//! Per-session networking helper. No daemon, setuid bit or reusable privileged
//! endpoint. The only accepted requests are a bounded list of numeric networks
//! on our fresh device, then shutdown. Mihomo stays in the user's session.
#[cfg(unix)]
#[macro_use]
#[allow(dead_code)]
#[path = "../i18n.rs"]
mod i18n;
#[cfg(unix)]
#[path = "../tun_ipc.rs"]
mod ipc;
#[cfg(unix)]
#[path = "../tun_device.rs"]
mod tun_device;

#[cfg(unix)]
mod session {
    use super::{ipc, tun_device};
    use anyhow::{Result, ensure};
    use ipnet::IpNet;
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
        time::Duration,
    };

    fn read_plan(mut conn: impl Read) -> Result<(bool, Vec<IpNet>)> {
        let mut header = [0; 2];
        conn.read_exact(&mut header)?;
        ensure!(
            header[0] <= 1 && (1..=ipc::MAX_ROUTES).contains(&(header[1] as usize)),
            "invalid route count"
        );
        let ipv6 = header[0] == 1;
        let mut plan = vec![];
        for _ in 0..header[1] {
            let mut bytes = [0; 48];
            conn.read_exact(&mut bytes)?;
            let route: IpNet = std::str::from_utf8(&bytes)?
                .trim_end_matches('\0')
                .parse()?;
            ensure!(
                route.addr() == route.network()
                    && route.prefix_len() > 0
                    && (ipv6 || route.addr().is_ipv4()),
                "invalid route"
            );
            plan.push(route);
        }
        Ok((ipv6, plan))
    }

    pub fn run() -> Result<()> {
        ensure!(
            nix::unistd::Uid::effective().is_root(),
            "requires system authorization"
        );
        let args = std::env::args().collect::<Vec<_>>();
        ensure!(args.len() == 3, "expected user and session identifier");
        let uid = args[1].parse::<u32>()?;
        #[cfg(target_os = "linux")]
        ensure!(
            std::env::var("PKEXEC_UID")?.parse::<u32>()? == uid,
            "incorrect caller"
        );
        let path = ipc::directory(uid, &args[2])?.join("tun");
        let mut sock = UnixStream::connect(path)?;
        ensure!(ipc::peer(&sock)? == uid, "different socket owner");
        sock.set_read_timeout(Some(Duration::from_secs(90)))?;
        sock.set_write_timeout(Some(Duration::from_secs(5)))?;
        let dev = tun_device::open()?;
        // The desktop requests routing only after the ordinary-user core has
        // positively confirmed that its TUN listener is up.
        let result = (|| -> Result<()> {
            ipc::offer(&sock, &dev.file, &dev.name)?;
            let (ipv6, plan) = read_plan(&sock)?;
            dev.configure(ipv6)?;
            for net in plan {
                dev.route(net.network(), net.prefix_len())?;
            }
            sock.write_all(b"1")?;
            sock.set_read_timeout(None)?;
            // Both normal shutdown and crash (EOF) release this session.
            let _ = sock.read(&mut [0]);
            Ok(())
        })();
        dev.down();
        result
    }

    #[test]
    fn reject_default_and_non_canonical_routes() {
        for (text, ok) in [
            ("0.0.0.0/1", true),
            ("0.0.0.0/0", false),
            ("::/1", false),
            ("192.0.2.1/24", false),
            ("bad", false),
        ] {
            let mut data = vec![0, 1];
            data.extend_from_slice(text.as_bytes());
            data.resize(50, 0);
            assert_eq!(read_plan(data.as_slice()).is_ok(), ok);
        }
        assert!(read_plan(&[0, 0][..]).is_err());
        assert!(read_plan(&[1, 255][..]).is_err());
    }
}
#[cfg(unix)]
fn main() -> anyhow::Result<()> {
    session::run()
}
// Windows distributes the native service instead of this helper.
#[cfg(not(unix))]
fn main() {
    std::process::exit(1)
}
