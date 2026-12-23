//! Run with VERGE_MIHOMO=/path/to/mihomo cargo test --release --test real_mihomo -- --ignored
//! Loopback only. No system DNS, TUN, elevation or system proxy changes.
#[macro_use]
#[allow(dead_code)]
#[path = "../src/i18n.rs"]
mod i18n;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/elevation.rs"]
mod elevation;
#[cfg(unix)]
#[allow(dead_code)]
#[path = "../src/elevation_unix.rs"]
mod elevation;
#[allow(dead_code)]
#[path = "../src/engine.rs"]
mod engine;
#[allow(dead_code)]
#[path = "../src/mihomo.rs"]
mod mihomo;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/owner_identity.rs"]
mod owner_identity;
#[path = "../src/profiles.rs"]
mod profiles;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/trusted_core.rs"]
mod trusted_core;
#[path = "../src/tun_config.rs"]
mod tun_config;
#[cfg(unix)]
#[allow(dead_code)]
#[path = "../src/tun_ipc.rs"]
mod tun_ipc;

use anyhow::{Context, Result, ensure};
use engine::Engine;
use mihomo::Client;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const TIMEOUT: Duration = Duration::from_secs(5);

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl TempDir {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("verge-it-{:032x}", rand::random::<u128>()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn import(&self, group: &str) -> Result<String> {
        let original = self.0.join(format!("{group}.yaml"));
        let body = format!(
            r#"
mode: rule
log-level: info
ipv6: false
dns: {{enable: false}}
proxies:
  - {{name: 直连一, type: direct}}
  - {{name: 直连二, type: direct}}
proxy-groups:
  - name: '{group}'
    type: select
    proxies: [直连一, 直连二]
rules:
  - IP-CIDR,127.0.0.1/32,{group},no-resolve
  - MATCH,REJECT
"#
        );
        fs::write(&original, &body)?;
        let item = profiles::import(&self.0, original.to_str().context("non-UTF-8 temp path")?)?;
        fs::remove_file(original)?;
        Ok(item.id)
    }
}

// Keep both TCP sockets reserved until a matching free UDP port has been found.
fn free_ports() -> Result<(u16, u16)> {
    let controller = TcpListener::bind((LOCAL, 0))?;
    for _ in 0..16 {
        let mixed = TcpListener::bind((LOCAL, 0))?;
        let port = mixed.local_addr()?.port();
        if UdpSocket::bind((LOCAL, port)).is_ok() {
            return Ok((port, controller.local_addr()?.port()));
        }
    }
    anyhow::bail!("no loopback TCP/UDP pair available")
}

fn check_group(client: &Client, group: &str) -> Result<()> {
    let rules = client.get("/rules")?;
    assert_eq!(rules["rules"][0]["proxy"], group);
    assert_eq!(rules["rules"][1]["proxy"], "REJECT");
    let proxies = client.get("/proxies")?;
    let selector = &proxies["proxies"][group];
    assert_eq!(selector["type"], "Selector");
    assert_eq!(selector["now"], "直连一");
    client.select(group, "直连二")?;
    assert_eq!(client.get("/proxies")?["proxies"][group]["now"], "直连二");
    Ok(())
}

// Talk HTTP directly to the mixed port. A library HTTP client might silently
// bypass a proxy for localhost. Check the live connection chain before replying.
fn proxy_round_trip(client: &Client, mixed: u16, group: &str) -> Result<()> {
    let origin = TcpListener::bind((LOCAL, 0))?;
    origin.set_nonblocking(true)?;
    let addr = origin.local_addr()?;
    let mut proxy = TcpStream::connect_timeout(&SocketAddr::from((LOCAL, mixed)), TIMEOUT)?;
    proxy.set_read_timeout(Some(TIMEOUT))?;
    proxy.set_write_timeout(Some(TIMEOUT))?;
    write!(
        proxy,
        "GET http://{addr}/verge HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )?;
    let deadline = Instant::now() + TIMEOUT;
    let (mut socket, peer) = loop {
        match origin.accept() {
            Ok(pair) => break pair,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                ensure!(
                    Instant::now() < deadline,
                    "HTTP request did not reach local origin"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e.into()),
        }
    };
    assert!(peer.ip().is_loopback());
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    let mut reader = BufReader::new((&socket).take(8192));
    let mut request = String::new();
    while !request.ends_with("\r\n\r\n") {
        ensure!(
            reader.read_line(&mut request)? > 0,
            "incomplete HTTP request"
        );
    }
    assert!(request.starts_with("GET /verge HTTP/1."));
    let connections = client.get("/connections")?;
    let active = connections["connections"]
        .as_array()
        .context("missing connections")?;
    assert!(
        active.iter().any(|conn| {
            conn["chains"].as_array().is_some_and(|chain| {
                chain.iter().any(|v| v == group) && chain.iter().any(|v| v == "直连二")
            })
        }),
        "expected the selected proxy and group in active connections"
    );
    let body = format!("loopback-{:032x}", rand::random::<u128>());
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    drop(socket);
    let mut response = String::new();
    proxy.take(8192).read_to_string(&mut response)?;
    assert!(response.starts_with("HTTP/1.1 200"));
    assert_eq!(
        response.split_once("\r\n\r\n").map(|(_, data)| data),
        Some(body.as_str())
    );
    Ok(())
}

#[test]
#[ignore = "requires a trusted local Mihomo binary via VERGE_MIHOMO"]
fn staged_config_preserves_profile_routes_and_rolls_back_with_tun_off() -> Result<()> {
    ensure!(
        std::env::var_os("VERGE_MIHOMO").is_some(),
        "set VERGE_MIHOMO to a local Mihomo executable"
    );
    let dir = TempDir::new()?;
    let id = dir.import("离线测试")?;
    // Only numeric loopback resolvers, no listen address or DNS requests.
    // These documentation prefixes are configuration data, never destinations.
    profiles::save(
        &dir.0,
        &id,
        r#"
mode: rule
ipv6: false
dns:
  enable: false
  nameserver: ['127.0.0.1:65535']
  default-nameserver: ['127.0.0.1']
tun:
  enable: false
  auto-route: false
  auto-detect-interface: false
  strict-route: true
  route-address: ['198.51.100.0/24', '2001:db8::/32']
  route-exclude-address: ['198.51.100.0/28', '2001:db8:1::/48']
proxies: []
rules: ['MATCH,REJECT']
"#,
    )?;
    let (mixed, controller) = free_ports()?;
    let mut engine = Engine::new(dir.0.clone());
    engine.start(&id, mixed, controller)?;
    let client = engine.client().context("controller missing")?.clone();
    let runtime = dir.0.join("runtime.yaml");
    let original = fs::read_to_string(&runtime)?;
    let before = client.get("/configs")?;
    assert_eq!(before["tun"]["enable"], false);
    assert_eq!(before["mode"], "rule");
    let payload = tun_config::prepare(&original, "direct")?;
    let cfg: serde_yaml::Value = serde_yaml::from_str(&payload)?;
    // Safety boundary: even a regression in prepare() must never send an
    // enabled TUN to a real controller. No activation endpoint is called.
    assert_eq!(cfg["tun"]["enable"], false);
    assert_eq!(cfg["dns"]["enable"], true);
    assert_eq!(cfg["dns"]["enhanced-mode"], "fake-ip");
    assert_eq!(cfg["dns"]["fake-ip-range"], "198.18.0.1/16");
    assert_eq!(cfg["dns"]["nameserver"][0], "127.0.0.1:65535");
    assert_eq!(cfg["dns"]["default-nameserver"][0], "127.0.0.1");
    assert!(cfg["dns"].get("listen").is_none());
    assert_eq!(cfg["tun"]["strict-route"], true);
    assert_eq!(cfg["allow-lan"], false);
    client.prepare_tun(&payload)?;
    let current = client.get("/configs")?;
    tun_config::verify(&current)?;
    assert_eq!(current["mode"], "direct");
    assert_eq!(current["mixed-port"], mixed);
    assert_eq!(current["allow-lan"], false);
    let tun = &current["tun"];
    assert_eq!(tun["enable"], false);
    assert_eq!(tun["auto-route"], true);
    assert_eq!(tun["auto-detect-interface"], true);
    assert_eq!(tun["strict-route"], true);
    assert_eq!(tun["dns-hijack"], serde_json::json!(["any:53"]));
    assert_eq!(tun["route-address"], before["tun"]["route-address"]);
    let mut routes: Vec<String> = serde_json::from_value(tun["route-address"].clone())?;
    routes.sort();
    assert_eq!(routes, ["198.51.100.0/24", "2001:db8::/32"]);
    assert_eq!(
        tun["route-exclude-address"],
        before["tun"]["route-exclude-address"]
    );
    let mut excludes: Vec<String> = serde_json::from_value(tun["route-exclude-address"].clone())?;
    excludes.sort();
    assert_eq!(excludes, ["198.51.100.0/28", "2001:db8:1::/48"]);

    // Full controller reloads must leave the original rollback file untouched.
    // Do not include the runtime document or its secret in assertion output.
    ensure!(
        fs::read_to_string(&runtime)? == original,
        "preflight changed runtime.yaml"
    );
    client.reload(&runtime)?;
    let restored = client.get("/configs")?;
    assert_eq!(restored["tun"]["enable"], false);
    assert_eq!(restored["tun"], before["tun"]);
    for key in ["mode", "mixed-port", "allow-lan", "dns"] {
        assert_eq!(restored[key], before[key], "rollback mismatch for {key}");
    }
    engine.stop();
    assert!(!runtime.exists());
    Ok(())
}

#[test]
#[ignore = "requires a trusted local Mihomo binary via VERGE_MIHOMO"]
fn local_engine_switches_profiles_and_proxies_http() -> Result<()> {
    ensure!(
        std::env::var_os("VERGE_MIHOMO").is_some(),
        "set VERGE_MIHOMO to a local Mihomo executable"
    );
    let dir = TempDir::new()?;
    let first = dir.import("本地 A")?;
    let second = dir.import("本地 B")?;
    assert_eq!(profiles::list(&dir.0)?.len(), 2);
    let (mixed, controller) = free_ports()?;
    let mut engine = Engine::new(dir.0.clone());
    engine.start(&first, mixed, controller)?;
    assert!(engine.running());
    let client = engine.client().context("controller missing")?.clone();
    let version = client.version()?;
    eprintln!("Mihomo {version}, mixed {mixed}, controller {controller}");
    assert!(!version.is_empty());
    assert_eq!(client.get("/configs")?["tun"]["enable"], false);
    let unauthorized = Client {
        endpoint: client.endpoint.clone(),
        secret: String::new(),
    };
    assert!(unauthorized.version().is_err());
    check_group(&client, "本地 A")?;
    for mode in ["global", "direct", "rule"] {
        client.set_mode(mode)?;
        assert_eq!(client.get("/configs")?["mode"], mode);
    }
    // Check the HTTP log stream against the real core and ensure it can be cancelled.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel = stop.clone();
    let watch = client.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let observer = std::thread::spawn(move || {
        watch.stream_logs(&cancel, |line| {
            let _ = tx.send(line);
        })
    });
    std::thread::sleep(Duration::from_millis(200));
    proxy_round_trip(&client, mixed, "本地 A")?;
    let message = rx.recv_timeout(Duration::from_secs(3));
    stop.store(true, std::sync::atomic::Ordering::Release);
    observer.join().expect("logs thread")?;
    ensure!(
        !message.context("missing traffic log")?.is_empty(),
        "empty traffic log"
    );
    let _ = client.get("/memory")?;
    assert!(
        client.get("/connections")?["memory"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );

    let runtime = dir.0.join("runtime.yaml");
    let before = fs::read(&runtime)?;
    // A malformed rule target passes YAML parsing but must fail Mihomo's -t.
    let saved = fs::read_to_string(profiles::path(&dir.0, &second))?;
    profiles::save(&dir.0, &second, "rules: ['MATCH,MissingTarget']")?;
    assert!(engine.reload(&second).is_err());
    profiles::save(&dir.0, &second, &saved)?;
    assert!(
        fs::read(&runtime)? == before,
        "failed reload must restore the running profile"
    );
    assert_eq!(
        client.get("/proxies")?["proxies"]["本地 A"]["now"],
        "直连二"
    );

    engine.reload(&second)?;
    assert!(engine.running());
    assert!(client.get("/proxies")?["proxies"].get("本地 A").is_none());
    assert_eq!(client.get("/configs")?["tun"]["enable"], false);
    check_group(&client, "本地 B")?;
    proxy_round_trip(&client, mixed, "本地 B")?;
    engine.stop();
    assert!(!engine.running());
    assert!(engine.client().is_none());
    assert!(!runtime.exists());
    for port in [mixed, controller] {
        assert!(TcpStream::connect_timeout(&SocketAddr::from((LOCAL, port)), TIMEOUT).is_err());
    }
    UdpSocket::bind((LOCAL, mixed))?;
    Ok(())
}

/// Exercise the service's -d/-f plus secondary controller arguments on a local
/// Unix test host. Stage a fresh disabled-TUN bundle in an independent directory.
#[cfg(unix)]
#[test]
#[ignore = "uses only the bundled Mihomo and loopback, no network changes"]
fn staged_service_config_keeps_loopback_controller_and_manual_choices() -> Result<()> {
    use std::process::{Command, Stdio};
    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let core = std::env::var_os("VERGE_MIHOMO").context("missing test core")?;
    let dir = TempDir::new()?;
    let staged = TempDir::new()?;
    let id = dir.import("服务切换")?;
    let (port, ctl) = free_ports()?;
    let secret = format!("{:064x}", rand::random::<u128>());
    let runtime = profiles::prepare(&dir.0, &id, port, ctl, &secret)?;
    let original = fs::read_to_string(&runtime)?;
    let payload = tun_config::prepare(&original, "rule")?;
    let cfg: serde_yaml::Value = serde_yaml::from_str(&payload)?;
    ensure!(cfg["tun"]["enable"] == false, "TUN must stay disabled");
    assert!(cfg["tun"].get("route-exclude-address").is_none());
    assert!(cfg["tun"].get("strict-route").is_none());
    let path = staged.0.join("config.yaml");
    fs::write(&path, payload)?;
    let mut child = ChildGuard(
        Command::new(core)
            .current_dir(&staged.0)
            .arg("-d")
            .arg(&staged.0)
            .arg("-f")
            .arg(&path)
            .args(["-ext-ctl-unix", "./service.sock"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let client = Client {
        endpoint: format!("http://127.0.0.1:{ctl}"),
        secret,
    };
    let end = Instant::now() + TIMEOUT;
    while client.version().is_err() {
        ensure!(
            child.0.try_wait()?.is_none() && Instant::now() < end,
            "service configuration failed to start"
        );
        std::thread::sleep(Duration::from_millis(60));
    }
    let view = client.get("/configs")?;
    tun_config::verify(&view)?;
    client.select("服务切换", "直连二")?;
    assert_eq!(
        client.get("/proxies")?["proxies"]["服务切换"]["now"],
        "直连二"
    );
    assert_eq!(client.rule_count()?, 2);
    assert_eq!(fs::read_to_string(&runtime)?, original);
    Ok(())
}

#[cfg(unix)]
#[test]
#[ignore = "requires a trusted local Mihomo binary via VERGE_MIHOMO"]
fn user_core_stages_an_inherited_descriptor_without_activating_it() -> Result<()> {
    use std::os::unix::net::UnixStream;
    let binary = PathBuf::from(std::env::var_os("VERGE_MIHOMO").context("set VERGE_MIHOMO")?);
    let dir = TempDir::new()?;
    let id = dir.import("模拟网卡")?;
    let (mixed, controller) = free_ports()?;
    let client = Client {
        endpoint: format!("http://127.0.0.1:{controller}"),
        secret: format!("{:032x}", rand::random::<u128>()),
    };
    let runtime = profiles::prepare(&dir.0, &id, mixed, controller, &client.secret)?;
    let original = fs::read_to_string(&runtime)?;
    let payload = tun_config::prepare(&original, "rule")?;
    let (conn, peer) = UnixStream::pair()?;
    let mut broker = elevation::Broker::simulated(fs::File::open("/dev/null")?, conn)?;
    broker.start(&dir.0, &binary, &payload)?;
    let end = Instant::now() + TIMEOUT;
    while client.version().is_err() {
        ensure!(Instant::now() < end && broker.alive(), "core unavailable");
        std::thread::sleep(Duration::from_millis(50));
    }
    broker.stage(&client, &payload)?;
    broker.verify(&client.get("/configs")?)?;
    assert_eq!(original, fs::read_to_string(runtime)?);
    drop(peer);
    assert!(!broker.alive());
    drop(broker);
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "CI only, needs a disposable network namespace and the installed DEB"]
fn isolated_linux_tun_cycle() -> Result<()> {
    use std::process::Command;
    // /proc/1/ns/net belongs to root and is inaccessible to the desktop
    // user. Compare with the namespace observed before unshare instead.
    let host = std::env::var("VERGE_NETNS_TEST").context("run in a disposable test network")?;
    ensure!(
        host.starts_with("net:[") && fs::read_link("/proc/self/ns/net")? != PathBuf::from(host),
        "refusing to modify host routes"
    );
    ensure!(
        fs::read_dir("/sys/class/net")?
            .all(|d| d.is_ok_and(|e| e.file_name() == "lo" || e.file_name() == "demo0")),
        "unexpected host device"
    );
    // This test uses the runner's noninteractive sudo, never an app fallback.
    // All known routes and dummy links exist exclusively inside unshare -n.
    elevation::TEST_AUTH
        .set(|uid, id| {
            let mut cmd = Command::new("/usr/bin/sudo");
            cmd.args([
                "-n",
                "/usr/bin/env",
                &format!("PKEXEC_UID={uid}"),
                "/usr/lib/clash-verge-slint/verge-tun",
                &uid.to_string(),
                id,
            ]);
            Ok(cmd)
        })
        .unwrap();
    let routes = || -> Result<String> {
        Ok(String::from_utf8(
            Command::new("ip")
                .args(["-4", "route", "show"])
                .output()?
                .stdout,
        )?)
    };
    let before = routes()?;
    ensure!(before.contains("demo0") && !before.contains("vslint"));
    let dir = TempDir::new()?;
    let id = dir.import("isolated")?;
    let (mixed, controller) = free_ports()?;
    let mut engine = Engine::new(dir.0.clone());
    engine.start(&id, mixed, controller)?;
    let client = engine.client().unwrap().clone();
    client.select("isolated", "直连二")?;
    engine.enable_tun("rule")?;
    ensure!(
        engine.elevated() && engine.running() && client.get("/configs")?["tun"]["enable"] == true
    );
    ensure!(routes()?.contains("dev vslint"));
    ensure!(client.get("/proxies")?["proxies"]["isolated"]["now"] == "直连二");
    engine.end_tun("rule")?;
    ensure!(
        engine.running() && !engine.elevated() && client.get("/configs")?["tun"]["enable"] == false
    );
    ensure!(routes()? == before);
    ensure!(client.get("/proxies")?["proxies"]["isolated"]["now"] == "直连二");
    engine.enable_tun("rule")?;
    engine.stop();
    ensure!(routes()? == before && !engine.running());
    Ok(())
}
