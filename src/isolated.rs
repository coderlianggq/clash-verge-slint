//! Per-launch environment and application data roots. This is a compatibility
//! feature for trusted applications, not a filesystem or network sandbox.
use anyhow::{Context, Result, ensure};
use jiff::tz::TimeZone;
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The same allowlist is used for browser lookups and local app launches.
/// Never pass a path, an arbitrary POSIX TZ expression or an unknown ID.
pub fn validate_zone(zone: &str) -> Result<()> {
    ensure!(
        !zone.is_empty()
            && zone.len() <= 96
            && zone
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b))
            && TimeZone::get(zone).is_ok_and(|tz| tz.iana_name() == Some(zone)),
        tr!("无法识别出口时区", "Unrecognized exit time zone")
    );
    Ok(())
}

// The Microsoft CRT accepts a POSIX offset with the opposite sign, not an
// IANA identifier. Its automatic DST rules are US-specific. Resolve the actual
// offset at launch instead, including DST, half-hour and quarter-hour zones.
#[cfg(any(windows, test))]
fn crt_tz(zone: &TimeZone, now: jiff::Timestamp) -> String {
    let west = -zone.to_offset(now).seconds() / 60;
    let sign = if west < 0 { "-" } else { "" };
    format!("UTC{sign}{}:{:02}", west.abs() / 60, west.abs() % 60)
}

pub fn check_app(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute(),
        tr!(
            "请选择本机应用的完整路径",
            "Select an absolute local app path"
        )
    );
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        ensure!(
            matches!(path.components().next(), Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                && path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                && path.is_file(),
            tr!("请选择本机的 .exe 程序", "Select a local .exe file")
        );
    }
    #[cfg(target_os = "macos")]
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("app"))
            && path.join("Contents/Info.plist").is_file()
            && path.join("Contents/MacOS").is_dir(),
        tr!("请选择 macOS 的 .app 应用", "Select a macOS .app bundle")
    );
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = path.metadata()?;
        ensure!(
            meta.is_file()
                && meta.permissions().mode() & 0o6000 == 0
                && meta.permissions().mode() & 0o111 != 0,
            tr!(
                "请选择可执行文件或 AppImage，不支持特权程序",
                "Select an executable or AppImage without setuid or setgid"
            )
        );
    }
    Ok(())
}

fn private_folder(dir: &Path) -> Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    if let Err(error) = builder.create(dir) {
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(error.into());
        }
    }
    let meta = fs::symlink_metadata(dir)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            tr!("隔离目录不能是重解析点", "Invalid app data junction")
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid reads the numeric effective user ID.
        ensure!(
            meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
            tr!(
                "隔离目录须为当前用户专用",
                "App data folder must be private to this user"
            )
        );
    }
    ensure!(
        meta.is_dir(),
        tr!("隔离目录无效", "Invalid app data folder")
    );
    Ok(())
}

fn profile(path: &Path, data_dir: &Path) -> Result<PathBuf> {
    // A stable directory label, not a security boundary. Use the entire path
    // to distinguish unrelated apps with the same file name.
    let mut hash = 0x6c62272e07bb014262b821756295c58du128;
    for byte in path.as_os_str().as_encoded_bytes() {
        hash = (hash ^ u128::from(*byte)).wrapping_mul(0x1000000000000000000013b);
    }
    let root = data_dir.join("isolated");
    private_folder(&root)?;
    let dir = root.join(format!("{hash:032x}"));
    private_folder(&dir)?;
    for child in ["config", "data", "cache", "state", "tmp"] {
        private_folder(&dir.join(child))?;
    }
    Ok(dir)
}

fn environment(
    zone: &str,
    port: u16,
    dir: &Path,
    english: bool,
) -> Result<Vec<(&'static str, OsString)>> {
    validate_zone(zone)?;
    ensure!(port != 0, tr!("无效的代理端口", "Invalid proxy port"));
    let http = OsString::from(format!("http://127.0.0.1:{port}"));
    let socks = OsString::from(format!("socks5h://127.0.0.1:{port}"));
    let local = OsString::from("localhost,127.0.0.1,::1");
    #[cfg(windows)]
    let tz = crt_tz(&TimeZone::get(zone)?, jiff::Timestamp::now());
    #[cfg(not(windows))]
    let tz = zone;
    let mut vars = vec![
        ("TZ", OsString::from(tz)),
        ("VERGE_TIME_ZONE", OsString::from(zone)),
        ("HTTP_PROXY", http.clone()),
        ("HTTPS_PROXY", http.clone()),
        ("ALL_PROXY", socks.clone()),
        ("NO_PROXY", local.clone()),
        ("XDG_CONFIG_HOME", dir.join("config").into_os_string()),
        ("XDG_DATA_HOME", dir.join("data").into_os_string()),
        ("XDG_CACHE_HOME", dir.join("cache").into_os_string()),
        ("XDG_STATE_HOME", dir.join("state").into_os_string()),
        ("TMPDIR", dir.join("tmp").into_os_string()),
    ];
    if english {
        let english_locale = "en_US.UTF-8";
        #[cfg(target_os = "linux")]
        let english_locale = {
            // A minimal Linux installation may ship only C.UTF-8. Check
            // availability without calling setlocale on the parent process.
            // SAFETY: The string is NUL-terminated. A successful call returns
            // a new locale object which we release exactly once.
            let loc = unsafe {
                libc::newlocale(
                    libc::LC_ALL_MASK,
                    c"en_US.UTF-8".as_ptr(),
                    std::ptr::null_mut(),
                )
            };
            if loc.is_null() {
                "C.UTF-8"
            } else {
                unsafe {
                    libc::freelocale(loc);
                }
                english_locale
            }
        };
        vars.extend([
            ("LANGUAGE", "en_US:en".into()),
            ("LANG", english_locale.into()),
            ("LC_ALL", english_locale.into()),
        ]);
    }
    // The Java runtime can use the full IANA ID even on Windows. Preserve
    // pre-existing JVM configuration and avoid changing the parent process.
    if std::env::var_os("JAVA_TOOL_OPTIONS").is_none() {
        vars.push((
            "JAVA_TOOL_OPTIONS",
            if english {
                format!("-Duser.timezone={zone} -Duser.language=en -Duser.country=US")
            } else {
                format!("-Duser.timezone={zone}")
            }
            .into(),
        ));
    }
    #[cfg(unix)]
    vars.extend([
        ("http_proxy", http.clone()),
        ("https_proxy", http),
        ("all_proxy", socks),
        ("no_proxy", local),
    ]);
    #[cfg(windows)]
    vars.extend([
        ("APPDATA", dir.join("config").into_os_string()),
        ("LOCALAPPDATA", dir.join("data").into_os_string()),
        ("TEMP", dir.join("tmp").into_os_string()),
        ("TMP", dir.join("tmp").into_os_string()),
    ]);
    Ok(vars)
}

pub fn launch(
    path: &Path,
    zone: &str,
    proxy_port: u16,
    data_dir: &Path,
    english: bool,
) -> Result<()> {
    check_app(path)?;
    #[cfg(unix)]
    // SAFETY: geteuid reads the numeric effective user ID.
    let privileged = unsafe { libc::geteuid() == 0 };
    #[cfg(windows)]
    // SAFETY: IsUserAnAdmin checks the effective token and takes no pointers.
    let privileged = unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 };
    ensure!(
        !privileged,
        tr!(
            "请以普通用户身份运行客户端后再启动应用",
            "Run the client without elevation to launch apps"
        )
    );
    ensure!(
        data_dir.is_absolute(),
        tr!("数据目录无效", "Invalid data directory")
    );
    let path = path.canonicalize()?;
    check_app(&path)?;
    let dir = profile(&path, data_dir)?;
    let vars = environment(zone, proxy_port, &dir, english)?;

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut open = Command::new("/usr/bin/open");
        open.arg("-n");
        for (key, val) in vars {
            let mut pair = OsString::from(key);
            pair.push("=");
            pair.push(val);
            open.arg("--env").arg(pair);
        }
        open.arg("-a").arg(&path);
        if english {
            // NSArgumentDomain applies to this launch only.
            open.args(["--args", "-AppleLanguages", "(en)", "-AppleLocale", "en_US"]);
        }
        open
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut app = Command::new(&path);
        app.envs(vars);
        app
    };
    command
        .current_dir(&dir)
        .env_remove("TZDIR")
        .env_remove("VERGE_DATA_DIR")
        .env_remove("VERGE_MIHOMO")
        .env_remove("VERGE_QA")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let error = tr!("无法启动所选应用", "Could not start the selected app");
    #[cfg(target_os = "macos")]
    ensure!(command.status().context(error)?.success(), "{error}");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW for console-subsystem tools. Closing the local
        // process handle leaves the child running independently.
        drop(command.creation_flags(0x08000000).spawn().context(error)?);
    }
    #[cfg(target_os = "linux")]
    {
        let mut child = command.spawn().context(error)?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_real_iana_identifiers() {
        for zone in [
            "Asia/Tokyo",
            "America/Los_Angeles",
            "Asia/Kathmandu",
            "UTC",
            "Europe/Berlin",
            "Etc/UTC",
            "Etc/GMT+4",
        ] {
            assert!(validate_zone(zone).is_ok(), "{zone}");
        }
        for zone in [
            "",
            "/etc/localtime",
            ":/tmp/tz",
            "America/no_such_city",
            "../Asia/Tokyo",
            "Etc/Unknown",
            "UTC; echo",
            "UTC\n",
            "UTC -Dexample=true",
        ] {
            assert!(validate_zone(zone).is_err(), "{zone}");
        }
        assert!(check_app(Path::new("relative.exe")).is_err());
    }

    #[test]
    fn crt_uses_actual_offset_on_launch() -> Result<()> {
        let jan = jiff::Timestamp::from_second(1767225600)?;
        let jul = jiff::Timestamp::from_second(1782864000)?;
        let la = TimeZone::get("America/Los_Angeles")?;
        assert_eq!(crt_tz(&la, jan), "UTC8:00");
        assert_eq!(crt_tz(&la, jul), "UTC7:00");
        assert_eq!(crt_tz(&TimeZone::get("Asia/Kathmandu")?, jan), "UTC-5:45");
        assert_eq!(crt_tz(&TimeZone::get("America/St_Johns")?, jan), "UTC3:30");
        Ok(())
    }

    #[test]
    fn proxy_and_language_are_scoped_to_the_child() -> Result<()> {
        let dir = std::env::temp_dir();
        let parent = std::env::var_os("TZ");
        assert!(environment("UTC", 0, &dir, false).is_err());
        for english in [true, false] {
            let vars = environment("Asia/Tokyo", 17897, &dir, english)?
                .into_iter()
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(vars["HTTPS_PROXY"], "http://127.0.0.1:17897");
            assert_eq!(vars["ALL_PROXY"], "socks5h://127.0.0.1:17897");
            assert_eq!(vars["VERGE_TIME_ZONE"], "Asia/Tokyo");
            #[cfg(unix)]
            assert_eq!(vars["TZ"], "Asia/Tokyo");
            #[cfg(windows)]
            assert_eq!(vars["TZ"], "UTC-9:00");
            assert_eq!(vars["XDG_CONFIG_HOME"], dir.join("config").into_os_string());
            assert_eq!(vars.contains_key("LC_ALL"), english);
            assert_eq!(vars.contains_key("LANGUAGE"), english);
            if english {
                assert_eq!(vars["LANGUAGE"], "en_US:en");
            }
        }
        assert_eq!(std::env::var_os("TZ"), parent);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_child_receives_scoped_settings() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid takes no arguments. Root launches are refused by design.
        if unsafe { libc::geteuid() == 0 } {
            return Ok(());
        }
        let dir = std::env::temp_dir().join(format!("verge-child-{:032x}", rand::random::<u128>()));
        fs::create_dir(&dir)?;
        let path = dir.join("Test App");
        fs::write(
            &path,
            r#"#!/bin/sh
printf '%s|%s|%s' "$TZ" "$http_proxy" "$LANGUAGE" > "$XDG_STATE_HOME/child"
"#,
        )?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
        launch(&path, "Asia/Tokyo", 17897, &dir, true)?;
        let report = profile(&path.canonicalize()?, &dir)?.join("state/child");
        let mut value = String::new();
        for _ in 0..100 {
            if let Ok(text) = fs::read_to_string(&report) {
                if !text.is_empty() {
                    value = text;
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        fs::remove_dir_all(&dir)?;
        assert_eq!(value, "Asia/Tokyo|http://127.0.0.1:17897|en_US:en");
        Ok(())
    }

    #[test]
    fn application_directories_are_private_and_stable() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("verge-launch-{:032x}", rand::random::<u128>()));
        fs::create_dir(&dir)?;
        let a = dir.join("a/My App");
        let b = dir.join("b/My App");
        let first = profile(&a, &dir)?;
        assert_ne!(first, profile(&b, &dir)?);
        assert_eq!(first, profile(&a, &dir)?);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            assert_eq!(first.metadata()?.permissions().mode() & 0o077, 0);
            fs::remove_dir(first.join("cache"))?;
            symlink(&dir, first.join("cache"))?;
            assert!(profile(&a, &dir).is_err());
        }
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
