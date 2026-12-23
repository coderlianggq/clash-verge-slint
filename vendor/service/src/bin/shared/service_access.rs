//! The installer grants its own user just SERVICE_START, QUERY_CONFIG and
//! QUERY_STATUS. No SERVICE_CHANGE_CONFIG or arbitrary stop right for clients.
use anyhow::{Result, ensure};
use platform_lib::service::Service;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    System::{Services::*, Threading::*},
};

struct Mem(*mut std::ffi::c_void);
impl Drop for Mem {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

pub fn allow_owner_start(service: &Service) -> Result<()> {
    let mut raw = ptr::null_mut();
    // SAFETY: handles are released by OwnedHandle/LocalFree. The SID points
    // into aligned storage which stays alive throughout conversion.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut info = [0usize; 64];
        let mut bytes = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            info.as_mut_ptr().cast(),
            std::mem::size_of_val(&info) as u32,
            &mut bytes,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut text = ptr::null_mut();
        if ConvertSidToStringSidW((*info.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let _text = Mem(text.cast());
        let mut n = 0;
        while *text.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16(std::slice::from_raw_parts(text, n))?;
        ensure!(
            sid.starts_with("S-1-") && sid[4..].bytes().all(|v| v.is_ascii_digit() || v == b'-'),
            "invalid installation SID"
        );
        let acl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00000015;;;{sid})")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut sd = ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(acl.as_ptr(), SDDL_REVISION_1, &mut sd, ptr::null_mut())
            == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let _sd = Mem(sd);
        if SetServiceObjectSecurity(service.raw_handle(), DACL_SECURITY_INFORMATION, sd) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}
