//! One non-persistent TUN per session. Keep the creating descriptor until
//! shutdown. The unprivileged core receives a duplicate, never a device path.
use anyhow::{Context, Result, bail, ensure};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read};
use std::net::IpAddr;
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Device {
    pub file: File,
    pub name: String,
    index: u32,
}

pub fn open() -> Result<Device> {
    let file = platform::create()?;
    let name = platform::name(&file)?;
    let index = interface_index(&name)?;
    Ok(Device { file, name, index })
}

fn interface_index(name: &str) -> Result<u32> {
    let name = CString::new(name)?;
    // SAFETY: name is NUL-terminated and lives through the call.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    ensure!(
        index != 0,
        tr!(
            "找不到新建的虚拟网卡",
            "Could not find the new virtual network adapter"
        )
    );
    Ok(index)
}

fn device_name(raw: &[u8], prefix: &str) -> Result<String> {
    let name = CStr::from_bytes_until_nul(raw)?.to_str()?;
    ensure!(
        name.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())),
        tr!(
            "系统返回的虚拟网卡名称无效",
            "The system returned an invalid virtual network adapter name"
        )
    );
    Ok(name.to_owned())
}

fn network(addr: IpAddr, prefix: u8) -> Result<String> {
    let (width, zeros) = match addr {
        IpAddr::V4(ip) => (32, ip.to_bits().trailing_zeros()),
        IpAddr::V6(ip) => (128, ip.to_bits().trailing_zeros()),
    };
    // Only add more-specific routes. Never manipulate either default route.
    ensure!(
        (1..=width).contains(&prefix) && zeros >= u32::from(width - prefix),
        tr!("虚拟网卡路由前缀无效", "Invalid TUN route prefix")
    );
    Ok(format!("{addr}/{prefix}"))
}

impl Device {
    fn run(&self, binary: &str, args: &[&str]) -> Result<()> {
        // Refuse a stale name, including one reused after device removal.
        ensure!(
            platform::name(&self.file)? == self.name && interface_index(&self.name)? == self.index,
            tr!(
                "虚拟网卡已变化，已取消操作",
                "The virtual network adapter changed. The operation was canceled."
            )
        );
        // Darwin's route can report a routing-socket write failure on
        // stderr and still exit with code zero. Treat that as a failure.
        let diagnostics = if binary == "/sbin/route" {
            Stdio::piped()
        } else {
            Stdio::null()
        };
        let mut child = Command::new(binary)
            .args(args)
            .current_dir("/")
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(diagnostics)
            .spawn()
            .with_context(|| trf!("无法启动 {binary}", "Could not start {binary}"))?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    ensure!(
                        status.success(),
                        trf!(
                            "{binary} 执行失败（{status}）",
                            "{binary} failed ({status})"
                        )
                    );
                    if let Some(mut error) = child.stderr.take() {
                        ensure!(
                            error.read(&mut [0])? == 0,
                            tr!(
                                "系统未接受虚拟网卡路由",
                                "The system rejected the TUN route"
                            )
                        );
                    }
                    return Ok(());
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    result?;
                    bail!(trf!("{binary} 执行超时", "{binary} timed out"));
                }
            }
        }
    }

    pub fn configure(&self, ipv6: bool) -> Result<()> {
        platform::configure(self, ipv6).context(tr!(
            "设置虚拟网卡地址或 MTU 失败",
            "Could not set the virtual network adapter address or MTU"
        ))
    }

    pub fn route(&self, cidr: IpAddr, prefix: u8) -> Result<()> {
        let dest = network(cidr, prefix)?;
        platform::route(self, &dest, cidr.is_ipv6())
            .with_context(|| trf!("无法添加虚拟网卡路由 {dest}，请检查是否已有相同路由", "Could not add TUN route {dest}. Check for an existing route to the same destination."))
    }

    /// Disable this interface even if the core still holds a duplicate.
    /// Closing the last descriptor destroys the interface and its routes.
    pub fn down(&self) {
        let _ = platform::down(self);
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::fs::OpenOptions;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    use std::path::Path;

    pub(super) fn create() -> Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open("/dev/net/tun")
            .context(tr!(
                "无法打开 /dev/net/tun，请检查 TUN 驱动和权限",
                "Could not open /dev/net/tun. Check the TUN driver and permissions."
            ))?;
        ensure!(
            file.metadata()?.file_type().is_char_device(),
            tr!("TUN 设备无效", "Invalid TUN device")
        );
        // SAFETY: the native ifreq is plain C storage. Zeroing initializes
        // the trailing name bytes and the entire ioctl union.
        let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
        for (slot, byte) in request.ifr_name.iter_mut().zip(b"vslint%d") {
            *slot = *byte as libc::c_char;
        }
        request.ifr_ifru.ifru_flags =
            (libc::IFF_TUN | libc::IFF_NO_PI | libc::IFF_TUN_EXCL) as libc::c_short;
        // SAFETY: the kernel receives a writable native ifreq for this fd.
        if unsafe { libc::ioctl(file.as_raw_fd(), libc::TUNSETIFF, &mut request) } < 0 {
            return Err(io::Error::last_os_error()).context(tr!(
                "创建独立 TUN 网卡失败",
                "Could not create a dedicated TUN adapter"
            ));
        }
        Ok(file)
    }

    pub(super) fn name(file: &File) -> Result<String> {
        // SAFETY: TUNGETIFF writes an ifreq. Read only its bounded name array.
        let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
        if unsafe { libc::ioctl(file.as_raw_fd(), libc::TUNGETIFF, &mut request) } < 0 {
            return Err(io::Error::last_os_error()).context(tr!(
                "读取 TUN 网卡名称失败",
                "Could not read the TUN adapter name"
            ));
        }
        device_name(&request.ifr_name.map(|b| b as u8), "vslint")
    }

    fn ip() -> Result<&'static str> {
        ["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip", "/bin/ip"]
            .into_iter()
            .find(|path| Path::new(path).is_file())
            .context(tr!(
                "未找到 ip 命令，请安装 iproute2",
                "The ip command is missing. Install iproute2."
            ))
    }

    pub(super) fn configure(dev: &Device, ipv6: bool) -> Result<()> {
        let ip = ip()?;
        // iproute2 places the prefix on the peer for point-to-point IPv4.
        dev.run(
            ip,
            &[
                "-4",
                "address",
                "add",
                "local",
                "198.18.0.1",
                "peer",
                "198.18.0.2/30",
                "dev",
                &dev.name,
            ],
        )?;
        if ipv6 {
            dev.run(
                ip,
                &[
                    "-6",
                    "address",
                    "add",
                    "fdfe:dcba:9876::1/126",
                    "dev",
                    &dev.name,
                    "nodad",
                ],
            )?;
        }
        dev.run(ip, &["link", "set", "dev", &dev.name, "mtu", "1500", "up"])
    }

    pub(super) fn route(dev: &Device, dest: &str, ipv6: bool) -> Result<()> {
        let family = if ipv6 { "-6" } else { "-4" };
        dev.run(ip()?, &[family, "route", "add", dest, "dev", &dev.name])
    }

    pub(super) fn down(dev: &Device) -> Result<()> {
        let ip = ip()?;
        // Removing our ephemeral link also detaches a descriptor left open
        // by a crashed session's child and drops the link's temporary routes.
        // Older kernels can refuse explicit removal. In that case disable
        // only the still-attached device and let last-close reclaim it.
        dev.run(ip, &["link", "delete", "dev", &dev.name])
            .or_else(|_| dev.run(ip, &["link", "set", "dev", &dev.name, "down"]))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::mem::size_of;
    use std::os::fd::FromRawFd;

    const IFCONFIG: &str = "/sbin/ifconfig";

    pub(super) fn create() -> Result<File> {
        // SAFETY: socket returns a fresh descriptor. Wrap it immediately so
        // every later error also closes a partially connected control socket.
        let fd = unsafe { libc::socket(libc::AF_SYSTEM, libc::SOCK_DGRAM, libc::SYSPROTO_CONTROL) };
        if fd < 0 {
            return Err(io::Error::last_os_error()).context(tr!(
                "无法创建 utun 控制套接字",
                "Could not create the utun control socket"
            ));
        }
        let file = unsafe { File::from_raw_fd(fd) };
        // SAFETY: fd is live and F_SETFD takes an integer flag argument.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error()).context(tr!(
                "无法隔离 utun 文件描述符",
                "Could not isolate the utun file descriptor"
            ));
        }
        // SAFETY: ctl_info is an integer and a fixed-size character array.
        let mut info: libc::ctl_info = unsafe { std::mem::zeroed() };
        for (slot, byte) in info.ctl_name.iter_mut().zip(b"com.apple.net.utun_control") {
            *slot = *byte as libc::c_char;
        }
        // SAFETY: CTLIOCGINFO fills ctl_id in this writable ctl_info.
        if unsafe { libc::ioctl(fd, libc::CTLIOCGINFO, &mut info) } < 0 {
            return Err(io::Error::last_os_error()).context(tr!(
                "找不到 utun 内核控制器",
                "Could not find the utun kernel control"
            ));
        }
        let addr = libc::sockaddr_ctl {
            sc_len: size_of::<libc::sockaddr_ctl>() as u8,
            sc_family: libc::AF_SYSTEM as u8,
            ss_sysaddr: libc::AF_SYS_CONTROL as u16,
            sc_id: info.ctl_id,
            sc_unit: 0, // Ask the kernel to allocate a new unit.
            sc_reserved: [0; 5],
        };
        // SAFETY: sockaddr_ctl is the AF_SYSTEM address type, with the
        // matching byte length, and connect does not retain this pointer.
        if unsafe { libc::connect(fd, std::ptr::from_ref(&addr).cast(), addr.sc_len.into()) } < 0 {
            return Err(io::Error::last_os_error()).context(tr!(
                "创建独立 utun 网卡失败",
                "Could not create a dedicated utun adapter"
            ));
        }
        Ok(file)
    }

    pub(super) fn name(file: &File) -> Result<String> {
        let mut buf = [0u8; libc::IFNAMSIZ];
        let mut len = buf.len() as libc::socklen_t;
        // SAFETY: the kernel can write up to len bytes into this live buffer.
        if unsafe {
            libc::getsockopt(
                file.as_raw_fd(),
                libc::SYSPROTO_CONTROL,
                libc::UTUN_OPT_IFNAME,
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        } < 0
        {
            return Err(io::Error::last_os_error()).context(tr!(
                "读取 utun 网卡名称失败",
                "Could not read the utun adapter name"
            ));
        }
        device_name(&buf, "utun")
    }

    pub(super) fn configure(dev: &Device, ipv6: bool) -> Result<()> {
        dev.run(
            IFCONFIG,
            &[
                &dev.name,
                "inet",
                "198.18.0.1",
                "198.18.0.2",
                "netmask",
                "255.255.255.252",
                "mtu",
                "1500",
                "up",
            ],
        )?;
        if ipv6 {
            dev.run(
                IFCONFIG,
                &[&dev.name, "inet6", "fdfe:dcba:9876::1/126", "alias"],
            )?;
        }
        Ok(())
    }

    pub(super) fn route(dev: &Device, dest: &str, ipv6: bool) -> Result<()> {
        let family = if ipv6 { "-inet6" } else { "-inet" };
        let (kind, dest) = match dest.strip_suffix(if ipv6 { "/128" } else { "/32" }) {
            Some(host) => ("-host", host),
            None => ("-net", dest),
        };
        dev.run(
            "/sbin/route",
            &["-n", "add", family, kind, dest, "-interface", &dev.name],
        )
    }

    pub(super) fn down(dev: &Device) -> Result<()> {
        dev.run(IFCONFIG, &[&dev.name, "down"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_kernel_assigned_names_are_accepted() {
        assert_eq!(device_name(b"utun19\0", "utun").unwrap(), "utun19");
        assert_eq!(device_name(b"vslint0\0", "vslint").unwrap(), "vslint0");
        for invalid in [b"utun\0".as_slice(), b"utun1", b"en0\0", b"utun-4\0"] {
            assert!(device_name(invalid, "utun").is_err());
        }
    }

    #[test]
    fn only_canonical_non_default_prefixes_are_accepted() {
        for (addr, prefix) in [
            ("0.0.0.0", 1),
            ("198.18.0.1", 32),
            ("8000::", 1),
            ("::1", 128),
        ] {
            assert_eq!(
                network(addr.parse().unwrap(), prefix).unwrap(),
                format!("{addr}/{prefix}")
            );
        }
        for (addr, prefix) in [
            ("0.0.0.0", 0),
            ("::", 0),
            ("::1", 64),
            ("::", 129),
            ("10.0.0.1", 8),
            ("0.0.0.0", 33),
        ] {
            assert!(network(addr.parse().unwrap(), prefix).is_err());
        }
    }
}
