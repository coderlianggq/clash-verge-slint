//! Elevate only the short-lived device helper. The GUI, the subscription,
//! controller and Mihomo always run as the desktop user.
use crate::{engine::ManagedChild, mihomo::Client, tun_ipc as ipc};
use anyhow::{Context, Result, bail, ensure};
use ipnet::IpNet;
use serde_yaml::Value;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::DirBuilderExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

fn paths(tun: &Value, keys: &[&str]) -> Result<Vec<IpNet>> {
    let mut nets = vec![];
    for key in keys {
        let Some(values) = tun.get(*key).filter(|v| !v.is_null()) else {
            continue;
        };
        for v in values.as_sequence().context(tr!(
            "TUN 路由应为 CIDR 列表",
            "TUN routes must be a list of CIDR blocks"
        ))? {
            let net = v
                .as_str()
                .and_then(|s| s.parse::<IpNet>().ok())
                .context(tr!("TUN 地址段格式无效", "Invalid TUN address range"))?;
            nets.push(net.trunc());
            ensure!(
                nets.len() <= ipc::MAX_ROUTES,
                tr!("TUN 路由数量超出限制", "Too many TUN routes")
            );
        }
    }
    Ok(IpNet::aggregate(&nets))
}

fn split(net: IpNet, exclude: &[IpNet], out: &mut Vec<IpNet>) -> Result<()> {
    if exclude.iter().any(|e| e.contains(&net)) {
        return Ok(());
    }
    if net.prefix_len() == 0 || exclude.iter().any(|e| net.contains(e)) {
        for child in net.subnets(net.prefix_len() + 1)? {
            split(child, exclude, out)?;
        }
    } else {
        ensure!(
            out.len() < ipc::MAX_ROUTES,
            tr!(
                "展开后的 TUN 路由超过 128 条，请简化排除地址",
                "The expanded list exceeds 128 TUN routes. Simplify the excluded address ranges."
            )
        );
        out.push(net);
    }
    Ok(())
}
struct Plan {
    v6: bool,
    nets: Vec<IpNet>,
}
impl Plan {
    fn new(payload: &str) -> Result<Self> {
        let cfg: Value = serde_yaml::from_str(payload).map_err(|_| {
            anyhow::anyhow!(tr!(
                "无法读取临时 TUN 配置",
                "Could not read the temporary TUN configuration"
            ))
        })?;
        let tun = &cfg["tun"];
        for key in [
            "route-address-set",
            "route-exclude-address-set",
            "include-uid",
            "exclude-uid",
            "include-uid-range",
            "exclude-uid-range",
            "include-interface",
            "exclude-interface",
        ] {
            ensure!(
                tun[key].is_null() || tun[key].as_sequence().is_some_and(Vec::is_empty),
                trf!(
                    "当前平台的按需 TUN 不支持 {key}，已保留普通内核",
                    "On-demand TUN on this platform does not support {key}. The standard core is still running."
                )
            );
        }
        ensure!(
            tun["auto-redirect"] != true && tun["strict-route"] != true,
            tr!(
                "当前平台的按需 TUN 不支持自动重定向或严格路由",
                "On-demand TUN on this platform does not support automatic redirection or strict routing"
            )
        );
        let v6 = cfg["ipv6"].as_bool().unwrap_or(false);
        let mut include = paths(
            tun,
            &[
                "route-address",
                "inet4-route-address",
                "inet6-route-address",
            ],
        )?;
        let exclude = paths(
            tun,
            &[
                "route-exclude-address",
                "inet4-route-exclude-address",
                "inet6-route-exclude-address",
            ],
        )?;
        if include.is_empty() {
            include.push("0.0.0.0/0".parse()?);
            if v6 {
                include.push("::/0".parse()?);
            }
        }
        let mut nets = vec![];
        for net in include {
            if net.addr().is_ipv4() || v6 {
                split(net, &exclude, &mut nets)?;
            }
        }
        ensure!(
            !nets.is_empty(),
            tr!("没有可用的 TUN 路由", "No usable TUN routes")
        );
        Ok(Self { v6, nets })
    }
    fn send(&self, mut conn: impl Write) -> Result<()> {
        conn.write_all(&[u8::from(self.v6), self.nets.len() as u8])?;
        for net in &self.nets {
            let mut buf = [0; 48];
            let cidr = net.to_string();
            buf[..cidr.len()].copy_from_slice(cidr.as_bytes());
            conn.write_all(&buf)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn request(uid: u32, id: &str) -> Result<Command> {
    use std::os::unix::fs::MetadataExt;
    let path = Path::new("/usr/lib/clash-verge-slint/verge-tun");
    for p in path.ancestors() {
        let m = fs::symlink_metadata(p).context(tr!(
            "请先安装官方 DEB 安装包",
            "Install the official DEB package first"
        ))?;
        ensure!(
            m.uid() == 0 && m.mode() & 0o022 == 0 && !m.is_symlink(),
            tr!(
                "TUN 辅助程序路径权限不正确，请重新安装",
                "Incorrect permissions on the TUN helper path. Reinstall the app."
            )
        );
    }
    let mut cmd = Command::new("/usr/bin/pkexec");
    cmd.arg("--disable-internal-agent")
        .arg(path)
        .arg(uid.to_string())
        .arg(id);
    Ok(cmd)
}
#[cfg(target_os = "macos")]
fn request(uid: u32, id: &str) -> Result<Command> {
    let digest = option_env!("VERGE_TUN_HELPER_SHA256").context(tr!(
        "请使用 DMG 中已绑定 TUN 助手的应用",
        "Use the app from the DMG that includes the verified TUN helper"
    ))?;
    ensure!(
        digest.len() == 64 && digest.bytes().all(|x| x.is_ascii_hexdigit()),
        tr!("辅助程序摘要无效", "Invalid TUN helper checksum")
    );
    let app = Path::new("/Applications/Clash Verge Slint.app/Contents/MacOS");
    ensure!(
        std::env::current_exe()? == app.join("verge-slint"),
        tr!(
            "请先将应用拖入「应用程序」，再从那里启动",
            "Drag the app into Applications and launch it from there"
        )
    );
    // Only constant paths and validated numeric identifiers reach the shell.
    // Copy to a root-only staging directory BEFORE checking the pinned digest.
    // Do not execute a second lookup through a user-writable application path.
    let prompt = tr!(
        "Clash Verge Slint 需要创建临时虚拟网卡。关闭 TUN 后辅助程序将退出。",
        "Clash Verge Slint needs to create a temporary virtual network adapter. The helper will quit when you turn off TUN."
    );
    let script = r#"on run argv
set promptText to item 2 of argv
set shellText to item 1 of argv
with timeout of 86400 seconds
    do shell script shellText with prompt promptText with administrator privileges
end timeout
end run"#;
    let shell = format!(
        r#"set -eu
umask 077
cd /private/var/tmp
d=$(/usr/bin/mktemp -d /private/var/tmp/cvs.XXXXXXXX)
trap '/bin/rm -f "$d/helper"; /bin/rmdir "$d"' EXIT
/bin/cat '/Applications/Clash Verge Slint.app/Contents/MacOS/verge-tun' > "$d/helper"
test "$(/usr/bin/shasum -a 256 < "$d/helper" | /usr/bin/awk '{{print $1}}')" = '{digest}'
/bin/chmod 500 "$d/helper"
"$d/helper" {uid} {id}"#
    );
    let mut cmd = Command::new("/usr/bin/osascript");
    cmd.args(["-e", script, &shell, prompt]);
    Ok(cmd)
}
struct Rendezvous(PathBuf);
impl Drop for Rendezvous {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("tun"));
        let _ = fs::remove_dir(&self.0);
    }
}
#[cfg(test)]
pub static TEST_AUTH: std::sync::OnceLock<fn(u32, &str) -> Result<Command>> =
    std::sync::OnceLock::new();

fn authorize() -> Result<UnixStream> {
    let uid = nix::unistd::Uid::current().as_raw();
    let id = format!("{:032x}", rand::random::<u128>());
    let path = ipc::directory(uid, &id)?;
    fs::DirBuilder::new().mode(0o700).create(&path)?;
    let guard = Rendezvous(path);
    let listener = UnixListener::bind(guard.0.join("tun"))?;
    listener.set_nonblocking(true)?;
    #[cfg(test)]
    let request = TEST_AUTH.get().copied().unwrap_or(request);
    let mut child = request(uid, &id)?
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(if cfg!(test) {
            Stdio::inherit()
        } else {
            Stdio::null()
        })
        .spawn()
        .context(tr!("无法启动系统授权，请检查安装文件或桌面授权组件", "Could not request system authorization. Check the installation and your desktop's authentication agent."))?;
    let until = Instant::now() + Duration::from_secs(120);
    let result = (|| -> Result<UnixStream> {
        loop {
            match listener.accept() {
                Ok((sock, _)) => {
                    ensure!(
                        ipc::peer(&sock)? == 0,
                        tr!(
                            "虚拟网卡助手未获得系统授权",
                            "The system did not authorize the TUN helper"
                        )
                    );
                    sock.set_read_timeout(Some(Duration::from_secs(20)))?;
                    sock.set_write_timeout(Some(Duration::from_secs(5)))?;
                    return Ok(sock);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
            if child.try_wait()?.is_some() {
                bail!(tr!(
                    "已取消授权或 TUN 助手启动失败，请检查安装位置与系统授权组件",
                    "Authorization was canceled or the TUN helper failed to start. Check the installation path and system authorization settings."
                ));
            }
            ensure!(
                Instant::now() < until,
                tr!(
                    "系统授权超时，普通代理仍在运行",
                    "Authorization timed out. The standard proxy is still running."
                )
            );
            sleep(Duration::from_millis(80));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    result
}

pub struct Broker {
    conn: UnixStream,
    file: Option<File>,
    name: String,
    fd: i32,
    child: Option<ManagedChild>,
    plan: Plan,
}
impl Broker {
    pub fn authorize(payload: &str) -> Result<Self> {
        let plan = Plan::new(payload)?;
        let conn = authorize()?;
        let (file, name) = ipc::receive(&conn)?;
        Ok(Self {
            conn,
            fd: file.as_raw_fd(),
            name,
            file: Some(file),
            child: None,
            plan,
        })
    }
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn simulated(file: File, conn: UnixStream) -> Result<Self> {
        Ok(Self {
            conn,
            fd: file.as_raw_fd(),
            name: "utun12".into(),
            file: Some(file),
            child: None,
            plan: Plan::new("tun: {}")?,
        })
    }
    pub fn start(&mut self, dir: &Path, binary: &Path, _: &str) -> Result<()> {
        self.child = Some(ManagedChild::launch_inner(
            binary,
            dir,
            &dir.join("runtime.yaml"),
            false,
            Some(self.fd),
        )?);
        self.file.take();
        Ok(())
    }
    pub fn stage(&self, client: &Client, payload: &str) -> Result<()> {
        let mut cfg: Value = serde_yaml::from_str(payload)
            .map_err(|_| anyhow::anyhow!(tr!("临时配置无效", "Invalid temporary configuration")))?;
        // Routing belongs only to the helper. Never ask the ordinary core to
        // run firewall hooks or update system DNS. Bind outbound traffic to
        // the detected physical interface, not the newly-created device.
        cfg["dns"]["fake-ip-range"] = "198.18.0.1/16".into();
        cfg["tun"] = serde_yaml::to_value(serde_json::json!({
            "enable":false,"device":self.name,"file-descriptor":self.fd,
            "auto-route":false,"auto-detect-interface":true,"auto-redirect":false,
            "stack":"gvisor","mtu":1500,"dns-hijack":cfg["tun"]["dns-hijack"],
            "dns-mode":"disabled","inet6-address":["fdfe:dcba:9876::1/126"]
        }))?;
        let staged = serde_yaml::to_string(&cfg).map_err(|_| {
            anyhow::anyhow!(tr!(
                "无法生成 TUN 配置",
                "Could not generate the TUN configuration"
            ))
        })?;
        client.prepare_tun(&staged)
    }
    pub fn verify(&self, view: &serde_json::Value) -> Result<()> {
        let t = &view["tun"];
        ensure!(
            t["enable"] == false
                && t["auto-route"] == false
                && t["auto-detect-interface"] == true
                && t["file-descriptor"] == self.fd
                && t["device"] == self.name,
            tr!(
                "虚拟网卡设备校验未通过",
                "Could not verify the virtual network adapter"
            )
        );
        Ok(())
    }
    pub fn mark_active(&self) -> Result<()> {
        self.plan.send(&self.conn)?;
        let mut result = [0];
        (&self.conn).read_exact(&mut result).context(tr!(
            "无法添加 TUN 路由，检查系统权限或其他 VPN 的路由冲突",
            "Could not add TUN routes. Check system permissions and conflicting VPN routes."
        ))?;
        ensure!(
            result == *b"1",
            tr!("TUN 路由未生效", "TUN routes did not take effect")
        );
        Ok(())
    }
    pub fn alive(&mut self) -> bool {
        // The socket remains quiet after routing. EOF or hangup means the
        // privileged session ended, even if the child has not yet stopped.
        let mut poll = libc::pollfd {
            fd: self.conn.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll borrows one valid descriptor synchronously.
        let n = unsafe { libc::poll(&mut poll, 1, 0) };
        (n == 0 || (n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted))
            && self.child.as_mut().is_some_and(|p| !p.finished())
    }
}
impl Drop for Broker {
    fn drop(&mut self) {
        let _ = self.conn.shutdown(std::net::Shutdown::Write);
        self.child.take();
        self.file.take();
        let _ = self.conn.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = (&self.conn).read(&mut [0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_routes_never_replace_the_default_and_preserve_exclusions() -> Result<()> {
        let p =
            Plan::new("ipv6: true\ntun: { route-exclude-address: ['192.168.0.0/16','fd00::/8'] }")?;
        assert!(p.nets.iter().all(|net| net.prefix_len() > 0));
        for (ip, expected) in [
            ("192.168.1.2", false),
            ("fd00::1", false),
            ("1.1.1.1", true),
            ("2606:4700:4700::1111", true),
        ] {
            let address = ip.parse::<std::net::IpAddr>()?;
            assert_eq!(p.nets.iter().any(|net| net.contains(&address)), expected);
        }
        assert!(Plan::new("tun: {route-address: ['not-cidr']}").is_err());
        assert!(Plan::new("tun: {strict-route: true}").is_err());
        Ok(())
    }
}
