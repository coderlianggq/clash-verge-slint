//! All state-changing operations are serialized here. Slint runs on the main thread.
use crate::{
    data::{self, Item, Nodes},
    deliver,
    engine::Engine,
    home, metrics,
    mihomo::Client,
    profiles, sysproxy,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub port: u16,
    pub controller: u16,
    pub active: String,
    #[serde(alias = "dark")]
    pub theme_mode: crate::theme::Mode,
    pub silent: bool,
    pub resume: bool,
    pub auto_update: bool,
    pub sort_delay: bool,
    pub home: home::Preferences,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            port: 17897,
            controller: 19097,
            active: String::new(),
            theme_mode: crate::theme::Mode::System,
            silent: false,
            resume: false,
            auto_update: false,
            sort_delay: false,
            home: Default::default(),
        }
    }
}
impl Settings {
    pub fn read(d: &Path) -> Result<Self> {
        let path = d.join("settings.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(path)?).context("无法读取 settings.json，请检查设置文件")
    }
    fn save(&self, d: &Path) -> Result<()> {
        let temp = d.join("settings.json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temp, d.join("settings.json")).context("设置保存失败")
    }
}

#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub cfg: Settings,
    pub online: bool,
    pub service_mode: String,
    pub sort_delay: bool,
    pub version: String,
    pub system: bool,
    pub recovery: bool,
    pub autostart: bool,
    pub tun: bool,
    pub active_name: String,
    pub mode: String,
    pub primary: (String, String, Vec<String>),
    pub paused: bool,
    pub testing: bool,
    pub home: Option<Box<home::HomeSnapshot>>,
}
#[derive(Serialize, Deserialize)]
pub enum Event {
    Open(i32),
    State(Snapshot),
    Rows(i32, Vec<Item>, String),
    Note(String, bool),
    FinishImport,
    Edit(String, String),
    Saved,
    Sample(metrics::Sample),
    HomeClock(home::HomeClock),
    Quit,
}
fn post(event: Event) {
    let _ = slint::invoke_from_event_loop(move || deliver(event));
}
fn notify(s: impl Into<String>) {
    post(Event::Note(s.into(), false));
}
fn fail(e: anyhow::Error) {
    post(Event::Note(format!("{e:#}"), true));
}
pub enum Msg {
    Action(String, String, String),
    Delay(u64, String, String, Option<String>),
    TestDone(u64),
    Home(home::Update),
    Exit,
}
type Flag = Arc<AtomicBool>;
struct Worker {
    dir: PathBuf,
    cfg: Settings,
    engine: Engine,
    tx: Sender<Msg>,
    page: i32,
    query: String,
    expanded: String,
    version: String,
    mode: String,
    tun: bool,
    system: bool,
    nodes: Nodes,
    home: home::HomeState,
    profiles: Vec<profiles::Profile>,
    logs: Arc<Mutex<VecDeque<String>>>,
    paused: bool,
    logging: Option<Flag>,
    monitor: Option<Flag>,
    testing: Option<Flag>,
    epoch: u64,
    last_rows: Option<Vec<Item>>,
    last_auto: Instant,
    owns_proxy: bool,
    autostart: bool,
    media: std::collections::HashMap<String, Item>,
}
fn stop(flag: &mut Option<Flag>) {
    if let Some(f) = flag.take() {
        f.store(true, Ordering::Release);
    }
}
impl Worker {
    fn client(&self) -> Result<&Client> {
        self.engine.client().context("请先启动内核")
    }
    fn active(&self) -> String {
        self.profiles
            .iter()
            .find(|p| p.id == self.cfg.active)
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }
    fn backup(&self) -> bool {
        self.dir.join("system-proxy-backup.json").is_file()
    }
    fn state(&self) {
        let current = if self.mode == "direct" {
            ("直连模式".into(), "DIRECT".into(), vec![])
        } else {
            self.nodes.primary()
        };
        post(Event::State(Snapshot {
            cfg: self.cfg.clone(),
            online: self.engine.client().is_some(),
            #[cfg(windows)]
            service_mode: crate::elevation::status(),
            #[cfg(not(windows))]
            service_mode: if self.engine.client().is_some() {
                "普通内核"
            } else {
                "未运行"
            }
            .into(),
            version: self.version.clone(),
            system: self.system,
            recovery: self.backup(),
            autostart: self.autostart,
            tun: self.tun,
            active_name: self.active(),
            mode: self.mode.clone(),
            primary: current,
            paused: self.paused,
            testing: self.testing.is_some(),
            sort_delay: self.cfg.sort_delay,
            home: (self.page == 0).then(|| {
                Box::new(
                    self.home
                        .snapshot(&self.cfg.home, self.engine.client().is_some()),
                )
            }),
        }));
    }
    fn refresh_profiles(&mut self) -> Result<()> {
        self.profiles = profiles::list(&self.dir)?;
        if !self.profiles.iter().any(|p| p.id == self.cfg.active) {
            self.cfg.active = self
                .profiles
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_default();
            self.cfg.save(&self.dir)?;
        }
        Ok(())
    }
    fn refresh_core(&mut self) -> Result<()> {
        if let Some(c) = self.engine.client() {
            let conf = c.get("/configs")?;
            self.mode = data::string(&conf, "mode").to_ascii_lowercase();
            self.tun = conf["tun"]["enable"].as_bool().unwrap_or(false);
            if self.version.is_empty() {
                self.version = c.version()?;
            }
            self.nodes.load(c.get("/proxies")?, &self.mode);
            if self.expanded.is_empty() {
                self.expanded = self.nodes.primary().0;
            }
        } else {
            self.nodes = Nodes::default();
            self.mode.clear();
            self.version.clear();
            self.tun = false;
        }
        Ok(())
    }
    fn services(&self) -> Vec<Item> {
        clash_verge_media_unlock::names()
            .into_iter()
            .map(|name| {
                self.media
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| data::media_item(&name, "", String::new(), String::new()))
            })
            .filter(|r| {
                r.title.to_lowercase().contains(&self.query)
                    || r.key.to_lowercase().contains(&self.query)
            })
            .collect()
    }
    fn clear_probes(&mut self) {
        self.home.invalidate(false);
        stop(&mut self.testing);
        self.epoch += 1;
        self.media.clear();
    }
    fn rows(&mut self) -> Result<()> {
        let q = &self.query;
        let (items, empty) = match self.page {
            2 => (
                data::profile_items(&self.profiles, &self.cfg.active),
                "尚未添加订阅或本地配置",
            ),
            0 | 7 | -1 => {
                return Ok(());
            }
            _ if self.engine.client().is_none() => (vec![], "内核未启动"),
            1 => (
                self.nodes.rows(&self.expanded, q, self.cfg.sort_delay),
                "没有匹配的代理组",
            ),
            3 => (
                data::connections(&self.client()?.get("/connections")?, q),
                "暂无活动连接",
            ),
            4 => (
                data::rules(&self.client()?.get("/rules")?, q),
                "没有匹配的规则",
            ),
            5 => (
                self.logs
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .filter(|v| v.to_lowercase().contains(q))
                    .map(|v| data::log_item(v))
                    .collect(),
                "正在等待内核日志",
            ),
            6 => (self.nodes.tests(q), "没有可测试的节点"),
            8 => (self.services(), "没有匹配的服务"),
            9 => (
                data::providers(&self.client()?.get("/providers/proxies")?, q, false),
                "此配置没有外部代理集合",
            ),
            10 => (
                data::providers(&self.client()?.get("/providers/rules")?, q, true),
                "此配置没有外部规则集合",
            ),
            _ => return Ok(()),
        };
        if !matches!(self.page, 3 | 5 | 6 | 8) {
            // Static lists like rule sets need no second copy after delivery.
            post(Event::Rows(self.page, items, empty.into()));
        } else if self.last_rows.as_ref() != Some(&items) {
            self.last_rows = Some(items.clone());
            post(Event::Rows(self.page, items, empty.into()));
        }
        Ok(())
    }
    fn streams(&mut self) {
        if self.page == 0
            && let Some(client) = self.engine.client()
        {
            self.home.load_rules(client, &self.tx);
        }
        if self.page < 0 || self.engine.client().is_none() {
            stop(&mut self.monitor);
        } else if self.monitor.is_none() {
            let f = Flag::default();
            self.monitor = Some(f.clone());
            let c = self.engine.client().unwrap().clone();
            thread::spawn(move || {
                metrics::monitor(c, f.clone(), move |sample| {
                    if !f.load(Ordering::Acquire) {
                        post(Event::Sample(sample));
                    }
                })
            });
        }
        if self.page != 5 || self.paused || self.engine.client().is_none() {
            stop(&mut self.logging);
        } else if self.logging.is_none() {
            let f = Flag::default();
            self.logging = Some(f.clone());
            let log = self.logs.clone();
            let c = self.engine.client().unwrap().clone();
            thread::spawn(move || {
                while !f.load(Ordering::Acquire) {
                    let _ = c.stream_logs(&f, |mut line| {
                        if f.load(Ordering::Acquire) {
                            return;
                        }
                        if line.len() > 4096 {
                            line.truncate(line.floor_char_boundary(4096));
                        }
                        let mut q = log.lock().unwrap();
                        if q.len() >= 300 {
                            q.pop_front();
                        }
                        q.push_back(line);
                    });
                    thread::sleep(Duration::from_secs(1));
                }
            });
        }
    }
    fn reset(&mut self) {
        self.home.invalidate(true);
        stop(&mut self.monitor);
        stop(&mut self.logging);
        stop(&mut self.testing);
        self.epoch += 1;
        self.expanded.clear();
        self.media.clear();
        self.nodes = Nodes::default();
        self.logs.lock().unwrap().clear();
        self.last_rows = None;
    }
    fn activate(&mut self, id: String) -> Result<()> {
        ensure!(!id.is_empty(), "请先在订阅页面添加配置");
        if self.engine.running() {
            self.engine.reload(&id)?;
        } else {
            self.engine.start(&id, self.cfg.port, self.cfg.controller)?;
            self.home.restarted();
        }
        self.reset();
        self.cfg.active = id;
        self.cfg.save(&self.dir)?;
        self.refresh_core()?;
        Ok(())
    }
    fn restore(&mut self) -> Result<()> {
        if self.owns_proxy {
            ensure!(
                self.backup(),
                "系统代理备份已丢失，请核对系统设置后再停止内核"
            );
            if let Err(problem) = sysproxy::disable(&self.dir) {
                // An unrelated proxy can replace us while we are running.
                // Never overwrite it. Retain the backup if it cannot be verified.
                if !matches!(sysproxy::still_points_here(&self.dir), Ok(false)) {
                    return Err(problem).context("恢复失败，请先在系统网络设置中核对代理");
                }
                notify("代理已被外部更改，保留现有设置和原备份");
            }
            self.owns_proxy = false;
            self.system = false;
        }
        Ok(())
    }
    fn shutdown(&mut self) -> Result<()> {
        self.restore()?;
        self.reset();
        self.engine.stop();
        self.refresh_core()
    }
    fn test(&mut self, names: Vec<String>, media: bool) -> Result<()> {
        let c = self.client()?.clone();
        ensure!(!names.is_empty(), "没有可测试的节点");
        ensure!(self.testing.is_none(), "正在测试，请稍候");
        let port = self.cfg.port;
        if media {
            for name in &names {
                self.media.insert(
                    name.clone(),
                    data::media_item(name, "测试中", String::new(), String::new()),
                );
            }
        }
        let jobs = Arc::new(Mutex::new(names));
        let f = Flag::default();
        self.testing = Some(f.clone());
        self.epoch += 1;
        let epoch = self.epoch;
        let tx = self.tx.clone();
        thread::spawn(move || {
            thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        while !f.load(Ordering::Acquire) {
                            let Some(name) = jobs.lock().unwrap().pop() else {
                                break;
                            };
                            let (value, region) = if media {
                                let (out, region) =
                                    clash_verge_media_unlock::check_local(port, &name)
                                        .unwrap_or_else(|_| ("检测失败".into(), String::new()));
                                (out, Some(region))
                            } else {
                                (
                                    c.delay(&name)
                                        .map(|v| format!("{v} ms"))
                                        .unwrap_or_else(|_| "失败".into()),
                                    None,
                                )
                            };
                            if !f.load(Ordering::Acquire) {
                                let _ = tx.send(Msg::Delay(epoch, name, value, region));
                            }
                        }
                    });
                }
            });
            let _ = tx.send(Msg::TestDone(epoch));
        });
        Ok(())
    }
    fn update_all(&mut self, automatic: bool) -> Result<()> {
        let mut count = 0;
        let mut errors = 0;
        for p in &self.profiles {
            if automatic
                && (!p.source.starts_with("http") || data::unix().saturating_sub(p.updated) < 86400)
            {
                continue;
            }
            if profiles::update(&self.dir, &p.id).is_err() {
                errors += 1;
            } else {
                count += 1;
            }
        }
        self.refresh_profiles()?;
        if errors > 0 {
            bail!("更新成功 {count} 项，失败 {errors} 项，运行中的配置未更改");
        }
        if !automatic {
            notify(format!("已更新 {count} 项，重载后生效"));
        }
        Ok(())
    }
    #[cfg(windows)]
    fn revert_tun(&mut self) -> Result<()> {
        self.tun = false;
        self.reset();
        let result = self.engine.end_tun(&self.mode);
        self.home.restarted();
        if self.engine.client().is_none() {
            self.restore()?;
        }
        self.refresh_core()?;
        result
    }

    #[cfg(windows)]
    fn windows_tun(&mut self, op: &str) -> Result<()> {
        match op {
            "tun-start" => {
                ensure!(!self.engine.elevated() && !self.tun, "TUN 已开启");
                self.client()?;
                notify("正在启动 TUN 服务…");
                self.reset();
                let result = self.engine.enable_tun(&self.mode);
                self.home.restarted();
                if self.engine.client().is_none() {
                    self.restore()?;
                }
                let refreshed = self.refresh_core();
                result?;
                if refreshed.is_err() || !self.tun {
                    self.revert_tun()?;
                    bail!("内核状态无法确认，已取消 TUN");
                }
                notify("TUN 已开启");
            }
            "tun-stop" => {
                if self.engine.elevated() {
                    self.revert_tun()?;
                } else if self.tun {
                    self.client()?.set_tun(false)?;
                    self.home.invalidate(false);
                    self.refresh_core()?;
                    ensure!(!self.tun, "内核仍在使用 TUN，请停止内核");
                }
                notify("已关闭 TUN");
            }
            _ => bail!("无效的 TUN 操作"),
        }
        Ok(())
    }
    fn action(&mut self, op: &str, a: String, b: String) -> Result<()> {
        match op {
            "ip-auto" | "site-add" | "site-remove" => {
                let mut next = self.cfg.clone();
                self.home.edit(&mut next.home, op, &a, &b)?;
                next.save(&self.dir)?;
                self.cfg = next;
                if op == "site-remove" {
                    self.home.forget_site(&a);
                }
            }
            "ip-tick" => {
                if self.page == 0 && self.home.auto_due(&self.cfg.home) && self.engine.running() {
                    self.home.query_ip(self.cfg.port, &self.tx);
                }
            }
            "ip-refresh" | "site-test" | "site-all" => {
                ensure!(
                    self.page == 0 && self.engine.running(),
                    "请先启动内核并打开首页"
                );
                if op == "ip-refresh" {
                    self.home.query_ip(self.cfg.port, &self.tx);
                } else {
                    let target = (op == "site-test").then_some(a.as_str());
                    self.home
                        .test(&self.cfg.home, target, self.cfg.port, &self.tx)?;
                }
            }
            "page" => {
                self.page = a.parse()?;
                self.query.clear();
                self.last_rows = None;
                if self.page < 0 {
                    stop(&mut self.logging);
                    self.logs.lock().unwrap().clear();
                    self.nodes = Nodes::default();
                    stop(&mut self.testing);
                    self.media.retain(|_, r| r.state != 3);
                    self.epoch += 1;
                } else {
                    if self.page == 2 {
                        self.refresh_profiles()?;
                    }
                    if self.page == 7 {
                        self.system = sysproxy::status(&self.dir)?;
                    }
                    if matches!(self.page, 0 | 1 | 6 | 7) {
                        self.refresh_core()?;
                    }
                }
            }
            "refresh" => {
                self.last_rows = None;
                self.refresh_profiles()?;
                self.refresh_core()?;
                self.system = sysproxy::status(&self.dir)?;
            }
            "filter" => self.query = a.to_lowercase(),
            "import" => {
                notify("正在导入配置…");
                let before = self.profiles.len();
                let p = profiles::import(&self.dir, &a)?;
                if self.cfg.active.is_empty() {
                    self.cfg.active = p.id.clone();
                    self.cfg.save(&self.dir)?;
                }
                self.refresh_profiles()?;
                post(Event::FinishImport);
                if self.profiles.len() > before + 1 {
                    notify(format!(
                        "已迁移 {} 个配置副本，请选择要运行的配置",
                        self.profiles.len() - before
                    ));
                    return Ok(());
                }
                notify(format!(
                    "已导入 {}，点击「{}」运行",
                    p.name,
                    if self.cfg.active == p.id {
                        "启动"
                    } else {
                        "使用"
                    }
                ));
            }
            "activate" => {
                notify("正在校验配置…");
                self.activate(a)?;
                notify("配置已生效");
            }
            "power" => {
                if self.engine.running() {
                    self.shutdown()?;
                    notify("内核已停止");
                } else {
                    notify("正在启动内核…");
                    self.activate(self.cfg.active.clone())?;
                    notify("内核已启动");
                }
            }
            "remove" => {
                ensure!(
                    !self.engine.running() || self.cfg.active != a,
                    "请先停止内核或切换配置"
                );
                profiles::remove(&self.dir, &a)?;
                self.refresh_profiles()?;
                notify("已删除本地副本");
            }
            "update" => {
                notify("正在更新配置…");
                profiles::update(&self.dir, if a.is_empty() { &self.cfg.active } else { &a })?;
                self.refresh_profiles()?;
                notify("已更新本地副本，重载后生效");
            }
            "update-all" => {
                notify("正在刷新配置…");
                self.update_all(false)?;
            }
            "edit" => {
                let text = fs::read_to_string(profiles::path(&self.dir, &a))?;
                ensure!(text.len() <= 4 * 1024 * 1024, "文件超过 4 MiB");
                post(Event::Edit(a, text));
            }
            "save" => {
                profiles::save(&self.dir, &a, &b)?;
                post(Event::Saved);
                self.refresh_profiles()?;
                notify("已保存本地副本，重载后生效");
            }
            "expand" => {
                if self.expanded == a {
                    self.expanded = "\0".to_owned();
                } else {
                    self.expanded = a;
                }
            }
            "select" => {
                self.client()?
                    .select(&a, &b)
                    .context("切换失败，请确认该组支持手动选择")?;
                self.clear_probes();
                self.refresh_core()?;
                notify(format!("已切换到 {b}"));
            }
            "mode" => {
                self.client()?.set_mode(&a)?;
                self.clear_probes();
                self.refresh_core()?;
            }
            #[cfg(windows)]
            "tun-start" | "tun-stop" => self.windows_tun(op)?,
            #[cfg(not(windows))]
            "tun-start" | "tun-stop" => {
                let enable = op == "tun-start";
                self.client()?.set_tun(enable)?;
                self.home.invalidate(false);
                self.refresh_core()?;
                ensure!(self.tun == enable, "TUN 状态未改变，请检查系统权限");
            }
            "system" => {
                ensure!(
                    !self.owns_proxy || self.backup(),
                    "系统代理备份已丢失，未改动系统设置"
                );
                if self.backup() {
                    sysproxy::disable(&self.dir)?;
                    self.owns_proxy = false;
                } else {
                    self.client()?;
                    if let Err(e) = sysproxy::enable(&self.dir, self.cfg.port) {
                        self.owns_proxy =
                            self.backup() && sysproxy::still_points_here(&self.dir).unwrap_or(true);
                        self.system = sysproxy::status(&self.dir).unwrap_or(false);
                        return Err(e);
                    }
                    self.owns_proxy = true;
                }
                self.system = sysproxy::status(&self.dir)?;
                ensure!(
                    self.system == self.owns_proxy,
                    "系统代理未生效，请检查当前网络或恢复原设置"
                );
            }
            "disconnect" => {
                ensure!(
                    a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !a.is_empty(),
                    "连接 ID 无效"
                );
                self.client()?.delete(&format!("/connections/{a}"))?;
            }
            "disconnect-all" => self.client()?.delete("/connections")?,
            "pause" => self.paused = !self.paused,
            "clear" => self.logs.lock().unwrap().clear(),
            "sort-delay" => {
                let mut next = self.cfg.clone();
                next.sort_delay = !next.sort_delay;
                next.save(&self.dir)?;
                self.cfg = next;
            }
            "test-group" => {
                ensure!(
                    self.page == 1 && self.nodes.groups.contains(&a),
                    "代理组已变化，请刷新"
                );
                self.test(self.nodes.members(&a), false)?;
                self.expanded = a.clone();
                notify(format!("正在测速 · {a}"));
            }
            "test" => {
                self.test(vec![a.clone()], false)?;
                notify(format!("正在测试 {a}…"));
            }
            "service" => {
                self.test(vec![a], true)?;
                notify("正在检测服务…");
            }
            "provider" => {
                ensure!(matches!(self.page, 9 | 10), "请在集合页面更新");
                self.client()?.update_provider(self.page == 10, &a)?;
                self.home.invalidate(self.page == 10);
                self.refresh_core()?;
                notify("已更新集合");
            }
            "autostart" => {
                crate::autostart::set(!self.autostart)?;
                self.autostart = crate::autostart::enabled();
            }
            "test-all" => {
                if self.testing.is_some() {
                    stop(&mut self.testing);
                    self.media.retain(|_, r| r.state != 3);
                    self.epoch += 1;
                    notify("已停止测速");
                } else {
                    let media = self.page == 8;
                    let list = if media {
                        self.services()
                    } else {
                        self.nodes.tests(&self.query)
                    };
                    self.test(
                        list.into_iter()
                            .map(|r| if media { r.key } else { r.title })
                            .collect(),
                        media,
                    )?;
                }
            }
            "ports" => {
                ensure!(
                    !self.engine.running() && !self.backup(),
                    "请先关闭代理和内核"
                );
                let p: u16 = a.trim().parse().context("混合端口无效")?;
                let c: u16 = b.trim().parse().context("控制端口无效")?;
                ensure!(p > 0 && c > 0 && c != p, "请设置两个不同的有效端口");
                self.cfg.port = p;
                self.cfg.controller = c;
                self.cfg.save(&self.dir)?;
                notify("端口已保存");
            }
            "theme" => {
                let mut next = self.cfg.clone();
                next.theme_mode = crate::theme::Mode::parse(&a).context("外观选项无效")?;
                next.save(&self.dir)?;
                self.cfg = next;
            }
            "resume" | "silent" | "auto-update" => {
                let flag = match op {
                    "resume" => &mut self.cfg.resume,
                    "silent" => &mut self.cfg.silent,
                    _ => &mut self.cfg.auto_update,
                };
                *flag = !*flag;
                self.cfg.save(&self.dir)?;
            }
            _ => bail!("未知操作"),
        }
        Ok(())
    }
    fn run(&mut self, rx: Receiver<Msg>) {
        if let Err(e) = self.refresh_profiles() {
            fail(e);
        }
        self.system = sysproxy::status(&self.dir).unwrap_or(false);
        self.owns_proxy = self.system
            || (self.backup() && sysproxy::still_points_here(&self.dir).unwrap_or(false));
        if self.backup() {
            fail(anyhow::anyhow!(
                "检测到系统代理备份，请在设置页检查并恢复原代理"
            ));
        }
        if self.cfg.resume && !self.cfg.active.is_empty() {
            if let Err(e) = self.activate(self.cfg.active.clone()) {
                fail(e);
            }
        }
        self.state();
        let mut tick = Instant::now();
        let mut last_list = Instant::now();
        let mut dirty = false;
        loop {
            let mut redraw = true;
            match rx.recv_timeout(Duration::from_millis(if self.page < 0 {
                1000
            } else {
                350
            })) {
                Ok(Msg::Action(op, a, b)) => {
                    if op == "quit" {
                        if let Err(e) = self.shutdown() {
                            fail(e);
                            continue;
                        }
                        post(Event::Quit);
                        break;
                    }
                    if let Err(e) = self.action(&op, a, b) {
                        #[cfg(windows)]
                        if op.starts_with("tun-") {
                            // Retain the last failed check when the live log page was closed.
                            // Only short diagnostics constructed here; no raw YAML or core logs.
                            let reason = e.to_string();
                            let diagnostic = format!(
                                "[error] TUN · {}",
                                reason.lines().next().unwrap_or("操作失败")
                            );
                            let mut logs = self.logs.lock().unwrap();
                            if logs.len() >= 300 {
                                logs.pop_front();
                            }
                            logs.push_back(diagnostic);
                        }
                        fail(e);
                    }
                    self.streams();
                    if !matches!(op.as_str(), "filter" | "expand" | "edit" | "clear") {
                        self.state();
                    }
                }
                Ok(Msg::Delay(epoch, name, value, region)) => {
                    if self.epoch == epoch {
                        if let Some(region) = region {
                            let checked =
                                chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
                            self.media.insert(
                                name.clone(),
                                data::media_item(&name, &value, region, checked),
                            );
                        } else {
                            self.nodes.delays.insert(name, value);
                        }
                        dirty = true;
                    }
                    redraw = false;
                }
                Ok(Msg::Home(update)) => {
                    if self.home.finish(update) && self.page == 0 {
                        self.state();
                    }
                    redraw = false;
                }
                Ok(Msg::TestDone(epoch)) => {
                    if self.epoch != epoch {
                        continue;
                    }
                    self.testing = None;
                    notify("测试完成");
                    self.state();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => redraw = false,
                Ok(Msg::Exit) | Err(_) => break,
            }
            if tick.elapsed() >= Duration::from_secs(1) {
                tick = Instant::now();
                let request = self.dir.join("show.request");
                if request.exists() && fs::remove_file(request).is_ok() {
                    post(Event::Open(0));
                }
                // A service-side core restart reloads the staged, disabled config.
                // Release the service if a refresh reports that TUN is no longer active.
                #[cfg(windows)]
                if self.engine.elevated() && (!self.tun || !self.engine.running()) {
                    match self.revert_tun() {
                        Ok(()) => fail(anyhow::anyhow!("TUN 已停止，已恢复普通内核")),
                        Err(e) => fail(e),
                    }
                    self.streams();
                    self.state();
                }
                if self.engine.client().is_some() && !self.engine.running() {
                    if let Err(e) = self.restore() {
                        fail(e);
                    }
                    self.engine.stop();
                    self.reset();
                    let _ = self.refresh_core();
                    self.state();
                    redraw = true;
                    fail(anyhow::anyhow!("Mihomo 意外退出，请检查配置或端口"));
                }
                if self.cfg.auto_update && self.last_auto.elapsed() >= Duration::from_secs(3600) {
                    self.last_auto = tick;
                    if let Err(e) = self.update_all(true) {
                        fail(e);
                    }
                    redraw = true;
                }
                if self.page == 0 && self.engine.client().is_some() {
                    post(Event::HomeClock(self.home.clock(
                        &self.cfg.home,
                        true,
                        tick,
                    )));
                }
                if self.page == 3 || self.page == 5 && !self.paused {
                    redraw = true;
                }
            }
            if redraw || dirty && last_list.elapsed() > Duration::from_millis(200) {
                if let Err(e) = self.rows() {
                    fail(e);
                }
                dirty = false;
                last_list = Instant::now();
            }
        }
        let _ = self.restore();
        self.reset();
        self.engine.stop();
    }
}
pub fn start(dir: PathBuf, cfg: Settings) -> (Sender<Msg>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let sender = tx.clone();
    let thread = thread::spawn(move || {
        let mut worker = Worker {
            dir: dir.clone(),
            cfg,
            engine: Engine::new(dir),
            tx: sender,
            page: -1,
            query: String::new(),
            expanded: String::new(),
            version: String::new(),
            mode: String::new(),
            tun: false,
            system: false,
            nodes: Nodes::default(),
            home: Default::default(),
            profiles: vec![],
            logs: Default::default(),
            paused: false,
            logging: None,
            monitor: None,
            testing: None,
            epoch: 0,
            last_rows: None,
            last_auto: Instant::now()
                .checked_sub(Duration::from_secs(3600))
                .unwrap_or_else(Instant::now),
            owns_proxy: false,
            autostart: crate::autostart::enabled(),
            media: Default::default(),
        };
        worker.run(rx);
    });
    (tx, thread)
}
