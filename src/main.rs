#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod autostart;
mod bridge;
mod browser_setup;
mod controller;
mod dashboard;
mod data;
#[cfg(windows)]
mod elevation;
#[cfg(unix)]
#[path = "elevation_unix.rs"]
mod elevation;
mod engine;
mod home;
mod isolated;
mod metrics;
mod mihomo;
#[cfg(windows)]
mod owner_identity;
mod profiles;
#[cfg(feature = "qa")]
mod qa;
#[cfg(test)]
#[path = "../vendor/service/src/bin/shared/window.rs"]
mod service_window;
mod sysproxy;
mod theme;
#[cfg(windows)]
mod trusted_core;
mod tun_config;
#[cfg(unix)]
mod tun_ipc;
mod zones;
slint::include_modules!();

use anyhow::{Context, Result};
use controller::{Event, Msg, Settings, Snapshot};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc, sync::mpsc::Sender, time::Duration};
thread_local! {static UI:RefCell<Option<Desktop>>=const{RefCell::new(None)};}
fn with_ui(f: impl FnOnce(&mut Desktop)) {
    UI.with_borrow_mut(|slot| {
        if let Some(d) = slot.as_mut() {
            f(d)
        }
    })
}

struct Desktop {
    panel: Option<App>,
    tx: Sender<Msg>,
    dir: PathBuf,
    notice: Timer,
}
fn model<T: 'static + Clone>(items: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(items)).into()
}
fn send(tx: &Sender<Msg>, op: &str, a: &str, b: &str) {
    let _ = tx.send(Msg::Action(op.to_owned(), a.to_owned(), b.to_owned()));
}
fn copy_text(text: String) -> Result<()> {
    // On X11 the owner must stay alive to fulfil future selection requests.
    #[cfg(target_os = "linux")]
    {
        thread_local! {static OWNER: RefCell<Option<arboard::Clipboard>> = const {RefCell::new(None)};}
        OWNER.with_borrow_mut(|owner| {
            if owner.is_none() {
                *owner = Some(arboard::Clipboard::new()?);
            }
            owner.as_mut().unwrap().set_text(text)?;
            Ok(())
        })
    }
    #[cfg(not(target_os = "linux"))]
    Ok(arboard::Clipboard::new()?.set_text(text)?)
}
fn dialog_error(message: &str) {
    rfd::MessageDialog::new()
        .set_title("Clash Verge Slint")
        .set_description(message)
        .set_level(rfd::MessageLevel::Error)
        .show();
}
fn dispatch(op: SharedString, a: SharedString, b: SharedString) {
    #[cfg(feature = "qa")]
    if op.starts_with("extension-")
        || matches!(
            op.as_str(),
            "tun-start" | "tun-stop" | "system" | "zone-launch" | "zone-launch-en"
        )
    {
        qa::record_action(op.as_str());
        return;
    }
    #[cfg(feature = "qa")]
    if matches!(
        op.as_str(),
        "site-test"
            | "site-all"
            | "ip-refresh"
            | "ip-auto"
            | "ip-tick"
            | "test"
            | "test-group"
            | "test-all"
            | "service"
            | "autostart"
    ) {
        return;
    }
    if op.starts_with("extension-") {
        let outcome = browser_setup::handle(op.as_str(), a.as_str());
        with_ui(|ui| match outcome {
            Ok(text) => ui.note(text, false),
            Err(e) => ui.note(e.to_string(), true),
        });
        return;
    }
    if op == "zone-add" {
        let picker = rfd::FileDialog::new().set_title(tr!("选择本机应用", "Choose a local app"));
        #[cfg(windows)]
        let picker = picker.add_filter("Applications", &["exe"]);
        #[cfg(target_os = "macos")]
        let picker = picker
            .set_directory("/Applications")
            .add_filter("Applications", &["app"]);
        if let Some(path) = picker.pick_file() {
            with_ui(|ui| {
                if let Some(s) = path.to_str() {
                    send(&ui.tx, "zone-add", s, "")
                } else {
                    ui.note(
                        tr!("不支持该路径编码", "Unsupported path encoding.").into(),
                        true,
                    );
                }
            });
        }
        return;
    }
    if op == "file" || op == "migrate" {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Clash / Mihomo", &["yaml", "yml"])
            .pick_file()
        {
            if op == "migrate" && path.file_name() != Some(std::ffi::OsStr::new("profiles.yaml")) {
                with_ui(|ui| {
                    ui.note(
                        tr!(
                            "请选择原版配置目录中的 profiles.yaml",
                            "Select profiles.yaml in the original profile directory."
                        )
                        .into(),
                        true,
                    )
                });
                return;
            }
            with_ui(|ui| send(&ui.tx, "import", &path.to_string_lossy(), ""));
        }
        return;
    }
    with_ui(|ui| match op.as_str() {
        "hide" => ui.hide(),
        "theme" => {
            if let (Some(panel), Some(mode)) = (&ui.panel, theme::Mode::parse(a.as_str())) {
                theme::apply(panel, mode);
                send(&ui.tx, "theme", &a, "");
            }
        }
        "open" => {
            if let Err(e) = ui.open(a.parse().unwrap_or(0)) {
                dialog_error(&e.to_string())
            }
        }
        "folder" | "zone-guide" => {
            let cmd = if cfg!(windows) {
                "explorer"
            } else if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            let target = if op == "zone-guide" {
                std::ffi::OsStr::new(concat!(
                    "https://github.com/coderlianggq/clash-verge-slint/blob/v",
                    env!("CARGO_PKG_VERSION"),
                    "/docs/time-zones.md"
                ))
            } else {
                ui.dir.as_os_str()
            };
            if std::process::Command::new(cmd)
                .arg(target)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .is_err()
            {
                ui.note(
                    if op == "zone-guide" {
                        tr!("无法打开时区指南", "Could not open the time zone guide.")
                    } else {
                        tr!(
                            "无法打开配置目录",
                            "Could not open the configuration folder."
                        )
                    }
                    .into(),
                    true,
                );
            }
        }
        "copy" => match copy_text(a.to_string()) {
            Ok(()) => ui.note(
                tr!("已复制到剪贴板", "Copied to the clipboard.").into(),
                false,
            ),
            Err(_) => ui.note(
                tr!("无法访问剪贴板", "Could not access the clipboard.").into(),
                true,
            ),
        },
        _ => send(&ui.tx, &op, &a, &b),
    });
}

impl Desktop {
    fn open(&mut self, page: i32) -> Result<()> {
        if self.panel.is_none() {
            let p = App::new().map_err(|e| anyhow::anyhow!(e.to_string()))?;
            let cfg = Settings::read(&self.dir)?;
            cfg.language.apply();
            p.global::<Locale>().set_english(i18n::english());
            p.set_language(cfg.language.key().into());
            theme::install(&p, cfg.theme_mode);
            p.on_action(dispatch);
            p.set_app_version(env!("CARGO_PKG_VERSION").into());
            p.set_windows_tun(cfg!(windows));
            p.set_mac_picker(cfg!(target_os = "macos"));
            p.window().on_close_requested(|| {
                Timer::single_shot(Duration::ZERO, || with_ui(|ui| ui.hide()));
                slint::CloseRequestResponse::HideWindow
            });
            self.panel = Some(p);
        }
        let p = self.panel.as_ref().unwrap();
        p.set_page(page);
        p.set_query("".into());
        p.set_notice("".into());
        p.show().map_err(|e| anyhow::anyhow!(e.to_string()))?;
        p.window().set_minimized(false);
        use slint::winit_030::WinitWindowAccessor;
        let _ = p.window().with_winit_window(|w| w.focus_window());
        send(&self.tx, "page", &page.to_string(), "");
        Ok(())
    }
    fn hide(&mut self) {
        self.notice.stop();
        if let Some(p) = self.panel.take() {
            let _ = p.hide();
            let _ = slint::quit_event_loop();
        }
    }
    fn note(&self, message: String, error: bool) {
        if let Some(p) = &self.panel {
            p.set_notice(message.into());
            p.set_error(error);
            let weak = p.as_weak();
            self.notice.start(
                TimerMode::SingleShot,
                Duration::from_secs(if error { 9 } else { 3 }),
                move || {
                    if let Some(p) = weak.upgrade() {
                        p.set_notice("".into());
                    }
                },
            );
        }
    }
    fn update(&self, s: Snapshot) {
        let (group, node, _) = s.primary;
        if let Some(p) = &self.panel {
            if i18n::set_english(s.english) {
                p.set_notice("".into());
                p.global::<Locale>().set_english(s.english);
            }
            p.set_language(s.cfg.language.key().into());
            p.set_zone_enabled(s.cfg.zone_enabled);
            p.set_zone_ready(s.zone_ready);
            p.set_zone_busy(s.zone_busy);
            p.set_zone_status(s.zone_status.into());
            if p.get_page() == 11 {
                p.set_zone_apps(model(
                    s.cfg
                        .zone_apps
                        .iter()
                        .map(|path| {
                            let name = std::path::Path::new(path)
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or(path);
                            Row {
                                key: path.as_str().into(),
                                title: name.into(),
                                detail: path.as_str().into(),
                                ..Default::default()
                            }
                        })
                        .collect(),
                ));
            }
            p.set_service_mode(s.service_mode.into());
            p.set_sort_delay(s.sort_delay);
            p.set_system_on(s.system);
            p.set_recovery(s.recovery);
            p.set_online(s.online);
            p.set_version(s.version.into());
            p.set_active_name(s.active_name.into());
            p.set_mode(s.mode.into());
            p.set_group_name(group.into());
            p.set_current_node(node.into());
            p.set_tun(s.tun);
            theme::apply(p, s.cfg.theme_mode);
            p.set_silent(s.cfg.silent);
            p.set_auto_update(s.cfg.auto_update);
            p.set_resume(s.cfg.resume);
            p.set_autostart(s.autostart);
            p.set_paused(s.paused);
            p.set_testing(s.testing);
            if let Some(home) = s.home {
                home.apply(p, &self.tx, &s.cfg.home);
            }
            if p.get_port().is_empty()
                || p.get_port().as_str() != s.cfg.port.to_string()
                || p.get_controller().as_str() != s.cfg.controller.to_string()
            {
                p.set_port(s.cfg.port.to_string().into());
                p.set_controller(s.cfg.controller.to_string().into());
                p.set_new_port(p.get_port());
                p.set_new_controller(p.get_controller());
            }
            if !s.online {
                p.set_memory("—".into());
                p.set_connections("—".into());
                p.set_up("—".into());
                p.set_down("—".into());
                p.set_total_down("—".into());
                p.set_total_up("—".into());
                p.set_chart_down("M 0 98 L 600 98".into());
                p.set_chart_up("M 0 98 L 600 98".into());
            }
        }
    }
}
fn deliver(event: Event) {
    let mut event = Some(event);
    HOST.with_borrow_mut(|host| {
        if let Some(h) = host.as_mut() {
            h.receive(event.take().unwrap());
        }
    });
    let Some(event) = event else {
        return;
    };
    with_ui(|ui| match event {
        Event::Open(page) => {
            let _ = ui.open(page);
        }
        Event::Quit => {
            let _ = slint::quit_event_loop();
        }
        Event::State(s) => ui.update(s),
        Event::Pairing(key) => match copy_text(key) {
            Ok(()) => ui.note(
                tr!(
                    "配对码已复制，请粘贴到扩展",
                    "Pairing code copied. Paste it into the extension."
                )
                .into(),
                false,
            ),
            Err(_) => ui.note(
                tr!("无法访问剪贴板", "Could not access the clipboard.").into(),
                true,
            ),
        },
        Event::Note(note, error) => {
            if error && ui.panel.is_none() {
                let _ = ui.open(0);
            }
            ui.note(note, error);
        }
        Event::Rows(page, items, empty) => {
            if let Some(p) = &ui.panel
                && p.get_page() == page
            {
                p.set_empty_text(empty.into());
                if page == 1 {
                    p.set_lines_wide(model(data::node_lines(&items, 3)));
                    p.set_lines_narrow(model(data::node_lines(&items, 2)));
                } else {
                    p.set_lines_wide(Default::default());
                    p.set_lines_narrow(Default::default());
                }
                p.set_rows(model(items.into_iter().map(Row::from).collect()));
            }
        }
        Event::FinishImport => {
            if let Some(p) = &ui.panel {
                p.set_source_url("".into());
            }
        }
        Event::Edit(id, text) => {
            if let Some(p) = &ui.panel {
                p.set_body(text.into());
                p.set_edit_id(id.into());
            }
        }
        Event::Saved => {
            if let Some(p) = &ui.panel {
                p.set_edit_id("".into());
                p.set_body("".into());
            }
        }
        Event::HomeClock(clock) => {
            if let Some(p) = &ui.panel
                && p.get_page() == 0
                && p.get_online()
            {
                clock.apply(p, &ui.tx);
            }
        }
        Event::Sample(sample) => {
            if let Some(p) = &ui.panel
                && p.get_online()
            {
                p.set_up(sample.up.into());
                p.set_down(sample.down.into());
                p.set_connections(sample.connections.into());
                p.set_total_up(sample.total_up.into());
                p.set_total_down(sample.total_down.into());
                p.set_memory(sample.memory.into());
                p.set_chart_up(sample.chart_up.into());
                p.set_chart_down(sample.chart_down.into());
            }
        }
    });
}
fn run() -> Result<()> {
    i18n::Language::System.apply();
    let dir = if let Some(d) = std::env::var_os("VERGE_DATA_DIR") {
        std::path::absolute(d)?
    } else {
        dirs::data_local_dir()
            .context(tr!(
                "找不到用户数据目录",
                "Could not locate the user data folder."
            ))?
            .join("io.vergeslint.desktop")
    };
    let is_panel = std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--panel"));
    let backend = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into());
    // On macOS only the window process belongs in the Dock.
    #[cfg(target_os = "macos")]
    let backend = {
        use slint::winit_030::winit::{
            event_loop::EventLoop,
            platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
        };
        let mut events = EventLoop::with_user_event();
        if !is_panel {
            events
                .with_activation_policy(ActivationPolicy::Accessory)
                .with_activate_ignoring_other_apps(false);
        }
        backend.with_winit_event_loop_builder(events)
    };
    backend
        .select()
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    if is_panel {
        let page = std::env::args()
            .nth(2)
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
        let mut ui = Desktop {
            tx: bridge::connect(),
            dir,
            panel: None,
            notice: Default::default(),
        };
        ui.open(page)?;
        UI.with_borrow_mut(|slot| *slot = Some(ui));
        #[cfg(feature = "qa")]
        qa::drive();
        let result = slint::run_event_loop();
        UI.with_borrow_mut(|slot| *slot = None);
        return result.map_err(|e| anyhow::anyhow!(e.to_string()));
    }
    let mut folder = fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        folder.mode(0o700);
    }
    folder.create(&dir)?;
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("desktop.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            if !std::env::args_os().any(|s| s == "--silent") {
                let _ = fs::File::create_new(dir.join("show.request"));
            }
            return Ok(());
        }
        Err(e) => {
            return Err(e).context(tr!(
                "无法锁定配置目录",
                "Could not lock the configuration folder."
            ));
        }
    }
    let cfg = Settings::read(&dir)?;
    cfg.language.apply();
    let silent = cfg.silent || std::env::args_os().any(|s| s == "--silent");
    let tray = Tray::new().map_err(|e| anyhow::anyhow!(e.to_string()))?;
    tray.global::<Locale>().set_english(i18n::english());
    tray.on_action(|op, a, b| {
        HOST.with_borrow_mut(|slot| {
            if let Some(h) = slot.as_mut() {
                if op == "open" {
                    if let Err(e) = h.open(a.parse().unwrap_or(0)) {
                        eprintln!("{e:#}");
                    }
                } else {
                    send(&h.tx, &op, &a, &b);
                }
            }
        })
    });
    #[cfg(unix)]
    let mut signals = signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGHUP,
    ])?;
    let (tx, worker) = controller::start(dir.clone(), cfg);
    #[cfg(unix)]
    {
        let shutdown = tx.clone();
        std::thread::spawn(move || {
            for _ in signals.forever() {
                if shutdown
                    .send(Msg::Action("quit".into(), String::new(), String::new()))
                    .is_err()
                {
                    break;
                }
            }
        });
    }
    let mut host = Host {
        tray,
        tx: tx.clone(),
        pipe: None,
    };
    if !silent {
        host.open(0)?;
    }
    HOST.with_borrow_mut(|slot| *slot = Some(host));
    // A Linux desktop need not provide a StatusNotifier host. Keep the tray
    // process alive for a second launch to re-open the panel in that case.
    let result = slint::run_event_loop_until_quit();
    HOST.with_borrow_mut(|slot| *slot = None);
    let _ = tx.send(Msg::Exit);
    let _ = worker.join();
    result.map_err(|e| anyhow::anyhow!(e.to_string()))
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e:#}");
        dialog_error(&format!("{e:#}"));
    }
}

struct Host {
    tray: Tray,
    tx: Sender<Msg>,
    pipe: Option<Sender<Event>>,
}
thread_local! {static HOST:RefCell<Option<Host>>=const{RefCell::new(None)};}
impl Host {
    fn open(&mut self, page: i32) -> Result<()> {
        if let Some(pipe) = &self.pipe {
            let _ = pipe.send(Event::Open(page));
        } else {
            self.pipe = Some(bridge::launch(self.tx.clone(), page)?);
        }
        Ok(())
    }
    fn receive(&mut self, e: Event) {
        match &e {
            Event::Open(page) => {
                let _ = self.open(*page);
                return;
            }
            Event::State(s) => {
                self.tray.global::<Locale>().set_english(s.english);
                #[cfg(feature = "qa")]
                assert_eq!(self.tray.global::<Locale>().get_english(), s.english);
                self.tray.set_online(s.online);
                self.tray.set_system_on(s.system);
                self.tray.set_tun(s.tun);
                self.tray.set_mode(s.mode.as_str().into());
                let (group, node, names) = &s.primary;
                if !s.online || !group.is_empty() {
                    self.tray.set_shortcuts(model(
                        names
                            .iter()
                            .map(|n| Shortcut {
                                group: group.as_str().into(),
                                selected: n == node,
                                node: n.as_str().into(),
                            })
                            .collect(),
                    ));
                }
            }
            Event::Note(_, true) if self.pipe.is_none() => {
                let _ = self.open(0);
            }
            Event::Quit => {
                let _ = slint::quit_event_loop();
            }
            _ => {}
        }
        if let Some(pipe) = &self.pipe {
            let _ = pipe.send(e);
        }
    }
}
fn panel_closed(success: bool) {
    HOST.with_borrow_mut(|slot| {
        if let Some(h) = slot.as_mut() {
            h.pipe = None;
        }
    });
    if !success {
        eprintln!("Panel stopped unexpectedly");
    }
    #[cfg(feature = "qa")]
    qa::reopen();
}
