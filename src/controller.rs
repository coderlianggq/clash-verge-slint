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
    pub language: crate::i18n::Language,
    pub silent: bool,
    pub resume: bool,
    pub auto_update: bool,
    pub sort_delay: bool,
    pub home: home::Preferences,
    pub zone_enabled: bool,
    pub zone_apps: Vec<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            port: 17897,
            controller: 19097,
            active: String::new(),
            theme_mode: crate::theme::Mode::System,
            language: crate::i18n::Language::System,
            silent: false,
            resume: false,
            auto_update: false,
            sort_delay: false,
            home: Default::default(),
            zone_enabled: false,
            zone_apps: vec![],
        }
    }
}
impl Settings {
    pub fn read(d: &Path) -> Result<Self> {
        let path = d.join("settings.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(path)?).context(tr!(
            "无法读取 settings.json，请检查设置文件",
            "Could not read settings.json. Check the settings file."
        ))
    }
    fn save(&self, d: &Path) -> Result<()> {
        let temp = d.join("settings.json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temp, d.join("settings.json"))
            .context(tr!("设置保存失败", "Could not save settings."))
    }
}

#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub cfg: Settings,
    pub zone_ready: bool,
    pub zone_status: String,
    pub zone_busy: bool,
    pub english: bool,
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
    Pairing(String),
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
    ZoneLaunch(u64, String, bool, Result<String>),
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
    media: std::collections::HashMap<String, data::MediaResult>,
    zone_bridge: Option<crate::zones::Bridge>,
    zone_generation: u64,
    zone_status: String,
    zone_busy: bool,
}
fn stop(flag: &mut Option<Flag>) {
    if let Some(f) = flag.take() {
        f.store(true, Ordering::Release);
    }
}
impl Worker {
    fn client(&self) -> Result<&Client> {
        self.engine
            .client()
            .context(tr!("请先启动内核", "Start the core first."))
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
        self.sync_bridge();
        let current = if self.mode == "direct" {
            (
                tr!("直连模式", "Direct mode").into(),
                "DIRECT".into(),
                vec![],
            )
        } else {
            self.nodes.primary()
        };
        post(Event::State(Snapshot {
            cfg: self.cfg.clone(),
            zone_ready: self.zone_bridge.as_ref().is_some_and(|b| b.ready()),
            zone_busy: self.zone_busy,
            zone_status: self.zone_status.clone(),
            english: crate::i18n::english(),
            online: self.engine.client().is_some(),
            #[cfg(windows)]
            service_mode: crate::elevation::status(),
            #[cfg(not(windows))]
            service_mode: if self.engine.elevated() {
                tr!("按需 TUN", "On-demand TUN")
            } else if self.engine.client().is_some() {
                tr!("普通内核", "Regular core")
            } else {
                tr!("未运行", "Offline")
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
                self.media.get(&name).map_or_else(
                    || data::media_item(&name, "", String::new(), String::new()),
                    |result| result.row(&name),
                )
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
                tr!(
                    "尚未添加订阅或本地配置",
                    "Add a subscription or a local profile to get started."
                ),
            ),
            0 | 7 | -1 => {
                return Ok(());
            }
            _ if self.engine.client().is_none() => (vec![], tr!("内核未启动", "Core is offline")),
            1 => (
                self.nodes.rows(&self.expanded, q, self.cfg.sort_delay),
                tr!("没有匹配的代理组", "No matching proxy groups"),
            ),
            3 => (
                data::connections(&self.client()?.get("/connections")?, q),
                tr!("暂无活动连接", "No active connections"),
            ),
            4 => (
                data::rules(&self.client()?.get("/rules")?, q),
                tr!("没有匹配的规则", "No matching rules"),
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
                tr!("正在等待内核日志", "Waiting for core logs…"),
            ),
            6 => (
                self.nodes.tests(q),
                tr!("没有可测试的节点", "No nodes to test"),
            ),
            8 => (
                self.services(),
                tr!("没有匹配的服务", "No matching services"),
            ),
            9 => (
                data::providers(&self.client()?.get("/providers/proxies")?, q, false),
                tr!(
                    "此配置没有外部代理集合",
                    "This profile has no external proxy providers."
                ),
            ),
            10 => (
                data::providers(&self.client()?.get("/providers/rules")?, q, true),
                tr!(
                    "此配置没有外部规则集合",
                    "This profile has no external rule providers."
                ),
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
    fn changed_route(&mut self) {
        self.zone_generation = self.zone_generation.wrapping_add(1);
        self.zone_status.clear();
        if let Some(b) = &self.zone_bridge {
            b.reset();
        }
    }
    fn reset(&mut self) {
        self.changed_route();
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
        ensure!(
            !id.is_empty(),
            tr!(
                "请先在订阅页面添加配置",
                "Add a profile on the Profiles page first."
            )
        );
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
                tr!(
                    "系统代理备份已丢失，请核对系统设置后再停止内核",
                    "System proxy backup missing. Check your system settings before stopping the core."
                )
            );
            if let Err(problem) = sysproxy::disable(&self.dir) {
                // An unrelated proxy can replace us while we are running.
                // Never overwrite it. Retain the backup if it cannot be verified.
                if !matches!(sysproxy::still_points_here(&self.dir), Ok(false)) {
                    return Err(problem).context(tr!(
                        "恢复失败，请先在系统网络设置中核对代理",
                        "Restore failed. Check the proxy in system network settings."
                    ));
                }
                notify(tr!(
                    "代理已被外部更改，保留现有设置和原备份",
                    "The system proxy changed externally. The current settings and backup were kept."
                ));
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
        ensure!(
            !names.is_empty(),
            tr!("没有可测试的节点", "No nodes to test")
        );
        ensure!(
            self.testing.is_none(),
            tr!("正在测试，请稍候", "A test is in progress. Please wait.")
        );
        let port = self.cfg.port;
        if media {
            for name in &names {
                self.media
                    .insert(name.clone(), data::MediaResult::pending());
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
            bail!(trf!(
                "更新成功 {count} 项，失败 {errors} 项，运行中的配置未更改",
                "Updated {count} profiles. {errors} failed. The running profile is unchanged."
            ));
        }
        if !automatic {
            notify(trf!(
                "已更新 {count} 项，重载后生效",
                "Updated {count} profiles. Reload to apply changes."
            ));
        }
        Ok(())
    }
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

    fn switch_tun(&mut self, op: &str) -> Result<()> {
        match op {
            "tun-start" => {
                ensure!(
                    !self.engine.elevated() && !self.tun,
                    tr!("TUN 已开启", "TUN is on.")
                );
                self.client()?;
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
                    bail!(tr!(
                        "内核状态无法确认，已取消 TUN",
                        "Could not confirm the core status. TUN was cancelled."
                    ));
                }
            }
            "tun-stop" => {
                if self.engine.elevated() {
                    self.revert_tun()?;
                } else if self.tun {
                    self.client()?.set_tun(false)?;
                    self.home.invalidate(false);
                    self.refresh_core()?;
                    ensure!(
                        !self.tun,
                        tr!(
                            "内核仍在使用 TUN，请停止内核",
                            "TUN is still active. Stop the core."
                        )
                    );
                }
            }
            _ => bail!(tr!("无效的 TUN 操作", "Invalid TUN action.")),
        }
        Ok(())
    }
    fn sync_bridge(&self) {
        if let Some(bridge) = &self.zone_bridge {
            bridge.sync(self.engine.client(), self.cfg.port)
        }
    }

    fn zone_action(&mut self, op: &str, a: String, b: String) -> Result<()> {
        ensure!(
            self.page == 11,
            tr!("请打开时区页面", "Open the Time zones page.")
        );
        let mut next = self.cfg.clone();
        match op {
            "zone-toggle" => {
                next.zone_enabled = !next.zone_enabled;
                let bridge = if next.zone_enabled {
                    Some(crate::zones::Bridge::start(&self.dir)?)
                } else {
                    None
                };
                next.save(&self.dir)?;
                self.cfg = next;
                self.zone_bridge = bridge;
                self.sync_bridge();
                return Ok(());
            }
            "zone-copy" | "zone-rotate" => {
                let helper = self
                    .zone_bridge
                    .as_ref()
                    .filter(|h| h.ready())
                    .context(tr!(
                        "请先开启浏览器联动",
                        "Enable the browser helper first."
                    ))?;
                if op == "zone-rotate" {
                    helper.rotate(&self.dir)?;
                    self.sync_bridge();
                    notify(tr!(
                        "配对码已重置，请重新复制",
                        "Pairing code reset. Copy the new code."
                    ));
                } else {
                    post(Event::Pairing(helper.token()));
                }
                return Ok(());
            }
            "zone-add" => {
                crate::isolated::check_app(Path::new(&a))?;
                ensure!(
                    !next.zone_apps.contains(&a),
                    tr!("该应用已添加", "App already added.")
                );
                ensure!(
                    next.zone_apps.len() < 64,
                    tr!("最多添加 64 个应用", "You can add up to 64 apps.")
                );
                next.zone_apps.push(a);
            }
            "zone-remove" => {
                next.zone_apps.retain(|p| p != &a);
            }
            "zone-launch" | "zone-launch-en" => {
                ensure!(
                    !self.zone_busy && self.engine.running() && self.cfg.zone_apps.contains(&a),
                    tr!("内核或应用未就绪", "The core or app is not ready.")
                );
                let port = self.cfg.port;
                let english = op == "zone-launch-en";
                let tx = self.tx.clone();
                let generation = self.zone_generation;
                thread::Builder::new()
                    .name("launch-zone".into())
                    .spawn(move || {
                        let result = (|| -> Result<String> {
                            let zone = if b.trim().is_empty() {
                                crate::dashboard::ip_info(port)?.timezone
                            } else {
                                b.trim().to_string()
                            };
                            crate::isolated::validate_zone(&zone)?;
                            Ok(zone)
                        })();
                        let _ = tx.send(Msg::ZoneLaunch(generation, a, english, result));
                    })?;
                self.zone_busy = true;
                return Ok(());
            }
            _ => bail!(tr!("无效操作", "Invalid action.")),
        }
        next.save(&self.dir)?;
        self.cfg = next;
        self.zone_status.clear();
        Ok(())
    }

    fn zone_launch(
        &mut self,
        generation: u64,
        app: &str,
        english: bool,
        result: Result<String>,
    ) -> Result<()> {
        self.zone_busy = false;
        self.zone_status.clear();
        ensure!(
            self.zone_generation == generation
                && self.engine.running()
                && self.cfg.zone_apps.iter().any(|p| p == app),
            tr!(
                "代理配置或应用已更改，请重新启动应用",
                "The route or app changed. Please launch again."
            )
        );
        let zone = result?;
        crate::isolated::launch(Path::new(app), &zone, self.cfg.port, &self.dir, english)?;
        let name = Path::new(app)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        self.zone_status = trf!(
            "已请求启动 {name} · {zone}",
            "Launch requested for {name} · {zone}"
        );
        Ok(())
    }

    fn action(&mut self, op: &str, a: String, b: String) -> Result<()> {
        if op.starts_with("zone-") {
            return self.zone_action(op, a, b);
        }
        if matches!(
            op,
            "mode"
                | "select"
                | "tun-start"
                | "tun-stop"
                | "reload"
                | "stop"
                | "provider"
                | "start"
                | "activate"
                | "system"
        ) {
            self.changed_route();
        }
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
                    tr!(
                        "请先启动内核并打开首页",
                        "Start the core and open the dashboard."
                    )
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
                self.sync_language();
                self.page = a.parse()?;
                self.query.clear();
                self.last_rows = None;
                if self.page < 0 {
                    stop(&mut self.logging);
                    self.logs.lock().unwrap().clear();
                    self.nodes = Nodes::default();
                    stop(&mut self.testing);
                    self.media.retain(|_, r| !r.is_pending());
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
                notify(tr!("正在导入配置…", "Importing profile…"));
                let before = self.profiles.len();
                let p = profiles::import(&self.dir, &a)?;
                if self.cfg.active.is_empty() {
                    self.cfg.active = p.id.clone();
                    self.cfg.save(&self.dir)?;
                }
                self.refresh_profiles()?;
                post(Event::FinishImport);
                if self.profiles.len() > before + 1 {
                    notify(trf!(
                        "已迁移 {} 个配置副本，请选择要运行的配置",
                        "Imported {} profiles. Select one to start.",
                        self.profiles.len() - before
                    ));
                    return Ok(());
                }
                notify(trf!(
                    "已导入 {}，点击「{}」运行",
                    "Imported {}. Click “{}” to run it.",
                    p.name,
                    if self.cfg.active == p.id {
                        tr!("启动", "Start")
                    } else {
                        tr!("使用", "Use")
                    }
                ));
            }
            "activate" => {
                notify(tr!("正在校验配置…", "Validating profile…"));
                self.activate(a)?;
                notify(tr!("配置已生效", "Profile applied."));
            }
            "power" => {
                if self.engine.running() {
                    self.shutdown()?;
                    notify(tr!("内核已停止", "Core stopped."));
                } else {
                    notify(tr!("正在启动内核…", "Starting the core…"));
                    self.activate(self.cfg.active.clone())?;
                    notify(tr!("内核已启动", "Core started."));
                }
            }
            "remove" => {
                ensure!(
                    !self.engine.running() || self.cfg.active != a,
                    tr!(
                        "请先停止内核或切换配置",
                        "Stop the core or switch profiles first."
                    )
                );
                profiles::remove(&self.dir, &a)?;
                self.refresh_profiles()?;
                notify(tr!("已删除本地副本", "Local copy deleted."));
            }
            "update" => {
                notify(tr!("正在更新配置…", "Updating profile…"));
                profiles::update(&self.dir, if a.is_empty() { &self.cfg.active } else { &a })?;
                self.refresh_profiles()?;
                notify(tr!(
                    "已更新本地副本，重载后生效",
                    "Local copy updated. Reload to apply changes."
                ));
            }
            "update-all" => {
                notify(tr!("正在刷新配置…", "Refreshing profiles…"));
                self.update_all(false)?;
            }
            "edit" => {
                let text = fs::read_to_string(profiles::path(&self.dir, &a))?;
                ensure!(
                    text.len() <= 4 * 1024 * 1024,
                    tr!("文件超过 4 MiB", "The file exceeds 4 MiB.")
                );
                post(Event::Edit(a, text));
            }
            "save" => {
                profiles::save(&self.dir, &a, &b)?;
                post(Event::Saved);
                self.refresh_profiles()?;
                notify(tr!(
                    "已保存本地副本，重载后生效",
                    "Local copy saved. Reload to apply changes."
                ));
            }
            "expand" => {
                if self.expanded == a {
                    self.expanded = "\0".to_owned();
                } else {
                    self.expanded = a;
                }
            }
            "select" => {
                self.client()?.select(&a, &b).context(tr!(
                    "切换失败，请确认该组支持手动选择",
                    "Switch failed. Check whether this group allows manual selection."
                ))?;
                self.clear_probes();
                self.refresh_core()?;
                notify(trf!("已切换到 {b}", "Switched to {b}"));
            }
            "mode" => {
                self.client()?.set_mode(&a)?;
                self.clear_probes();
                self.refresh_core()?;
            }
            "tun-start" | "tun-stop" => self.switch_tun(op)?,
            "system" => {
                ensure!(
                    !self.owns_proxy || self.backup(),
                    tr!(
                        "系统代理备份已丢失，未改动系统设置",
                        "System proxy backup missing. System settings are unchanged."
                    )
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
                    tr!(
                        "系统代理未生效，请检查当前网络或恢复原设置",
                        "System proxy did not take effect. Check your network or restore previous settings."
                    )
                );
            }
            "disconnect" => {
                ensure!(
                    a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !a.is_empty(),
                    tr!("连接 ID 无效", "Invalid connection ID.")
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
                    tr!(
                        "代理组已变化，请刷新",
                        "The proxy group changed. Please refresh."
                    )
                );
                self.test(self.nodes.members(&a), false)?;
                self.expanded = a.clone();
                notify(trf!("正在测速 · {a}", "Testing latency · {a}"));
            }
            "test" => {
                self.test(vec![a.clone()], false)?;
                notify(trf!("正在测试 {a}…", "Testing {a}…"));
            }
            "service" => {
                self.test(vec![a], true)?;
                notify(tr!("正在检测服务…", "Checking service availability…"));
            }
            "provider" => {
                ensure!(
                    matches!(self.page, 9 | 10),
                    tr!(
                        "请在集合页面更新",
                        "Update the provider on its Providers page."
                    )
                );
                self.client()?.update_provider(self.page == 10, &a)?;
                self.home.invalidate(self.page == 10);
                self.refresh_core()?;
                notify(tr!("已更新集合", "Provider updated."));
            }
            "autostart" => {
                crate::autostart::set(!self.autostart)?;
                self.autostart = crate::autostart::enabled();
            }
            "test-all" => {
                if self.testing.is_some() {
                    stop(&mut self.testing);
                    self.media.retain(|_, r| !r.is_pending());
                    self.epoch += 1;
                    notify(tr!("已停止测速", "Testing stopped."));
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
                    tr!(
                        "请先关闭代理和内核",
                        "Turn off the proxy and stop the core first."
                    )
                );
                let p: u16 = a
                    .trim()
                    .parse()
                    .context(tr!("混合端口无效", "Invalid mixed port."))?;
                let c: u16 = b
                    .trim()
                    .parse()
                    .context(tr!("控制端口无效", "Invalid controller port."))?;
                ensure!(
                    p > 0 && c > 0 && c != p,
                    tr!(
                        "请设置两个不同的有效端口",
                        "Enter two different valid ports."
                    )
                );
                self.cfg.port = p;
                self.cfg.controller = c;
                self.cfg.save(&self.dir)?;
                notify(tr!("端口已保存", "Ports saved."));
            }
            "language" => {
                let mut next = self.cfg.clone();
                next.language = crate::i18n::Language::parse(&a)
                    .context(tr!("语言选项无效", "Invalid language selection"))?;
                next.save(&self.dir)?;
                self.cfg = next;
                self.sync_language();
            }
            "theme" => {
                let mut next = self.cfg.clone();
                next.theme_mode = crate::theme::Mode::parse(&a)
                    .context(tr!("外观选项无效", "Invalid theme selection."))?;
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
            _ => bail!(tr!("未知操作", "Unknown action.")),
        }
        Ok(())
    }
    fn sync_language(&mut self) -> bool {
        if self.cfg.language.apply() {
            self.last_rows = None;
            self.zone_status.clear();
            self.home.clear_localized_error();
            return true;
        }
        false
    }
    fn run(&mut self, rx: Receiver<Msg>) {
        if self.cfg.zone_enabled {
            match crate::zones::Bridge::start(&self.dir) {
                Ok(b) => self.zone_bridge = Some(b),
                Err(e) => fail(e),
            }
        }
        if let Err(e) = self.refresh_profiles() {
            fail(e);
        }
        self.system = sysproxy::status(&self.dir).unwrap_or(false);
        self.owns_proxy = self.system
            || (self.backup() && sysproxy::still_points_here(&self.dir).unwrap_or(false));
        if self.backup() {
            fail(anyhow::anyhow!(tr!(
                "检测到系统代理备份，请在设置页检查并恢复原代理",
                "A system proxy backup was found. Review it in Settings to restore the previous proxy."
            )));
        }
        if self.cfg.resume && !self.cfg.active.is_empty() {
            if let Err(e) = self.activate(self.cfg.active.clone()) {
                fail(e);
            }
        }
        self.state();
        let mut tick = Instant::now();
        let mut last_list = Instant::now();
        let mut last_language_check = Instant::now();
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
                        if op.starts_with("tun-") {
                            // Retain the last failed check when the live log page was closed.
                            // Only short diagnostics constructed here; no raw YAML or core logs.
                            let reason = e.to_string();
                            let diagnostic = format!(
                                "[error] TUN · {}",
                                reason
                                    .lines()
                                    .next()
                                    .unwrap_or(tr!("操作失败", "Operation failed"))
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
                                data::MediaResult {
                                    status: value,
                                    region,
                                    checked,
                                },
                            );
                        } else {
                            self.nodes.delays.insert(name, value);
                        }
                        dirty = true;
                    }
                    redraw = false;
                }
                Ok(Msg::ZoneLaunch(generation, path, english, result)) => {
                    if let Err(e) = self.zone_launch(generation, &path, english, result) {
                        fail(e);
                    }
                    self.state();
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
                    notify(tr!("测试完成", "Tests complete."));
                    self.state();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => redraw = false,
                Ok(Msg::Exit) | Err(_) => break,
            }
            if tick.elapsed() >= Duration::from_secs(1) {
                tick = Instant::now();
                if self.cfg.language == crate::i18n::Language::System
                    && last_language_check.elapsed() >= Duration::from_secs(15)
                {
                    last_language_check = tick;
                    if self.sync_language() {
                        self.state();
                        redraw = true;
                    }
                }
                let request = self.dir.join("show.request");
                if request.exists() && fs::remove_file(request).is_ok() {
                    post(Event::Open(0));
                }
                // A service-side core restart reloads the staged, disabled config.
                // Release the service if a refresh reports that TUN is no longer active.
                if self.engine.elevated() && (!self.tun || !self.engine.running()) {
                    match self.revert_tun() {
                        Ok(()) => fail(anyhow::anyhow!(tr!(
                            "TUN 已停止，已恢复普通内核",
                            "TUN stopped. The regular core is running again."
                        ))),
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
                    fail(anyhow::anyhow!(tr!(
                        "Mihomo 意外退出，请检查配置或端口",
                        "Mihomo stopped unexpectedly. Check the profile and ports."
                    )));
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
            zone_bridge: None,
            zone_generation: 0,
            zone_busy: false,
            zone_status: String::new(),
        };
        worker.run(rx);
    });
    (tx, thread)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_settings_follow_system_without_losing_other_preferences() -> Result<()> {
        let mut cfg: Settings =
            serde_json::from_str(r#"{"port":17799,"dark":true,"silent":true}"#)?;
        assert_eq!(cfg.language, crate::i18n::Language::System);
        assert_eq!(cfg.theme_mode, crate::theme::Mode::Dark);
        for choice in ["en", "zh-CN", "system"] {
            cfg.language = crate::i18n::Language::parse(choice).unwrap();
            let saved = serde_json::to_value(&cfg)?;
            assert_eq!(saved["language"], choice);
            cfg = serde_json::from_value(saved)?;
            assert_eq!(cfg.port, 17799);
            assert!(cfg.silent);
            assert_eq!(cfg.language.key(), choice);
        }
        Ok(())
    }
}
