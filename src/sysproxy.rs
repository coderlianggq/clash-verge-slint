//! The app owns a proxy setting only while it exactly matches its saved target.
//! A durable journal is created before the first OS write, so a later launch can
//! recover after a crash. Merely querying status never creates files or prompts.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
};

const BACKUP: &str = "system-proxy-backup.json";
fn proxy_changed() -> &'static str {
    tr!(
        "系统代理已被外部修改。已保留备份，未覆盖当前设置",
        "Another app changed the system proxy. Your current settings and backup have been preserved."
    )
}

pub fn status(dir: &Path) -> Result<bool> {
    is_active::<platform::Settings>(dir)
}

/// A failed restore may be caused by an external edit. A mismatch alone does
/// not prove that stopping the core is safe (e.g. only HTTPS was changed).
pub fn still_points_here(dir: &Path) -> Result<bool> {
    let saved = load::<platform::Settings>(dir)?.context(tr!(
        "缺少系统代理备份，无法确认原代理端口",
        "The system proxy backup is missing. The original proxy port cannot be verified."
    ))?;
    saved.original.references(saved.port)
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn local_host(value: &str) -> Result<bool> {
    let host = value.trim();
    ensure!(
        !host.is_empty(),
        tr!("代理主机名为空", "The proxy host is empty")
    );
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Ok(ip.is_loopback() || ip.is_unspecified());
    }
    Ok(
        match url::Host::parse(host).context(tr!("无法识别代理主机", "Unrecognized proxy host"))?
        {
            url::Host::Ipv4(ip) => ip.is_loopback() || ip.is_unspecified(),
            url::Host::Ipv6(ip) => ip.is_loopback() || ip.is_unspecified(),
            url::Host::Domain(name) => name.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        },
    )
}

#[cfg(any(windows, test))]
fn wininet_targets(server: &str, port: u16) -> Result<bool> {
    let mut parsed = false;
    for spec in server.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let endpoint = spec.split_once('=').map_or(spec, |(_, addr)| addr.trim());
        ensure!(
            !endpoint.chars().any(char::is_whitespace),
            tr!(
                "无法确定 Windows 代理目标",
                "Could not determine the Windows proxy destination"
            )
        );
        let endpoint = endpoint
            .split_once("://")
            .map_or(endpoint, |(_, addr)| addr);
        let (host, raw) = endpoint.rsplit_once(':').context(tr!(
            "无法确定 Windows 代理端口",
            "Could not determine the Windows proxy port"
        ))?;
        let number: u16 = raw.parse().context(tr!(
            "无法确定 Windows 代理端口",
            "Could not determine the Windows proxy port"
        ))?;
        ensure!(
            number != 0,
            tr!("无效的 Windows 代理端口", "Invalid Windows proxy port")
        );
        if local_host(host)? && number == port {
            return Ok(true);
        }
        parsed = true;
    }
    ensure!(
        parsed,
        tr!("Windows 代理地址为空", "The Windows proxy address is empty")
    );
    Ok(false)
}

pub fn enable(dir: &Path, port: u16) -> Result<()> {
    #[cfg(target_os = "linux")]
    platform::check_session(port)?;
    turn_on::<platform::Settings>(dir, port)
}

pub fn disable(dir: &Path) -> Result<()> {
    turn_off::<platform::Settings>(dir)
}

trait Proxy: Eq + Serialize + DeserializeOwned {
    // None selects the active network. Restore always addresses the saved one.
    fn read(saved: Option<&Self>) -> Result<Self>;
    fn local(&self, port: u16) -> Self;
    fn replace(&self, next: &Self) -> Result<()>;
    fn is_effective(&self) -> Result<bool> {
        Ok(*self == Self::read(None)?)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Backup<P> {
    version: u8,
    original: P,
    port: u16,
}

fn load<P: Proxy>(dir: &Path) -> Result<Option<Backup<P>>> {
    let file = match File::open(dir.join(BACKUP)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(e).context(tr!(
                "无法读取系统代理备份",
                "Could not read the system proxy backup"
            ));
        }
    };
    let saved: Backup<P> = serde_json::from_reader(file).context(tr!(
        "系统代理备份损坏，未修改设置",
        "The system proxy backup is corrupted. Settings are unchanged."
    ))?;
    ensure!(
        saved.version == 1 && saved.port != 0,
        tr!(
            "系统代理备份格式不受支持",
            "Unsupported system proxy backup format"
        )
    );
    Ok(Some(saved))
}

fn lock(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("system-proxy.lock"))?;
    file.try_lock().context(tr!(
        "另一项系统代理操作正在进行",
        "Another system proxy operation is in progress"
    ))?;
    Ok(file)
}

fn save<P: Proxy>(dir: &Path, backup: &Backup<P>) -> Result<()> {
    let path = dir.join(BACKUP);
    let temp = path.with_extension("tmp");
    // The lock excludes other writers. A stale temporary file cannot represent
    // a committed operation because the OS is only touched after this rename.
    if temp.try_exists()? {
        fs::remove_file(&temp)?;
    }
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&temp)?;
    file.write_all(&serde_json::to_vec_pretty(backup)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

fn is_active<P: Proxy>(dir: &Path) -> Result<bool> {
    let Some(saved) = load::<P>(dir)? else {
        return Ok(false);
    };
    saved.original.local(saved.port).is_effective()
}

fn turn_on<P: Proxy>(dir: &Path, port: u16) -> Result<()> {
    ensure!(
        port != 0,
        tr!("代理端口不能为 0", "The proxy port cannot be 0")
    );
    let _lock = lock(dir)?;
    if let Some(saved) = load::<P>(dir)? {
        let current = P::read(Some(&saved.original))?;
        if current == saved.original.local(saved.port) {
            ensure!(
                saved.port == port,
                tr!(
                    "请先关闭系统代理再切换端口",
                    "Turn off the system proxy before changing ports"
                )
            );
            ensure!(
                current == P::read(None)?,
                tr!(
                    "当前网络已切换，请先恢复原网络的代理设置",
                    "The network has changed. Restore the proxy settings for the original network first."
                )
            );
            return Ok(());
        }
        ensure!(current == saved.original, proxy_changed());
        // An interrupted operation already left the network in its initial state.
        fs::remove_file(dir.join(BACKUP))?;
    }
    let original = P::read(None)?;
    let local = original.local(port);
    ensure!(
        original != local,
        tr!(
            "该端口已经由其他程序设为系统代理，未接管",
            "Another app already uses this port for the system proxy. Settings are unchanged."
        )
    );
    let saved = Backup {
        version: 1,
        original,
        port,
    };
    save(dir, &saved).context(tr!(
        "保存代理备份失败，未修改设置",
        "Could not save the proxy backup. Settings are unchanged."
    ))?;
    let result = saved.original.replace(&local).and_then(|_| {
        ensure!(
            P::read(None)? == local,
            tr!(
                "系统代理写入后校验失败",
                "Could not verify the new system proxy settings"
            )
        );
        Ok(())
    });
    if let Err(err) = result {
        if let Err(restore) = restore(dir, &saved) {
            bail!(trf!(
                "无法设置代理 ({err:#})，恢复失败 ({restore:#})，请检查 {BACKUP}",
                "Could not set the proxy ({err:#}) or restore the previous settings ({restore:#}). Check {BACKUP}."
            ));
        }
        return Err(err).context(tr!(
            "无法设置系统代理，已保留原设置",
            "Could not set the system proxy. The original settings are unchanged."
        ));
    }
    Ok(())
}

fn restore<P: Proxy>(dir: &Path, saved: &Backup<P>) -> Result<()> {
    let current = P::read(Some(&saved.original))?;
    if current != saved.original {
        ensure!(current == saved.original.local(saved.port), proxy_changed());
        current.replace(&saved.original)?;
        ensure!(
            P::read(Some(&saved.original))? == saved.original,
            tr!(
                "代理恢复校验失败，已保留备份",
                "Could not verify the restored proxy settings. The backup has been retained."
            )
        );
    }
    fs::remove_file(dir.join(BACKUP)).context(tr!(
        "设置已恢复，清理备份失败",
        "The settings were restored, but the backup could not be removed"
    ))
}

fn turn_off<P: Proxy>(dir: &Path) -> Result<()> {
    let _lock = lock(dir)?;
    if let Some(saved) = load::<P>(dir)? {
        restore(dir, &saved)?;
    }
    Ok(())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{ptr, slice};
    use windows_sys::Win32::{Foundation::GlobalFree, Networking::WinInet::*};

    // Only the LAN server and mode flags are touched. WinINet preserves bypass
    // lists, the saved PAC URL, VPN profiles and machine-wide WinHTTP settings.
    #[derive(Serialize, Deserialize, PartialEq, Eq)]
    pub(super) struct Settings {
        flags: u32,
        server: String,
    }

    type OptionW = INTERNET_PER_CONN_OPTIONW;
    type ListW = INTERNET_PER_CONN_OPTION_LISTW;

    impl Settings {
        pub(super) fn references(&self, port: u16) -> Result<bool> {
            let current = Self::read(Some(self))?;
            if current.flags & PROXY_TYPE_PROXY != 0 && wininet_targets(&current.server, port)? {
                return Ok(true);
            }
            ensure!(
                current.flags != 0 && current.flags & !(PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY) == 0,
                tr!(
                    "存在自动配置或未知代理模式，无法确定代理目标",
                    "Automatic configuration or an unknown proxy mode prevents detection of the proxy destination"
                )
            );
            Ok(false)
        }
    }

    fn options(flags_id: u32) -> [OptionW; 2] {
        [flags_id, INTERNET_PER_CONN_PROXY_SERVER].map(|dw_option| OptionW {
            dwOption: dw_option,
            ..Default::default()
        })
    }

    fn list(options: &mut [OptionW]) -> ListW {
        ListW {
            dwSize: size_of::<ListW>() as u32,
            dwOptionCount: options.len() as u32,
            pOptions: options.as_mut_ptr(),
            ..Default::default() // NULL connection name selects the user LAN profile.
        }
    }

    impl Proxy for Settings {
        fn read(_: Option<&Self>) -> Result<Self> {
            let mut values = options(INTERNET_PER_CONN_FLAGS_UI);
            let mut query = list(&mut values);
            let mut len = query.dwSize;
            // SAFETY: WinINet fills two typed options and allocates the optional
            // NUL-terminated UTF-16 string. Copy it before calling GlobalFree.
            unsafe {
                if InternetQueryOptionW(
                    ptr::null(),
                    INTERNET_OPTION_PER_CONNECTION_OPTION,
                    ptr::from_mut(&mut query).cast(),
                    &mut len,
                ) == 0
                {
                    return Err(io::Error::last_os_error()).context(tr!(
                        "无法读取 Windows 代理设置",
                        "Could not read the Windows proxy settings"
                    ));
                }
                let p = values[1].Value.pszValue;
                let server = if p.is_null() {
                    String::new()
                } else {
                    let mut n = 0;
                    while *p.add(n) != 0 {
                        n += 1;
                    }
                    let value = String::from_utf16(slice::from_raw_parts(p, n));
                    GlobalFree(p.cast());
                    value.context(tr!(
                        "现有代理地址不是有效的 UTF-16",
                        "The existing proxy address is not valid UTF-16"
                    ))?
                };
                Ok(Self {
                    flags: values[0].Value.dwValue,
                    server,
                })
            }
        }

        fn local(&self, port: u16) -> Self {
            Self {
                flags: PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY,
                server: format!("127.0.0.1:{port}"),
            }
        }

        fn replace(&self, next: &Self) -> Result<()> {
            ensure!(
                !next.server.contains('\0'),
                tr!("代理地址无效", "Invalid proxy address")
            );
            let mut server: Vec<u16> = next.server.encode_utf16().chain([0]).collect();
            let mut options = options(INTERNET_PER_CONN_FLAGS);
            options[0].Value.dwValue = next.flags;
            options[1].Value.pszValue = server.as_mut_ptr();
            let value = list(&mut options);
            ensure!(*self == Self::read(None)?, proxy_changed());
            // SAFETY: the list, option array and UTF-16 buffer outlive the call.
            unsafe {
                if InternetSetOptionW(
                    ptr::null(),
                    INTERNET_OPTION_PER_CONNECTION_OPTION,
                    ptr::from_ref(&value).cast(),
                    value.dwSize,
                ) == 0
                {
                    return Err(io::Error::last_os_error()).context(tr!(
                        "Windows 拒绝修改系统代理",
                        "Windows denied the system proxy change"
                    ));
                }
                for flag in [INTERNET_OPTION_SETTINGS_CHANGED, INTERNET_OPTION_REFRESH] {
                    if InternetSetOptionW(ptr::null(), flag, ptr::null(), 0) == 0 {
                        return Err(io::Error::last_os_error()).context(tr!(
                            "刷新 Windows 代理设置失败",
                            "Could not refresh the Windows proxy settings"
                        ));
                    }
                }
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use core_foundation::{
        base::{CFType, TCFType},
        dictionary::{CFDictionary, CFMutableDictionary},
        number::CFNumber,
        string::CFString,
    };
    use std::{collections::BTreeMap, ffi::c_void, ptr};

    type Ref = *const c_void;
    type Dict = CFDictionary<CFString, CFType>;

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCopyValue(store: Ref, key: Ref) -> Ref;
        fn SCDynamicStoreCopyProxies(store: Ref) -> Ref;
        fn SCPreferencesCreate(allocator: Ref, name: Ref, id: Ref) -> Ref;
        fn SCPreferencesCreateWithAuthorization(
            allocator: Ref,
            name: Ref,
            id: Ref,
            auth: Ref,
        ) -> Ref;
        fn SCPreferencesLock(prefs: Ref, wait: u8) -> u8;
        fn SCPreferencesUnlock(prefs: Ref) -> u8;
        fn SCPreferencesCommitChanges(prefs: Ref) -> u8;
        fn SCPreferencesApplyChanges(prefs: Ref) -> u8;
        fn SCNetworkServiceCopy(prefs: Ref, id: Ref) -> Ref;
        fn SCNetworkServiceCopyProtocol(service: Ref, kind: Ref) -> Ref;
        fn SCNetworkProtocolGetConfiguration(protocol: Ref) -> Ref;
        fn SCNetworkProtocolGetEnabled(protocol: Ref) -> u8;
        fn SCNetworkProtocolSetConfiguration(protocol: Ref, dictionary: Ref) -> u8;
        fn SCError() -> i32;
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn AuthorizationCreate(rights: Ref, env: Ref, flags: u32, auth: *mut Ref) -> i32;
        fn AuthorizationFree(auth: Ref, flags: u32) -> i32;
    }

    struct Authorization(Ref);
    impl Drop for Authorization {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    AuthorizationFree(self.0, 0);
                }
            }
        }
    }

    struct Lock<'a>(&'a CFType);
    impl Drop for Lock<'_> {
        fn drop(&mut self) {
            unsafe {
                SCPreferencesUnlock(self.0.as_CFTypeRef());
            }
        }
    }

    // Every object handed to this helper comes from a Create/Copy API.
    unsafe fn owned(raw: Ref, what: &str) -> Result<CFType> {
        ensure!(
            !raw.is_null(),
            trf!("{what}失败 (SC {})", "Could not {what} (SC {})", unsafe {
                SCError()
            })
        );
        Ok(unsafe { CFType::wrap_under_create_rule(raw) })
    }

    fn active_service() -> Result<String> {
        for key in ["State:/Network/Global/IPv4", "State:/Network/Global/IPv6"] {
            // Both dynamic-store keys are dictionaries containing a service UUID.
            let raw =
                unsafe { SCDynamicStoreCopyValue(ptr::null(), CFString::new(key).as_CFTypeRef()) };
            if raw.is_null() {
                continue;
            }
            let dict = unsafe { Dict::wrap_under_create_rule(raw.cast()) };
            if let Some(id) = dict
                .find(&CFString::new("PrimaryService"))
                .and_then(|v| v.downcast::<CFString>())
            {
                return Ok(id.to_string());
            }
        }
        bail!(tr!(
            "当前没有可用的主网络服务",
            "No primary network service is available"
        ))
    }

    // Exclude PAC URLs, credentials, exceptions and all unrelated system settings
    // from the journal. Missing keys are removed again on restore.
    const KEYS: [&str; 9] = [
        "HTTPEnable",
        "HTTPProxy",
        "HTTPPort",
        "HTTPSEnable",
        "HTTPSProxy",
        "HTTPSPort",
        "ProxyAutoConfigEnable",
        "ProxyAutoDiscoveryEnable",
        "SOCKSEnable",
    ];

    #[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
    enum Scalar {
        Text(String),
        Number(i32),
    }

    #[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
    pub(super) struct Settings {
        service: String,
        fields: BTreeMap<String, Scalar>,
    }

    impl Settings {
        fn snapshot(service: &str, dict: &Dict) -> Result<Self> {
            Self::read_fields(service, dict, &KEYS)
        }

        fn read_fields(service: &str, dict: &Dict, keys: &[&str]) -> Result<Self> {
            let mut fields = BTreeMap::new();
            for &key in keys {
                let Some(value) = dict.find(&CFString::new(key)) else {
                    continue;
                };
                let field = if let Some(s) = value.downcast::<CFString>() {
                    Scalar::Text(s.to_string())
                } else if let Some(n) = value.downcast::<CFNumber>().and_then(|n| n.to_i32()) {
                    Scalar::Number(n)
                } else {
                    bail!(trf!(
                        "无法安全备份代理设置 {key}",
                        "Could not safely back up the {key} proxy setting"
                    ));
                };
                fields.insert(key.to_owned(), field);
            }
            Ok(Self {
                service: service.to_owned(),
                fields,
            })
        }

        fn references_port(&self, port: u16) -> Result<bool> {
            for prefix in ["HTTP", "HTTPS", "SOCKS"] {
                match self.fields.get(&format!("{prefix}Enable")) {
                    None | Some(Scalar::Number(0)) => continue,
                    Some(Scalar::Number(1)) => (),
                    _ => bail!(trf!(
                        "无法确定 {prefix} 代理开关状态",
                        "Could not determine whether the {prefix} proxy is enabled"
                    )),
                }
                let Some(Scalar::Number(n)) = self.fields.get(&format!("{prefix}Port")) else {
                    bail!(trf!(
                        "无法确定 {prefix} 代理端口",
                        "Could not determine the {prefix} proxy port"
                    ));
                };
                ensure!(
                    (1..=65535).contains(n),
                    trf!("无效的 {prefix} 代理端口", "Invalid {prefix} proxy port")
                );
                if *n == i32::from(port) {
                    let Some(Scalar::Text(host)) = self.fields.get(&format!("{prefix}Proxy"))
                    else {
                        bail!(trf!(
                            "无法确定 {prefix} 代理地址",
                            "Could not determine the {prefix} proxy address"
                        ));
                    };
                    if local_host(host)? {
                        return Ok(true);
                    }
                }
            }
            for key in ["ProxyAutoConfigEnable", "ProxyAutoDiscoveryEnable"] {
                ensure!(
                    matches!(self.fields.get(key), None | Some(Scalar::Number(0))),
                    tr!(
                        "已启用自动代理，无法确认代理目标",
                        "Automatic proxy configuration is enabled. The proxy destination cannot be verified."
                    )
                );
            }
            Ok(false)
        }

        pub(super) fn references(&self, port: u16) -> Result<bool> {
            // Inspect the saved service even if Wi-Fi was disconnected since
            // activation. A failed ApplyChanges can also leave live settings
            // different from the persisted preferences.
            ensure!(
                !self.service.is_empty(),
                tr!(
                    "系统代理备份缺少网络服务标识",
                    "The system proxy backup is missing the network service ID"
                )
            );
            let current = Self::access(&self.service, None, true)?;
            if current.references_port(port)? {
                return Ok(true);
            }
            let raw = unsafe { SCDynamicStoreCopyProxies(ptr::null()) };
            ensure!(
                !raw.is_null(),
                tr!(
                    "无法读取当前生效的系统代理",
                    "Could not read the active system proxy settings"
                )
            );
            let dict = unsafe { Dict::wrap_under_create_rule(raw.cast()) };
            Self::inspection(&self.service, &dict)?.references_port(port)
        }

        fn inspection(service: &str, dict: &Dict) -> Result<Self> {
            let mut current = Self::snapshot(service, dict)?;
            // Read these for the safety check only. Do not journal or write them.
            current
                .fields
                .extend(Self::read_fields(service, dict, &["SOCKSProxy", "SOCKSPort"])?.fields);
            Ok(current)
        }

        fn access(service: &str, change: Option<(&Self, &Self)>, inspect: bool) -> Result<Self> {
            let mut auth = Authorization(ptr::null());
            let name = CFString::new("Clash Verge Slint");
            let null = ptr::null();
            // SAFETY: all CF Create/Copy references are owned for the duration of
            // the operation. Lock, prefs and auth drop in reverse acquisition order.
            unsafe {
                let prefs = if change.is_some() {
                    let result = AuthorizationCreate(null, null, 0, &mut auth.0);
                    ensure!(
                        result == 0,
                        trf!(
                            "无法获取 macOS 网络设置授权 ({result})",
                            "Could not obtain authorization to change macOS network settings ({result})"
                        )
                    );
                    SCPreferencesCreateWithAuthorization(null, name.as_CFTypeRef(), null, auth.0)
                } else {
                    SCPreferencesCreate(null, name.as_CFTypeRef(), null)
                };
                let prefs = owned(prefs, tr!("读取网络偏好设置", "read network preferences"))?;
                let p = prefs.as_CFTypeRef();
                let _lock = if change.is_some() {
                    ensure!(
                        SCPreferencesLock(p, 0) != 0,
                        trf!(
                            "网络设置正在使用或未获授权 (SC {})",
                            "Network settings are in use or access was denied (SC {})",
                            SCError()
                        )
                    );
                    Some(Lock(&prefs))
                } else {
                    None
                };
                let svc = owned(
                    SCNetworkServiceCopy(p, CFString::new(service).as_CFTypeRef()),
                    tr!("查找原网络服务", "find the original network service"),
                )?;
                let proto = owned(
                    SCNetworkServiceCopyProtocol(
                        svc.as_CFTypeRef(),
                        CFString::new("Proxies").as_CFTypeRef(),
                    ),
                    tr!("读取网络代理协议", "read the network proxy protocol"),
                )?;
                let protocol = proto.as_CFTypeRef();
                ensure!(
                    SCNetworkProtocolGetEnabled(protocol) != 0,
                    tr!(
                        "主网络服务的代理协议已停用",
                        "The proxy protocol is disabled on the primary network service"
                    )
                );
                let config = SCNetworkProtocolGetConfiguration(protocol);
                ensure!(
                    !config.is_null(),
                    tr!(
                        "未找到可安全备份的代理配置",
                        "No proxy settings could be safely backed up"
                    )
                );
                let dict = Dict::wrap_under_get_rule(config.cast());
                if inspect {
                    return Self::inspection(service, &dict);
                }
                let current = Self::snapshot(service, &dict)?;
                if let Some((expected, next)) = change {
                    ensure!(
                        current == *expected && service == next.service,
                        proxy_changed()
                    );
                    let mut updated = CFMutableDictionary::from(&dict);
                    for key in KEYS {
                        let id = CFString::new(key);
                        match next.fields.get(key) {
                            None => updated.remove(id),
                            Some(Scalar::Text(v)) => {
                                updated.set(id, CFString::new(v).into_CFType())
                            }
                            Some(Scalar::Number(v)) => {
                                updated.set(id, CFNumber::from(*v).into_CFType())
                            }
                        }
                    }
                    ensure!(
                        SCNetworkProtocolSetConfiguration(protocol, updated.as_CFTypeRef()) != 0,
                        trf!(
                            "macOS 拒绝修改代理设置 (SC {})",
                            "macOS denied the proxy settings change (SC {})",
                            SCError()
                        )
                    );
                    ensure!(
                        SCPreferencesCommitChanges(p) != 0,
                        trf!(
                            "提交代理设置失败 (SC {})",
                            "Could not save the proxy settings (SC {})",
                            SCError()
                        )
                    );
                    ensure!(
                        SCPreferencesApplyChanges(p) != 0,
                        trf!(
                            "应用代理设置失败 (SC {})",
                            "Could not apply the proxy settings (SC {})",
                            SCError()
                        )
                    );
                }
                Ok(current)
            }
        }
    }

    impl Proxy for Settings {
        fn read(saved: Option<&Self>) -> Result<Self> {
            let service = match saved {
                Some(s) => s.service.clone(),
                None => active_service()?,
            };
            Self::access(&service, None, false)
        }

        fn is_effective(&self) -> Result<bool> {
            if *self != Self::read(None)? {
                return Ok(false);
            }
            // A VPN or managed profile can override the primary service's
            // preferences. Check the active proxy dictionary as well.
            let raw = unsafe { SCDynamicStoreCopyProxies(ptr::null()) };
            ensure!(
                !raw.is_null(),
                tr!(
                    "无法读取当前生效的系统代理",
                    "Could not read the active system proxy settings"
                )
            );
            let dict = unsafe { Dict::wrap_under_create_rule(raw.cast()) };
            let live = Self::snapshot(&self.service, &dict)?;
            Ok(KEYS[..6]
                .iter()
                .all(|&k| live.fields.get(k) == self.fields.get(k))
                && KEYS[6..]
                    .iter()
                    .all(|&k| matches!(live.fields.get(k), None | Some(Scalar::Number(0)))))
        }

        fn local(&self, port: u16) -> Self {
            let mut next = self.clone();
            for prefix in ["HTTP", "HTTPS"] {
                next.fields
                    .insert(format!("{prefix}Enable"), Scalar::Number(1));
                next.fields
                    .insert(format!("{prefix}Proxy"), Scalar::Text("127.0.0.1".into()));
                next.fields
                    .insert(format!("{prefix}Port"), Scalar::Number(port.into()));
            }
            for key in [
                "ProxyAutoConfigEnable",
                "ProxyAutoDiscoveryEnable",
                "SOCKSEnable",
            ] {
                if let Some(field) = next.fields.get_mut(key) {
                    *field = Scalar::Number(0);
                }
            }
            next
        }

        fn replace(&self, next: &Self) -> Result<()> {
            Self::access(&self.service, Some((self, next)), false).map(|_| ())
        }
    }

    #[test]
    fn partial_external_edits_keep_the_original_port_protected() -> Result<()> {
        let mut current = Settings {
            service: "wifi".into(),
            fields: BTreeMap::new(),
        }
        .local(7890);
        current
            .fields
            .insert("HTTPPort".into(), Scalar::Number(8080));
        assert!(current.references_port(7890)?);
        current
            .fields
            .insert("HTTPSEnable".into(), Scalar::Number(0));
        assert!(!current.references_port(7890)?);
        current
            .fields
            .insert("SOCKSEnable".into(), Scalar::Number(1));
        assert!(current.references_port(7890).is_err());
        current
            .fields
            .insert("SOCKSProxy".into(), Scalar::Text("localhost".into()));
        current
            .fields
            .insert("SOCKSPort".into(), Scalar::Number(7890));
        assert!(current.references_port(7890)?);
        Ok(())
    }

    #[test]
    fn local_proxy_keeps_the_service_and_excludes_private_fields() -> Result<()> {
        let dict = Dict::from_CFType_pairs(&[
            (
                CFString::new("HTTPProxy"),
                CFString::new("proxy.office").into_CFType(),
            ),
            (
                CFString::new("ProxyAutoConfigEnable"),
                CFNumber::from(1).into_CFType(),
            ),
            (
                CFString::new("ProxyAutoConfigURLString"),
                CFString::new("private").into_CFType(),
            ),
        ]);
        let saved = Settings::snapshot("wifi", &dict)?;
        assert_eq!(saved.fields.len(), 2);
        assert!(!serde_json::to_string(&saved)?.contains("private"));
        let local = saved.local(7890);
        assert_eq!(local.service, "wifi");
        assert!(matches!(local.fields["HTTPSPort"], Scalar::Number(7890)));
        assert!(matches!(
            local.fields["ProxyAutoConfigEnable"],
            Scalar::Number(0)
        ));
        assert!(matches!(
            saved.fields["ProxyAutoConfigEnable"],
            Scalar::Number(1)
        ));
        Ok(())
    }
}

#[cfg(target_os = "linux")]
#[path = "sysproxy_linux.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod platform {
    use super::*;
    #[derive(Serialize, Deserialize, PartialEq, Eq)]
    pub(super) struct Settings;
    impl Settings {
        pub(super) fn references(&self, _: u16) -> Result<bool> {
            bail!(tr!(
                "当前平台不支持系统代理检查",
                "System proxy checks are unavailable on this platform"
            ))
        }
    }
    impl Proxy for Settings {
        fn read(_: Option<&Self>) -> Result<Self> {
            bail!(tr!(
                "当前平台不支持自动设置系统代理",
                "Automatic system proxy setup is unavailable on this platform"
            ))
        }
        fn local(&self, _: u16) -> Self {
            Self
        }
        fn replace(&self, _: &Self) -> Result<()> {
            bail!(tr!(
                "当前平台不支持自动设置系统代理",
                "Automatic system proxy setup is unavailable on this platform"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, path::PathBuf};

    // No test accesses the host's real network preferences.
    thread_local! {
        static CURRENT: Cell<u16> = const { Cell::new(8181) };
        static FAIL_AFTER_WRITE: Cell<bool> = const { Cell::new(false) };
    }

    #[derive(PartialEq, Eq, Serialize, Deserialize)]
    struct Fake(u16);
    impl Proxy for Fake {
        fn read(_: Option<&Self>) -> Result<Self> {
            Ok(Self(CURRENT.get()))
        }
        fn local(&self, port: u16) -> Self {
            Self(port)
        }
        fn replace(&self, next: &Self) -> Result<()> {
            ensure!(CURRENT.get() == self.0, "unexpected write");
            CURRENT.set(next.0);
            ensure!(!FAIL_AFTER_WRITE.replace(false), "simulated apply failure");
            Ok(())
        }
    }

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            CURRENT.set(8181);
            FAIL_AFTER_WRITE.set(false);
            let dir = std::env::temp_dir().join(format!("verge-proxy-{}", rand::random::<u64>()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_ownership_and_ambiguous_windows_endpoints_are_not_safe() -> Result<()> {
        let temp = Temp::new();
        assert!(still_points_here(&temp.0).is_err());
        assert!(wininet_targets(
            "http=proxy.example:8888;https=127.0.0.1:7890",
            7890
        )?);
        assert!(wininet_targets("socks=[::1]:7890", 7890)?);
        assert!(wininet_targets("LOCALHOST:7890", 7890)?);
        assert!(!wininet_targets(
            "127.0.0.1:7891;https=proxy.example:7890",
            7890
        )?);
        assert!(wininet_targets("https=localhost", 7890).is_err());
        Ok(())
    }

    #[test]
    fn saves_once_and_restores() -> Result<()> {
        let temp = Temp::new();
        let dir = &temp.0;
        assert!(!is_active::<Fake>(dir)?);
        assert!(turn_on::<Fake>(dir, 0).is_err());
        assert!(turn_on::<Fake>(dir, 8181).is_err());
        assert!(!dir.join(BACKUP).exists());
        turn_on::<Fake>(dir, 7890)?;
        turn_on::<Fake>(dir, 7890)?;
        assert!(is_active::<Fake>(dir)?);
        assert!(turn_on::<Fake>(dir, 7891).is_err());
        turn_off::<Fake>(dir)?;
        turn_off::<Fake>(dir)?;
        assert_eq!(CURRENT.get(), 8181);
        assert!(!dir.join(BACKUP).exists());
        Ok(())
    }

    #[test]
    fn never_overwrites_external_changes() -> Result<()> {
        let temp = Temp::new();
        let dir = &temp.0;
        turn_on::<Fake>(dir, 7890)?;
        CURRENT.set(3128);
        assert!(!is_active::<Fake>(dir)?);
        assert!(turn_on::<Fake>(dir, 7890).is_err());
        assert!(turn_off::<Fake>(dir).is_err());
        assert_eq!(CURRENT.get(), 3128);
        assert_eq!(load::<Fake>(dir)?.unwrap().original.0, 8181);
        Ok(())
    }

    #[test]
    fn rolls_back_apply_failure_and_handles_interruption() -> Result<()> {
        let temp = Temp::new();
        let dir = &temp.0;
        FAIL_AFTER_WRITE.set(true);
        assert!(turn_on::<Fake>(dir, 7890).is_err());
        assert_eq!(CURRENT.get(), 8181);
        assert!(!dir.join(BACKUP).exists());
        turn_on::<Fake>(dir, 7890)?;
        FAIL_AFTER_WRITE.set(true);
        assert!(turn_off::<Fake>(dir).is_err());
        assert!(dir.join(BACKUP).exists());
        turn_off::<Fake>(dir)?;
        assert_eq!(CURRENT.get(), 8181);
        assert!(!dir.join(BACKUP).exists());
        Ok(())
    }

    #[test]
    fn invalid_backup_blocks_all_writes() -> Result<()> {
        let temp = Temp::new();
        let dir = &temp.0;
        fs::write(dir.join(BACKUP), b"{")?;
        assert!(turn_on::<Fake>(dir, 7890).is_err());
        assert!(turn_off::<Fake>(dir).is_err());
        assert_eq!(CURRENT.get(), 8181);
        assert_eq!(fs::read(dir.join(BACKUP))?, b"{");
        Ok(())
    }
}
