//! Dashboard state lives in the tray worker. The panel is disposable, and
//! only preferences (never IP metadata, delays or errors) belong on disk.
use crate::{
    App, Site,
    controller::Msg,
    dashboard::{self, IpInfo},
    mihomo::Client,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread,
    time::{Duration, Instant},
};

const IP_INTERVAL: Duration = Duration::from_secs(300);
const DEFAULTS: [(&str, &str); 4] = [
    ("Apple", "https://www.apple.com/"),
    ("GitHub", "https://github.com/"),
    ("Google", "https://www.google.com/generate_204"),
    ("YouTube", "https://www.youtube.com/generate_204"),
];

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    ip_auto: bool,
    custom: Vec<(String, String)>,
}

impl Preferences {
    fn sites(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        DEFAULTS
            .iter()
            .map(|&(name, url)| (name, url, false))
            .chain(
                self.custom
                    .iter()
                    .map(|(name, url)| (name.as_str(), url.as_str(), true)),
            )
    }

    pub fn change(&mut self, op: &str, a: &str, b: &str) -> Result<()> {
        match op {
            "ip-auto" => self.ip_auto = !self.ip_auto,
            "site-add" => {
                let (suggestion, url) = dashboard::normalize_site(b)?;
                ensure!(
                    !self.sites().any(|(_, u, _)| u == url),
                    tr!(
                        "该地址已在网站测试列表中",
                        "This site is already on the list."
                    )
                );
                let name = a.trim();
                let name = if name.is_empty() { &suggestion } else { name };
                ensure!(
                    !name.chars().any(char::is_control) && name.chars().count() <= 96,
                    tr!(
                        "请使用 1 到 96 个可见字符作为网站名称",
                        "Use 1–96 visible characters for the site name."
                    )
                );
                self.custom.push((name.to_owned(), url));
            }
            "site-remove" => {
                let before = self.custom.len();
                self.custom.retain(|(_, url)| url != a);
                ensure!(
                    self.custom.len() < before,
                    tr!(
                        "只能移除已添加的自定义网站",
                        "Only custom sites can be removed."
                    )
                );
            }
            _ => anyhow::bail!(tr!("无效的首页设置", "Invalid dashboard setting.")),
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct HomeClock {
    elapsed: Option<u64>,
    countdown: i32,
    due: bool,
}

#[derive(Serialize, Deserialize)]
pub struct HomeSnapshot {
    clock: HomeClock,
    rules: Option<usize>,
    ip: IpInfo,
    error: String,
    loading: bool,
    testing: bool,
    results: HashMap<String, String>,
}

enum Output {
    Rules(Option<usize>),
    Ip(Result<IpInfo, String>),
    Site(String, String),
}

// A route or core change cancels queued probes. Each update carries the same
// token so late completions cannot change a new route's results or flags.
type Cancel = Arc<AtomicBool>;
pub struct Update {
    cancel: Cancel,
    output: Output,
}

#[derive(Default)]
pub struct HomeState {
    started: Option<Instant>,
    rules: Option<usize>,
    requested_rules: bool,
    ip: IpInfo,
    error: String,
    loading: bool,
    next_refresh: Option<Instant>,
    results: HashMap<String, String>,
    pending: usize,
    cancel: Cancel,
}

impl HomeState {
    pub fn clear_localized_error(&mut self) {
        self.error.clear();
    }

    pub fn restarted(&mut self) {
        self.started = Some(Instant::now());
    }

    pub fn invalidate(&mut self, config_changed: bool) {
        self.cancel.store(true, Ordering::Release);
        self.cancel = Cancel::default();
        self.ip = IpInfo::default();
        self.error.clear();
        self.loading = false;
        self.results.clear();
        self.pending = 0;
        if config_changed {
            self.rules = None;
        }
        self.requested_rules = self.rules.is_some();
        // Keep the 5 minute rate limit across route changes and panel restarts.
    }

    pub fn edit(&self, prefs: &mut Preferences, op: &str, a: &str, b: &str) -> Result<()> {
        ensure!(
            op == "ip-auto" || self.pending == 0,
            tr!(
                "网站测试尚未完成，请稍后再试",
                "Wait for website tests to finish."
            )
        );
        prefs.change(op, a, b)
    }

    pub fn forget_site(&mut self, url: &str) {
        self.results.remove(url);
    }

    pub fn clock(&self, prefs: &Preferences, online: bool, now: Instant) -> HomeClock {
        let remaining = self
            .next_refresh
            .map_or(Duration::ZERO, |t| t.saturating_duration_since(now));
        let auto = prefs.ip_auto && online;
        HomeClock {
            elapsed: self
                .started
                .filter(|_| online)
                .map(|t| now.saturating_duration_since(t).as_secs()),
            countdown: if auto {
                remaining.as_millis().div_ceil(1000) as i32
            } else {
                0
            },
            due: auto && !self.loading && remaining.is_zero(),
        }
    }

    pub fn snapshot(&self, prefs: &Preferences, online: bool) -> HomeSnapshot {
        HomeSnapshot {
            clock: self.clock(prefs, online, Instant::now()),
            rules: self.rules,
            ip: self.ip.clone(),
            error: self.error.clone(),
            loading: self.loading,
            testing: self.pending > 0,
            results: self.results.clone(),
        }
    }

    pub fn load_rules(&mut self, client: &Client, tx: &Sender<Msg>) {
        if self.requested_rules {
            return;
        }
        self.requested_rules = true;
        let (client, tx, cancel) = (client.clone(), tx.clone(), self.cancel.clone());
        thread::spawn(move || {
            if !cancel.load(Ordering::Acquire) {
                let output = Output::Rules(client.rule_count().ok());
                let _ = tx.send(Msg::Home(Update { cancel, output }));
            }
        });
    }

    pub fn query_ip(&mut self, port: u16, tx: &Sender<Msg>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error.clear();
        self.next_refresh = Some(Instant::now() + IP_INTERVAL);
        let (tx, cancel) = (tx.clone(), self.cancel.clone());
        thread::spawn(move || {
            if !cancel.load(Ordering::Acquire) {
                let output = Output::Ip(dashboard::ip_info(port).map_err(|e| e.to_string()));
                let _ = tx.send(Msg::Home(Update { cancel, output }));
            }
        });
    }

    pub fn auto_due(&self, prefs: &Preferences) -> bool {
        self.clock(prefs, true, Instant::now()).due
    }

    pub fn test(
        &mut self,
        prefs: &Preferences,
        target: Option<&str>,
        port: u16,
        tx: &Sender<Msg>,
    ) -> Result<()> {
        ensure!(
            self.pending == 0,
            tr!("网站测试正在进行", "Website tests are running.")
        );
        let urls = prefs
            .sites()
            .filter(|(_, url, _)| target.is_none_or(|t| t == *url))
            .map(|(_, url, _)| url.to_owned())
            .collect::<Vec<_>>();
        ensure!(
            !urls.is_empty(),
            tr!("网站不在测试列表中", "This site is not on the test list.")
        );
        self.pending = urls.len();
        for url in &urls {
            self.results.insert(url.clone(), "测试中…".into());
        }
        let jobs = Arc::new(Mutex::new(urls));
        for _ in 0..self.pending.min(4) {
            let (jobs, tx, cancel) = (jobs.clone(), tx.clone(), self.cancel.clone());
            thread::spawn(move || {
                while !cancel.load(Ordering::Acquire) {
                    let Some(url) = jobs.lock().unwrap().pop() else {
                        break;
                    };
                    if cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let result = dashboard::test_site(port, &url)
                        .map(|ms| format!("{ms} ms"))
                        .unwrap_or_else(|_| "失败".into());
                    let output = Output::Site(url, result);
                    if tx
                        .send(Msg::Home(Update {
                            cancel: cancel.clone(),
                            output,
                        }))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        Ok(())
    }

    pub fn finish(&mut self, update: Update) -> bool {
        if update.cancel.load(Ordering::Acquire) {
            return false;
        }
        match update.output {
            Output::Rules(count) => self.rules = count,
            Output::Ip(result) => {
                self.loading = false;
                match result {
                    Ok(info) => self.ip = info,
                    Err(error) => {
                        self.ip = IpInfo::default();
                        self.error = error;
                    }
                }
            }
            Output::Site(url, result) => {
                self.pending = self.pending.saturating_sub(1);
                self.results.insert(url, result);
            }
        }
        true
    }
}

fn uptime(elapsed: Option<u64>) -> String {
    let Some(s) = elapsed else {
        return "—".into();
    };
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn os_info() -> String {
    #[cfg(windows)]
    {
        use winreg::{
            RegKey,
            enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY},
        };
        static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let version = VERSION.get_or_init(|| {
            let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
                r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
                KEY_READ | KEY_WOW64_64KEY,
            ) else {
                return String::new();
            };
            let build = key
                .get_value::<String, _>("CurrentBuildNumber")
                .unwrap_or_default();
            let mut product = key
                .get_value::<String, _>("ProductName")
                .unwrap_or_else(|_| "Windows".into());
            if build.parse::<u32>().unwrap_or(0) >= 22000 && product.starts_with("Windows 10") {
                product = product.replacen("Windows 10", "Windows 11", 1);
            }
            let display = key
                .get_value::<String, _>("DisplayVersion")
                .unwrap_or(build);
            format!("{product} {display}").trim().to_owned()
        });
        if !version.is_empty() {
            return version.clone();
        }
    }

    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    format!("{os} · {}", std::env::consts::ARCH)
}

impl HomeClock {
    pub fn apply(self, panel: &App, tx: &Sender<Msg>) {
        panel.set_uptime(uptime(self.elapsed).into());
        panel.set_ip_countdown(self.countdown);
        // The worker cannot see when the separate window process is minimized.
        // Authorize an automatic lookup only while the home page is visible.
        if self.due
            && panel.get_page() == 0
            && panel.get_online()
            && panel.get_ip_auto()
            && !panel.get_ip_loading()
            && panel.window().is_visible()
            && !panel.window().is_minimized()
        {
            crate::send(tx, "ip-tick", "", "");
        }
    }
}

impl HomeSnapshot {
    pub fn apply(self, panel: &App, tx: &Sender<Msg>, prefs: &Preferences) {
        panel.set_os_info(os_info().into());
        panel.set_rule_count(
            self.rules
                .map_or_else(|| "—".to_owned(), |n| n.to_string())
                .into(),
        );
        panel.set_site_testing(self.testing);
        panel.set_sites(crate::model(
            prefs
                .sites()
                .map(|(name, url, custom)| Site {
                    name: name.into(),
                    url: url.into(),
                    custom,
                    result: self
                        .results
                        .get(url)
                        .map(String::as_str)
                        .unwrap_or_default()
                        .into(),
                })
                .collect(),
        ));
        panel.set_ip_auto(prefs.ip_auto);
        panel.set_ip_loading(self.loading);
        panel.set_ip_error(self.error.into());
        panel.set_ip_address(self.ip.ip.into());
        panel.set_ip_country(self.ip.country.into());
        panel.set_ip_code(self.ip.code.into());
        panel.set_ip_asn(self.ip.asn.into());
        panel.set_ip_isp(self.ip.isp.into());
        panel.set_ip_org(self.ip.org.into());
        panel.set_ip_location(self.ip.location.into());
        panel.set_ip_timezone(self.ip.timezone.into());
        panel.set_ip_coordinates(self.ip.coordinates.into());
        self.clock.apply(panel, tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_preferences_persist_and_sites_are_canonical() -> Result<()> {
        let mut prefs = Preferences::default();
        assert!(!prefs.ip_auto);
        for (name, url) in DEFAULTS {
            assert_eq!(dashboard::normalize_site(url)?, (name.into(), url.into()));
        }
        assert!(prefs.change("site-add", "duplicate", "github.com").is_err());
        assert!(prefs.change("site-add", "localhost", "localhost").is_err());
        assert!(prefs.change("site-remove", DEFAULTS[0].1, "").is_err());
        prefs.change("site-add", "Docs", "DOCS.rs")?;
        prefs.change("ip-auto", "", "")?;
        let saved = serde_json::to_value(&prefs)?;
        assert_eq!(
            saved,
            serde_json::json!({"ip_auto":true, "custom":[["Docs","https://docs.rs/"]]})
        );
        let mut restored: Preferences = serde_json::from_value(saved)?;
        restored.change("site-remove", "https://docs.rs/", "")?;
        assert_eq!(restored.sites().count(), 4);
        Ok(())
    }

    #[test]
    fn auto_requires_opt_in_online_and_interval() {
        let now = Instant::now();
        let mut state = HomeState::default();
        let mut prefs = Preferences::default();
        assert!(!state.clock(&prefs, true, now).due);
        prefs.ip_auto = true;
        assert!(!state.clock(&prefs, false, now).due);
        assert!(state.clock(&prefs, true, now).due);
        state.next_refresh = Some(now + IP_INTERVAL);
        assert_eq!(state.clock(&prefs, true, now).countdown, 300);
        state.invalidate(true);
        assert!(
            !state
                .clock(&prefs, true, now + Duration::from_secs(299))
                .due
        );
        assert!(state.clock(&prefs, true, now + IP_INTERVAL).due);
        state.loading = true;
        assert!(!state.clock(&prefs, true, now + IP_INTERVAL).due);
        assert_eq!(uptime(None), "—");
        assert_eq!(uptime(Some(90061)), "25:01:01");
    }

    #[test]
    fn delayed_answers_cannot_cross_routes_or_clear_new_progress() {
        let mut state = HomeState {
            rules: Some(12),
            pending: 1,
            loading: true,
            ..Default::default()
        };
        state.ip.ip = "203.0.113.1".into();
        state.results.insert("old".into(), "150 ms".into());
        let cancel = state.cancel.clone();
        state.invalidate(false);
        assert!(state.ip.ip.is_empty() && state.results.is_empty() && !state.loading);
        assert_eq!(state.rules, Some(12));
        state.pending = 1;
        state.loading = true;
        for output in [
            Output::Rules(Some(99)),
            Output::Ip(Err("old".into())),
            Output::Site("old".into(), "11 ms".into()),
        ] {
            assert!(!state.finish(Update {
                cancel: cancel.clone(),
                output
            }));
        }
        assert!(state.loading && state.error.is_empty() && state.results.is_empty());
        assert_eq!(state.pending, 1);
        assert_eq!(state.rules, Some(12));
        state.invalidate(true);
        assert_eq!(state.rules, None);
    }
}
