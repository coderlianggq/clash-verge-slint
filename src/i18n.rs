//! Store the user's choice, not the resolved system language. Each process has
//! its own flag. The tray sends the resolved value to each new panel.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "zh-CN")]
    Chinese,
    #[serde(rename = "en")]
    English,
    #[default]
    #[serde(rename = "system", other)]
    System,
}

impl Language {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "system" => Some(Self::System),
            "zh-CN" => Some(Self::Chinese),
            "en" => Some(Self::English),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Chinese => "zh-CN",
            Self::English => "en",
        }
    }

    fn resolve(self, system: impl FnOnce() -> Option<String>) -> bool {
        match self {
            Self::English => true,
            Self::Chinese => false,
            Self::System => {
                let locale = system().unwrap_or_default();
                let tag = locale.split(['-', '_', '.', '@']).next().unwrap_or("");
                !tag.eq_ignore_ascii_case("zh")
            }
        }
    }

    pub fn apply(self) -> bool {
        set_english(self.resolve(sys_locale::get_locale))
    }
}

// The ordinary desktop process sets this before starting any workers. The
// initial value also makes tests independent of the machine's locale.
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn set_english(value: bool) -> bool {
    ENGLISH.swap(value, Ordering::Relaxed) != value
}

// Translate at the origin, never by replacing substrings of user content.
// Both format strings are checked by the compiler.
#[allow(unused_macros)]
macro_rules! tr {
    ($zh:expr, $en:expr $(,)?) => {
        if $crate::i18n::english() { $en } else { $zh }
    };
}
#[allow(unused_macros)]
macro_rules! trf {
    ($zh:literal, $en:literal $(, $($args:tt)*)?) => {
        if $crate::i18n::english() {
            format!($en $(, $($args)*)?)
        } else {
            format!($zh $(, $($args)*)?)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_tags_and_fallback() {
        for tag in ["zh", "zh-Hans-CN", "ZH_hant_TW", "zh_CN.UTF-8", "zh-HK"] {
            assert!(!Language::System.resolve(|| Some(tag.into())));
        }
        for tag in ["en-GB", "en_US.UTF-8", "es-ES", "C", "zhx", ""] {
            assert!(Language::System.resolve(|| Some(tag.into())));
        }
        assert!(Language::System.resolve(|| None));
    }

    #[test]
    fn overrides_skip_system_lookup_and_round_trip() {
        assert!(!Language::Chinese.resolve(|| panic!("unneeded system read")));
        assert!(Language::English.resolve(|| panic!("unneeded system read")));
        for selection in [Language::System, Language::English, Language::Chinese] {
            let json = serde_json::to_string(&selection).unwrap();
            assert_eq!(json, format!("\"{}\"", selection.key()));
            assert_eq!(serde_json::from_str::<Language>(&json).unwrap(), selection);
            assert_eq!(Language::parse(selection.key()), Some(selection));
        }
        assert_eq!(Language::parse("xx"), None);
        assert_eq!(
            serde_json::from_str::<Language>(r#""future""#).unwrap(),
            Language::System
        );
    }
}
