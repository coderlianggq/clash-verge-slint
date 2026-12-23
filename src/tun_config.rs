//! Common TUN preflight. Build a temporary controller payload from the last
//! validated runtime, leaving the original available for rollback and shutdown.
use anyhow::{Result, anyhow, bail};
use serde_yaml::{Mapping, Value};

fn section(root: &mut Mapping, key: &str) -> Result<Mapping> {
    match root.remove(key) {
        Some(Value::Mapping(map)) => Ok(map),
        None | Some(Value::Null) => Ok(Mapping::new()),
        _ => bail!(trf!(
            "运行配置中的 {key} 必须是映射",
            "The {key} field in the runtime configuration must be a mapping"
        )),
    }
}

fn unset(map: &Mapping, key: &str) -> bool {
    match map.get(key) {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(Value::Sequence(values)) => values.is_empty(),
        _ => false,
    }
}

// Mihomo v1.19.35 dispatches intercepted DNS to its internal DNS service.
// Without this service a hijacked request gets SERVFAIL. No public bind is needed.
fn enable_dns(root: &mut Mapping) -> Result<()> {
    let mut dns = section(root, "dns")?;
    dns.remove("listen");
    dns.insert("enable".into(), true.into());
    // Omission uses the core's configured defaults. An explicit empty list
    // instead fails validation. Do not replace a working custom resolver.
    for key in ["nameserver", "default-nameserver"] {
        if unset(&dns, key) {
            dns.remove(key);
        }
    }
    if unset(&dns, "enhanced-mode") {
        dns.insert("enhanced-mode".into(), "fake-ip".into());
    }
    if dns.get("enhanced-mode").and_then(Value::as_str) == Some("fake-ip") {
        if unset(&dns, "fake-ip-range") {
            dns.insert("fake-ip-range".into(), "198.18.0.1/16".into());
        }
        if unset(&dns, "ipv6") {
            let ipv6 = root.get("ipv6").and_then(Value::as_bool).unwrap_or(false);
            dns.insert("ipv6".into(), ipv6.into());
        }
        if dns.get("ipv6").and_then(Value::as_bool) == Some(true) && unset(&dns, "fake-ip-range6") {
            dns.insert("fake-ip-range6".into(), "2001:2::0/64".into());
        }
    }
    root.insert("dns".into(), Value::Mapping(dns));
    Ok(())
}

pub fn prepare(runtime: &str, mode: &str) -> Result<String> {
    // Never propagate serde errors containing a line from a subscription.
    let mut root: Mapping = serde_yaml::from_str(runtime).map_err(|_| {
        anyhow!(tr!(
            "无法读取当前运行配置，请先重载配置",
            "Could not read the active configuration. Reload the profile first."
        ))
    })?;
    let mode = mode.trim().to_ascii_lowercase();
    if matches!(mode.as_str(), "rule" | "direct" | "global") {
        root.insert("mode".into(), mode.into());
    }
    enable_dns(&mut root)?;
    let mut tun = section(&mut root, "tun")?;
    // Activate only after the staged settings have been read back.
    tun.insert("enable".into(), false.into());
    tun.insert("device".into(), "VergeSlint".into());
    tun.insert("auto-route".into(), true.into());
    tun.insert("auto-detect-interface".into(), true.into());
    if unset(&tun, "dns-hijack") {
        tun.insert("dns-hijack".into(), Value::Sequence(vec!["any:53".into()]));
    }
    root.insert("tun".into(), Value::Mapping(tun));
    serde_yaml::to_string(&root).map_err(|_| {
        anyhow!(tr!(
            "无法生成临时 TUN 配置",
            "Could not generate the temporary TUN configuration"
        ))
    })
}

/// Check that Mihomo staged the routing options without activating TUN.
#[cfg(any(windows, test))]
pub fn verify(view: &serde_json::Value) -> Result<()> {
    let tun = &view["tun"];
    if tun["enable"].as_bool() != Some(false)
        || tun["auto-route"].as_bool() != Some(true)
        || tun["auto-detect-interface"].as_bool() != Some(true)
    {
        bail!(tr!(
            "内核未载入预期的虚拟网卡设置，已取消开启 TUN",
            "The core did not load the expected adapter settings. TUN remains off."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_requires_disabled_tun_and_both_auto_options() {
        let readback = serde_json::json!({"tun":{
            "enable":false,"auto-route":true,"auto-detect-interface":true,
            "strict-route":true}});
        assert!(verify(&readback).is_ok());
        for field in ["enable", "auto-route", "auto-detect-interface"] {
            let mut invalid = readback.clone();
            invalid["tun"][field] = (field == "enable").into();
            assert!(verify(&invalid).is_err());
            invalid["tun"][field] = serde_json::Value::Null;
            assert!(verify(&invalid).is_err());
        }
    }

    #[test]
    fn missing_and_disabled_dns_are_prepared_without_turning_on_tun() -> Result<()> {
        for source in [
            "proxies: []",
            "dns: {enable: false, nameserver: [], default-nameserver: [], listen: '0.0.0.0:53'}",
            include_str!("../examples/local.yaml"),
        ] {
            let cfg: Value = serde_yaml::from_str(&prepare(source, "rule")?)?;
            assert_eq!(cfg["dns"]["enable"], true);
            assert_eq!(cfg["dns"]["enhanced-mode"], "fake-ip");
            assert_eq!(cfg["dns"]["fake-ip-range"], "198.18.0.1/16");
            for key in ["listen", "nameserver", "default-nameserver"] {
                assert!(cfg["dns"].get(key).is_none());
            }
            assert_eq!(cfg["tun"]["enable"], false);
            assert_eq!(cfg["tun"]["auto-route"], true);
            assert_eq!(cfg["tun"]["auto-detect-interface"], true);
            assert_eq!(cfg["tun"]["dns-hijack"][0], "any:53");
            assert!(cfg["tun"].get("strict-route").is_none());
            assert!(cfg["tun"].get("route-exclude-address").is_none());
        }
        Ok(())
    }

    #[test]
    fn preserves_custom_resolvers_credentials_and_current_mode() -> Result<()> {
        let source = r#"
mode: direct
secret: test-secret
external-controller: 127.0.0.1:19090
mixed-port: 18080
dns:
  enable: true
  enhanced-mode: redir-host
  listen: '127.0.0.1:53'
  nameserver: ['127.0.0.1:5555']
  nameserver-policy: {example.test: 192.0.2.1}
tun:
  enable: true
  strict-route: true
  auto-route: false
  auto-detect-interface: false
  dns-hijack: ['192.0.2.1:53']
"#;
        let cfg: Value = serde_yaml::from_str(&prepare(source, "Global")?)?;
        assert_eq!(cfg["mode"], "global");
        assert_eq!(cfg["secret"], "test-secret");
        assert_eq!(cfg["external-controller"], "127.0.0.1:19090");
        assert_eq!(cfg["mixed-port"], 18080);
        assert_eq!(cfg["dns"]["enhanced-mode"], "redir-host");
        assert_eq!(cfg["dns"]["nameserver"][0], "127.0.0.1:5555");
        assert_eq!(cfg["dns"]["nameserver-policy"]["example.test"], "192.0.2.1");
        assert!(cfg["dns"].get("listen").is_none());
        assert!(cfg["dns"].get("fake-ip-range").is_none());
        assert_eq!(cfg["tun"]["enable"], false);
        assert_eq!(cfg["tun"]["auto-route"], true);
        assert_eq!(cfg["tun"]["auto-detect-interface"], true);
        assert_eq!(cfg["tun"]["strict-route"], true);
        assert_eq!(cfg["tun"]["dns-hijack"][0], "192.0.2.1:53");
        Ok(())
    }

    #[test]
    fn preserves_profile_route_fields_across_repeated_preparation() -> Result<()> {
        let source = r#"
ipv6: true
tun:
  strict-route: true
  route-exclude-address: [10.0.0.0/8]
  inet4-route-exclude-address: [192.168.0.0/16]
  inet6-route-exclude-address: ['fd00::/8']
  route-exclude-address-set: [local]
"#;
        let original: Value = serde_yaml::from_str(source)?;
        let once = prepare(source, "rule")?;
        let cfg: Value = serde_yaml::from_str(&prepare(&once, "rule")?)?;
        assert_eq!(cfg["dns"]["fake-ip-range6"], "2001:2::0/64");
        for key in [
            "strict-route",
            "route-exclude-address",
            "inet4-route-exclude-address",
            "inet6-route-exclude-address",
            "route-exclude-address-set",
        ] {
            assert_eq!(cfg["tun"][key], original["tun"][key]);
        }
        Ok(())
    }

    #[test]
    fn malformed_yaml_and_sections_fail_without_echoing_config() {
        for source in [
            "secret: [hidden-token",
            "tun: hidden-token",
            "dns: hidden-token",
        ] {
            let err = prepare(source, "rule").unwrap_err();
            assert!(!format!("{err:#}").contains("hidden-token"));
        }
    }
}
