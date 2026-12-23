//! Optional per-user login registration. Only the settings action calls set().
//! Use the ordinary executable entry point so the saved silent-start setting wins.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn login_conflict() -> &'static str {
    tr!(
        "同名登录项由其他程序创建或已被修改，未覆盖或删除",
        "Another app created or changed this login item. It was left untouched."
    )
}

// A private receipt distinguishes our own entry from an identical executable
// registered by another installation. No startup entries are enumerated.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    exe: String,
    id: u64,
}

fn receipt() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context(tr!(
            "找不到当前用户的数据目录",
            "Could not find the current user's data folder"
        ))?
        .join("io.vergeslint.desktop")
        .join("login-registration.json"))
}

fn read_receipt(path: &Path) -> Result<Option<Registration>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => ensure!(
            meta.is_file() && meta.len() < 65536,
            tr!("登录项记录异常", "Invalid login item record")
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    Ok(Some(serde_json::from_slice(&fs::read(path)?).context(
        tr!("登录项记录损坏", "The login item record is corrupted"),
    )?))
}

fn create_new(path: &Path, contents: &[u8]) -> Result<()> {
    fs::create_dir_all(
        path.parent()
            .context(tr!("登录项目录无效", "Invalid login item folder"))?,
    )?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).context(tr!(
        "无法新建登录项或同名文件已存在",
        "Could not create the login item. A file with the same name may already exist."
    ))?;
    if let Err(e) = file.write_all(contents).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(e).context(tr!("无法保存登录项", "Could not save the login item"));
    }
    Ok(())
}

pub fn enabled() -> bool {
    let Some(record) = receipt().and_then(|p| read_receipt(&p)).ok().flatten() else {
        return false;
    };
    platform::update(&record, None).unwrap_or(false)
}

pub fn set(on: bool) -> Result<()> {
    let path = receipt()?;
    let saved = read_receipt(&path)?;
    if !on {
        if let Some(record) = saved {
            platform::update(&record, Some(false))?;
            fs::remove_file(path).context(tr!(
                "登录项已停用，但清理本地记录失败",
                "The login item is disabled, but its local record could not be removed"
            ))?;
        }
        return Ok(());
    }

    let executable = std::env::current_exe()?;
    ensure!(
        executable.is_absolute(),
        tr!(
            "无法确定程序的完整路径",
            "Could not determine the full path to the app"
        )
    );
    let exe = executable.to_str().context(tr!(
        "登录路径包含无效字符",
        "The login item path contains invalid characters"
    ))?;
    ensure!(
        !exe.chars().any(char::is_control),
        tr!(
            "登录路径含有控制字符",
            "The login item path contains control characters"
        )
    );
    if let Some(record) = saved {
        if platform::update(&record, None)? {
            ensure!(
                record.exe == exe,
                tr!(
                    "程序位置已变化，请先关闭登录启动再重新开启",
                    "The app has moved. Turn launch at login off, then back on."
                )
            );
            return Ok(());
        }
        // The OS entry was removed. Only an explicit enable may recreate it.
        fs::remove_file(&path)?;
    }

    let record = Registration {
        exe: exe.into(),
        id: rand::random(),
    };
    ensure!(!platform::update(&record, None)?, login_conflict());
    create_new(&path, &serde_json::to_vec_pretty(&record)?)?;
    // Persist ownership first. If interrupted, retrying or disabling is safe.
    platform::update(&record, Some(true))?;
    ensure!(
        platform::update(&record, None)?,
        tr!(
            "登录项写入后校验失败",
            "Could not verify the new login item"
        )
    );
    Ok(())
}

// Compare the whole entry, including the receipt marker, before removal.
// Refuse symlinks and never overwrite a registration modified by another app.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn update_file(path: &Path, expected: &str, change: Option<bool>) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_file() && meta.len() == expected.len() as u64,
                login_conflict()
            );
            ensure!(fs::read(path)? == expected.as_bytes(), login_conflict());
            if change == Some(false) {
                fs::remove_file(path)
                    .context(tr!("移除登录项失败", "Could not remove the login item"))?;
                return Ok(false);
            }
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if change == Some(true) {
                create_new(path, expected.as_bytes())?;
                return Ok(true);
            }
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    fn plist(record: &Registration) -> String {
        let exe = record
            .exe
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <!-- Verge Slint {:016x} -->
    <key>Label</key><string>io.vergeslint.desktop</string>
    <key>ProgramArguments</key><array><string>{exe}</string></array>
    <key>LimitLoadToSessionType</key><string>Aqua</string>
    <key>RunAtLoad</key><true/>
</dict>
</plist>
"#,
            record.id
        )
    }

    pub(super) fn update(record: &Registration, change: Option<bool>) -> Result<bool> {
        let path = dirs::home_dir()
            .context(tr!("找不到用户主目录", "Could not find your home folder"))?
            .join("Library/LaunchAgents/io.vergeslint.desktop.plist");
        let expected = plist(record);
        update_file(&path, &expected, change)
    }

    #[test]
    fn plist_has_one_escaped_program_argument_and_a_unique_marker() {
        let mut record = Registration {
            exe: "/Apps/A & B/<测试>/Verge Slint".into(),
            id: 1,
        };
        let xml = plist(&record);
        assert!(
            xml.contains(
                "<array><string>/Apps/A &amp; B/&lt;测试&gt;/Verge Slint</string></array>"
            )
        );
        assert!(!xml.contains("KeepAlive"));
        record.id = 2;
        assert_ne!(xml, plist(&record));
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
        types::ToRegValue,
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const ENTRY: &str = "Verge Slint";

    fn command(record: &Registration) -> Result<String> {
        ensure!(
            !record.exe.contains('"'),
            tr!(
                "程序路径包含无效引号",
                "The app path contains an invalid quotation mark"
            )
        );
        // The marker is ignored by the app. Never invoke cmd.exe or PowerShell.
        let command = format!(r#""{}" --login={:016x}"#, record.exe, record.id);
        ensure!(
            command.encode_utf16().count() <= 260,
            tr!(
                "Windows 登录启动命令过长，请将程序移动到较短的路径",
                "The Windows startup command is too long. Move the app to a shorter path."
            )
        );
        Ok(command)
    }

    pub(super) fn update(record: &Registration, change: Option<bool>) -> Result<bool> {
        let expected = command(record)?.to_reg_value();
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let rights = if change.is_some() {
            KEY_QUERY_VALUE | KEY_SET_VALUE
        } else {
            KEY_QUERY_VALUE
        };
        let key = match hkcu.open_subkey_with_flags(RUN, rights) {
            Ok(key) => key,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if change != Some(true) {
                    return Ok(false);
                }
                hkcu.create_subkey_with_flags(RUN, rights)?.0
            }
            Err(e) => return Err(e.into()),
        };
        match key.get_raw_value(ENTRY) {
            Ok(actual) => {
                ensure!(actual == expected, login_conflict());
                if change == Some(false) {
                    key.delete_value(ENTRY).context(tr!(
                        "移除 Windows 登录项失败",
                        "Could not remove the Windows startup entry"
                    ))?;
                    return Ok(false);
                }
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if change == Some(true) {
                    key.set_raw_value(ENTRY, &expected).context(tr!(
                        "无法创建 Windows 登录项",
                        "Could not create the Windows startup entry"
                    ))?;
                    return Ok(true);
                }
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    #[test]
    fn windows_command_quotes_path_and_enforces_run_limit() -> Result<()> {
        let mut r = Registration {
            exe: r"C:\Program Files\Verge Slint\app.exe".into(),
            id: 1,
        };
        assert_eq!(
            command(&r)?,
            r#""C:\Program Files\Verge Slint\app.exe" --login=0000000000000001"#
        );
        r.exe = "a".repeat(260);
        assert!(command(&r).is_err());
        Ok(())
    }
}

#[cfg(target_os = "linux")]
use xdg as platform;

#[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
mod xdg {
    use super::*;

    // The desktop entry parser unescapes backslashes before interpreting
    // double quotes, then expands field codes. Exec never invokes a shell.
    fn desktop_entry(record: &Registration) -> Result<String> {
        let exe = &record.exe;
        ensure!(
            Path::new(exe).is_absolute() && !exe.chars().any(char::is_control),
            tr!("登录路径无效", "Invalid login item path")
        );
        ensure!(
            !exe.contains('='),
            tr!(
                "桌面登录项不支持包含等号的程序路径",
                "Desktop startup entries cannot use app paths containing an equals sign"
            )
        );
        let mut escaped = String::new();
        for c in exe.chars() {
            match c {
                '\\' => escaped.push_str(r"\\\\"),
                '"' | '$' | '`' => {
                    escaped.push_str(r"\\");
                    escaped.push(c);
                }
                '%' => escaped.push_str("%%"),
                _ => escaped.push(c),
            }
        }
        Ok(format!(
            r#"[Desktop Entry]
Type=Application
Name=Clash Verge Slint
Icon=clash-verge-slint
Exec="{escaped}"
Terminal=false
X-Clash-Verge-Slint-Id={:016x}
"#,
            record.id
        ))
    }

    fn update_in(config: &Path, record: &Registration, change: Option<bool>) -> Result<bool> {
        ensure!(
            config.is_absolute(),
            tr!("登录项目录无效", "Invalid login item folder")
        );
        let path = config.join("autostart/clash-verge-slint.desktop");
        update_file(&path, &desktop_entry(record)?, change)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn update(record: &Registration, change: Option<bool>) -> Result<bool> {
        let config = dirs::config_dir().context(tr!(
            "找不到当前用户的配置目录",
            "Could not find the current user's settings folder"
        ))?;
        update_in(&config, record, change)
    }

    #[test]
    fn desktop_exec_treats_path_as_one_literal_argument() -> Result<()> {
        let mut record = Registration {
            exe: r#"/opt/测试 A/"$`\%U; &/verge-slint"#.into(),
            id: 1,
        };
        let entry = desktop_entry(&record)?;
        assert_eq!(
            entry.lines().find(|line| line.starts_with("Exec=")),
            Some(r#"Exec="/opt/测试 A/\\"\\$\\`\\\\%%U; &/verge-slint""#)
        );
        assert!(entry.contains("X-Clash-Verge-Slint-Id=0000000000000001\n"));
        for invalid in ["relative", "/opt/a=b", "/tmp/A\nExec=extra", "/tmp/\0"] {
            record.exe = invalid.into();
            assert!(desktop_entry(&record).is_err());
        }
        Ok(())
    }

    #[test]
    fn desktop_registration_respects_receipt_and_existing_files() -> Result<()> {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = std::env::temp_dir().join(format!("verge-xdg-{:032x}", rand::random::<u128>()));
        fs::create_dir(&dir)?;
        let path = dir.join("autostart/clash-verge-slint.desktop");
        let mut record = Registration {
            exe: "/usr/lib/clash-verge-slint/verge-slint".into(),
            id: 42,
        };
        assert!(!update_in(&dir, &record, None)?);
        assert!(!dir.join("autostart").exists());
        assert!(update_in(&dir, &record, Some(true))?);
        assert!(update_in(&dir, &record, None)?);
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        let original = fs::read(&path)?;
        record.id += 1;
        assert!(update_in(&dir, &record, Some(false)).is_err());
        assert_eq!(fs::read(&path)?, original);
        record.id -= 1;
        assert!(!update_in(&dir, &record, Some(false))?);
        assert!(!path.exists());
        fs::write(&path, "Hidden=true\n")?;
        for change in [None, Some(true), Some(false)] {
            assert!(update_in(&dir, &record, change).is_err());
        }
        assert_eq!(fs::read_to_string(&path)?, "Hidden=true\n");
        fs::remove_file(&path)?;
        let other = dir.join("other.desktop");
        fs::write(&other, &original)?;
        symlink(&other, &path)?;
        assert!(update_in(&dir, &record, Some(false)).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read(other)?, original);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod platform {
    use super::*;
    pub(super) fn update(_: &Registration, _: Option<bool>) -> Result<bool> {
        anyhow::bail!(tr!(
            "当前平台不支持登录启动",
            "Launch at login is unavailable on this platform"
        ))
    }
}
