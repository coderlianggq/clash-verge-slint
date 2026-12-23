//! A per-launch Unix socket transfers one new device. No file paths, proxy
//! configuration or executable names are accepted by the privileged helper.
use anyhow::{Context, Result, ensure};
use nix::sys::socket::{self, MsgFlags};
use std::{
    fs::File,
    io::{IoSlice, IoSliceMut, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
};

pub const MAX_ROUTES: usize = 128;
pub fn directory(uid: u32, id: &str) -> Result<PathBuf> {
    ensure!(
        uid != 0 && id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        tr!("无效的 TUN 会话", "Invalid TUN session")
    );
    Ok(PathBuf::from(format!("/tmp/cvs-{uid}-{id}")))
}
pub fn peer(socket: &UnixStream) -> Result<u32> {
    #[cfg(target_os = "linux")]
    return Ok(socket::getsockopt(socket, socket::sockopt::PeerCredentials)?.uid());
    #[cfg(target_os = "macos")]
    Ok(nix::unistd::getpeereid(socket)?.0.as_raw())
}

#[allow(dead_code)]
pub fn offer(mut socket: &UnixStream, file: &File, name: &str) -> Result<()> {
    ensure!(
        (1..=15).contains(&name.len()),
        tr!("无效的设备名", "Invalid device name")
    );
    let len = [name.len() as u8];
    let ios = [IoSlice::new(&len)];
    let fds = [file.as_raw_fd()];
    ensure!(
        socket::sendmsg::<()>(
            socket.as_raw_fd(),
            &ios,
            &[socket::ControlMessage::ScmRights(&fds)],
            MsgFlags::empty(),
            None
        )? == 1,
        tr!("无法发送设备", "Could not send the TUN device")
    );
    socket.write_all(name.as_bytes())?;
    Ok(())
}
#[allow(dead_code)]
pub fn receive(mut socket: &UnixStream) -> Result<(File, String)> {
    let mut len = [0u8];
    let mut files = vec![];
    {
        let mut iov = [IoSliceMut::new(&mut len)];
        let mut ancillary = nix::cmsg_space!([i32; 1]);
        #[cfg(target_os = "linux")]
        let flags = MsgFlags::MSG_CMSG_CLOEXEC;
        #[cfg(not(target_os = "linux"))]
        let flags = MsgFlags::empty();
        let msg = socket::recvmsg::<()>(socket.as_raw_fd(), &mut iov, Some(&mut ancillary), flags)?;
        for cmsg in msg.cmsgs()? {
            if let socket::ControlMessageOwned::ScmRights(rights) = cmsg {
                for fd in rights {
                    // SAFETY: recvmsg transfers ownership of each received descriptor once.
                    files.push(unsafe { File::from_raw_fd(fd) });
                }
            }
        }
        ensure!(
            msg.bytes == 1 && files.len() == 1,
            tr!(
                "系统未能创建虚拟网卡，请检查 TUN 设备与权限",
                "The system could not create the virtual adapter. Check the TUN device and permissions."
            )
        );
    }
    let file = files
        .pop()
        .context(tr!("未收到 TUN 设备", "No TUN device received"))?;
    nix::fcntl::fcntl(
        &file,
        nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC),
    )?;
    ensure!(
        (1..=15).contains(&len[0]) && file.as_raw_fd() >= 3,
        tr!("无效的 TUN 设备", "Invalid TUN device")
    );
    let mut name = vec![0; len[0] as usize];
    socket.read_exact(&mut name)?;
    ensure!(
        name.iter().all(|b| b.is_ascii_alphanumeric()),
        tr!("无效的设备名", "Invalid device name")
    );
    Ok((file, String::from_utf8(name)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_socket_transfers_one_descriptor_without_a_device() -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let (a, b) = UnixStream::pair()?;
        let file = File::open("/dev/null")?;
        offer(&a, &file, "utun11")?;
        let (other, name) = receive(&b)?;
        assert_eq!(other.metadata()?.ino(), file.metadata()?.ino());
        assert_ne!(other.as_raw_fd(), file.as_raw_fd());
        assert_eq!(name, "utun11");
        assert_ne!(
            nix::fcntl::fcntl(&other, nix::fcntl::FcntlArg::F_GETFD)? & libc::FD_CLOEXEC,
            0
        );
        assert!(directory(1000, "../../invalid").is_err());
        assert!(directory(0, &"a".repeat(32)).is_err());
        Ok(())
    }
}
