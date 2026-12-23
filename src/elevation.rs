//! Demand-start Windows SCM client. Service registration and core approval are
//! installer-only. The GUI never supplies a command line to a privileged process.
use crate::{owner_identity, trusted_core};
use anyhow::{Context, Result, bail, ensure};
use clash_verge_service_ipc as ipc;
use std::{
    ffi::OsStr,
    fs::File,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_service::{
    service::{Service, ServiceAccess, ServiceStartType, ServiceState},
    service_manager::{ServiceManager, ServiceManagerAccess},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

fn open() -> Result<Service> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .context(tr!(
            "无法访问 Windows 服务管理器",
            "Could not access the Windows Service Control Manager"
        ))?;
    let service = manager
        .open_service(
            ipc::WINDOWS_SERVICE_NAME,
            ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG | ServiceAccess::START,
        )
        .map_err(|e| match &e {
            windows_service::Error::Winapi(x) if x.raw_os_error() == Some(5) => {
                anyhow::anyhow!(tr!("此账号没有 TUN 服务启动权限，请用当前管理员账号重新运行安装包", "This account cannot start the TUN service. Run the installer again using your current administrator account."))
            }
            windows_service::Error::Winapi(x) if x.raw_os_error() == Some(1060) => {
                anyhow::anyhow!(tr!("TUN 服务未安装，请重新运行安装包并同意安装服务", "The TUN service is missing. Run the installer again and approve the service installation."))
            }
            _ => anyhow::anyhow!(trf!("无法查询 TUN 服务（{e}）", "Could not query the TUN service ({e})")),
        })?;
    ensure!(
        service.query_config()?.start_type == ServiceStartType::OnDemand,
        tr!(
            "TUN 服务启动类型不正确，请重新运行安装程序修复",
            "The TUN service has the wrong startup type. Run the installer again to repair it."
        )
    );
    Ok(service)
}

pub fn status() -> String {
    match open().and_then(|s| Ok(s.query_status()?.current_state)) {
        Ok(ServiceState::Stopped) => tr!("按需服务 · 已停止", "On demand · Stopped"),
        Ok(ServiceState::Running) => tr!("按需服务 · 运行中", "On demand · Running"),
        Ok(ServiceState::StartPending) => tr!("按需服务 · 正在启动", "On demand · Starting"),
        Ok(ServiceState::StopPending) => tr!("按需服务 · 正在停止", "On demand · Stopping"),
        _ => tr!(
            "服务不可用 · 普通模式",
            "Service unavailable · Standard mode"
        ),
    }
    .into()
}

struct Signals {
    stop: OwnedHandle,
    arm: OwnedHandle,
    keep: OwnedHandle,
}
fn new_event(key: &str, part: &str) -> Result<OwnedHandle> {
    // SCM and the tray run in different Windows sessions.
    let name: Vec<u16> = format!(r"Global\VergeSlint-{key}-{part}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        SetLastError(0);
        let raw = CreateEventW(ptr::null(), 1, 0, name.as_ptr());
        if raw.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let duplicate = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = OwnedHandle::from_raw_handle(raw);
        ensure!(!duplicate, tr!("TUN 会话冲突", "Conflicting TUN sessions"));
        Ok(event)
    }
}
fn signal(h: &OwnedHandle) -> Result<()> {
    if unsafe { SetEvent(h.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

// Keep services independent of the user's writable directory. Hand the
// upstream service a manifest of only validated, profile-owned input files.
fn bundle(dir: &Path, binary: &Path, yaml: &str) -> Result<ipc::RuntimeBundle> {
    let cfg: serde_yaml::Value = serde_yaml::from_str(yaml).map_err(|_| {
        anyhow::anyhow!(tr!(
            "无法读取运行配置",
            "Could not read the active configuration"
        ))
    })?;
    let mut assets = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |relative: &str| -> Result<()> {
        let destination = relative
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_owned();
        ensure!(
            !destination.is_empty()
                && !destination.contains(':')
                && destination
                    .split('/')
                    .all(|s| !s.is_empty() && s != ".." && s != "."),
            tr!("不安全的本地资源路径", "Unsafe local resource path")
        );
        let root = dir.canonicalize()?;
        let file = dir
            .join(relative)
            .canonicalize()
            .context(tr!("本地规则文件不存在", "Local rule file not found"))?;
        ensure!(
            file.starts_with(&root) && file.is_file(),
            tr!(
                "本地资源必须位于应用数据目录内",
                "Local resources must be inside the app data folder"
            )
        );
        if seen.insert(destination.to_lowercase()) {
            assets.push(ipc::RuntimeAsset {
                source: file
                    .to_str()
                    .context(tr!("本地资源路径无效", "Invalid local resource path"))?
                    .into(),
                destination,
            });
        }
        Ok(())
    };
    for section in ["proxy-providers", "rule-providers"] {
        if let Some(providers) = cfg[section].as_mapping() {
            for v in providers
                .values()
                .filter(|v| v["type"].as_str() == Some("file"))
            {
                add(v["path"].as_str().context(tr!(
                    "本地资源缺少路径",
                    "A local resource is missing its path"
                ))?)?;
            }
        }
    }
    for name in ["Country.mmdb", "GeoIP.dat", "GeoSite.dat", "ASN.mmdb"] {
        if dir.join(name).is_file() {
            add(name)?;
        }
    }
    Ok(ipc::RuntimeBundle {
        yaml: yaml.to_owned(),
        assets,
        remote_providers: vec![],
        core_path: binary
            .to_str()
            .context(tr!("随附内核路径无效", "Invalid bundled core path"))?
            .into(),
    })
}

pub struct Broker {
    service: Service,
    signals: Signals,
    pid: Option<u32>,
    credentials: ipc::OwnerCredentials,
    session: Option<ipc::OwnerSessionProof>,
    rt: tokio::runtime::Runtime,
    _file: File,
}
impl Broker {
    pub fn authorize(dir: &Path) -> Result<Self> {
        ensure!(
            dir == dirs::data_local_dir()
                .context(tr!("未找到应用目录", "App folder not found"))?
                .join("io.vergeslint.desktop")
                && std::env::var_os("VERGE_MIHOMO").is_none(),
            tr!(
                "按需服务仅支持随附内核及默认配置目录",
                "The on-demand service requires the bundled core and the default configuration folder"
            )
        );
        let (_, file) = trusted_core::verified()?;
        let credentials = owner_identity::credentials(dir)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let service = open()?;
        ensure!(
            service.query_status()?.current_state == ServiceState::Stopped,
            tr!(
                "TUN 服务正在使用或尚未停止，请稍后重试",
                "The TUN service is in use or still stopping. Try again shortly."
            )
        );
        let key = format!("{:032x}", rand::random::<u128>());
        let signals = Signals {
            stop: new_event(&key, "stop")?,
            arm: new_event(&key, "arm")?,
            keep: new_event(&key, "keep")?,
        };
        let pid = std::process::id().to_string();
        service
            .start(&[OsStr::new(&pid), OsStr::new(&key)])
            .context(tr!(
                "无法启动 Windows 按需服务，原内核继续运行",
                "Could not start the Windows on-demand service. The original core is still running."
            ))?;
        let mut broker = Self {
            service,
            signals,
            pid: None,
            credentials,
            session: None,
            rt,
            _file: file,
        };
        let until = Instant::now() + Duration::from_secs(15);
        broker.rt.block_on(ipc::set_config(Some(ipc::IpcConfig {
            default_timeout: Duration::from_secs(2),
            max_retries: 1,
            retry_delay: Duration::from_millis(100),
        })));
        while Instant::now() < until {
            let state = broker.service.query_status()?;
            if state.current_state == ServiceState::Stopped {
                bail!(tr!(
                    "TUN 服务在就绪前退出，请重新运行安装包修复服务",
                    "The TUN service exited before it was ready. Run the installer again to repair it."
                ));
            }
            if state.current_state == ServiceState::Running && state.process_id.is_some() {
                broker.pid = state.process_id;
                if let Ok(response) = broker.rt.block_on(ipc::get_version()) {
                    ensure!(
                        response.code == 0
                            && response.data.is_some_and(|v| v.supports_client(
                                ipc::ProtocolVersion::current(),
                                ipc::MIN_REQUIRED_SERVICE_REVISION
                            )),
                        tr!(
                            "TUN 服务版本不兼容，请重新安装",
                            "Incompatible TUN service version. Reinstall the app."
                        )
                    );
                    return Ok(broker);
                }
            }
            sleep(Duration::from_millis(130));
        }
        bail!(tr!(
            "TUN 服务启动超时，原内核继续运行",
            "The TUN service timed out during startup. The original core is still running."
        ))
    }
    pub fn start(&mut self, dir: &Path, binary: &Path, yaml: &str) -> Result<()> {
        let req = ipc::StartClashRequest {
            runtime: bundle(dir, binary, yaml)?,
            proposed_session_token: format!(
                "{:032x}{:032x}",
                rand::random::<u128>(),
                rand::random::<u128>()
            ),
            macos_proxy: None,
        };
        let reply = self
            .rt
            .block_on(ipc::start_clash(&self.credentials, &req))
            .map_err(|_| {
                anyhow::anyhow!(tr!(
                    "与 TUN 服务通信失败，请检查服务安装",
                    "Could not contact the TUN service. Check the service installation."
                ))
            })?;
        if reply.code != 0 {
            let hint = match reply.code {
                1001 => tr!(
                    "本地账号或文件权限验证未通过",
                    "Check the local account and file permissions."
                ),
                1003 => tr!(
                    "服务内核路径未通过验证，请重新安装",
                    "The service could not verify the core path. Reinstall the app."
                ),
                1004 => tr!(
                    "请检查本地配置资源的路径与权限",
                    "Check the paths and permissions of local configuration files."
                ),
                1007 => tr!(
                    "服务协议版本不兼容，请重新安装",
                    "Incompatible service protocol. Reinstall the app."
                ),
                _ => tr!(
                    "请检查服务配置、端口和内核资源",
                    "Check the service configuration, ports and core resources."
                ),
            };
            bail!(trf!(
                "服务未能启动内核（{}），{hint}",
                "The service could not start the core ({}). {hint}",
                reply.code
            ));
        }
        self.session = Some(ipc::OwnerSessionProof {
            generation: reply
                .data
                .context(tr!(
                    "服务未返回内核会话",
                    "The service returned no core session"
                ))?
                .session
                .generation,
            token: req.proposed_session_token,
        });
        Ok(())
    }
    pub fn arm(&self) -> Result<()> {
        signal(&self.signals.arm)
    }
    pub fn mark_active(&self) -> Result<()> {
        ensure!(
            self.alive(),
            tr!("TUN 服务已停止", "The TUN service has stopped")
        );
        signal(&self.signals.keep)
    }
    pub fn alive(&self) -> bool {
        self.service
            .query_status()
            .is_ok_and(|s| s.current_state == ServiceState::Running && s.process_id == self.pid)
    }
}
impl Drop for Broker {
    fn drop(&mut self) {
        // Stop only our authenticated generation. Even a stalled IPC operation
        // cannot keep the service alive after the tray goes away.
        if self.alive()
            && let Some(proof) = self.session.take()
        {
            let _ = self.rt.block_on(async {
                tokio::time::timeout(
                    Duration::from_secs(4),
                    ipc::stop_clash(&self.credentials, &proof),
                )
                .await
            });
        }
        let _ = signal(&self.signals.stop);
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if !self.service.query_status().is_ok_and(|s| {
                s.current_state != ServiceState::Stopped
                    && (self.pid.is_none() || s.process_id == self.pid)
            }) {
                break;
            }
            sleep(Duration::from_millis(80));
        }
        self.rt.block_on(ipc::set_config(None));
    }
}

/// Upstream CoreExecutionGuard requires exclusive use of both release channels.
/// Check before stopping our own working proxy, and never close another client's core.
pub fn ensure_exclusive(current_core: u32) -> Result<()> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    // SAFETY: snapshot handle is scoped, and the OS populates one bounded
    // PROCESSENTRY32W at a time. Only compare the two known executable names.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error()).context(tr!(
                "无法检查内核占用",
                "Could not check whether the core is in use"
            ));
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while ok != 0 {
            if entry.th32ProcessID != current_core {
                let n = entry
                    .szExeFile
                    .iter()
                    .position(|&u| u == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..n]);
                if ["verge-mihomo.exe", "verge-mihomo-alpha.exe"]
                    .iter()
                    .any(|x| name.eq_ignore_ascii_case(x))
                {
                    bail!(tr!(
                        "其他 Clash 客户端正在运行 Mihomo，请先从其托盘退出再开启 TUN。当前代理未改动",
                        "Another Clash client is running Mihomo. Quit it from the system tray before enabling TUN. Your current proxy is unchanged."
                    ));
                }
            }
            ok = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        ensure!(
            GetLastError() == ERROR_NO_MORE_FILES,
            tr!(
                "检查内核占用失败，未开启 TUN",
                "Could not check whether the core is in use. TUN remains off."
            )
        );
    }
    Ok(())
}
