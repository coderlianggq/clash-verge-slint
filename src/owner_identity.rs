//! Windows service credentials. Adapted from Clash Verge Rev v2.6.0
//! src-tauri/src/core/owner_identity.rs and the service IPC owner checks.
//! No ownership repair, token replacement, ACL modification or directory migration.
#![cfg(windows)]

use anyhow::{Context as _, Result, bail, ensure};
use clash_verge_service_ipc::{OWNER_TOKEN_FILE_NAME, OwnerCredentials, OwnerIdentity};
use rand::{TryRngCore as _, rngs::OsRng};
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::Path;
use std::ptr::{addr_of, null_mut};
use windows_sys::Win32::Foundation::{
    GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
    GetSecurityDescriptorControl, GetSecurityDescriptorOwner, GetTokenInformation, IsValidAcl,
    IsValidSid, IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSID, SE_DACL_PROTECTED,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid,
    WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_TYPE_DISK, GetFileInformationByHandle, GetFileType, READ_CONTROL,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const TOKEN_BYTES: usize = 32;

// Own a Windows-allocated descriptor or wide string, never an interior SID/ACL.
struct LocalBuffer(*mut c_void);

impl Drop for LocalBuffer {
    fn drop(&mut self) {
        // SAFETY: each successful Win32 allocation is wrapped exactly once.
        unsafe { LocalFree(self.0) };
    }
}

fn current_sid() -> Result<String> {
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(std::io::Error::last_os_error()).context(tr!(
            "无法读取当前 Windows 账户",
            "Could not read the current Windows account"
        ));
    }
    // SAFETY: OpenProcessToken has returned a new handle owned by this call.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut size = 0;
    unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size) };
    ensure!(
        size as usize >= size_of::<TOKEN_USER>(),
        tr!(
            "无法获取账户 SID 长度",
            "Could not determine the account SID length"
        )
    );
    let mut data = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error())
            .context(tr!("无法读取账户 SID", "Could not read the account SID"));
    }
    // SAFETY: TOKEN_USER is pointer-aligned, and its SID is valid while data is live.
    let sid = unsafe { (*data.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text = null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 || text.is_null() {
        return Err(std::io::Error::last_os_error())
            .context(tr!("无法转换账户 SID", "Could not convert the account SID"));
    }
    let _guard = LocalBuffer(text.cast());
    // SAFETY: ConvertSidToStringSidW returns an allocated NUL-terminated string.
    let len = (0..).take_while(|i| unsafe { *text.add(*i) } != 0).count();
    String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) })
        .context(tr!("账户 SID 格式无效", "Invalid account SID format"))
}

fn private_descriptor(sid: &str) -> Result<LocalBuffer> {
    // Explicit owner, no inherited grants. Only this user, SYSTEM and local admins.
    let sddl = format!("O:{sid}D:P(A;;FA;;;{sid})(A;;FA;;;SY)(A;;FA;;;BA)");
    let wide: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
        || descriptor.is_null()
    {
        return Err(std::io::Error::last_os_error()).context(tr!(
            "无法创建服务凭据权限描述符",
            "Could not create the security descriptor for the service credentials"
        ));
    }
    Ok(LocalBuffer(descriptor))
}

// Check the actual open object, not a second path lookup. A directory needs
// only ownership validation. The private token also needs a protected DACL.
fn validate(file: &File, expected: PSID, token_len: Option<u32>) -> Result<()> {
    let handle = file.as_raw_handle();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error()).context(tr!(
            "无法检查服务凭据文件",
            "Could not inspect the service credentials file"
        ));
    }
    ensure!(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) == token_len.is_none(),
        tr!(
            "服务凭据路径类型异常，不能使用链接或重解析点",
            "The service credentials path must not contain links or reparse points"
        )
    );
    if let Some(len) = token_len {
        ensure!(
            unsafe { GetFileType(handle) } == FILE_TYPE_DISK
                && info.nNumberOfLinks == 1
                && info.nFileSizeHigh == 0
                && info.nFileSizeLow == len,
            tr!(
                "服务凭据不是有效的独立普通文件",
                "The service credentials must be in a regular file with no other hard links"
            )
        );
    }
    let mut owner = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor = null_mut();
    let flags = OWNER_SECURITY_INFORMATION
        | if token_len.is_some() {
            DACL_SECURITY_INFORMATION
        } else {
            0
        };
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            flags,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    ensure!(
        status == 0 && !descriptor.is_null(),
        trf!(
            "无法检查服务凭据权限，Windows 错误 {status}",
            "Could not check service credential permissions (Windows error {status})"
        )
    );
    let security = LocalBuffer(descriptor);
    ensure!(
        !owner.is_null() && unsafe { EqualSid(owner, expected) } != 0,
        tr!(
            "应用数据目录或服务凭据不属于当前 Windows 账户",
            "The current Windows account does not own the app data folder or the service credentials"
        )
    );
    if token_len.is_none() {
        return Ok(());
    }

    let mut control = 0;
    let mut revision = 0;
    // SAFETY: owner and dacl point inside the live GetSecurityInfo allocation.
    ensure!(
        unsafe { GetSecurityDescriptorControl(security.0, &mut control, &mut revision) } != 0
            && control & SE_DACL_PROTECTED != 0
            && !dacl.is_null()
            && unsafe { IsValidAcl(dacl) } != 0
            && unsafe { (*dacl).AceCount } == 3,
        tr!(
            "服务凭据的访问控制列表未受保护或不完整",
            "The access control list for the service credentials is incomplete or unprotected"
        )
    );
    let mut grants = [false; 3];
    for index in 0..3 {
        let mut ace = null_mut();
        ensure!(
            unsafe { GetAce(dacl, index, &mut ace) } != 0 && !ace.is_null(),
            tr!(
                "无法检查服务凭据的授权项",
                "Could not inspect the permissions on the service credentials"
            )
        );
        // SAFETY: GetAce returns an ACE_HEADER. Check the entry's shape and
        // variable-length SID bounds before using it as an ACCESS_ALLOWED_ACE.
        let head = unsafe { &*ace.cast::<ACE_HEADER>() };
        ensure!(
            head.AceType == 0
                && head.AceFlags == 0
                && usize::from(head.AceSize) >= offset_of!(ACCESS_ALLOWED_ACE, SidStart) + 8,
            tr!(
                "服务凭据包含异常授权项",
                "Unexpected access control entry for the service credentials"
            )
        );
        let grant = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
        let sid = addr_of!(grant.SidStart).cast_mut().cast::<c_void>();
        let sub_count = unsafe { *sid.cast::<u8>().add(1) } as usize;
        ensure!(
            grant.Mask & FILE_ALL_ACCESS == FILE_ALL_ACCESS
                && usize::from(head.AceSize)
                    >= offset_of!(ACCESS_ALLOWED_ACE, SidStart) + 8 + 4 * sub_count
                && unsafe { IsValidSid(sid) } != 0,
            tr!(
                "服务凭据授权范围或账户 SID 无效",
                "Invalid service credential permissions or account SID"
            )
        );
        if unsafe { EqualSid(sid, expected) } != 0 {
            grants[0] = true;
        } else if unsafe { IsWellKnownSid(sid, WinLocalSystemSid) } != 0 {
            grants[1] = true;
        } else if unsafe { IsWellKnownSid(sid, WinBuiltinAdministratorsSid) } != 0 {
            grants[2] = true;
        } else {
            bail!(tr!(
                "服务凭据向其他账户授予了访问权限",
                "Other accounts have access to the service credentials"
            ));
        }
    }
    ensure!(
        grants == [true; 3],
        tr!(
            "服务凭据缺少必要授权",
            "The service credentials lack required permissions"
        )
    );
    Ok(())
}

fn load_or_create(path: &Path, security: &LocalBuffer, owner: PSID) -> Result<[u8; TOKEN_BYTES]> {
    let mut bytes = [0u8; TOKEN_BYTES];
    match File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(mut file) => {
            validate(&file, owner, Some(TOKEN_BYTES as u32))?;
            file.read_exact(&mut bytes).context(tr!(
                "无法读取服务凭据",
                "Could not read the service credentials"
            ))?;
            return Ok(bytes);
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).context(tr!(
                "无法打开服务凭据",
                "Could not open the service credentials"
            ));
        }
    }

    // Generate before CREATE_NEW. Never truncate or replace an existing token.
    OsRng.try_fill_bytes(&mut bytes).map_err(|_| {
        anyhow::anyhow!(tr!(
            "无法生成服务凭据",
            "Could not generate the service credentials"
        ))
    })?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.0,
        bInheritHandle: 0,
    };
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    ensure!(
        !wide.contains(&0),
        tr!("服务凭据路径无效", "Invalid service credentials path")
    );
    wide.push(0);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE | READ_CONTROL,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_HIDDEN | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error()).context(tr!(
            "无法新建私有服务凭据",
            "Could not create private service credentials"
        ));
    }
    // SAFETY: CREATE_NEW succeeded and returned the sole handle to the new file.
    let mut file = unsafe { File::from_raw_handle(handle) };
    validate(&file, owner, Some(0))?;
    file.write_all(&bytes).context(tr!(
        "无法写入服务凭据",
        "Could not write the service credentials"
    ))?;
    file.sync_all().context(tr!(
        "无法保存服务凭据",
        "Could not save the service credentials"
    ))?;
    Ok(bytes)
}

pub fn credentials(root: &Path) -> Result<OwnerCredentials> {
    let sid = current_sid()?;
    let descriptor = private_descriptor(&sid)?;
    let mut owner = null_mut();
    let mut defaulted = 0;
    ensure!(
        unsafe { GetSecurityDescriptorOwner(descriptor.0, &mut owner, &mut defaulted) } != 0
            && !owner.is_null(),
        tr!(
            "无法确认 Windows 账户身份",
            "Could not verify the Windows account"
        )
    );

    // Keep the verified root open without FILE_SHARE_DELETE until the token is read.
    let directory = File::options()
        .read(true)
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root)
        .context(tr!(
            "无法打开应用数据目录",
            "Could not open the app data folder"
        ))?;
    validate(&directory, owner, None)?;
    let canonical = root.canonicalize().context(tr!(
        "无法确认应用数据目录",
        "Could not verify the app data folder"
    ))?;
    let app_data_dir = canonical
        .to_str()
        .context(tr!(
            "应用数据目录的字符编码无效",
            "Invalid character encoding in the app data folder path"
        ))?
        .to_owned();
    let bytes = load_or_create(&canonical.join(OWNER_TOKEN_FILE_NAME), &descriptor, owner)?;
    let mut token = String::with_capacity(TOKEN_BYTES * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(token, "{byte:02x}")?;
    }
    Ok(OwnerCredentials {
        identity: OwnerIdentity::Windows { sid },
        app_data_dir,
        token: Some(token),
    })
}
