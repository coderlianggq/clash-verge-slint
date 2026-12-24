//! Blocking, opt-in dashboard requests. No background work, direct fallback,
//! cross-origin redirects, cookie jar, local target DNS lookup or persistent cache.
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;
use std::io::{self, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};
use url::{Host, Url};

// One provider from Clash Verge Rev's src/services/api.ts. No retry through
// other providers: only this service observes the egress of an IP lookup.
const GEO_URL: &str = "https://api.ip.sb/geoip";
const MAX_BODY: u64 = 32 * 1024;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct IpInfo {
    pub ip: String,
    pub country: String,
    pub code: String,
    pub asn: String,
    pub isp: String,
    pub org: String,
    pub location: String,
    pub timezone: String,
    pub coordinates: String,
}

fn proxy_resolver(port: u16) -> impl Fn(&str) -> io::Result<Vec<SocketAddr>> {
    let proxy = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let expected = proxy.to_string();
    // ureq 2 resolves the proxy endpoint for CONNECT. Fail closed if it ever
    // tries to resolve the destination instead, even after a library change.
    move |host| {
        if host == expected {
            Ok(vec![proxy])
        } else {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
}

fn get(port: u16, url: &str) -> Result<ureq::Response> {
    routed_get(port, url, None)
}

fn routed_get(
    port: u16,
    url: &str,
    probe: Option<(String, std::sync::Arc<crate::zones::VerifiedTls>)>,
) -> Result<ureq::Response> {
    ensure!(
        port != 0,
        tr!(
            "请先启动内核并检查混合端口",
            "Start the core and check the mixed port."
        )
    );
    let mut builder = ureq::AgentBuilder::new();
    let address = if let Some((tag, tls)) = probe {
        builder = builder.tls_connector(tls);
        format!("http://{tag}:lookup@127.0.0.1:{port}")
    } else {
        format!("http://127.0.0.1:{port}")
    };
    let proxy = ureq::Proxy::new(address)
        .map_err(|_| anyhow!(tr!("混合端口无效", "Invalid mixed port.")))?;
    let agent = builder
        .try_proxy_from_env(false)
        .proxy(proxy)
        .resolver(proxy_resolver(port))
        .https_only(true)
        .redirects(0)
        .timeout_connect(Duration::from_secs(2))
        .timeout(Duration::from_secs(8))
        .max_idle_connections(0)
        .user_agent("VergeSlint")
        .build();
    let response = agent
        .get(url)
        .set("Accept-Encoding", "identity")
        .set("Connection", "close")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(429, _) => anyhow!(tr!(
                "请求过于频繁，请稍后再试",
                "Too many requests. Try again later."
            )),
            ureq::Error::Status(status, _) => anyhow!(trf!(
                "服务返回 HTTP {status}",
                "The service returned HTTP {status}."
            )),
            ureq::Error::Transport(_) => {
                anyhow!(tr!(
                    "无法通过 Mihomo 访问，请检查内核、网络及当前节点",
                    "Could not connect through Mihomo. Check the core, network and selected node."
                ))
            }
        })?;
    check_status(response.status())?;
    Ok(response)
}

fn check_status(status: u16) -> Result<()> {
    match status {
        200..=299 => Ok(()),
        300..=399 => bail!(tr!(
            "站点要求重定向，请填写最终 HTTPS 地址",
            "This site redirects. Enter its final HTTPS URL."
        )),
        status => bail!(trf!(
            "服务返回 HTTP {status}",
            "The service returned HTTP {status}."
        )),
    }
}

fn display(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(96)
        .collect()
}

fn parse_ip(reader: impl Read) -> Result<IpInfo> {
    let mut data = Vec::new();
    reader
        .take(MAX_BODY + 1)
        .read_to_end(&mut data)
        .map_err(|_| anyhow!(tr!("读取 IP 信息失败", "Could not read IP information.")))?;
    ensure!(
        data.len() as u64 <= MAX_BODY,
        tr!("IP 检测响应过大", "The IP lookup response is too large.")
    );
    let raw: Value = serde_json::from_slice(&data).map_err(|_| {
        anyhow!(tr!(
            "IP 检测服务返回了无效数据",
            "The IP lookup returned invalid data."
        ))
    })?;
    let addr = raw["ip"]
        .as_str()
        .and_then(|s| s.parse::<IpAddr>().ok())
        .context(tr!(
            "IP 检测服务没有返回有效的 IP 地址",
            "The IP lookup returned an invalid address."
        ))?
        .to_canonical();
    ensure!(
        !addr.is_loopback() && !addr.is_unspecified() && !addr.is_multicast(),
        tr!(
            "IP 检测服务没有返回有效的出口地址",
            "The service returned an invalid exit address."
        )
    );
    let mut code = display(&raw["country_code"]).to_ascii_uppercase();
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        code.clear();
    }
    let asn = raw["asn"]
        .as_u64()
        .or_else(|| {
            let s = raw["asn"].as_str()?.trim();
            s.strip_prefix("AS").unwrap_or(s).parse().ok()
        })
        .filter(|n| (1..=u32::MAX as u64).contains(n))
        .map(|n| format!("AS{n}"))
        .unwrap_or_default();
    let mut region = display(&raw["region"]);
    let city = display(&raw["city"]);
    if !city.is_empty() && city != region {
        if !region.is_empty() {
            region.push_str(" · ");
        }
        region.push_str(&city);
    }
    let coordinates = match (raw["latitude"].as_f64(), raw["longitude"].as_f64()) {
        (Some(lat), Some(lon)) if lat.abs() <= 90.0 && lon.abs() <= 180.0 => {
            format!("{lat:.4}, {lon:.4}")
        }
        _ => String::new(),
    };
    let mut org = display(&raw["asn_organization"]);
    if org.is_empty() {
        org = display(&raw["organization"]);
    }
    Ok(IpInfo {
        ip: addr.to_string(),
        country: display(&raw["country"]),
        code,
        asn,
        isp: display(&raw["isp"]),
        org,
        location: region,
        timezone: display(&raw["timezone"]),
        coordinates,
    })
}

pub fn routed_zone(
    port: u16,
    tag: String,
    tls: std::sync::Arc<crate::zones::VerifiedTls>,
) -> Result<String> {
    let res = routed_get(port, GEO_URL, Some((tag, tls)))?;
    Ok(parse_ip(res.into_reader())?.timezone)
}

pub fn ip_info(port: u16) -> Result<IpInfo> {
    parse_ip(get(port, GEO_URL)?.into_reader())
}

// Validate literal input without resolving arbitrary names outside Mihomo.
// Routing (including any DIRECT rules) and DNS are controlled by its profile.
fn public_domain(host: &str) -> bool {
    if host.len() > 253
        || !host.contains('.')
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return false;
    }
    let tld = host.rsplit('.').next().unwrap_or("");
    if !(tld.starts_with("xn--")
        || (tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic())))
    {
        return false;
    }
    ![
        "localhost",
        "local",
        "localdomain",
        "lan",
        "intranet",
        "private",
        "internal",
        "home",
        "corp",
        "arpa",
        "onion",
        "example",
        "test",
        "invalid",
        "localhost.localdomain",
        "localtest.me",
        "lvh.me",
        "nip.io",
        "sslip.io",
    ]
    .iter()
    .any(|suffix| host == *suffix || host.strip_suffix(*suffix).is_some_and(|s| s.ends_with('.')))
}

pub fn normalize_site(input: &str) -> Result<(String, String)> {
    let input = input.trim();
    ensure!(
        !input.is_empty() && input.len() <= 512,
        tr!("请输入域名或 HTTPS 网址", "Enter a domain or an HTTPS URL.")
    );
    ensure!(
        !input.contains(['@', '?', '#', '\\', '%', ';', '='])
            && !input.chars().any(|c| c.is_control() || c.is_whitespace()),
        tr!(
            "测试地址不能包含账号、查询参数、片段或特殊转义字符",
            "Remove credentials, query parameters, fragments and escapes from the URL."
        )
    );
    let absolute = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let (_, authority) = absolute
        .split_once("://")
        .context(tr!("网址格式无效", "Invalid URL."))?;
    ensure!(
        !authority.starts_with('/') && !authority.contains("://"),
        tr!("网址格式无效", "Invalid URL.")
    );
    let url = Url::parse(&absolute).map_err(|_| anyhow!(tr!("网址格式无效", "Invalid URL.")))?;
    ensure!(
        url.scheme() == "https" && url.port().is_none(),
        tr!("仅支持 HTTPS 默认端口", "Use the standard HTTPS port.")
    );
    // A normalized address can be saved and reused. Do not silently introduce
    // encoded paths that would fail our own validation on the next invocation.
    ensure!(
        !url.path().contains('%'),
        tr!(
            "请使用域名或不含转义字符的 HTTPS 路径",
            "Enter a domain or an HTTPS path without escape sequences."
        )
    );
    let Some(Host::Domain(host)) = url.host() else {
        bail!(tr!(
            "请输入公网域名，不能使用 IP 地址",
            "Enter a public domain name instead of an IP address."
        ));
    };
    ensure!(
        public_domain(host),
        tr!("请输入有效的公网域名", "Enter a valid public domain name.")
    );
    let name = match host.strip_prefix("www.").unwrap_or(host) {
        "apple.com" => "Apple",
        "github.com" => "GitHub",
        "google.com" => "Google",
        "youtube.com" => "YouTube",
        other => other,
    };
    Ok((name.to_owned(), url.to_string()))
}

/// Wall time until successful HTTPS response headers, including the local
/// CONNECT and TLS handshakes. The page body is neither parsed nor retained.
pub fn test_site(port: u16, url: &str) -> Result<u64> {
    let (_, url) = normalize_site(url)?;
    let start = Instant::now();
    let _response = get(port, &url)?;
    Ok((start.elapsed().as_millis() as u64).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_site_names_and_https_paths_are_canonical() -> Result<()> {
        assert_eq!(
            normalize_site(" GitHub.COM ")?,
            ("GitHub".to_owned(), "https://github.com/".to_owned())
        );
        assert_eq!(
            normalize_site("https://www.google.com:443/generate_204")?,
            (
                "Google".to_owned(),
                "https://www.google.com/generate_204".to_owned()
            )
        );
        assert_eq!(normalize_site("docs.rs")?.0, "docs.rs");
        assert_eq!(
            normalize_site("https://例子.中国/")?.0,
            "xn--fsqu00a.xn--fiqs8s"
        );
        Ok(())
    }

    #[test]
    fn local_addresses_redirect_parameters_and_credentials_are_rejected() {
        for input in [
            "http://github.com",
            "file:///etc/hosts",
            "https://localhost:443",
            "api.local",
            "node.lan",
            "host.internal",
            "x.home.arpa",
            "127.0.0.1",
            "127.0.1",
            "0x7f000001",
            "https://[::1]",
            "169.254.169.254",
            "127-0-0-1.sslip.io",
            "localhost.",
            "https://token@site.org",
            "https://site.org?token=sensitive",
            "site.org/#secret",
            "site.org:123",
            "https:///site.org",
            "https://.bad.org",
            "bad..org",
            "site.org/%2e%2e",
            "site.org\\other",
            "site.org\nexample.org",
        ] {
            assert!(
                normalize_site(input).is_err(),
                "unexpected accepted input: {input}"
            );
        }
    }

    #[test]
    fn transport_permits_only_the_chosen_mixed_port() {
        let resolve = proxy_resolver(17890);
        assert_eq!(
            resolve("127.0.0.1:17890").unwrap(),
            vec![SocketAddr::from((Ipv4Addr::LOCALHOST, 17890))]
        );
        assert!(resolve("127.0.0.1:7890").is_err());
        assert!(resolve("api.ip.sb:443").is_err());
        assert!(ip_info(0).is_err());
        assert!(test_site(0, "github.com").is_err());
        assert!(check_status(204).is_ok());
        for status in [301, 302, 307, 308, 400, 502] {
            assert!(check_status(status).is_err());
        }
    }

    #[test]
    fn parse_geoip_and_avoid_synthetic_values() -> Result<()> {
        let info = parse_ip(
            br#"{
          "ip":"203.0.113.10", "country_code":"us", "country":"United States",
          "asn":64500, "isp":"Example ISP", "asn_organization":"Example ASN",
          "region":"New York", "city":"New York", "timezone":"America/New_York",
          "latitude":40.7126, "longitude":-74.0066
        }"#
            .as_slice(),
        )?;
        assert_eq!(info.ip, "203.0.113.10");
        assert_eq!(info.code, "US");
        assert_eq!(info.location, "New York");
        assert_eq!(info.asn, "AS64500");
        assert_eq!(info.org, "Example ASN");
        assert_eq!(info.isp, "Example ISP");
        assert_eq!(info.timezone, "America/New_York");
        assert_eq!(info.country, "United States");
        assert_eq!(info.coordinates, "40.7126, -74.0066");
        let sparse = parse_ip(br#"{"ip":"2001:db8::1"}"#.as_slice())?;
        assert!(sparse.coordinates.is_empty() && sparse.asn.is_empty());
        assert!(parse_ip(io::repeat(0)).is_err());
        assert!(parse_ip(br#"{"ip":"not-an-ip"}"#.as_slice()).is_err());
        Ok(())
    }
}
