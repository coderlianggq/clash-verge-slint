//! Clash Verge Slint Windows service lifetime. SCM supplies [service, tray PID, nonce].
//! Events carry no commands or data. Core control still uses upstream authenticated IPC.
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

pub struct Lease {
    owner: OwnedHandle,
    stop: OwnedHandle,
    arm: OwnedHandle,
    keep: OwnedHandle,
}

fn own(raw: HANDLE) -> Result<OwnedHandle> {
    ensure!(
        !raw.is_null() && raw != INVALID_HANDLE_VALUE,
        "TUN session handle unavailable"
    );
    // SAFETY: only fresh process/event handles from OpenProcess/OpenEventW are passed.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
fn signalled(h: &OwnedHandle) -> Result<bool> {
    match unsafe { WaitForSingleObject(h.as_raw_handle(), 0) } {
        WAIT_TIMEOUT => Ok(false),
        WAIT_OBJECT_0 => Ok(true),
        _ => Err(std::io::Error::last_os_error().into()),
    }
}
impl Lease {
    pub fn open(args: &[OsString]) -> Result<Self> {
        let [_, pid, key] = args else {
            anyhow::bail!("Start TUN from the Clash Verge Slint desktop")
        };
        let pid: u32 = pid.to_str().context("missing pid")?.parse()?;
        let key = key.to_str().context("missing nonce")?;
        ensure!(
            pid > 0 && key.len() == 32 && key.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid session"
        );
        let owner = own(unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
        let mut path = vec![0u16; 32768];
        let mut n = path.len() as u32;
        ensure!(
            unsafe { QueryFullProcessImageNameW(owner.as_raw_handle(), 0, path.as_mut_ptr(), &mut n) } != 0,
            "tray not found"
        );
        let exe = String::from_utf16_lossy(&path[..n as usize]);
        ensure!(
            exe.to_ascii_lowercase().ends_with(r"\verge-slint.exe"),
            "wrong tray application"
        );
        // Events only shorten or extend this lease. The caller never supplies a binary path.
        let event = |purpose: &str| {
            let name: Vec<u16> = format!(r"Global\VergeSlint-{key}-{purpose}")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            own(unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) })
        };
        Ok(Self {
            owner,
            stop: event("stop")?,
            arm: event("arm")?,
            keep: event("keep")?,
        })
    }

    pub async fn until_closed(&self) {
        let mut window = window::Window::new(Instant::now());
        loop {
            let closing = signalled(&self.owner).unwrap_or(true) || signalled(&self.stop).unwrap_or(true);
            if !window.active(
                Instant::now(),
                signalled(&self.arm).unwrap_or(false),
                signalled(&self.keep).unwrap_or(false),
                closing,
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

#[path = "window.rs"]
mod window;
