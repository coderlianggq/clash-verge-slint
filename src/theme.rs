//! Persist a preference, never the current light/dark result of following the OS.
use crate::App;
use serde::{Deserialize, Deserializer, Serialize};
use slint::{
    ComponentHandle,
    winit_030::{
        EventResult, WinitWindowAccessor,
        winit::{event::WindowEvent, window::Theme},
    },
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

impl Mode {
    pub fn parse(choice: &str) -> Option<Self> {
        match choice {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn native(self) -> Option<Theme> {
        match self {
            Self::System => None,
            Self::Light => Some(Theme::Light),
            Self::Dark => Some(Theme::Dark),
        }
    }

    fn dark(self, system: Option<Theme>) -> bool {
        self.native().or(system) == Some(Theme::Dark)
    }
}

impl<'de> Deserialize<'de> for Mode {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stored {
            Choice(String),
            LegacyDark(bool),
        }
        Ok(match Stored::deserialize(de)? {
            Stored::Choice(s) => Self::parse(&s).unwrap_or_default(),
            Stored::LegacyDark(true) => Self::Dark,
            // Earlier releases saved false even when the user never chose a theme.
            Stored::LegacyDark(false) => Self::System,
        })
    }
}

fn current(panel: &App) -> Mode {
    Mode::parse(panel.get_theme_mode().as_str()).unwrap_or_default()
}

// On Linux, winit cannot report the desktop appearance reliably on X11 or
// Wayland. Slint 1.19 subscribes to the XDG settings portal, but exposes its
// raw signal only in the generated-code API. Read it in a pure binding so
// changing Palette.color-scheme for a manual override cannot disconnect it.
#[cfg(target_os = "linux")]
fn watch_desktop(panel: &App) {
    use slint::private_unstable_api::{ensure_context, re_exports::ColorScheme};
    let Ok(context) = ensure_context() else {
        return;
    };
    panel.on_desktop_prefers_dark(move || context.color_scheme(None) == ColorScheme::Dark);
    let weak = panel.as_weak();
    panel.on_preference_changed(move || {
        if let Some(panel) = weak.upgrade() {
            sync_window(&panel, current(&panel));
        }
    });
}

#[cfg(target_os = "linux")]
fn sync_window(panel: &App, mode: Mode) {
    let system = if panel.invoke_desktop_prefers_dark() {
        Theme::Dark
    } else {
        Theme::Light
    };
    panel.set_dark(mode.dark(Some(system)));
    let _ = panel
        .window()
        .with_winit_window(|w| w.set_theme(mode.native().or(Some(system))));
}

#[cfg(not(target_os = "linux"))]
fn sync_window(panel: &App, mode: Mode) {
    let observed = panel
        .window()
        .with_winit_window(|window| {
            // Clear a manual title-bar appearance when returning to system mode.
            window.set_theme(mode.native());
            window.theme()
        })
        .flatten();
    panel.set_dark(mode.dark(observed));
}

pub fn apply(panel: &App, mode: Mode) {
    if panel.get_theme_mode() != mode.name() {
        panel.set_theme_mode(mode.name().into());
        sync_window(panel, mode);
    }
}

/// Installed once on the disposable panel. Winit delivers OS appearance
/// changes through its existing event loop on Windows and macOS.
pub fn install(panel: &App, mode: Mode) {
    #[cfg(target_os = "linux")]
    watch_desktop(panel);
    panel.set_theme_mode(mode.name().into());
    sync_window(panel, mode);
    let weak = panel.as_weak();
    let mut first_frame = true;
    panel.window().on_winit_window_event(move |_, event| {
        match event {
            #[cfg(not(target_os = "linux"))]
            WindowEvent::ThemeChanged(theme) => {
                if let Some(panel) = weak.upgrade() {
                    let mode = current(&panel);
                    if mode == Mode::System {
                        panel.set_dark(mode.dark(Some(*theme)));
                    } else {
                        // Windows may repaint the title bar on WM_SETTINGCHANGE.
                        sync_window(&panel, mode);
                    }
                }
            }
            WindowEvent::RedrawRequested if first_frame => {
                first_frame = false;
                // On some backends the native window initially does not exist.
                if let Some(panel) = weak.upgrade() {
                    sync_window(&panel, current(&panel));
                }
            }
            #[cfg(not(target_os = "linux"))]
            WindowEvent::Focused(true) => {
                if let Some(panel) = weak.upgrade()
                    && current(&panel) == Mode::System
                {
                    let observed = panel.window().with_winit_window(|w| w.theme()).flatten();
                    if let Some(theme) = observed {
                        panel.set_dark(theme == Theme::Dark);
                    }
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Settings;

    #[test]
    fn migrate_legacy_preference_and_round_trip_all_choices() {
        for (json, expected) in [
            ("{}", Mode::System),
            (r#"{"dark":false}"#, Mode::System),
            (r#"{"dark":true}"#, Mode::Dark),
        ] {
            let cfg: Settings = serde_json::from_str(json).unwrap();
            assert_eq!(cfg.theme_mode, expected);
        }
        for mode in [Mode::System, Mode::Light, Mode::Dark] {
            let cfg = Settings {
                theme_mode: mode,
                ..Settings::default()
            };
            let json = serde_json::to_value(&cfg).unwrap();
            assert_eq!(json["theme_mode"], mode.name());
            assert!(json.get("dark").is_none());
            assert_eq!(
                serde_json::from_value::<Settings>(json).unwrap().theme_mode,
                mode
            );
        }
    }

    #[test]
    fn only_system_mode_changes_with_the_os() {
        for native in [Some(Theme::Light), Some(Theme::Dark), Some(Theme::Light)] {
            assert_eq!(Mode::System.dark(native), native == Some(Theme::Dark));
            assert!(!Mode::Light.dark(native));
            assert!(Mode::Dark.dark(native));
        }
        assert_eq!(Mode::parse("invalid"), None);
    }
}
