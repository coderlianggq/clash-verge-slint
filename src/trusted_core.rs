//! Verify the bundled Windows core before the caller requests UAC.
//! The ordinary, unelevated engine's environment overrides do not apply here.
use anyhow::{Context, Result, anyhow, ensure};
use serde_yaml::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
    BCryptFinishHash, BCryptHashData,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_READ,
    GetFileInformationByHandle,
};

// Mihomo v1.19.35, windows-amd64-compatible, unpacked verge-mihomo.exe.
// Update only alongside a verified replacement in the installer.
const EXPECTED_SHA256: [u8; 32] = [
    0xc9, 0xfd, 0x94, 0xdd, 0xd9, 0x22, 0xbb, 0xf0, 0x15, 0x1d, 0x04, 0x6f, 0x3b, 0x3d, 0xb4, 0xf4,
    0xbe, 0x02, 0xda, 0x9f, 0x8b, 0xfc, 0x32, 0xcf, 0x28, 0x8a, 0xcd, 0xe0, 0xcd, 0x50, 0x7f, 0x27,
];

struct Hash(BCRYPT_HASH_HANDLE);

impl Drop for Hash {
    fn drop(&mut self) {
        // SAFETY: only a successful BCryptCreateHash initializes this owner.
        unsafe { BCryptDestroyHash(self.0) };
    }
}

fn check_status(status: i32) -> Result<()> {
    ensure!(status >= 0, "Windows SHA-256 校验失败（0x{status:08X}）");
    Ok(())
}

fn sha256(reader: &mut impl Read) -> Result<[u8; 32]> {
    let mut raw = null_mut();
    // SAFETY: Windows 10+ supplies the SHA-256 pseudo-handle. CNG owns the
    // hash object buffer, and this unkeyed hash requires no secret buffer.
    check_status(unsafe {
        BCryptCreateHash(
            BCRYPT_SHA256_ALG_HANDLE,
            &mut raw,
            null_mut(),
            0,
            null(),
            0,
            0,
        )
    })?;
    let hash = Hash(raw);
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("读取随附内核失败"),
        };
        // SAFETY: count never exceeds the 64 KiB buffer and the hash is live.
        check_status(unsafe { BCryptHashData(hash.0, buffer.as_ptr(), count as u32, 0) })?;
    }
    let mut digest = [0_u8; 32];
    // SAFETY: SHA-256 always writes 32 bytes into the supplied output buffer.
    check_status(unsafe { BCryptFinishHash(hash.0, digest.as_mut_ptr(), digest.len() as u32, 0) })?;
    Ok(digest)
}

fn check_directory(dir: &Path) -> Result<()> {
    // FILE_FLAG_OPEN_REPARSE_POINT applies to the final component only.
    for path in dir.ancestors() {
        let meta = fs::symlink_metadata(path).context("无法检查内核所在目录")?;
        ensure!(
            meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "内核所在路径包含目录链接或重解析点，已取消提权"
        );
    }
    Ok(())
}

fn locked_file(path: &Path) -> Result<File> {
    check_directory(path.parent().context("文件目录无效")?)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE) == 0,
        "拒绝设备文件或重解析点"
    );
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file is open and the output structure is valid for this call.
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1,
        "无法确认文件为唯一副本，已取消提权"
    );
    Ok(file)
}

/// Retain the returned File across the entire elevation and process-creation
/// call. Its sharing mode denies writes, deletion and replacement of this file.
pub fn verified() -> Result<(PathBuf, File)> {
    let exe = std::env::current_exe().context("无法确定程序位置")?;
    let dir = exe
        .parent()
        .filter(|p| p.is_absolute())
        .context("无法确定程序目录")?;
    let path = dir.join("verge-mihomo.exe");
    let mut file =
        locked_file(&path).context("无法锁定随附的 verge-mihomo.exe，请检查安装文件和占用情况")?;
    ensure!(
        sha256(&mut file)? == EXPECTED_SHA256,
        "内核与随附版本不匹配，已取消提权。请重新安装完整的 Clash Verge Slint"
    );
    file.rewind().context("无法重置内核文件读取位置")?;
    check_directory(dir)?;
    Ok((path, file))
}

// The desktop renderer resolves merges before serializing. Reject merge
// directives, tagged data, command hooks and executable plugins. Preserve
// the built-in Shadowsocks transports used in ordinary subscriptions.
fn check_options(value: &Value) -> Result<()> {
    match value {
        Value::Mapping(map) => {
            for (key, child) in map {
                if let Some(key) = key.as_str() {
                    let key = key.trim().to_ascii_lowercase().replace('_', "-");
                    ensure!(
                        !key.starts_with("hook-")
                            && !key.starts_with("script-")
                            && !key.ends_with("-hook")
                            && !matches!(
                                key.as_str(),
                                "<<" | "script"
                                    | "scripts"
                                    | "hook"
                                    | "hooks"
                                    | "exec"
                                    | "executable"
                                    | "execute"
                                    | "command"
                                    | "commands"
                                    | "shell"
                                    | "cmd"
                                    | "post-up"
                                    | "post-down"
                                    | "pre-up"
                                    | "pre-down"
                                    | "plugin-path"
                                    | "plugin-command"
                                    | "external-program"
                                    | "program"
                                    | "executable-path"
                                    | "command-line"
                                    | "run"
                                    | "listen"
                                    | "listen-port"
                                    | "listeners"
                            ),
                        "提权配置包含额外监听、命令或未展开的合并字段"
                    );
                    if key == "plugin" {
                        ensure!(
                            matches!(
                                child.as_str(),
                                Some(
                                    "" | "obfs"
                                        | "v2ray-plugin"
                                        | "gost-plugin"
                                        | "shadow-tls"
                                        | "restls"
                                        | "jls"
                                        | "kcptun"
                                )
                            ),
                            "提权配置只允许内核自带的协议插件"
                        );
                    }
                    if key == "type" || key == "mode" {
                        let kind = child
                            .as_str()
                            .unwrap_or_default()
                            .trim()
                            .to_ascii_lowercase();
                        ensure!(
                            !matches!(
                                kind.as_str(),
                                "script" | "exec" | "command" | "shell" | "external"
                            ),
                            "不支持执行外部程序的配置"
                        );
                    }
                }
                check_options(child)?;
            }
        }
        Value::Sequence(items) => {
            for item in items {
                check_options(item)?;
            }
        }
        Value::Tagged(_) => return Err(anyhow!("提权配置不允许自定义 YAML 标签")),
        _ => {}
    }
    Ok(())
}

fn check_runtime_fields(config: &Value, dir: &Path) -> Result<()> {
    let root = config.as_mapping().context("运行配置格式无效")?;
    let controller = config["external-controller"]
        .as_str()
        .and_then(|v| v.strip_prefix("127.0.0.1:"))
        .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|p| p.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .context("控制器必须使用有效的本机回环地址和端口")?;
    let mixed = config["mixed-port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .context("混合端口无效")?;
    ensure!(
        mixed > 0
            && mixed != controller
            && config["allow-lan"].as_bool() == Some(false)
            && config["bind-address"].as_str() == Some("127.0.0.1")
            && config["tun"]["enable"].as_bool() == Some(false)
            && config["tun"]
                .get("file-descriptor")
                .is_none_or(|fd| fd.as_u64() == Some(0)),
        "提权配置必须仅在本机监听，并由程序单独开启 TUN"
    );
    // Engine::start generates the random value. Never echo it or a YAML error
    // containing credentials or subscription URLs to the user or the log.
    ensure!(
        config["secret"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
        "控制器密钥格式不正确"
    );
    for key in root.keys() {
        let raw = key.as_str().context("运行配置包含无效的顶层字段")?;
        let name = raw.trim().to_ascii_lowercase().replace('_', "-");
        let allowed = match name.as_str() {
            "external-controller"
            | "allow-lan"
            | "bind-address"
            | "tun"
            | "mixed-port"
            | "secret"
            | "dns"
            | "proxy-providers"
            | "rule-providers" => raw == name,
            "port" | "socks-port" | "redir-port" | "tproxy-port" | "ss-config" | "vmess-config"
            | "tuic-server" | "tunnels" | "authentication" | "skip-auth-prefixes"
            | "lan-allowed-ips" | "lan-disallowed-ips" | "iptables" | "tls" | "pprof" | "ntp"
            | "ebpf" | "routing-mark" => false,
            _ => !name.starts_with("external-"),
        };
        ensure!(allowed, "提权配置包含额外的控制、认证或监听字段");
    }
    check_options(config)?;
    // profiles::prepare removes custom write paths from downloaded providers.
    for section in ["proxy-providers", "rule-providers"] {
        let Some(providers) = config[section].as_mapping() else {
            continue;
        };
        for entry in providers.values() {
            if entry["type"].as_str() != Some("file") {
                ensure!(entry.get("path").is_none(), "远程资源不能指定缓存文件路径");
                continue;
            }
            let relative = entry["path"].as_str().context("本地资源路径无效")?;
            ensure!(
                !relative.contains(':')
                    && Path::new(relative)
                        .components()
                        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
                "本地资源必须位于应用数据目录"
            );
            locked_file(&dir.join(relative)).context("无法验证本地资源文件")?;
        }
    }
    Ok(())
}

/// The elevated supervisor must retain this handle until its child exits.
pub fn checked_runtime(path: &Path) -> Result<File> {
    ensure!(
        path.is_absolute()
            && path.file_name().is_some_and(|n| n == "runtime.yaml")
            && !path.components().any(|c| matches!(c, Component::ParentDir)),
        "无效的运行配置路径"
    );
    let mut file = locked_file(path).context("运行配置无法锁定，请重新启动内核")?;
    // Imported documents are capped at 4 MiB, but serialization can expand
    // inline lists and resolved YAML anchors.
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut contents = Vec::new();
    file.by_ref().take(LIMIT + 1).read_to_end(&mut contents)?;
    ensure!(contents.len() as u64 <= LIMIT, "提权运行配置超过 16 MiB");
    let config: Value = serde_yaml::from_slice(&contents)
        .map_err(|_| anyhow!("运行配置 YAML 无效或存在重复字段"))?;
    let dir = path.parent().context("无法确定运行配置目录")?;
    check_runtime_fields(&config, dir)?;
    check_directory(dir)?;
    file.rewind()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
mixed-port: 17897
external-controller: 127.0.0.1:19097
allow-lan: false
bind-address: 127.0.0.1
secret: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'
tun: {enable: false, auto-route: true, dns-hijack: ['any:53']}
proxies: [{name: Demo, type: ss, plugin: v2ray-plugin, plugin-opts: {mode: websocket}}]
rule-providers: {main: {type: http, url: 'https://example.invalid/rules'}}
rules: ['MATCH,DIRECT']
"#;

    #[test]
    fn guards_control_plane_and_preserves_builtin_transports() {
        let dir = Path::new(".");
        let valid: Value = serde_yaml::from_str(CONFIG).unwrap();
        check_runtime_fields(&valid, dir).unwrap();
        for (key, value) in [
            ("secret", "short"),
            ("external-controller", "0.0.0.0:19097"),
            ("external-controller", "127.0.0.1:0"),
            ("external-controller", "127.0.0.1:17897"),
            ("external-controller-pipe", "pipe"),
            ("bind-address", "*"),
            ("allow-lan", "true"),
            ("tun", "{enable: true}"),
            ("dns", "{enable: true, listen: '127.0.0.1:53'}"),
            ("listeners", "[]"),
            ("hooks", "{post-up: command}"),
            ("proxies", "[{type: ss, plugin: custom.exe}]"),
            ("proxy-providers", "{p: {type: http, path: file.yaml}}"),
        ] {
            let mut changed = valid.clone();
            changed[key] = serde_yaml::from_str(value).unwrap_or_else(|_| Value::from(value));
            assert!(check_runtime_fields(&changed, dir).is_err(), "{key}");
        }
    }

    #[test]
    fn cng_hashes_multiple_chunks() {
        // NIST SHA-256 test vector, one million lowercase 'a' bytes.
        let digest = sha256(&mut io::repeat(b'a').take(1_000_000)).unwrap();
        let hex = digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hex,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }
}
