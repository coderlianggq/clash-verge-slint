//! Isolated profile copies. The original file or subscription is read only on import/update.
//! Only the generated runtime document owns local ports, authentication and listeners.
use anyhow::{Context, Result, anyhow, bail, ensure};
use clash_verge_subscription::{decode_subscription, decode_subscription_link};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use url::Url;

const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub source: String,
    pub updated: u64,
}

// Subscription URLs frequently carry credentials in the path, not only the query.
impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Profile")
            .field("id", &self.id)
            .field("updated", &self.updated)
            .finish_non_exhaustive()
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn path(dir: &Path, id: &str) -> PathBuf {
    let safe_id = if valid_id(id) { id } else { "invalid" };
    dir.join("profiles").join(format!("{safe_id}.yaml"))
}

fn store(dir: &Path) -> Result<PathBuf> {
    let folder = dir.join("profiles");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&folder).context(tr!(
        "无法创建配置目录",
        "Could not create the profiles folder"
    ))?;
    ensure!(
        folder.symlink_metadata()?.is_dir(),
        tr!(
            "配置目录不能是链接",
            "The profiles folder cannot be a symbolic link"
        )
    );
    Ok(folder)
}

// Create under a fresh name in the destination directory. Both profile metadata
// and YAML can contain tokens. Never truncate the valid copy on a failed write.
pub(crate) fn write_private(file: &Path, data: &[u8]) -> Result<()> {
    let temp = file.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut out = opts.open(&temp).context(tr!(
        "无法创建临时配置",
        "Could not create the temporary profile"
    ))?;
    let result = (|| -> std::io::Result<()> {
        out.write_all(data)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&temp, file)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.context(tr!("写入配置失败", "Could not write the profile"))
}

fn profile(dir: &Path, id: &str) -> Result<Profile> {
    ensure!(valid_id(id), tr!("配置编号无效", "Invalid profile ID"));
    let file = path(dir, id);
    let meta = file.with_extension("json");
    let info = file
        .symlink_metadata()
        .context(tr!("找不到对应的配置文件", "Profile file not found"))?;
    ensure!(
        info.is_file() && meta.symlink_metadata()?.is_file(),
        tr!("配置必须是普通文件", "The profile must be a regular file")
    );
    let mut p: Profile = serde_json::from_reader(File::open(meta)?.take(65536))
        .map_err(|_| anyhow!(tr!("配置记录损坏", "The profile record is corrupted")))?;
    ensure!(p.id == id, tr!("配置编号不一致", "Profile ID mismatch"));
    // The file's replacement time is authoritative for edits as well as network refreshes.
    p.updated = info.modified()?.duration_since(UNIX_EPOCH)?.as_secs();
    Ok(p)
}

pub fn list(dir: &Path) -> Result<Vec<Profile>> {
    let mut items = Vec::new();
    for entry in fs::read_dir(store(dir)?)? {
        let file = entry?.path();
        if file.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Some(id) = file
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| valid_id(s))
        {
            items.push(profile(dir, id)?);
        }
    }
    items.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
    Ok(items)
}

fn read_bounded(reader: impl Read) -> Result<String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow!(tr!("读取配置内容失败", "Could not read the profile")))?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        tr!("配置超过 4 MiB 限制", "The profile exceeds the 4 MiB limit")
    );
    String::from_utf8(bytes).map_err(|_| {
        anyhow!(tr!(
            "配置必须使用 UTF-8 编码",
            "The profile must use UTF-8 encoding"
        ))
    })
}

fn parse(body: &str) -> Result<Value> {
    ensure!(
        body.len() <= MAX_BYTES,
        tr!("配置超过 4 MiB 限制", "The profile exceeds the 4 MiB limit")
    );
    let mut value: Value =
        serde_yaml::from_str(body.trim_start_matches('\u{feff}')).map_err(|err| {
            match err.location() {
                Some(loc) => anyhow!(trf!(
                    "YAML 格式有误，第 {} 行第 {} 列",
                    "Invalid YAML at line {}, column {}",
                    loc.line(),
                    loc.column()
                )),
                None => anyhow!(tr!("YAML 格式有误", "Invalid YAML")),
            }
        })?;
    value
        .apply_merge()
        .map_err(|_| anyhow!(tr!("YAML 合并字段有误", "Invalid YAML merge key")))?;
    let map = value.as_mapping().context(tr!(
        "需要 Clash / Mihomo YAML 配置",
        "A Clash or Mihomo YAML profile is required"
    ))?;
    ensure!(
        map.get("proxies").is_some_and(Value::is_sequence)
            || map.get("proxy-providers").is_some_and(Value::is_mapping)
            || map.get("rules").is_some_and(Value::is_sequence),
        tr!(
            "缺少有效的 proxies、proxy-providers 或 rules",
            "The profile needs a valid proxies, proxy-providers or rules section"
        )
    );
    Ok(value)
}

fn download(mut url: Url) -> Result<(String, String)> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(25))
        .build();
    for _ in 0..=4 {
        ensure!(
            matches!(url.scheme(), "http" | "https") && url.host().is_some(),
            tr!(
                "订阅仅支持 HTTP 或 HTTPS",
                "Subscription URLs must use HTTP or HTTPS"
            )
        );
        let response = agent
            .get(url.as_str())
            .set("User-Agent", "clash-verge/v2.6.0 (VergeSlint)")
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => anyhow!(trf!("订阅请求失败，HTTP {code}", "Subscription request failed (HTTP {code})")),
                _ => anyhow!(tr!("无法下载订阅，请检查网络、地址或证书", "Could not download the subscription. Check your connection, the URL and the certificate.")),
            })?;
        if matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
            let target = response
                .header("Location")
                .and_then(|loc| url.join(loc).ok())
                .context(tr!(
                    "订阅重定向地址无效",
                    "Invalid subscription redirect URL"
                ))?;
            ensure!(
                url.scheme() != "https" || target.scheme() == "https",
                tr!(
                    "已阻止订阅从 HTTPS 降级到 HTTP",
                    "Blocked a subscription redirect from HTTPS to HTTP"
                )
            );
            url = target;
            continue;
        }
        ensure!(
            response.status() == 200,
            tr!(
                "订阅返回了非正常状态",
                "The subscription server returned an unexpected status"
            )
        );
        let mut headers = http::HeaderMap::new();
        for key in [
            "content-disposition",
            "subscription-userinfo",
            "profile-update-interval",
        ] {
            if let Some(value) = response.header(key).and_then(|s| s.parse().ok()) {
                headers.insert(key, value);
            }
        }
        let body = read_bounded(response.into_reader())?;
        let doc = decode_subscription(&url, &headers, &body)
            .map_err(|_| anyhow!(tr!("订阅不是 Clash YAML，请检查链接或选择 Clash / Mihomo 格式", "Expected a Clash YAML subscription. Check the URL or select the Clash or Mihomo format.")))?;
        // The URL basename is often an API token. Only display an explicit server name.
        let name = doc
            .filename
            .filter(|_| headers.contains_key("content-disposition"))
            .unwrap_or_else(|| {
                url.host_str()
                    .unwrap_or(tr!("订阅", "Subscription"))
                    .to_string()
            });
        return Ok((name, body));
    }
    bail!(tr!("订阅重定向次数过多", "Too many subscription redirects"))
}

// Returns the source to remember, a display name and the original UTF-8 document.
fn fetch(source: &str) -> Result<(String, String, String)> {
    let source = source.trim();
    ensure!(
        !source.is_empty() && source.len() <= 8192,
        tr!(
            "请输入有效的文件路径或订阅链接",
            "Enter a valid file path or subscription URL"
        )
    );
    if source.contains("://") {
        let url = Url::parse(source)
            .map_err(|_| anyhow!(tr!("订阅链接格式不正确", "Invalid subscription URL")))?;
        let (link, name) = if let Some(decoded) = decode_subscription_link(&url) {
            (
                Url::parse(&decoded.url)
                    .map_err(|_| anyhow!(tr!("订阅链接格式不正确", "Invalid subscription URL")))?,
                decoded.name.map(|v| v.into_owned()),
            )
        } else {
            (url, None)
        };
        let (title, body) = download(link.clone())?;
        return Ok((link.to_string(), name.unwrap_or(title), body));
    }
    let file = match source.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()
            .context(tr!("无法获取主目录", "Could not find your home folder"))?
            .join(rest),
        None => PathBuf::from(source),
    };
    ensure!(
        file.symlink_metadata()
            .context(tr!("请检查配置文件路径", "Check the profile file path"))?
            .is_file()
            && !file.parent().is_some_and(Path::is_symlink),
        tr!(
            "请选择普通 YAML 文件，不能使用链接",
            "Select a regular YAML file. Symbolic links are not supported."
        )
    );
    let file = file
        .canonicalize()
        .context(tr!("请检查配置文件路径", "Check the profile file path"))?;
    let name = file
        .file_stem()
        .context(tr!("文件名无效", "Invalid file name"))?
        .to_string_lossy()
        .into_owned();
    let body = read_bounded(
        File::open(&file).context(tr!("无法读取本地配置", "Could not read the local profile"))?,
    )?;
    Ok((file.to_string_lossy().into_owned(), name, body))
}

pub fn import(dir: &Path, source: &str) -> Result<Profile> {
    // Only an explicit local index selection may enumerate neighboring profiles.
    let index = !source.contains("://")
        && Path::new(source.trim())
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("profiles.yaml"));
    let (source, name, body) = fetch(source)?;
    if index {
        let doc: Value =
            serde_yaml::from_str(body.trim_start_matches('\u{feff}')).map_err(|_| {
                anyhow!(tr!(
                    "profiles.yaml 格式有误",
                    "Invalid profiles.yaml format"
                ))
            })?;
        if let Some(items) = doc.get("items").and_then(Value::as_sequence) {
            return import_verge_index(dir, Path::new(&source), doc["current"].as_str(), items);
        }
    }
    parse(&body)?;
    store(dir)?;
    persist(dir, source, &name, &body)
}

// Clash Verge Rev v2.6.0, crates/clash-verge-profile: IProfiles and PrfItem.
// The index is untrusted. Only read a direct, ordinary child of profiles/.
// In particular, never follow file_data, scripts, merge options or remote URLs.
fn index_entry(folder: &Path, item: &Value) -> Option<(PathBuf, String)> {
    let kind = item["type"].as_str()?;
    if !matches!(kind, "local" | "remote") {
        return None;
    }
    let name = item["file"].as_str()?;
    let path = Path::new(name);
    let ext = path.extension()?.to_str()?;
    if name.contains(['/', '\\', ':'])
        || !matches!(path.components().next(), Some(Component::Normal(_)))
        || !(ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"))
    {
        return None;
    }
    let file = folder.join(name);
    if !file.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = file.canonicalize().ok()?;
    if file.parent()? != folder {
        return None;
    }
    let source = if kind == "remote" {
        let url = Url::parse(item["url"].as_str()?).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || url.as_str().len() > 8192
        {
            return None;
        }
        url.to_string()
    } else {
        file.to_str()?.to_owned()
    };
    Some((file, source))
}

fn import_verge_index(
    dir: &Path,
    index: &Path,
    current: Option<&str>,
    items: &[Value],
) -> Result<Profile> {
    let folder = index.with_file_name("profiles");
    ensure!(
        folder.symlink_metadata().is_ok_and(|m| m.is_dir()) && folder.canonicalize()? == folder,
        tr!(
            "请保留原版 profiles.yaml 旁的 profiles 文件夹，不能使用链接",
            "Keep the original profiles folder next to profiles.yaml. Symbolic links are not supported."
        )
    );
    ensure!(
        store(dir)?.canonicalize()? != folder,
        tr!(
            "原版配置与本应用的数据目录必须分开",
            "Keep the original profiles separate from this app's data folder"
        )
    );
    let mut sources: HashSet<String> = list(dir)?.into_iter().map(|p| p.source).collect();
    let mut files = HashSet::new();
    let mut uids = HashSet::new();
    let mut selected = None;
    for item in items {
        let Some((file, source)) = index_entry(&folder, item) else {
            continue;
        };
        let uid = item["uid"].as_str().filter(|id| !id.is_empty());
        if sources.contains(&source) || files.contains(&file) {
            uids.extend(uid);
            files.insert(file);
            continue;
        }
        if uid.is_some_and(|id| uids.contains(id)) {
            continue;
        }
        let Some(body) = File::open(&file).ok().and_then(|f| read_bounded(f).ok()) else {
            continue;
        };
        if parse(&body).is_err() {
            continue;
        }
        let name = item["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| file.file_stem()?.to_str())
            .unwrap_or(tr!("新配置", "New profile"));
        let p = persist(dir, source, name, &body)?;
        sources.insert(p.source.clone());
        files.insert(file);
        uids.extend(uid);
        if selected.is_none() || (current.is_some() && current == uid) {
            selected = Some(p);
        }
    }
    selected.context(tr!(
        "没有可导入的新配置，可能已导入或原版配置文件缺失、无效",
        "No new profiles to import. They may already be imported, missing or invalid."
    ))
}

fn persist(dir: &Path, source: String, name: &str, body: &str) -> Result<Profile> {
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    let p = Profile {
        id: format!("{:032x}", rand::random::<u128>()),
        name: if name.is_empty() {
            tr!("新配置", "New profile").to_string()
        } else {
            name
        },
        source,
        updated: std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_secs(),
    };
    let file = path(dir, &p.id);
    write_private(&file, body.as_bytes())?;
    if let Err(err) = write_private(&file.with_extension("json"), &serde_json::to_vec(&p)?) {
        let _ = fs::remove_file(&file);
        return Err(err);
    }
    Ok(p)
}

pub fn save(dir: &Path, id: &str, body: &str) -> Result<()> {
    store(dir)?;
    profile(dir, id)?;
    parse(body)?;
    write_private(&path(dir, id), body.as_bytes())
}

pub fn update(dir: &Path, id: &str) -> Result<Profile> {
    store(dir)?;
    let p = profile(dir, id)?;
    let (_, _, body) = fetch(&p.source)?;
    save(dir, id, &body)?;
    profile(dir, id)
}

pub fn remove(dir: &Path, id: &str) -> Result<()> {
    store(dir)?;
    profile(dir, id)?;
    let file = path(dir, id);
    let meta = file.with_extension("json");
    let tombstone = file.with_extension("deleting");
    fs::rename(&meta, &tombstone).context(tr!(
        "无法删除配置记录",
        "Could not delete the profile record"
    ))?;
    if let Err(err) = fs::remove_file(&file) {
        fs::rename(&tombstone, &meta).context(tr!(
            "无法恢复配置记录",
            "Could not restore the profile record"
        ))?;
        return Err(err).context(tr!("无法删除配置", "Could not delete the profile"));
    }
    fs::remove_file(tombstone).context(tr!(
        "无法移除配置记录",
        "Could not remove the profile record"
    ))
}

// A downloaded provider must never overwrite profiles, user settings or runtime.yaml.
// Mihomo supplies a URL-derived cache name when the optional HTTP path is absent.
fn isolate_providers(root: &mut Mapping, dir: &Path) -> Result<()> {
    for key in ["proxy-providers", "rule-providers"] {
        let Some(entries) = root.get_mut(key).and_then(Value::as_mapping_mut) else {
            continue;
        };
        for item in entries.values_mut().filter_map(Value::as_mapping_mut) {
            if item.get("type").and_then(Value::as_str) == Some("file") {
                let path = Path::new(item.get("path").and_then(Value::as_str).context(tr!(
                    "本地规则集缺少路径",
                    "A local rule set is missing its file path"
                ))?);
                ensure!(
                    path.components()
                        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
                        && dir
                            .join(path)
                            .canonicalize()
                            .is_ok_and(|p| p.starts_with(dir)),
                    tr!(
                        "本地规则集需要放在本应用的数据目录中",
                        "Place local rule sets in the app data folder"
                    )
                );
            } else {
                item.remove("path");
            }
        }
    }
    Ok(())
}

// Only a tagged HTTPS lookup to IP.SB uses this sub-rule. Ordinary requests
// fall through to the user's original rules. No public DNS/listener is added.
pub(crate) fn probe_user(node: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut id = DefaultHasher::new();
    node.hash(&mut id);
    format!("cvs-tz-{:016x}", id.finish())
}

fn probe_rules(root: &mut Mapping) {
    const NAME: &str = "CVS-EXIT-TIME-ZONE";
    if root
        .get("sub-rules")
        .is_some_and(|v| !v.is_mapping() || v.get(NAME).is_some())
        || root.get("rules").is_some_and(|v| !v.is_sequence())
    {
        return;
    }
    let mut seen = HashSet::new();
    let mut entries = vec![];
    let providers = root
        .get("proxy-providers")
        .and_then(Value::as_mapping)
        .is_some_and(|v| !v.is_empty());
    for key in ["proxies", "proxy-groups"] {
        if key == "proxy-groups" && !providers {
            break;
        }
        for item in root
            .get(key)
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
        {
            let Some(name) = item["name"].as_str() else {
                continue;
            };
            if name.is_empty()
                || name.trim() != name
                || name.len() > 512
                || name.contains([',', '\r', '\n'])
                || name.chars().any(char::is_control)
                || matches!(
                    item["type"].as_str(),
                    Some("direct" | "reject" | "pass" | "dns" | "reject-drop")
                )
            {
                continue;
            }
            let user = probe_user(name);
            if entries.len() >= 4096 || !seen.insert(user.clone()) {
                continue;
            }
            entries.push(Value::String(format!("IN-USER,{user},{name}")));
        }
    }
    if entries.is_empty() {
        return;
    }
    root.entry("sub-rules".into())
        .or_insert_with(|| Value::Mapping(Mapping::new()))[NAME] = Value::Sequence(entries);
    if let Some(rules) = root
        .entry("rules".into())
        .or_insert_with(|| Value::Sequence(vec![]))
        .as_sequence_mut()
    {
        rules.insert(
            0,
            Value::String(format!(
                "SUB-RULE,(AND,((DOMAIN,api.ip.sb),(DST-PORT,443))),{NAME}"
            )),
        );
    }
}

pub fn prepare(
    dir: &Path,
    id: &str,
    port: u16,
    controller_port: u16,
    secret: &str,
) -> Result<PathBuf> {
    ensure!(
        port != 0 && controller_port != 0 && port != controller_port,
        tr!(
            "代理端口和控制端口必须有效且不同",
            "Use valid, distinct proxy and controller ports"
        )
    );
    ensure!(
        !secret.trim().is_empty(),
        tr!(
            "本地控制密钥不能为空",
            "The local controller secret cannot be empty"
        )
    );
    store(dir)?;
    profile(dir, id)?;
    let body = read_bounded(File::open(path(dir, id))?)?;
    let mut config = parse(&body)?;
    let root = config
        .as_mapping_mut()
        .context(tr!("配置格式无效", "Invalid profile format"))?;

    // Follow the control-plane ownership used by Clash Verge Rev's config renderer.
    // Additional listening services must not come from a downloaded subscription.
    root.retain(|k, _| {
        let Some(k) = k.as_str() else { return false };
        let k = k.to_ascii_lowercase();
        !k.starts_with("external-")
            && !matches!(
                k.as_str(),
                "port"
                    | "socks-port"
                    | "mixed-port"
                    | "redir-port"
                    | "tproxy-port"
                    | "bind-address"
                    | "allow-lan"
                    | "lan-allowed-ips"
                    | "lan-disallowed-ips"
                    | "secret"
                    | "listeners"
                    | "tunnels"
                    | "authentication"
                    | "skip-auth-prefixes"
                    | "ss-config"
                    | "vmess-config"
                    | "tuic-server"
                    | "iptables"
                    | "tls"
                    | "pprof"
                    | "ntp"
                    | "ebpf"
                    | "routing-mark"
            )
    });
    root.insert("mixed-port".into(), port.into());
    root.insert("allow-lan".into(), false.into());
    root.insert("bind-address".into(), "127.0.0.1".into());
    root.insert(
        "external-controller".into(),
        format!("127.0.0.1:{controller_port}").into(),
    );
    root.insert("secret".into(), secret.into());
    if let Some(dns) = root.get_mut("dns").and_then(Value::as_mapping_mut) {
        dns.remove("listen");
    }
    let mut tun = root
        .remove("tun")
        .and_then(|v| match v {
            Value::Mapping(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default();
    // File descriptors belong to this process. A subscription must never choose one.
    tun.retain(|k, _| {
        !k.as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("file-descriptor"))
    });
    tun.insert("enable".into(), false.into());
    tun.entry("auto-route".into()).or_insert(true.into());
    tun.entry("auto-detect-interface".into())
        .or_insert(true.into());
    tun.entry("dns-hijack".into())
        .or_insert_with(|| Value::Sequence(vec!["any:53".into()]));
    root.insert("tun".into(), Value::Mapping(tun));
    isolate_providers(root, &dir.canonicalize()?)?;
    probe_rules(root);
    let result = dir.join("runtime.yaml");
    let yaml = serde_yaml::to_string(root).map_err(|_| {
        anyhow!(tr!(
            "无法生成运行配置",
            "Could not generate the runtime configuration"
        ))
    })?;
    write_private(&result, yaml.as_bytes())?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    struct TestDir(PathBuf);
    impl TestDir {
        fn create() -> Self {
            let path =
                std::env::temp_dir().join(format!("vergeslint-{:032x}", rand::random::<u128>()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn local(&self, body: &str) -> Profile {
            let file = self.0.join("source.yaml");
            fs::write(&file, body).unwrap();
            import(&self.0, file.to_str().unwrap()).unwrap()
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn probe_rules_are_scoped_and_preserve_user_configuration() -> Result<()> {
        let mut cfg: Mapping = serde_yaml::from_str(
            r#"
proxies:
  - {name: 'A / 线路', type: http}
  - {name: bypass, type: direct}
  - {name: 'bad,rule', type: http}
proxy-providers: {remote: {type: file}}
proxy-groups:
  - {name: chosen, type: select, use: [remote]}
sub-rules:
  local: [MATCH]
rules:
  - DOMAIN,api.ip.sb,DIRECT
  - MATCH,chosen
"#,
        )?;
        let before = cfg.clone();
        probe_rules(&mut cfg);
        assert_eq!(cfg["sub-rules"]["local"], before["sub-rules"]["local"]);
        let rule = cfg["rules"][0].as_str().unwrap();
        assert!(rule.contains("DOMAIN,api.ip.sb") && rule.contains("DST-PORT,443"));
        assert_eq!(
            cfg["rules"].as_sequence().unwrap()[1..],
            before["rules"].as_sequence().unwrap()[..]
        );
        let entries = cfg["sub-rules"]["CVS-EXIT-TIME-ZONE"]
            .as_sequence()
            .unwrap();
        assert_eq!(entries.len(), 2);
        for (i, name) in ["A / 线路", "chosen"].iter().enumerate() {
            assert_eq!(
                entries[i].as_str().unwrap(),
                format!("IN-USER,{},{name}", probe_user(name))
            );
        }
        let once = cfg.clone();
        probe_rules(&mut cfg);
        assert_eq!(cfg, once);
        Ok(())
    }

    #[test]
    fn verge_index_copies_only_local_snapshots_and_prefers_the_active_item() -> Result<()> {
        let src = TestDir::create();
        let app = TestDir::create();
        let folder = src.0.join("profiles");
        fs::create_dir(&folder)?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let url = format!("http://{}/sub?token=test", listener.local_addr()?);
        let index = src.0.join("profiles.yaml");
        let input = format!(
            r#"
current: r1
items:
  - {{uid: l1, type: local, name: 本地, file: l1.yaml}}
  - {{uid: s1, type: script, file: fake.yaml}}
  - {{uid: m1, type: merge, file: fake.yaml}}
  - {{uid: x1, type: remote, file: fake.yaml, url: 'file:///private'}}
  - {{uid: m2, type: local, file: gone.yaml}}
  - {{uid: bad, type: local, file: bad.yaml}}
  - {{uid: r1, type: remote, name: 我的订阅, file: r1.yaml, url: '{url}', option: {{script: s1, merge: m1}}}}
  - {{uid: r2, type: remote, file: fake.yaml, url: '{url}'}}
  - {{uid: l2, type: local, file: l1.yaml}}
  - {{uid: l1, type: local, file: fake.yaml}}
"#
        );
        fs::write(&index, &input)?;
        fs::write(folder.join("l1.yaml"), "proxies: []")?;
        fs::write(folder.join("r1.yaml"), "proxy-providers: {}")?;
        fs::write(folder.join("fake.yaml"), "rules: [DIRECT]")?;
        fs::write(folder.join("bad.yaml"), "bad: [")?;
        let current = import(&app.0, index.to_str().unwrap())?;
        assert_eq!(current.name, "我的订阅");
        assert_eq!(current.source, url);
        let all = list(&app.0)?;
        assert_eq!(all.len(), 2);
        let local = all.iter().find(|p| p.name == "本地").unwrap();
        assert_eq!(
            fs::read_to_string(path(&app.0, &current.id))?,
            "proxy-providers: {}"
        );
        assert!(import(&app.0, index.to_str().unwrap()).is_err());
        assert_eq!(list(&app.0)?.len(), 2);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        save(&app.0, &local.id, "rules: [DIRECT]")?;
        remove(&app.0, &current.id)?;
        assert_eq!(fs::read_to_string(folder.join("l1.yaml"))?, "proxies: []");
        assert_eq!(
            fs::read_to_string(folder.join("r1.yaml"))?,
            "proxy-providers: {}"
        );
        assert_eq!(fs::read_to_string(index)?, input);
        Ok(())
    }

    #[test]
    fn verge_index_ignores_traversal_and_links() -> Result<()> {
        let src = TestDir::create();
        let app = TestDir::create();
        let folder = src.0.join("profiles");
        fs::create_dir(&folder)?;
        let outside = src.0.join("outside.yaml");
        fs::write(&outside, "proxies: []")?;
        fs::write(folder.join("safe.yml"), "proxies: []")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, folder.join("link.yaml"))?;
        let index = src.0.join("profiles.yaml");
        fs::write(
            &index,
            format!(
                r#"
current: invalid
items:
  - {{type: local, file: ../outside.yaml}}
  - {{type: local, file: '..\outside.yaml'}}
  - {{type: local, file: '{}'}}
  - {{type: local, file: link.yaml}}
  - {{type: local, file: safe.yml}}
"#,
                outside.display()
            ),
        )?;
        let p = import(&app.0, index.to_str().unwrap())?;
        assert_eq!(p.name, "safe");
        assert_eq!(list(&app.0)?.len(), 1);
        #[cfg(unix)]
        {
            fs::rename(&folder, src.0.join("actual"))?;
            std::os::unix::fs::symlink(src.0.join("actual"), &folder)?;
            assert!(import(&app.0, index.to_str().unwrap()).is_err());
            assert!(update(&app.0, &p.id).is_err());
            fs::rename(&index, src.0.join("real.yaml"))?;
            std::os::unix::fs::symlink(src.0.join("real.yaml"), &index)?;
            assert!(import(&app.0, index.to_str().unwrap()).is_err());
        }
        Ok(())
    }

    #[test]
    fn isolated_edits_failed_update_and_deletion() -> Result<()> {
        let tmp = TestDir::create();
        let dir = &tmp.0;
        let p = tmp.local("proxies: []");
        assert_eq!(list(dir)?[0].id, p.id);
        save(dir, &p.id, "rules: [DIRECT]")?;
        assert_eq!(fs::read_to_string(&p.source)?, "proxies: []");
        fs::write(&p.source, "invalid")?;
        assert!(update(dir, &p.id).is_err());
        assert_eq!(fs::read_to_string(path(dir, &p.id))?, "rules: [DIRECT]");
        fs::write(&p.source, "proxy-providers: {}")?;
        update(dir, &p.id)?;
        assert_eq!(fs::read_to_string(path(dir, &p.id))?, "proxy-providers: {}");
        assert!(save(dir, "../source", "proxies: []").is_err());
        assert!(remove(dir, "../source").is_err());
        remove(dir, &p.id)?;
        assert!(list(dir)?.is_empty());
        assert_eq!(fs::read_to_string(&p.source)?, "proxy-providers: {}");
        Ok(())
    }

    #[test]
    fn controller_and_routes_are_separate() -> Result<()> {
        let tmp = TestDir::create();
        let dir = &tmp.0;
        let src = r#"
proxies: []
rules: ['MATCH,DIRECT']
listeners: [{name: test}]
external-controller-tls: '0.0.0.0:81'
external-controller-unix: '/tmp/unsafe.sock'
external-controller-pipe: 'unsafe'
external-ui: 'profiles'
allow-lan: true
secret: insecure
dns: {enable: true, listen: '0.0.0.0:53', nameserver: [1.1.1.1]}
tun: {enable: true, stack: mixed, file-descriptor: 7}
rule-providers: {one: {type: http, path: ../unsafe.yaml, url: 'https://example.invalid/r'}}
"#;
        let p = tmp.local(src);
        assert!(prepare(dir, &p.id, 0, 91, "token").is_err());
        assert!(prepare(dir, &p.id, 91, 91, "token").is_err());
        assert!(prepare(dir, &p.id, 90, 91, "").is_err());
        let runtime = prepare(dir, &p.id, 17890, 19090, "token")?;
        let cfg: Value = serde_yaml::from_reader(File::open(&runtime)?)?;
        assert_eq!(cfg["external-controller"], "127.0.0.1:19090");
        assert_eq!(cfg["mixed-port"], 17890);
        assert_eq!(cfg["secret"], "token");
        assert_eq!(cfg["allow-lan"], false);
        for key in [
            "listeners",
            "external-controller-pipe",
            "external-controller-tls",
            "external-controller-unix",
            "external-ui",
        ] {
            assert!(cfg.get(key).is_none());
        }
        assert!(cfg["dns"].get("listen").is_none());
        assert_eq!(cfg["dns"]["nameserver"][0], "1.1.1.1");
        assert_eq!(cfg["tun"]["enable"], false);
        assert_eq!(cfg["tun"]["stack"], "mixed");
        assert!(cfg["tun"].get("file-descriptor").is_none());
        assert_eq!(cfg["rules"][0], "MATCH,DIRECT");
        assert!(cfg["rule-providers"]["one"].get("path").is_none());
        assert_eq!(fs::read_to_string(path(dir, &p.id))?, src);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(runtime.metadata()?.permissions().mode() & 0o077, 0);
        }
        Ok(())
    }

    #[test]
    fn remote_subscription_is_bounded_and_invalid_refresh_keeps_the_copy() -> Result<()> {
        let tmp = TestDir::create();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let source = format!(
            "http://{}/subscription?token=private",
            listener.local_addr()?
        );
        let server = std::thread::spawn(move || {
            for body in ["proxies: []", "html error page"] {
                let (mut conn, _) = listener.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut req = [0; 2048];
                let _ = conn.read(&mut req).unwrap();
                write!(conn, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Disposition: attachment; filename=\"office.yaml\"\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        let p = import(&tmp.0, &source)?;
        assert_eq!(p.name, "office.yaml");
        assert!(!format!("{p:?}").contains("private"));
        let err = update(&tmp.0, &p.id).unwrap_err();
        assert!(!format!("{err:#}").contains("private"));
        assert_eq!(fs::read_to_string(path(&tmp.0, &p.id))?, "proxies: []");
        server.join().unwrap();
        assert!(read_bounded(std::io::repeat(b'x')).is_err());
        Ok(())
    }
}
