//! Own only the Mihomo child launched by this instance. No service lookup,
//! process-name matching or global proxy changes are performed here.
use crate::{mihomo::Client, profiles};
use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use std::fs::{self, File};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;
const VALIDATE_TIMEOUT: Duration = Duration::from_secs(30);
const START_TIMEOUT: Duration = Duration::from_secs(20);

fn executable() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("VERGE_MIHOMO") {
        let path = std::path::absolute(path)
            .context(tr!("VERGE_MIHOMO 路径无效", "Invalid VERGE_MIHOMO path"))?;
        ensure!(
            path.is_file(),
            tr!(
                "VERGE_MIHOMO 指定的内核文件不存在",
                "The core specified by VERGE_MIHOMO does not exist"
            )
        );
        return Ok(path);
    }
    let name = if cfg!(windows) {
        "verge-mihomo.exe"
    } else {
        "verge-mihomo"
    };
    let path = std::env::current_exe()?.with_file_name(name);
    if path.is_file() {
        return Ok(path);
    }
    #[cfg(target_os = "macos")]
    {
        let installed = PathBuf::from("/Applications/Clash Verge.app/Contents/MacOS/verge-mihomo");
        if installed.is_file() {
            return Ok(installed);
        }
    }
    bail!(trf!(
        "未找到内核，请将 {name} 放在程序同目录，或指定 VERGE_MIHOMO",
        "Core not found. Place {name} next to the app executable or set VERGE_MIHOMO."
    ))
}

fn check_ports(port: u16, controller: u16) -> Result<()> {
    ensure!(
        port > 0 && controller > 0 && port != controller,
        tr!(
            "代理端口与控制端口必须有效且不同",
            "Use valid, distinct proxy and controller ports"
        )
    );
    let _mixed = TcpListener::bind((LOOPBACK, port)).with_context(|| {
        trf!(
            "本机 TCP 代理端口 {port} 不可用，请检查是否已被占用",
            "Local TCP proxy port {port} is unavailable. Check whether it is in use."
        )
    })?;
    let _udp = UdpSocket::bind((LOOPBACK, port)).with_context(|| {
        trf!(
            "本机 UDP 代理端口 {port} 不可用，请检查是否已被占用",
            "Local UDP proxy port {port} is unavailable. Check whether it is in use."
        )
    })?;
    let _ctl = TcpListener::bind((LOOPBACK, controller)).with_context(|| {
        trf!(
            "本机控制端口 {controller} 不可用，请检查是否已被占用",
            "Local controller port {controller} is unavailable. Check whether it is in use."
        )
    })?;
    Ok(())
}

#[cfg(windows)]
fn assign_job(child: &Child) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    // SAFETY: the anonymous, non-inheritable handle is owned exactly once. The
    // input structure and the child's process handle live across both calls.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        ) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(job)
    }
}

pub(crate) struct ManagedChild {
    child: Child,
    #[cfg(windows)]
    _job: Option<std::os::windows::io::OwnedHandle>,
}

impl ManagedChild {
    pub(crate) fn finished(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub(crate) fn launch(binary: &Path, dir: &Path, config: &Path, test: bool) -> Result<Self> {
        Self::launch_inner(binary, dir, config, test, None)
    }

    pub(crate) fn launch_inner(
        binary: &Path,
        dir: &Path,
        config: &Path,
        test: bool,
        _tun_fd: Option<i32>,
    ) -> Result<Self> {
        let mut cmd = Command::new(binary);
        cmd.current_dir(dir)
            .arg("-d")
            .arg(dir)
            .arg("-f")
            .arg(config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // An inherited CLASH_CONFIG_STRING can supersede even an explicit -f.
        // Do not inherit another launcher's listeners, credentials or hooks.
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy().to_ascii_uppercase();
            if name.starts_with("CLASH_") || name == "SAFE_PATHS" {
                cmd.env_remove(key);
            }
        }
        if test {
            cmd.arg("-t");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            cmd.creation_flags(CREATE_NO_WINDOW);
            // Keep loader searches away from writable subscription directories.
            cmd.current_dir(
                binary
                    .parent()
                    .context(tr!("内核路径无效", "Invalid core path"))?,
            );
            for key in ["VERGE_MIHOMO", "VERGE_DATA_DIR", "GODEBUG", "GOTRACEBACK"] {
                cmd.env_remove(key);
            }
        }
        #[cfg(unix)]
        if let Some(fd) = _tun_fd {
            use std::os::unix::process::CommandExt;
            ensure!(
                fd >= 3,
                tr!("无效的 TUN 描述符", "Invalid TUN file descriptor")
            );
            // SAFETY: only async-signal-safe calls after fork. The broker
            // owns the descriptor until spawn returns. Do not expose it to
            // unrelated subprocesses of the desktop.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    #[cfg(target_os = "linux")]
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let child = cmd.spawn().context(tr!(
            "无法启动 Mihomo，请检查内核版本与执行权限",
            "Could not start Mihomo. Check the core version and execute permissions."
        ))?;
        #[cfg(windows)]
        {
            let mut managed = Self { child, _job: None };
            match assign_job(&managed.child) {
                Ok(job) => managed._job = Some(job),
                Err(err) if managed.child.try_wait()?.is_none() => {
                    return Err(err).context(tr!(
                        "无法将内核加入 Windows 作业对象",
                        "Could not add the core to the Windows job object"
                    ));
                }
                Err(_) => {} // A short configuration check may have already exited.
            }
            Ok(managed)
        }
        #[cfg(not(windows))]
        Ok(Self { child })
    }

    fn validate(binary: &Path, dir: &Path, config: &Path) -> Result<()> {
        let mut proc = Self::launch(binary, dir, config, true)?;
        let until = Instant::now() + VALIDATE_TIMEOUT;
        loop {
            if let Some(status) = proc.child.try_wait()? {
                ensure!(
                    status.success(),
                    trf!(
                        "Mihomo 配置校验失败（{status}），请检查规则、代理组与资源文件",
                        "Mihomo configuration check failed ({status}). Check the rules, proxy groups and resource files."
                    )
                );
                return Ok(());
            }
            ensure!(
                Instant::now() < until,
                tr!(
                    "Mihomo 配置校验超时，请检查规则和地理数据库",
                    "Mihomo configuration check timed out. Check the rules and geolocation database."
                )
            );
            sleep(Duration::from_millis(50));
        }
    }

    fn wait_ready(&mut self, client: &Client, port: u16) -> Result<()> {
        let until = Instant::now() + START_TIMEOUT;
        loop {
            if let Some(status) = self.child.try_wait()? {
                bail!(trf!(
                    "Mihomo 在启动时退出（{status}），请检查配置和端口",
                    "Mihomo exited during startup ({status}). Check the configuration and ports."
                ));
            }
            if client.version().is_ok() && TcpStream::connect((LOOPBACK, port)).is_ok() {
                return Ok(());
            }
            ensure!(
                Instant::now() < until,
                tr!(
                    "Mihomo 启动超时，请检查控制端口、代理端口及规则资源",
                    "Mihomo startup timed out. Check the controller and proxy ports and the rule files."
                )
            );
            sleep(Duration::from_millis(120));
        }
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            // SAFETY: this is the unreaped child we own. Let Mihomo release
            // tunnel resources on SIGTERM before falling back to Child::kill.
            let pid = self.child.id() as i32;
            if pid > 0 && unsafe { kill(pid, 15) } == 0 {
                let until = Instant::now() + Duration::from_secs(2);
                while Instant::now() < until {
                    if matches!(self.child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    sleep(Duration::from_millis(40));
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// A TUN transition restarts the child. Do not depend on the subscription
// having enabled the core's on-disk store-selected preference.
fn manual_selections(proxies: &serde_json::Value) -> Vec<(String, String)> {
    proxies["proxies"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, group)| {
            if group["type"].as_str()? != "Selector" {
                return None;
            }
            let current = group["now"].as_str()?;
            if current.is_empty() || !group["all"].as_array()?.iter().any(|v| v == current) {
                return None;
            }
            Some((name.clone(), current.to_owned()))
        })
        .collect()
}
fn restore_selections(client: &Client, previous: &[(String, String)]) -> Result<()> {
    if previous.is_empty() {
        return Ok(());
    }
    let proxies = client.get("/proxies")?;
    for (name, choice) in previous {
        let group = &proxies["proxies"][name];
        if group["type"] == "Selector"
            && group["now"] != *choice
            && group["all"]
                .as_array()
                .is_some_and(|nodes| nodes.iter().any(|v| v == choice))
        {
            client.select(name, choice).context(tr!(
                "无法恢复已选节点",
                "Could not restore the selected proxy"
            ))?;
        }
    }
    Ok(())
}

struct Session {
    process: Option<ManagedChild>,
    broker: Option<crate::elevation::Broker>,
    selections: Vec<(String, String)>,
    client: Client,
    binary: PathBuf,
    port: u16,
    controller: u16,
    _lock: File,
}

pub struct Engine {
    dir: PathBuf,
    session: Option<Session>,
}

impl Engine {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, session: None }
    }

    pub fn client(&self) -> Option<&Client> {
        self.session.as_ref().map(|s| &s.client)
    }

    pub fn running(&mut self) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        // A probe must not consume the session. Its owner still has to
        // restore the system proxy and remove runtime credentials.
        if let Some(broker) = &mut session.broker {
            return broker.alive();
        }
        session.process.as_mut().is_some_and(|p| !p.finished())
    }

    pub fn start(&mut self, id: &str, port: u16, controller: u16) -> Result<()> {
        ensure!(
            !self.running(),
            tr!(
                "内核已在运行，请切换配置或先停止内核",
                "The core is already running. Switch profiles or stop the core first."
            )
        );
        if self.session.is_some() {
            self.stop();
        }
        let binary = executable()?;
        self.dir = std::path::absolute(&self.dir)?;
        fs::create_dir_all(&self.dir).context(tr!(
            "无法创建内核数据目录",
            "Could not create the core data folder"
        ))?;
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("mihomo.lock"))?;
        FileExt::try_lock_exclusive(&lock).context(tr!(
            "该目录已有托管内核运行",
            "A managed core is already using this folder"
        ))?;
        check_ports(port, controller)?;
        let client = Client {
            endpoint: format!("http://127.0.0.1:{controller}"),
            secret: format!(
                "{:032x}{:032x}",
                rand::random::<u128>(),
                rand::random::<u128>()
            ),
        };
        let config = profiles::prepare(&self.dir, id, port, controller, &client.secret)?;
        let launched = (|| -> Result<ManagedChild> {
            ManagedChild::validate(&binary, &self.dir, &config)?;
            check_ports(port, controller)?;
            let mut proc = ManagedChild::launch(&binary, &self.dir, &config, false)?;
            proc.wait_ready(&client, port)?;
            Ok(proc)
        })();
        match launched {
            Ok(process) => {
                self.session = Some(Session {
                    process: Some(process),
                    broker: None,
                    selections: Vec::new(),
                    client,
                    binary,
                    port,
                    controller,
                    _lock: lock,
                });
                Ok(())
            }
            Err(err) => {
                let _ = fs::remove_file(config);
                Err(err)
            }
        }
    }

    pub fn elevated(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.broker.is_some())
    }

    pub fn enable_tun(&mut self, mode: &str) -> Result<()> {
        use crate::{elevation::Broker, tun_config};
        let s = self
            .session
            .as_mut()
            .context(tr!("请先启动内核", "Start the core first"))?;
        ensure!(
            s.broker.is_none(),
            tr!("TUN 已在运行", "TUN is already running")
        );
        let path = self.dir.join("runtime.yaml");
        let original =
            fs::read_to_string(&path).context(tr!("请重新启动内核", "Restart the core"))?;
        // Do not interrupt a working proxy on a failed service preflight.
        #[cfg(windows)]
        let _runtime = crate::trusted_core::checked_runtime(&path)?;
        #[cfg(windows)]
        crate::elevation::ensure_exclusive(
            s.process
                .as_ref()
                .context(tr!("普通内核已停止", "The standard core has stopped"))?
                .child
                .id(),
        )?;
        let payload = tun_config::prepare(&original, mode)?;
        #[cfg(windows)]
        let broker = Broker::authorize(&self.dir)?;
        #[cfg(unix)]
        let broker = Broker::authorize(&payload)?;
        ensure!(
            fs::read(&path)? == original.as_bytes(),
            tr!(
                "配置已变化，请重新启动内核",
                "The configuration has changed. Restart the core."
            )
        );
        s.selections = manual_selections(&s.client.get("/proxies")?);
        #[cfg(windows)]
        drop(_runtime);
        s.broker = Some(broker);
        drop(s.process.take());
        let attempt = (|| -> Result<()> {
            let broker = s.broker.as_mut().unwrap();
            broker.start(&self.dir, &s.binary, &payload)?;
            let until = Instant::now() + START_TIMEOUT;
            loop {
                ensure!(
                    broker.alive(),
                    tr!(
                        "服务内核已退出，请检查安装文件和应用控制策略",
                        "The TUN core exited. Check the installation files and application control policies."
                    )
                );
                if s.client.version().is_ok() && TcpStream::connect((LOOPBACK, s.port)).is_ok() {
                    break;
                }
                ensure!(
                    Instant::now() < until,
                    tr!("服务内核启动超时", "The TUN core timed out during startup")
                );
                sleep(Duration::from_millis(120));
            }
            // The service staged the temporary configuration with TUN disabled.
            #[cfg(unix)]
            broker.stage(&s.client, &payload)?;
            let view = s.client.get("/configs")?;
            #[cfg(windows)]
            tun_config::verify(&view)?;
            #[cfg(unix)]
            broker.verify(&view)?;
            restore_selections(&s.client, &s.selections)?;
            #[cfg(windows)]
            broker.arm()?;
            s.client.enable_tun_checked()?;
            // The core's positive readback completes startup even with the panel closed.
            broker.mark_active()?;
            s.selections.clear();
            Ok(())
        })();
        if let Err(err) = attempt {
            if let Err(restore) = self.end_tun(mode) {
                bail!(trf!(
                    "{err:#}。恢复普通内核失败，{restore:#}",
                    "{err:#}. Could not restore the standard core ({restore:#})"
                ));
            }
            return Err(err);
        }
        Ok(())
    }

    pub fn end_tun(&mut self, mode: &str) -> Result<()> {
        let Some(s) = self.session.as_mut() else {
            return Ok(());
        };
        let Some(broker) = s.broker.take() else {
            return Ok(());
        };
        #[cfg(unix)]
        let mut broker = broker;
        // Best effort graceful TUN shutdown, followed by stopping the authenticated service session.
        // Re-use the original runtime, never the temporary DNS or TUN settings.
        if broker.alive() {
            let _ = s.client.set_tun(false);
            if s.selections.is_empty()
                && let Ok(proxies) = s.client.get("/proxies")
            {
                s.selections = manual_selections(&proxies);
            }
        }
        drop(broker);
        let restored = (|| -> Result<ManagedChild> {
            check_ports(s.port, s.controller)?;
            let mut p =
                ManagedChild::launch(&s.binary, &self.dir, &self.dir.join("runtime.yaml"), false)?;
            p.wait_ready(&s.client, s.port)?;
            if matches!(mode, "direct" | "global" | "rule") {
                s.client.set_mode(mode)?;
            }
            Ok(p)
        })();
        match restored {
            Ok(proc) => {
                s.process = Some(proc);
                let previous = std::mem::take(&mut s.selections);
                restore_selections(&s.client, &previous)
            }
            Err(e) => {
                self.stop();
                Err(e).context(tr!(
                    "无法恢复普通内核，请重新启动",
                    "Could not restore the standard core. Restart the app."
                ))
            }
        }
    }

    pub fn reload(&self, id: &str) -> Result<()> {
        ensure!(
            !self.elevated(),
            tr!(
                "切换配置前请先关闭 TUN",
                "Turn off TUN before switching profiles"
            )
        );
        let s = self
            .session
            .as_ref()
            .context(tr!("内核未运行", "The core is not running"))?;
        let config = self.dir.join("runtime.yaml");
        let backup = self
            .dir
            .join(format!("runtime.{:032x}.bak", rand::random::<u128>()));
        fs::rename(&config, &backup).context(tr!(
            "无法备份当前运行配置",
            "Could not back up the active configuration"
        ))?;
        let mut applied = false;
        let attempt = (|| -> Result<()> {
            let next = profiles::prepare(&self.dir, id, s.port, s.controller, &s.client.secret)?;
            ManagedChild::validate(&s.binary, &self.dir, &next)?;
            applied = true;
            s.client.reload(&next)
        })();
        if let Err(err) = attempt {
            fs::rename(&backup, &config).context(tr!(
                "切换失败，无法还原原配置文件",
                "Could not switch profiles or restore the original configuration file"
            ))?;
            if applied {
                // The controller can time out after accepting the new document.
                s.client
                    .reload(&config)
                    .context(tr!("已还原原配置文件，但内核状态未能确认", "The original configuration file was restored, but the core status could not be verified"))?;
            }
            return Err(err);
        }
        let _ = fs::remove_file(backup);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            // Hold the directory lock until the process exits and secret is removed.
            if let Some(broker) = session.broker {
                #[cfg(unix)]
                let mut broker = broker;
                if broker.alive() {
                    let _ = session.client.set_tun(false);
                }
                drop(broker);
            }
            drop(session.process);
            let _ = fs::remove_file(self.dir.join("runtime.yaml"));
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_only_valid_manual_selections() {
        let view = serde_json::json!({"proxies":{
            "G":{"type":"Selector","now":"B","all":["A","B"]},
            "url":{"type":"URLTest","now":"A","all":["A","B"]},
            "gone":{"type":"Selector","now":"A","all":["B"]}
        }});
        assert_eq!(
            manual_selections(&view),
            vec![("G".to_string(), "B".to_string())]
        );
    }

    #[test]
    fn refuses_invalid_and_occupied_ports() {
        assert!(check_ports(0, 9090).is_err());
        assert!(check_ports(9090, 9090).is_err());
        let listener = TcpListener::bind((LOOPBACK, 0)).unwrap();
        let occupied = listener.local_addr().unwrap().port();
        assert!(check_ports(occupied, 9090).is_err());
    }

    #[test]
    fn idle_engine_has_no_controller_or_reload_target() {
        let mut engine = Engine::new(std::env::temp_dir().join("verge-slint-unused-test"));
        assert!(!engine.running());
        assert!(engine.client().is_none());
        assert!(engine.reload("invalid").is_err());
        engine.stop();
    }
}
