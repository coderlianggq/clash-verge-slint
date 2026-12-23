//! Blocking client for Mihomo's loopback HTTP controller. Call off the UI thread.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use url::{Host, Url};

#[derive(Clone)]
pub struct Client {
    pub endpoint: String,
    pub secret: String,
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_LINE: u64 = 256 * 1024;

// IgnoredAny is zero-sized. The dashboard only needs the array length, so
// even large rule sets need neither a Value tree nor storage for each rule.
fn count_rules(reader: impl Read) -> Result<usize> {
    #[derive(serde::Deserialize)]
    struct Rules {
        rules: Vec<serde::de::IgnoredAny>,
    }
    let result: Rules = serde_json::from_reader(BufReader::new(reader.take(32 * 1024 * 1024)))
        .context(tr!(
            "无法读取内核规则数量",
            "Could not read the core's rule count"
        ))?;
    Ok(result.rules.len())
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .redirects(0)
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout(Duration::from_secs(10))
            .max_idle_connections(4)
            .build()
    })
}

fn segment(name: &str) -> Result<String> {
    ensure!(
        !matches!(name, "" | "." | ".."),
        tr!("节点或代理组名称无效", "Invalid proxy or proxy group name")
    );
    let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    Ok(encoded.replace('+', "%20"))
}

fn check_status(status: u16) -> Result<()> {
    match status {
        200..=299 => Ok(()),
        401 | 403 => bail!(trf!(
            "控制器拒绝访问，请检查密钥 (HTTP {status})",
            "Controller access denied (HTTP {status}). Check the secret."
        )),
        300..=399 => bail!(trf!(
            "已拒绝控制器重定向 (HTTP {status})",
            "Blocked a controller redirect (HTTP {status})"
        )),
        504 => bail!(tr!("请求超时 (HTTP 504)", "Request timed out (HTTP 504)")),
        _ => bail!(trf!(
            "Mihomo 请求失败 (HTTP {status})",
            "Mihomo request failed (HTTP {status})"
        )),
    }
}

// Never include a raw diagnostic in the UI. Core logs can contain peer
// addresses, subscription URLs, paths and credentials.
fn tun_diagnostic(line: &str) -> Option<&'static str> {
    let text = line.to_ascii_lowercase();
    let text = text.strip_prefix("[error] ").unwrap_or(&text);
    if !text.starts_with("start tun listening error")
        && !text.starts_with("start tun listener error")
        && !text.starts_with("[tun]")
    {
        return None;
    }
    let mentions = |tokens: &[&str]| tokens.iter().any(|s| text.contains(*s));
    Some(
        if mentions(&[
            "access is denied",
            "access denied",
            "permission denied",
            "not permitted",
            "requires elevation",
            "privilege",
            "administrator",
            "0x00000005",
            "拒绝访问",
            "特权",
            "权限",
            "需要提升",
        ]) {
            tr!(
                "TUN 权限不足，请确认当前账号的管理员权限和虚拟网卡策略",
                "Insufficient TUN permissions. Check your administrator privileges and network adapter policies."
            )
        } else if mentions(&["dns", "域名解析"]) {
            tr!(
                "TUN 无法设置虚拟网卡 DNS，请检查 DNS 配置和系统策略",
                "Could not set DNS on the TUN adapter. Check the DNS configuration and system policies."
            )
        } else if mentions(&[
            "route",
            "routing",
            "gateway",
            "default interface",
            "路由",
            "网关",
        ]) {
            tr!(
                "TUN 无法配置路由，请检查默认网卡、网关及其他 VPN 的路由",
                "Could not configure TUN routes. Check the default adapter, gateway and other VPN routes."
            )
        } else if mentions(&[
            "already exists",
            "already in use",
            "resource busy",
            "already running",
            "open existing adapter",
            "0x000000b7",
            "已存在",
            "正在使用",
            "已被占用",
        ]) {
            tr!(
                "TUN 虚拟网卡已存在或被占用，请检查其他代理或 VPN 的虚拟网卡",
                "The TUN adapter already exists or is in use. Check adapters created by other proxies or VPNs."
            )
        } else if mentions(&[
            "wintun",
            "driver",
            "dll",
            "module could not be found",
            "驱动",
            "指定的模块",
        ]) {
            tr!(
                "无法加载 TUN 驱动，请检查 Wintun 驱动和系统安全策略",
                "Could not load the TUN driver. Check Wintun and your system security policies."
            )
        } else {
            tr!(
                "Mihomo 创建 TUN 虚拟网卡失败，请检查系统权限、驱动和内核日志",
                "Mihomo could not create the TUN adapter. Check system permissions, drivers and core logs."
            )
        },
    )
}

impl Client {
    // Resolve localhost ourselves. Never send a token to a DNS-resolved address.
    fn address(&self) -> Result<SocketAddr> {
        ensure!(
            !self.secret.chars().any(char::is_control),
            tr!(
                "控制器密钥含有无效字符",
                "The controller secret contains invalid characters"
            )
        );
        let endpoint = self.endpoint.trim();
        let endpoint = endpoint.strip_prefix("http://").unwrap_or(endpoint);
        ensure!(
            !endpoint.contains('@'),
            tr!(
                "控制器地址不能包含登录信息",
                "The controller address cannot contain login credentials"
            )
        );
        let url = Url::parse(&format!("http://{endpoint}"))
            .context(tr!("控制器地址无效", "Invalid controller address"))?;
        ensure!(
            url.path() == "/" && url.query().is_none() && url.fragment().is_none(),
            tr!(
                "控制器地址只需填写本机地址与端口",
                "Enter only the local controller address and port"
            )
        );
        let ip = match url.host() {
            Some(Host::Ipv4(ip)) if ip.is_loopback() => IpAddr::V4(ip),
            Some(Host::Ipv6(ip)) if ip.is_loopback() => IpAddr::V6(ip),
            Some(Host::Domain("localhost")) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            _ => bail!(tr!(
                "仅支持本机回环地址 127.0.0.1、localhost 或 [::1]",
                "Use a loopback address such as 127.0.0.1, localhost or [::1]"
            )),
        };
        let port = url
            .port_or_known_default()
            .context(tr!("控制器端口无效", "Invalid controller port"))?;
        ensure!(port != 0, tr!("控制器端口无效", "Invalid controller port"));
        Ok(SocketAddr::new(ip, port))
    }

    fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<ureq::Response> {
        self.request_timed(method, path, body, None)
    }

    fn request_timed(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<ureq::Response> {
        ensure!(
            path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains('\\')
                && !path.chars().any(char::is_control),
            tr!("控制器请求路径无效", "Invalid controller request path")
        );
        let url = format!("http://{}{path}", self.address()?);
        let mut req = agent().request(method, &url);
        if let Some(limit) = timeout {
            req = req.timeout(limit);
        }
        if !self.secret.is_empty() {
            req = req.set("Authorization", &format!("Bearer {}", self.secret));
        }
        let result = match body {
            Some(data) => req.send_json(data),
            None => req.call(),
        };
        // Do not show raw error bodies, URLs or headers. Core errors may contain secrets.
        let response = match result {
            Ok(resp) | Err(ureq::Error::Status(_, resp)) => resp,
            Err(ureq::Error::Transport(_)) => bail!(tr!(
                "无法连接 Mihomo，请检查内核状态与控制器端口",
                "Could not connect to Mihomo. Check the core status and controller port."
            )),
        };
        check_status(response.status())?;
        Ok(response)
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        let response = self.request("GET", path, None)?;
        let mut reader = BufReader::new(response.into_reader());
        // These endpoints never finish while the core runs. Sample a single record.
        if matches!(path.split('?').next(), Some("/traffic" | "/memory")) {
            let mut line = Vec::new();
            reader.take(MAX_LINE).read_until(b'\n', &mut line)?;
            return serde_json::from_slice(&line)
                .context(tr!("Mihomo 统计数据无效", "Invalid statistics from Mihomo"));
        }
        serde_json::from_reader(reader.by_ref().take(32 * 1024 * 1024)).context(tr!(
            "Mihomo 返回的数据无效或超过 32 MiB",
            "The response from Mihomo is invalid or exceeds 32 MiB"
        ))
    }

    pub fn rule_count(&self) -> Result<usize> {
        count_rules(self.request("GET", "/rules", None)?.into_reader())
    }

    pub fn put(&self, path: &str, data: Value) -> Result<()> {
        self.request("PUT", path, Some(data))?;
        Ok(())
    }

    pub fn patch(&self, path: &str, data: Value) -> Result<()> {
        self.request("PATCH", path, Some(data))?;
        Ok(())
    }

    pub fn delete(&self, path: &str) -> Result<()> {
        self.request("DELETE", path, None)?;
        Ok(())
    }

    pub fn update_provider(&self, rules: bool, name: &str) -> Result<()> {
        let area = if rules { "rules" } else { "proxies" };
        self.request(
            "PUT",
            &format!("/providers/{area}/{}", segment(name)?),
            None,
        )?;
        Ok(())
    }

    pub fn select(&self, group: &str, node: &str) -> Result<()> {
        self.put(
            &format!("/proxies/{}", segment(group)?),
            json!({ "name": node }),
        )
    }

    pub fn delay(&self, node: &str) -> Result<u64> {
        let path = format!(
            "/proxies/{}/delay?timeout=5000&url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204",
            segment(node)?
        );
        self.get(&path)?["delay"].as_u64().context(tr!(
            "未收到有效延迟",
            "No valid latency measurement received"
        ))
    }

    pub fn version(&self) -> Result<String> {
        self.get("/version")?["version"]
            .as_str()
            .map(str::to_owned)
            .context(tr!("未收到有效内核版本", "No valid core version received"))
    }

    pub fn set_mode(&self, mode: &str) -> Result<()> {
        let mode = mode.to_ascii_lowercase();
        ensure!(
            matches!(mode.as_str(), "rule" | "global" | "direct"),
            tr!("代理模式无效", "Invalid proxy mode")
        );
        self.patch("/configs", json!({ "mode": mode }))
    }

    pub fn set_tun(&self, enabled: bool) -> Result<()> {
        self.patch("/configs", json!({ "tun": { "enable": enabled } }))
    }

    #[cfg(any(test, unix))]
    pub fn prepare_tun(&self, payload: &str) -> Result<()> {
        ensure!(
            !payload.trim().is_empty(),
            tr!(
                "临时 TUN 配置不能为空",
                "The temporary TUN configuration cannot be empty"
            )
        );
        self.put("/configs?force=true", json!({ "payload": payload }))
            .context(tr!(
                "无法载入临时 TUN 配置，请检查 DNS 和路由设置",
                "Could not load the temporary TUN configuration. Check DNS and routing settings."
            ))
    }

    pub fn enable_tun_checked(&self) -> Result<()> {
        // A dedicated socket keeps only this attempt's logs. It is dropped on
        // all exits, including HTTP errors, with no background reader to join.
        let logs = self.open_log_stream()?;
        // Mihomo does not flush any headers until its first log entry. Give
        // the local listener a short opportunity to register the subscription.
        std::thread::sleep(Duration::from_millis(35));
        self.request_timed(
            "PATCH",
            "/configs",
            Some(json!({"tun": {"enable": true}})),
            Some(Duration::from_secs(20)),
        )?;
        // ReCreateTun can fail and still return 204. Require positive evidence.
        let actual = self.get("/configs").context(tr!(
            "未能读取内核的 TUN 状态",
            "Could not read the core's TUN status"
        ))?;
        if actual["tun"]["enable"].as_bool() == Some(true) {
            return Ok(());
        }
        let mut diagnostic = None;
        let until = std::time::Instant::now() + Duration::from_millis(450);
        logs.set_read_timeout(Some(Duration::from_millis(100)))?;
        let _ = self.read_logs(
            logs,
            || std::time::Instant::now() >= until,
            |line| {
                if line.starts_with("[error] ") {
                    diagnostic = tun_diagnostic(&line);
                }
                diagnostic.is_some()
            },
        );
        bail!(
            "{}",
            diagnostic.unwrap_or(tr!("内核未开启 TUN，请检查管理员权限、虚拟网卡及内核日志", "The core did not enable TUN. Check administrator privileges, the virtual adapter and core logs."))
        )
    }

    pub fn reload(&self, path: &Path) -> Result<()> {
        ensure!(
            path.is_absolute(),
            tr!(
                "请使用配置文件的绝对路径",
                "Use an absolute path to the configuration file"
            )
        );
        let path = path.to_str().context(tr!(
            "配置路径不是有效的 UTF-8",
            "The configuration path is not valid UTF-8"
        ))?;
        self.put("/configs?force=true", json!({ "path": path }))
            .context(tr!(
                "无法重载，请检查配置内容及内核允许的路径",
                "Reload failed. Check the configuration and the paths the core can access."
            ))
    }

    pub fn stream_logs(&self, stop: &AtomicBool, mut on_line: impl FnMut(String)) -> Result<()> {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        self.read_logs(
            self.open_log_stream()?,
            || stop.load(Ordering::Acquire),
            |line| {
                on_line(line);
                false
            },
        )
    }

    fn open_log_stream(&self) -> Result<TcpStream> {
        let addr = self.address()?;
        let mut socket = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).context(tr!(
            "无法连接 Mihomo 日志接口",
            "Could not connect to the Mihomo log stream"
        ))?;
        socket.set_write_timeout(Some(CONNECT_TIMEOUT))?;
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        // Go may hold even the headers until the first log. Poll the same socket
        // across idle periods instead of leaking a new subscription on each timeout.
        // HTTP/1.0 with Connection: close gives a plain, unchunked NDJSON stream.
        let mut request =
            format!("GET /logs?level=info HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\n");
        if !self.secret.is_empty() {
            request.push_str(&format!("Authorization: Bearer {}\r\n", self.secret));
        }
        request.push_str("\r\n");
        socket.write_all(request.as_bytes())?;
        Ok(socket)
    }

    fn read_logs(
        &self,
        socket: TcpStream,
        stop: impl Fn() -> bool,
        mut on_line: impl FnMut(String) -> bool,
    ) -> Result<()> {
        let mut reader = BufReader::new(socket);
        let mut line = Vec::new();
        let mut status_seen = false;
        let mut in_body = false;
        while !stop() {
            let remaining = MAX_LINE - line.len() as u64;
            ensure!(
                remaining > 0,
                tr!("日志单行超过大小限制", "A log line exceeds the size limit")
            );
            match reader.by_ref().take(remaining).read_until(b'\n', &mut line) {
                Ok(0) => break,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
                Ok(_) => {}
            }
            ensure!(
                line.ends_with(b"\n"),
                tr!(
                    "日志行过长或连接中断",
                    "Log line too long or connection interrupted"
                )
            );
            if !status_seen {
                let status = std::str::from_utf8(&line)?
                    .split_whitespace()
                    .nth(1)
                    .context(tr!(
                        "日志接口未返回 HTTP 状态",
                        "The log endpoint returned no HTTP status"
                    ))?
                    .parse::<u16>()?;
                check_status(status)?;
                status_seen = true;
            } else if !in_body {
                in_body = line == b"\r\n" || line == b"\n";
            } else if let Ok(event) = serde_json::from_slice::<Value>(&line) {
                if let Some(payload) = event["payload"].as_str() {
                    let level = event["type"].as_str().unwrap_or("info");
                    let mut text = format!("[{level}] {payload}");
                    if !self.secret.is_empty() && text.contains(&self.secret) {
                        text = text.replace(&self.secret, "***");
                    }
                    if on_line(text) {
                        break;
                    }
                }
            }
            line.clear();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn client(endpoint: &str) -> Client {
        Client {
            endpoint: endpoint.into(),
            secret: "test-token".into(),
        }
    }

    #[test]
    fn counts_rules_without_materializing_payloads() {
        let body = br#"{"rules":[{"payload":"a,b"}, {"payload":[1,2,3]}],"other":[]}"#;
        assert_eq!(count_rules(body.as_slice()).unwrap(), 2);
        assert_eq!(count_rules(br#"{"rules":[]}"#.as_slice()).unwrap(), 0);
        assert!(count_rules(br#"{"rules":{}}"#.as_slice()).is_err());
        assert!(count_rules(br#"{}"#.as_slice()).is_err());
    }

    #[test]
    fn loopback_only() {
        for host in ["http://127.0.0.1:9090", "localhost:9090/", "[::1]:9090"] {
            assert!(client(host).address().unwrap().ip().is_loopback());
        }
        for host in [
            "0.0.0.0:9090",
            "example.org",
            "http://127.0.0.1@host",
            "[::]",
            "127.0.0.1:0",
        ] {
            assert!(client(host).address().is_err());
        }
        let mut c = client("localhost:9090");
        c.secret.push_str("\r\nHost: invalid");
        assert!(c.address().is_err());
    }

    #[test]
    fn escapes_proxy_names_as_one_path_segment() {
        assert_eq!(segment("组 /+?#%").unwrap(), "%E7%BB%84%20%2F%2B%3F%23%25");
        assert!(segment("..").is_err());
    }

    fn read_request(socket: &TcpStream) -> String {
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(socket);
        let mut request = String::new();
        while !request.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut request).unwrap() > 0);
        }
        let len = request
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<u64>().unwrap())
            })
            .unwrap_or(0);
        reader.take(len).read_to_string(&mut request).unwrap();
        request
    }

    fn mock(response: &'static str) -> (Client, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let c = client(&listener.local_addr().unwrap().to_string());
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let request = read_request(&socket);
            socket.write_all(response.as_bytes()).unwrap();
            request
        });
        (c, server)
    }

    #[test]
    fn tun_payload_is_inline_and_does_not_use_a_file_path() {
        let (c, server) = mock("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        let data = "tun: {enable: false}\ndns: {enable: true}\n";
        c.prepare_tun(data).unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("PUT /configs?force=true "));
        let body = request.split_once("\r\n\r\n").unwrap().1;
        assert_eq!(
            serde_json::from_str::<Value>(body).unwrap(),
            json!({"payload":data})
        );
    }

    fn tun_attempt(state: Option<bool>) -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let c = client(&listener.local_addr().unwrap().to_string());
        let server = thread::spawn(move || {
            let (mut logs, _) = listener.accept().unwrap();
            assert!(read_request(&logs).starts_with("GET /logs?level=info "));
            let (mut patch, _) = listener.accept().unwrap();
            let request = read_request(&patch);
            assert!(request.starts_with("PATCH /configs "));
            assert!(request.ends_with(r#"{"tun":{"enable":true}}"#));
            if state == Some(false) {
                logs.write_all(concat!(
                    "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n",
                    "{\"type\":\"error\",\"payload\":\"unrelated DNS problem\"}\n",
                    "{\"type\":\"error\",\"payload\":\"Start TUN listening error: Access is denied. test-token private-host\"}\n"
                ).as_bytes()).unwrap();
            }
            patch
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
            drop(patch);
            let (mut get, _) = listener.accept().unwrap();
            assert!(read_request(&get).starts_with("GET /configs "));
            if let Some(enabled) = state {
                let body = json!({"tun":{"enable":enabled}}).to_string();
                write!(
                    get,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            drop(get); // Simulate a dropped controller connection if state is None.
            match logs.read(&mut [0; 1]) {
                Ok(0) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                    ) => {}
                other => panic!("temporary log connection still open: {other:?}"),
            }
        });
        let status = c.enable_tun_checked();
        server.join().unwrap();
        status
    }

    #[test]
    fn tun_204_but_disabled_gives_redacted_diagnostic() {
        let message = format!("{:#}", tun_attempt(Some(false)).unwrap_err());
        assert!(message.contains("管理员"));
        assert!(!message.contains("test-token") && !message.contains("private-host"));
    }

    #[test]
    fn tun_requires_positive_readback_and_closes_idle_log_stream() {
        tun_attempt(Some(true)).unwrap();
        assert!(tun_attempt(None).is_err());
    }

    #[test]
    fn tun_diagnostics_classify_only_relevant_events() {
        for (detail, category) in [
            ("Wintun.dll not found", "驱动"),
            ("adapter already exists", "被占用"),
            ("set ipv4 dns", "DNS"),
            ("set route failed", "路由"),
            ("unknown", "创建 TUN"),
        ] {
            let line = format!("Start TUN listening error: {detail}");
            assert!(tun_diagnostic(&line).unwrap().contains(category));
        }
        assert!(tun_diagnostic("[error] DNS lookup failed").is_none());
    }

    #[test]
    fn selector_uses_bearer_json_and_accepts_empty_reply() {
        let (c, server) = mock("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        c.select("A /B", "Tokyo").unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("PUT /proxies/A%20%2FB "));
        assert!(request.contains("Authorization: Bearer test-token\r\n"));
        assert!(request.ends_with(r#"{"name":"Tokyo"}"#));
    }

    #[test]
    fn redirects_rejected_without_exposing_token() {
        let (c, server) =
            mock("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/test-token\r\n\r\n");
        let error = c.version().unwrap_err().to_string();
        assert!(error.contains("302") && !error.contains("test-token"));
        server.join().unwrap();
    }

    #[test]
    fn ndjson_cancellation_and_redaction() {
        let (c, server) = mock(concat!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n",
            "{\"type\":\"info\",\"payload\":\"hello test-token\"}\n",
            "{\"type\":\"info\",\"payload\":\"ignored\"}\n"
        ));
        let stop = AtomicBool::new(false);
        let mut lines = Vec::new();
        c.stream_logs(&stop, |line| {
            lines.push(line);
            stop.store(true, Ordering::Release);
        })
        .unwrap();
        assert_eq!(lines, ["[info] hello ***"]);
        server.join().unwrap();
    }
}
