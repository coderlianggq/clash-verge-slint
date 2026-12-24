//! Opt-in, read-only browser bridge. A host is only a key into Mihomo's
//! current connections. It never becomes a network destination or a URL.
use crate::{dashboard, isolated, mihomo::Client, profiles};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

const ADDRESS: &str = "127.0.0.1:17987";
const TTL: Duration = Duration::from_secs(300);
const MAX_BODY: usize = 1024;
const MAX_HEADER: usize = 8192;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Site {
    host: String,
    port: u16,
    #[serde(default)]
    browser: String,
}

impl Site {
    fn valid(&self) -> bool {
        self.port != 0
            && (1..=255).contains(&self.host.len())
            && self
                .host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_:[]".contains(&b))
            && matches!(self.browser.as_str(), "" | "chromium" | "firefox")
    }

    fn matches(&self, meta: &Value) -> bool {
        let hostname = meta["sniffHost"]
            .as_str()
            .filter(|h| !h.is_empty())
            .or_else(|| meta["host"].as_str().filter(|h| !h.is_empty()))
            .or_else(|| meta["destinationIP"].as_str())
            .unwrap_or_default();
        if !hostname
            .trim_end_matches('.')
            .eq_ignore_ascii_case(self.host.trim_matches(['[', ']']).trim_end_matches('.'))
            || port(&meta["destinationPort"]) != Some(self.port)
        {
            return false;
        }
        let process = meta["process"].as_str().unwrap_or("").to_ascii_lowercase();
        if process.is_empty() || self.browser.is_empty() {
            return true;
        }
        match self.browser.as_str() {
            "firefox" => {
                process.contains("firefox")
                    || process.contains("librewolf")
                    || process.contains("waterfox")
            }
            _ => [
                "chrome",
                "chromium",
                "msedge",
                "microsoft edge",
                "brave",
                "vivaldi",
                "opera",
            ]
            .iter()
            .any(|s| process.contains(s)),
        }
    }
}
fn port(v: &Value) -> Option<u16> {
    v.as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| v.as_u64()?.try_into().ok())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Exit {
    node: String,
    provider: String,
}
impl Exit {
    fn from(row: &Value) -> Option<Self> {
        let node = row["chains"][0].as_str()?.to_owned();
        if node.is_empty() {
            return None;
        }
        Some(Self {
            node,
            provider: row["providerChains"][0]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Route {
    exit: Exit,
    via: String,
}

#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(tag = "status", rename_all = "lowercase")]
enum Answer {
    Ok { zone: String },
    Direct,
    Pending,
    Ambiguous,
    Offline,
    Error,
}

fn route(s: &Site, table: &Value) -> std::result::Result<Route, Answer> {
    let mut found: Option<Route> = None;
    let rows = table["connections"].as_array().ok_or(Answer::Pending)?;
    for row in rows {
        let m = &row["metadata"];
        if !s.matches(m)
            || m["inboundUser"]
                .as_str()
                .is_some_and(|u| u.starts_with("cvs-tz-"))
        {
            continue;
        }
        let exit = Exit::from(row).ok_or(Answer::Pending)?;
        if let Some(old) = &found {
            if old.exit != exit {
                return Err(Answer::Ambiguous);
            }
        } else {
            // Provider leaves need to be reached through their owning group.
            // Re-check the actual leaf on the probe socket in either case.
            let via = if exit.provider.is_empty() && !exit.node.contains(',') {
                exit.node.clone()
            } else {
                row["chains"]
                    .as_array()
                    .and_then(|a| {
                        a.iter()
                            .skip(1)
                            .filter_map(Value::as_str)
                            .find(|n| !n.contains(','))
                    })
                    .unwrap_or(&exit.node)
                    .to_owned()
            };
            found = Some(Route { exit, via });
        }
    }
    let hit = found.ok_or(Answer::Pending)?;
    match hit.exit.node.as_str() {
        "DIRECT" => Err(Answer::Direct),
        "REJECT" | "REJECT-DROP" | "PASS" => Err(Answer::Error),
        _ => Ok(hit),
    }
}

fn same_socket(table: &Value, source: u16, mixed: u16, expected: &Exit, tag: &str) -> bool {
    table["connections"].as_array().is_some_and(|rows| {
        rows.iter().any(|row| {
            let m = &row["metadata"];
            m["host"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("api.ip.sb"))
                && m["sourceIP"] == "127.0.0.1"
                && port(&m["sourcePort"]) == Some(source)
                && port(&m["inboundPort"]) == Some(mixed)
                && port(&m["destinationPort"]) == Some(443)
                && m["inboundUser"] == tag
                && Exit::from(row).as_ref() == Some(expected)
        })
    })
}

// Ureq calls the connector after HTTP CONNECT. Let rustls authenticate the
// fixed IP.SB endpoint, then verify the live socket before sending the GET.
pub struct VerifiedTls {
    core: Client,
    mixed: u16,
    expected: Exit,
    tag: String,
}
impl ureq::TlsConnector for VerifiedTls {
    fn connect(
        &self,
        host: &str,
        io: Box<dyn ureq::ReadWrite>,
    ) -> std::result::Result<Box<dyn ureq::ReadWrite>, ureq::Error> {
        use ureq::rustls;
        let source = io
            .socket()
            .context("socket")
            .and_then(|s| Ok(s.local_addr()?.port()))
            .map_err(|_| io::Error::other("no probe socket"))?;
        // Use the provider bundled by ureq 2, as in the other IP lookups.
        #[allow(deprecated, reason = "ureq 2 enables the ring provider only")]
        let config = rustls::ClientConfig::builder_with_provider(
            rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(rustls::RootCertStore::from_iter(
            webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
        ))
        .with_no_client_auth();
        let stream = ureq::TlsConnector::connect(&Arc::new(config), host, io)?;
        if host != "api.ip.sb"
            || !self
                .core
                .get("/connections")
                .is_ok_and(|t| same_socket(&t, source, self.mixed, &self.expected, &self.tag))
        {
            return Err(io::Error::other("unconfirmed probe route").into());
        }
        Ok(stream)
    }
}

struct Session {
    core: Client,
    mixed: u16,
    cache: Mutex<HashMap<Exit, (Instant, Answer)>>,
}
impl Session {
    fn resolve(&self, site: &Site) -> Result<Answer> {
        let target = match route(site, &self.core.get("/connections")?) {
            Ok(r) => r,
            Err(answer) => return Ok(answer),
        };
        let Ok(mut cache) = self.cache.try_lock() else {
            return Ok(Answer::Pending);
        };
        cache.retain(|_, (t, _)| t.elapsed() < TTL);
        if let Some((_, answer)) = cache.get(&target.exit) {
            return Ok(answer.clone());
        }
        let name = url::form_urlencoded::byte_serialize(target.exit.node.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        ensure!(!matches!(name.as_str(), "" | "." | ".."));
        if target.exit.provider.is_empty() {
            let detail = self.core.get(&format!("/proxies/{name}"))?;
            match detail["type"].as_str() {
                Some("Direct") => return Ok(Answer::Direct),
                Some("Reject" | "RejectDrop" | "Pass" | "DNS") | None => return Ok(Answer::Error),
                _ => {}
            }
        }
        let tag = profiles::probe_user(&target.via);
        let tls = VerifiedTls {
            core: self.core.clone(),
            mixed: self.mixed,
            expected: target.exit.clone(),
            tag: tag.clone(),
        };
        let zone = dashboard::routed_zone(self.mixed, tag, Arc::new(tls))?;
        isolated::validate_zone(&zone)?;
        // Redirects, load balancing or a manual switch can replace the route
        // while the lookup is in flight. Never apply the previous answer.
        match route(site, &self.core.get("/connections")?) {
            Ok(current) if current.exit == target.exit => {}
            Ok(_) => return Ok(Answer::Pending),
            Err(a) => return Ok(a),
        }
        if cache.len() >= 128 {
            cache.clear();
        }
        let answer = Answer::Ok { zone };
        cache.insert(target.exit, (Instant::now(), answer.clone()));
        Ok(answer)
    }
}

type Live = Arc<Mutex<Option<Arc<Session>>>>;
struct State {
    live: Live,
    key: Mutex<String>,
    open: AtomicBool,
    pending: AtomicUsize,
}
impl State {
    fn active(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }
    fn matches(&self, value: &[u8]) -> bool {
        let key = self.key.lock().unwrap();
        value.len() == 64 && bool::from(value.ct_eq(key.as_bytes()))
    }
    fn query(&self, site: &Site) -> Answer {
        let Some(snapshot) = self.live.lock().unwrap().clone() else {
            return Answer::Offline;
        };
        let result = snapshot.resolve(site).unwrap_or(Answer::Error);
        if self.active()
            && self
                .live
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|now| Arc::ptr_eq(now, &snapshot))
        {
            result
        } else {
            Answer::Offline
        }
    }
}

// One bounded, non-persistent request per connection. No requests from web
// origins, CORS, OPTIONS, forwarding, settings mutations or controller access.
fn header<'a>(headers: &'a [httparse::Header<'a>], name: &str) -> Option<&'a [u8]> {
    let mut h = headers.iter().filter(|h| h.name.eq_ignore_ascii_case(name));
    let v = h.next()?.value;
    h.next().is_none().then_some(v)
}
fn extension_origin(origin: &[u8]) -> bool {
    let s = std::str::from_utf8(origin).unwrap_or("");
    s.strip_prefix("chrome-extension://")
        .or_else(|| s.strip_prefix("moz-extension://"))
        .is_some_and(|id| {
            !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}
fn request(input: &mut impl Read, state: &State) -> std::result::Result<Site, u16> {
    let mut buf = [0u8; MAX_HEADER + MAX_BODY];
    let mut n = 0;
    loop {
        let k = input.read(&mut buf[n..]).map_err(|_| 400u16)?;
        if k == 0 {
            return Err(400);
        }
        n += k;
        if buf[..n].windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
        if n >= MAX_HEADER {
            return Err(400);
        }
    }
    let mut slots = [httparse::EMPTY_HEADER; 40];
    let mut req = httparse::Request::new(&mut slots);
    let httparse::Status::Complete(start) = req.parse(&buf[..n]).map_err(|_| 400u16)? else {
        return Err(400);
    };
    if start > MAX_HEADER
        || req.method != Some("POST")
        || req.path != Some("/v1/zone")
        || header(req.headers, "Host") != Some(ADDRESS.as_bytes())
        || req.headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("transfer-encoding")
                || (h.name.eq_ignore_ascii_case("origin") && !extension_origin(h.value))
        })
    {
        return Err(403);
    }
    let key = header(req.headers, "Authorization")
        .and_then(|v| v.strip_prefix(b"Bearer "))
        .ok_or(401u16)?;
    if !state.matches(key) {
        return Err(401);
    }
    let size = header(req.headers, "Content-Length")
        .and_then(|v| std::str::from_utf8(v).ok())
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|l| *l > 0 && *l <= MAX_BODY)
        .ok_or(400u16)?;
    if n > start + size {
        return Err(400);
    }
    input
        .read_exact(&mut buf[n..start + size])
        .map_err(|_| 400u16)?;
    let site: Site = serde_json::from_slice(&buf[start..start + size]).map_err(|_| 400u16)?;
    site.valid().then_some(site).ok_or(400)
}
fn serve(mut stream: TcpStream, state: &State) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let (code, result) = match request(&mut stream, state) {
        Ok(q) if state.active() => (200, state.query(&q)),
        Ok(_) => (503, Answer::Offline),
        Err(c) => (c, Answer::Error),
    };
    let body = serde_json::to_string(&result).unwrap();
    let reason = if code == 200 { "OK" } else { "Unavailable" };
    let _ = write!(
        stream,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn keyfile(dir: &Path, rotate: bool) -> Result<String> {
    let path = dir.join("browser-pairing.key");
    if !rotate
        && let Ok(s) = fs::read_to_string(&path)
        && s.len() == 64
        && s.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(s);
    }
    let key = format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    );
    profiles::write_private(&path, key.as_bytes())?;
    Ok(key)
}

pub struct Bridge {
    state: Arc<State>,
    acceptor: Option<thread::JoinHandle<()>>,
}
impl Bridge {
    pub fn start(dir: &Path) -> Result<Self> {
        let listener = TcpListener::bind(ADDRESS).context(tr!(
            "本地时区端口 17987 被占用，请关闭冲突程序",
            "Local time zone port 17987 is busy. Close the conflicting app."
        ))?;
        let state = Arc::new(State {
            live: Default::default(),
            key: Mutex::new(keyfile(dir, false)?),
            open: AtomicBool::new(true),
            pending: AtomicUsize::new(0),
        });
        let shared = state.clone();
        let acceptor = thread::Builder::new()
            .name("browser-time-zone".into())
            .spawn(move || {
                while shared.active() {
                    let Ok((stream, addr)) = listener.accept() else {
                        break;
                    };
                    if !shared.active() {
                        break;
                    }
                    if !addr.ip().is_loopback() || shared.pending.load(Ordering::Acquire) >= 8 {
                        continue;
                    }
                    shared.pending.fetch_add(1, Ordering::AcqRel);
                    let next = shared.clone();
                    if thread::Builder::new()
                        .spawn(move || {
                            serve(stream, &next);
                            next.pending.fetch_sub(1, Ordering::AcqRel);
                        })
                        .is_err()
                    {
                        shared.pending.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                shared.open.store(false, Ordering::Release);
            })?;
        Ok(Self {
            state,
            acceptor: Some(acceptor),
        })
    }
    pub fn token(&self) -> String {
        self.state.key.lock().unwrap().clone()
    }
    pub fn rotate(&self, dir: &Path) -> Result<()> {
        *self.state.key.lock().unwrap() = keyfile(dir, true)?;
        self.state.live.lock().unwrap().take();
        Ok(())
    }
    pub fn ready(&self) -> bool {
        self.state.active()
    }
    pub fn reset(&self) {
        self.state.live.lock().unwrap().take();
    }
    pub fn sync(&self, core: Option<&Client>, mixed: u16) {
        let mut live = self.state.live.lock().unwrap();
        if let Some(core) = core {
            if live.as_ref().is_none_or(|s| {
                s.core.secret != core.secret || s.core.endpoint != core.endpoint || s.mixed != mixed
            }) {
                *live = Some(Arc::new(Session {
                    core: core.clone(),
                    mixed,
                    cache: Mutex::default(),
                }));
            }
        } else {
            *live = None
        }
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.state.open.store(false, Ordering::Release);
        self.reset();
        if TcpStream::connect_timeout(&ADDRESS.parse().unwrap(), Duration::from_millis(100)).is_ok()
            && let Some(t) = self.acceptor.take()
        {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn browser() -> Site {
        Site {
            host: "example.org".into(),
            port: 443,
            browser: "chromium".into(),
        }
    }
    fn connection(name: &str, provider: &str) -> Value {
        json!({"metadata":{"host":"EXAMPLE.org.", "destinationPort":"443","process":"Chrome.exe"},
               "chains":[name,"Pages"],"providerChains":[provider,""]})
    }

    #[test]
    fn require_a_unique_live_exit_for_the_right_browser_and_port() {
        let mut unrelated = connection("other", "");
        unrelated["metadata"]["destinationPort"] = json!(8443);
        let mut other_browser = connection("unrelated", "");
        other_browser["metadata"]["process"] = json!("firefox");
        let mut probe = connection("lookup", "");
        probe["metadata"]["inboundUser"] = json!("cvs-tz-123");
        let mut table = json!({"connections":[unrelated,other_browser,probe]});
        assert_eq!(route(&browser(), &table), Err(Answer::Pending));
        table["connections"]
            .as_array_mut()
            .unwrap()
            .push(connection("DIRECT", ""));
        assert_eq!(route(&browser(), &table), Err(Answer::Direct));
        table["connections"]
            .as_array_mut()
            .unwrap()
            .push(connection("proxy", ""));
        assert_eq!(route(&browser(), &table), Err(Answer::Ambiguous));
        let table = json!({"connections":[connection("foo","a"),connection("foo","b")]});
        assert_eq!(route(&browser(), &table), Err(Answer::Ambiguous));
        let table = json!({"connections":[connection("foo","a"),connection("foo","a")]});
        let r = route(&browser(), &table).unwrap();
        assert_eq!((r.exit.node.as_str(), r.via.as_str()), ("foo", "Pages"));
        assert_eq!(
            route(&browser(), &json!({"connections":[connection("leaf","")]}))
                .unwrap()
                .via,
            "leaf"
        );
    }

    #[test]
    fn probe_is_bound_to_the_verified_socket_and_provider() {
        let exit = Exit {
            node: "test".into(),
            provider: "provider".into(),
        };
        let mut row = connection("test", "provider");
        row["metadata"] = json!({"host":"api.ip.sb","sourceIP":"127.0.0.1","sourcePort":"54321","inboundPort":17897,"destinationPort":443,"inboundUser":"cvs-tz-tag"});
        let mut table = json!({"connections":[row]});
        let check = |t: &Value| same_socket(t, 54321, 17897, &exit, "cvs-tz-tag");
        assert!(check(&table));
        for k in [
            "host",
            "sourceIP",
            "sourcePort",
            "inboundPort",
            "destinationPort",
            "inboundUser",
        ] {
            let mut bad = table.clone();
            bad["connections"][0]["metadata"][k] = json!("wrong");
            assert!(!check(&bad));
        }
        table["connections"][0]["providerChains"][0] = json!("other");
        assert!(!check(&table));
    }

    #[test]
    fn helper_accepts_only_paired_local_requests_with_minimal_fields() -> Result<()> {
        let state = State {
            key: Mutex::new("a".repeat(64)),
            live: Default::default(),
            open: AtomicBool::new(true),
            pending: AtomicUsize::new(0),
        };
        let packet = |origin: &str, body: &str| {
            format!(
                "POST /v1/zone HTTP/1.1\r\nHost: {ADDRESS}\r\nOrigin: {origin}\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{body}",
                "a".repeat(64),
                body.len()
            )
        };
        let parse = |s: &str| request(&mut s.as_bytes(), &state);
        let body = r#"{"host":"example.org","port":443,"browser":"chromium"}"#;
        let msg = packet("chrome-extension://extensionid", body);
        let site = parse(&msg).ok().context("paired request")?;
        assert_eq!(state.query(&site), Answer::Offline);
        assert!(parse(&packet("moz-extension://test-id", body)).is_ok());
        for bad in [
            packet("https://example.org", body),
            msg.replace(ADDRESS, "external.example"),
            msg.replace("POST", "GET"),
            msg.replace("/v1/zone", "/v1/launch"),
            packet(
                "moz-extension://test",
                r#"{"host":"example.org/path","port":80}"#,
            ),
            packet(
                "moz-extension://test",
                r#"{"host":"example.org","port":80,"path":"launch"}"#,
            ),
            msg.replace(
                "Content-Length:",
                "Transfer-Encoding: chunked\r\nContent-Length:",
            ),
            msg.replace("Authorization:", "Authorization: bad\r\nAuthorization:"),
        ] {
            assert!(parse(&bad).is_err());
        }
        *state.key.lock().unwrap() = "b".repeat(64);
        assert_eq!(parse(&msg).err(), Some(401));
        Ok(())
    }

    #[test]
    fn pairing_code_is_persistent_until_reset() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("cv-pair-{:032x}", rand::random::<u128>()));
        fs::create_dir(&dir)?;
        let first = keyfile(&dir, false)?;
        assert_eq!(first.len(), 64);
        assert_eq!(keyfile(&dir, false)?, first);
        let next = keyfile(&dir, true)?;
        assert_ne!(next, first);
        assert_eq!(keyfile(&dir, false)?, next);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dir.join("browser-pairing.key"))?
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
