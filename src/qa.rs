//! Optional local acceptance harness. Never included in the packaged executable.
use super::*;
use slint::{
    LogicalPosition, Model,
    platform::{PointerEventButton, WindowEvent},
};
thread_local! {
    static RECORDED_ACTION: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn record_action(op: &str) {
    RECORDED_ACTION.with_borrow_mut(|action| *action = op.to_owned());
}

fn panel() -> Option<App> {
    UI.with_borrow(|slot| slot.as_ref()?.panel.as_ref().map(|p| p.clone_strong()))
}
fn check_language(dir: &std::path::Path, key: &str) {
    let p = panel().unwrap();
    let mode = i18n::Language::parse(key).unwrap();
    let expected = match mode {
        i18n::Language::English => true,
        i18n::Language::Chinese => false,
        i18n::Language::System => !sys_locale::get_locale()
            .unwrap_or_default()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or("")
            .eq_ignore_ascii_case("zh"),
    };
    assert_eq!(p.get_language(), key);
    assert_eq!(Settings::read(&dir.join("data")).unwrap().language, mode);
    assert_eq!(p.global::<Locale>().get_english(), expected);
    assert_eq!(i18n::english(), expected);
    assert_eq!(p.get_current_node(), "本地直连 B");
    assert!(p.get_online());
    eprintln!("Language {key} persisted, English={expected}");
}

fn language_step(dir: PathBuf, index: usize) {
    let (x, key) = [
        (916., "en"),
        (833., "zh-CN"),
        (742., "system"),
        (916., "en"),
    ][index];
    click(x, 582.);
    Timer::single_shot(Duration::from_millis(660), move || {
        check_language(&dir, key);
        snap(&dir, &format!("09-settings-{key}"));
        if index == 3 {
            click(90., 337.);
            step(dir, 10);
        } else {
            language_step(dir, index + 1);
        }
    });
}

fn check_theme(dir: &std::path::Path, choice: &str) {
    use slint::winit_030::{WinitWindowAccessor, winit::window::Theme};
    let p = panel().unwrap();
    assert_eq!(p.get_theme_mode(), choice);
    let cfg = Settings::read(&dir.join("data")).unwrap();
    assert_eq!(cfg.theme_mode.name(), choice);
    let native = p.window().with_winit_window(|w| w.theme()).flatten();
    let expected = match choice {
        "system" if cfg!(target_os = "linux") => p.invoke_desktop_prefers_dark(),
        "system" => native.expect("missing native theme") == Theme::Dark,
        "light" => false,
        "dark" => true,
        _ => unreachable!(),
    };
    assert_eq!(p.get_dark(), expected);
    eprintln!("theme choice={choice} native={native:?} dark={expected}");
}
fn snap(path: &std::path::Path, tag: &str) {
    let p = panel().expect("missing panel");
    eprintln!(
        "snapshot {tag} page={} online={} rows={} node={} mode={} memory={} notice={}",
        p.get_page(),
        p.get_online(),
        p.get_rows().row_count(),
        p.get_current_node(),
        p.get_mode(),
        p.get_memory(),
        p.get_notice()
    );
    match tag {
        "04-live" => assert!(p.get_online() && p.get_mode() == "rule" && p.get_memory() != "—"),
        "06-nodes" => assert!(p.get_rows().row_count() >= 5),
        "07-picked" | "16-restored" => assert_eq!(p.get_current_node(), "本地直连 B"),
        "08-rules" => assert_eq!(p.get_rows().row_count(), 4),
        "13-dark" => assert!(p.get_dark()),
        "17-services" => assert_eq!(p.get_rows().row_count(), 13),
        _ => {}
    }
    let image = p.window().take_snapshot().unwrap();
    let mut encoder = png::Encoder::new(
        fs::File::create(path.join(format!("{tag}.png"))).unwrap(),
        image.width(),
        image.height(),
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(image.as_bytes())
        .unwrap();
}
fn click(x: f32, y: f32) {
    let p = panel().unwrap();
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        p.window().dispatch_event(event);
    }
}
fn step(dir: PathBuf, i: usize) {
    Timer::single_shot(
        Duration::from_millis(match i {
            0 => 1100,
            4 => 2800,
            16 => 1200,
            _ => 650,
        }),
        move || {
            match i {
                0 => {
                    snap(&dir, "00-home");
                    click(98., 190.);
                }
                1 => {
                    snap(&dir, "01-add");
                    if let Some(p) = panel() {
                        p.set_source_url(dir.join("local.yaml").to_string_lossy().as_ref().into());
                    }
                    click(952., 104.);
                }
                2 => {
                    snap(&dir, "02-import");
                    click(758., 184.);
                }
                3 => {
                    snap(&dir, "03-start");
                    click(90., 88.);
                }
                4 => {
                    panel().unwrap().invoke_show_top();
                    snap(&dir, "04-live");
                    // The QA dispatcher records both actions without touching the OS.
                    let p = panel().unwrap();
                    assert!(!p.get_tun());
                    let windows = p.get_windows_tun();
                    for is_windows in [false, true] {
                        p.set_windows_tun(is_windows);
                        for (on, op) in [(false, "tun-start"), (true, "tun-stop")] {
                            p.set_tun(on);
                            click(550., 309.);
                            RECORDED_ACTION
                                .with_borrow_mut(|action| assert_eq!(std::mem::take(action), op));
                            assert!(p.get_confirm_kind().is_empty());
                            eprintln!(
                                "Toggle dispatched {op} without a dialog, Windows={is_windows}"
                            );
                        }
                    }
                    p.set_tun(false);
                    for enabled in [false, true] {
                        p.set_system_on(enabled);
                        click(550., 269.);
                        RECORDED_ACTION
                            .with_borrow_mut(|action| assert_eq!(std::mem::take(action), "system"));
                        assert!(p.get_confirm_kind().is_empty());
                        eprintln!(
                            "System proxy toggle dispatched immediately, previously on={enabled}"
                        );
                    }
                    p.set_system_on(false);
                    p.set_windows_tun(windows);
                    click(90., 140.);
                }
                5 => {
                    snap(&dir, "05-groups");
                    assert!(panel().unwrap().get_lines_wide().row_count() >= 3);
                }
                6 => {
                    snap(&dir, "06-nodes");
                    click(550., 210.);
                }
                7 => {
                    snap(&dir, "07-picked");
                    click(90., 288.);
                }
                8 => {
                    snap(&dir, "08-rules");
                    click(90., 435.);
                }
                9 => {
                    snap(&dir, "09-settings");
                    check_language(&dir, "system");
                    language_step(dir, 0);
                    return;
                }
                10 => {
                    snap(&dir, "10-logs");
                    click(90., 386.);
                }
                11 => {
                    snap(&dir, "11-test");
                    click(90., 239.);
                }
                12 => {
                    snap(&dir, "12-connections");
                    check_theme(&dir, "system");
                    dispatch("open".into(), "7".into(), "".into());
                    dispatch("theme".into(), "light".into(), "".into());
                    Timer::single_shot(Duration::from_millis(550), move || {
                        check_theme(&dir, "light");
                        snap(&dir, "12-light");
                        dispatch("theme".into(), "system".into(), "".into());
                        Timer::single_shot(Duration::from_millis(550), move || {
                            check_theme(&dir, "system");
                            snap(&dir, "12-system");
                            dispatch("theme".into(), "dark".into(), "".into());
                            click(90., 88.);
                            step(dir, 13);
                        });
                    });
                    return;
                }
                13 => {
                    check_theme(&dir, "dark");
                    snap(&dir, "13-dark");
                    let page = panel().unwrap();
                    theme::apply(&page, theme::Mode::Light);
                    assert!(!page.get_dark());
                    snap(&dir, "13-light");
                    theme::apply(&page, theme::Mode::Dark);
                    let p = panel().unwrap();
                    assert_eq!(p.get_sites().row_count(), 4);
                    assert_eq!(p.get_rule_count(), "4");
                    assert!(!p.get_ip_auto() && p.get_ip_address().is_empty());
                    p.invoke_show_info();
                    snap(&dir, "13-dashboard");
                    p.invoke_show_top();
                }
                14 => {
                    eprintln!("hiding");
                    panel()
                        .unwrap()
                        .window()
                        .dispatch_event(WindowEvent::CloseRequested);
                }
                15 => return,
                16 => {
                    check_theme(&dir, "dark");
                    check_language(&dir, "en");
                    snap(&dir, "16-restored");
                    dispatch("open".into(), "8".into(), "".into());
                }
                17 => {
                    snap(&dir, "17-services");
                    let rows = panel().unwrap().get_rows();
                    assert!(rows.iter().any(|row| row.title == "Bilibili Mainland"));
                    assert!(rows.iter().all(|row| row.value == "Not tested"));
                    dispatch("open".into(), "9".into(), "".into());
                }
                18 => {
                    snap(&dir, "18-providers");
                    dispatch("open".into(), "10".into(), "".into());
                }
                19 => {
                    snap(&dir, "19-rule-sets");
                    click(90., 484.);
                }
                20 => {
                    assert_eq!(panel().unwrap().get_page(), 11);
                    snap(&dir, "20-zones");
                    dispatch("quit".into(), "".into(), "".into());
                    return;
                }
                _ => return,
            }
            step(dir, i + 1);
        },
    );
}
pub fn drive() {
    if let Some(path) = std::env::var_os("VERGE_QA") {
        let d = PathBuf::from(path);
        assert_eq!(
            std::env::var_os("VERGE_DATA_DIR").unwrap(),
            d.join("data").as_os_str()
        );
        assert!(d.join("local.yaml").is_file());
        let at = if d.join("13-dark.png").exists() {
            16
        } else {
            0
        };
        step(d, at);
    }
}

pub fn reopen() {
    if std::env::var_os("VERGE_QA").is_some() {
        eprintln!("tray only");
        Timer::single_shot(Duration::from_secs(5), || {
            HOST.with_borrow_mut(|slot| {
                if let Some(h) = slot.as_mut() {
                    h.open(1).unwrap();
                }
            })
        });
    }
}
