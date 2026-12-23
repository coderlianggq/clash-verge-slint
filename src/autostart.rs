//! Optional per-user login registration. Only the settings action calls set().
//! Use the ordinary executable entry point so the saved silent-start setting wins.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const CONFLICT: &str = "同名登录项由其他程序创建或已被修改，未覆盖或删除";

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
        .context("找不到当前用户的数据目录")?
        .join("io.vergeslint.desktop")
        .join("login-registration.json"))
}

fn read_receipt(path: &Path) -> Result<Option<Registration>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => ensure!(meta.is_file() && meta.len() < 65536, "登录项记录异常"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    Ok(Some(
        serde_json::from_slice(&fs::read(path)?).context("登录项记录损坏")?,
    ))
}

fn create_new(path: &Path, contents: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().context("登录项目录无效")?)?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .context("无法新建登录项或同名文件已存在")?;
    if let Err(e) = file.write_all(contents).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(e).context("无法保存登录项");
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
            fs::remove_file(path).context("登录项已停用，但清理本地记录失败")?;
        }
        return Ok(());
    }

    let executable = std::env::current_exe()?;
    ensure!(executable.is_absolute(), "无法确定程序的完整路径");
    let exe = executable.to_str().context("登录路径包含无效字符")?;
    ensure!(!exe.chars().any(char::is_control), "登录路径含有控制字符");
    if let Some(record) = saved {
        if platform::update(&record, None)? {
            ensure!(
                record.exe == exe,
                "程序位置已变化，请先关闭登录启动再重新开启"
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
    ensure!(!platform::update(&record, None)?, "{CONFLICT}");
    create_new(&path, &serde_json::to_vec_pretty(&record)?)?;
    // Persist ownership first. If interrupted, retrying or disabling is safe.
    platform::update(&record, Some(true))?;
    ensure!(platform::update(&record, None)?, "登录项写入后校验失败");
    Ok(())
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
            .context("找不到用户主目录")?
            .join("Library/LaunchAgents/io.vergeslint.desktop.plist");
        let expected = plist(record);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                ensure!(
                    meta.is_file() && meta.len() == expected.len() as u64,
                    "{CONFLICT}"
                );
                ensure!(fs::read(&path)? == expected.as_bytes(), "{CONFLICT}");
                if change == Some(false) {
                    fs::remove_file(path).context("移除登录项失败")?;
                    return Ok(false);
                }
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if change == Some(true) {
                    // launchd discovers this file next login. Do not launch a
                    // second instance, or unload the current process, here.
                    create_new(&path, expected.as_bytes())?;
                    return Ok(true);
                }
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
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
        ensure!(!record.exe.contains('"'), "程序路径包含无效引号");
        // The marker is ignored by the app. Never invoke cmd.exe or PowerShell.
        let command = format!(r#""{}" --login={:016x}"#, record.exe, record.id);
        ensure!(
            command.encode_utf16().count() <= 260,
            "Windows 登录启动命令过长，请将程序移动到较短的路径"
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
                ensure!(actual == expected, "{CONFLICT}");
                if change == Some(false) {
                    key.delete_value(ENTRY).context("移除 Windows 登录项失败")?;
                    return Ok(false);
                }
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if change == Some(true) {
                    key.set_raw_value(ENTRY, &expected)
                        .context("无法创建 Windows 登录项")?;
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

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::*;
    pub(super) fn update(_: &Registration, _: Option<bool>) -> Result<bool> {
        anyhow::bail!("当前平台不支持登录启动")
    }
}
