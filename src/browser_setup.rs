//! Browser setup is local and user initiated. Only the browser can grant
//! extension permissions. Never edit browser preferences or enterprise policy.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Browser {
    Chrome,
    Edge,
    Firefox,
}

impl Browser {
    fn parse(key: &str) -> Result<Self> {
        match key {
            "chrome" => Ok(Self::Chrome),
            "edge" => Ok(Self::Edge),
            "firefox" => Ok(Self::Firefox),
            _ => bail!(tr!("请选择浏览器", "Choose a browser.")),
        }
    }

    fn manager(self) -> &'static str {
        match self {
            Self::Chrome => "chrome://extensions/",
            Self::Edge => "edge://extensions/",
            Self::Firefox => "about:debugging#/runtime/this-firefox",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Self::Chrome | Self::Edge => "Chromium",
            Self::Firefox => "Firefox",
        }
    }

    fn target(self, root: &Path) -> Result<PathBuf> {
        let dir = root.join(self.folder());
        let file = dir.join("manifest.json");
        let meta = fs::symlink_metadata(&file)?;
        ensure!(meta.is_file() && meta.len() <= 64 * 1024);
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
        ensure!(
            manifest["version"] == env!("CARGO_PKG_VERSION") && manifest["manifest_version"] == 3
        );
        let background = &manifest["background"];
        let entry = if self == Self::Firefox {
            ensure!(
                background["scripts"][0] == "firefox.js" && background["scripts"][1] == "worker.js"
            );
            "firefox.js"
        } else {
            ensure!(background["service_worker"] == "chromium.js");
            "chromium.js"
        };
        for name in [
            entry,
            "worker.js",
            "popup.js",
            "popup.html",
            "popup.css",
            "32x32.png",
            "128x128.png",
            "_locales/en/messages.json",
            "_locales/zh_CN/messages.json",
        ] {
            let meta = fs::symlink_metadata(dir.join(name))?;
            ensure!(meta.is_file() && meta.len() > 0);
        }
        Ok(if self == Self::Firefox { file } else { dir })
    }

    #[cfg(target_os = "macos")]
    fn open_manager(self) -> io::Result<()> {
        let app = match self {
            Self::Chrome => "Google Chrome",
            Self::Edge => "Microsoft Edge",
            Self::Firefox => "Firefox",
        };
        // Launch Services can deliver the internal page to an existing
        // Chrome window. Passing the same URL as an argv can open a blank tab.
        for base in [
            Some(PathBuf::from("/Applications")),
            dirs::home_dir().map(|p| p.join("Applications")),
        ]
        .into_iter()
        .flatten()
        {
            let bundle = base.join(format!("{app}.app"));
            if bundle.is_dir() {
                return start(
                    Command::new("/usr/bin/open")
                        .arg("-a")
                        .arg(bundle)
                        .arg(self.manager()),
                );
            }
        }
        Err(io::ErrorKind::NotFound.into())
    }

    #[cfg(target_os = "linux")]
    fn open_manager(self) -> io::Result<()> {
        let names: &[&str] = match self {
            Self::Chrome => &[
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
            ],
            Self::Edge => &["microsoft-edge", "microsoft-edge-stable"],
            Self::Firefox => &["firefox", "firefox-esr"],
        };
        for name in names {
            if start(Command::new(name).arg(self.manager())).is_ok() {
                return Ok(());
            }
        }
        Err(io::ErrorKind::NotFound.into())
    }

    #[cfg(windows)]
    fn open_manager(self) -> io::Result<()> {
        use winreg::{
            RegKey,
            enums::{
                HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
            },
        };
        let (name, default) = match self {
            Self::Chrome => ("chrome.exe", r"Google\Chrome\Application\chrome.exe"),
            Self::Edge => ("msedge.exe", r"Microsoft\Edge\Application\msedge.exe"),
            Self::Firefox => ("firefox.exe", r"Mozilla Firefox\firefox.exe"),
        };
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{name}");
        let mut candidates = Vec::new();
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                if let Ok(value) = RegKey::predef(hive)
                    .open_subkey_with_flags(&key, KEY_READ | view)
                    .and_then(|k| k.get_value::<String, _>(""))
                {
                    candidates.push(PathBuf::from(value.trim_matches('"')));
                }
            }
        }
        for env in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(dir) = std::env::var_os(env) {
                candidates.push(PathBuf::from(dir).join(default));
            }
        }
        for exe in candidates {
            if exe.is_absolute()
                && exe
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
                && exe.is_file()
                && start(Command::new(&exe).arg(self.manager())).is_ok()
            {
                return Ok(());
            }
        }
        Err(io::ErrorKind::NotFound.into())
    }
}

fn extensions_root(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    #[cfg(target_os = "macos")]
    if bin.ends_with("Contents/MacOS") {
        return Some(bin.parent()?.join("Resources/extensions"));
    }
    Some(bin.join("extensions"))
}

fn start(command: &mut Command) -> io::Result<()> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // A Unix browser may hand off to a running instance or stay alive.
    // Reap its child without waiting on Slint's event thread.
    #[cfg(unix)]
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    #[cfg(windows)]
    drop(child);
    Ok(())
}

fn reveal(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    return start(Command::new("/usr/bin/open").arg("-R").arg(path));
    #[cfg(not(target_os = "macos"))]
    {
        let folder = if path.is_file() {
            path.parent().ok_or(io::ErrorKind::NotFound)?
        } else {
            path
        };
        #[cfg(windows)]
        let manager = "explorer.exe";
        #[cfg(target_os = "linux")]
        let manager = "xdg-open";
        start(Command::new(manager).arg(folder))
    }
}

pub fn handle(op: &str, key: &str) -> Result<String> {
    let browser = Browser::parse(key)?;
    match op {
        "extension-copy-url" | "extension-manager" => {
            // Browsers can replace an externally supplied internal URL with
            // a new tab. Make the exact address available for a user paste.
            super::copy_text(browser.manager().to_owned()).map_err(|_| {
                anyhow::anyhow!(tr!(
                    "无法访问剪贴板，请手动输入上方地址",
                    "Clipboard unavailable. Type the address shown above."
                ))
            })?;
            if op == "extension-manager" && browser.open_manager().is_err() {
                bail!(tr!(
                    "地址已复制，请手动打开浏览器并粘贴到地址栏",
                    "Address copied. Open the browser manually and paste it into the address bar."
                ));
            }
            Ok(tr!(
                "已复制管理页地址，请粘贴到浏览器地址栏",
                "Address copied. Paste it into the browser address bar."
            )
            .into())
        }
        "extension-folder" => {
            let root =
                extensions_root(&std::env::current_exe()?).context("application directory")?;
            let target = browser.target(&root).map_err(|_| {
                anyhow::anyhow!(tr!(
                    "内置扩展缺失或版本不符，请重新安装完整客户端",
                    "The bundled extension is missing or outdated. Reinstall the desktop package."
                ))
            })?;
            let copied = target
                .to_str()
                .is_some_and(|path| super::copy_text(path.to_owned()).is_ok());
            let revealed = reveal(&target).is_ok();
            match (copied, revealed) {
                (true, true) => Ok(if browser == Browser::Firefox {
                    tr!(
                        "已复制 manifest.json 路径，请在 Firefox 中临时加载",
                        "Manifest path copied. Load it as a temporary add-on in Firefox."
                    )
                } else {
                    tr!(
                        "已复制扩展目录路径，请在浏览器的目录选择框中粘贴",
                        "Folder path copied. Paste it into the browser’s folder picker."
                    )
                }
                .into()),
                (true, false) => Ok(tr!(
                    "路径已复制，请在浏览器的文件选择窗口中粘贴",
                    "Path copied. Paste it into the browser’s file picker."
                )
                .into()),
                (false, true) => Ok(tr!(
                    "已打开扩展位置，请手动选取",
                    "Extension location opened. Select it manually."
                )
                .into()),
                (false, false) => bail!(trf!(
                    "请手动选择 {}",
                    "Select {} manually.",
                    target.display()
                )),
            }
        }
        _ => bail!(tr!("无效操作", "Invalid action.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_known_browser_actions_can_be_requested() {
        assert_eq!(
            Browser::parse("chrome").unwrap().manager(),
            "chrome://extensions/"
        );
        assert_eq!(
            Browser::parse("edge").unwrap().manager(),
            "edge://extensions/"
        );
        assert_eq!(
            Browser::parse("firefox").unwrap().manager(),
            "about:debugging#/runtime/this-firefox"
        );
        for invalid in ["", "../Firefox", "chrome --test", "http://example.test/"] {
            assert!(Browser::parse(invalid).is_err());
        }
        assert!(handle("extension-other", "chrome").is_err());
    }

    #[test]
    fn assets_are_relative_to_the_installed_program() {
        let base = std::env::temp_dir().join("Test App");
        assert_eq!(
            extensions_root(&base.join("verge-slint.exe")),
            Some(base.join("extensions"))
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            extensions_root(&base.join("Contents/MacOS/verge-slint")),
            Some(base.join("Contents/Resources/extensions"))
        );
    }

    #[test]
    fn choose_a_directory_or_manifest_only_for_complete_matching_bundles() -> Result<()> {
        let root = std::env::temp_dir().join(format!("扩展 test {:032x}", rand::random::<u128>()));
        for browser in [Browser::Chrome, Browser::Firefox] {
            let dir = root.join(browser.folder());
            fs::create_dir_all(&dir)?;
            let manifest = dir.join("manifest.json");
            assert!(browser.target(&root).is_err());
            let background = if browser == Browser::Firefox {
                json!({"scripts":["firefox.js","worker.js"]})
            } else {
                json!({"service_worker":"chromium.js"})
            };
            let mut data = json!({"version":env!("CARGO_PKG_VERSION"),"manifest_version":3,"background":background});
            fs::write(&manifest, data.to_string())?;
            assert!(browser.target(&root).is_err());
            for name in [
                "chromium.js",
                "firefox.js",
                "popup.css",
                "popup.html",
                "popup.js",
                "32x32.png",
                "128x128.png",
                "worker.js",
                "_locales/en/messages.json",
                "_locales/zh_CN/messages.json",
            ] {
                let asset = dir.join(name);
                fs::create_dir_all(asset.parent().unwrap())?;
                fs::write(asset, "test")?;
            }
            if browser == Browser::Firefox {
                assert_eq!(browser.target(&root)?, manifest);
            } else {
                assert_eq!(browser.target(&root)?, dir);
                assert_eq!(Browser::Edge.target(&root)?, dir);
            }
            data["version"] = json!("0.0.0");
            fs::write(&manifest, data.to_string())?;
            assert!(browser.target(&root).is_err());
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
