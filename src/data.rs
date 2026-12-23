//! Convert bounded local Mihomo snapshots to the visible list for a single page.
use crate::{NodeLine, Row, profiles::Profile};
use serde_json::Value;
use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub badge: String,
    pub value: String,
    pub state: i32,
    pub kind: String,
}
impl From<Item> for Row {
    fn from(r: Item) -> Self {
        Self {
            key: r.key.into(),
            title: r.title.into(),
            detail: r.detail.into(),
            badge: r.badge.into(),
            value: r.value.into(),
            state: r.state,
            kind: r.kind.into(),
        }
    }
}
pub fn unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn age(t: u64) -> String {
    let d = unix().saturating_sub(t);
    match d {
        0..60 => tr!("刚刚", "Just now").into(),
        60..3600 => trf!("{} 分钟前", "{} min ago", d / 60),
        3600..86400 => trf!("{} 小时前", "{} h ago", d / 3600),
        _ => trf!("{} 天前", "{} d ago", d / 86400),
    }
}
pub fn profile_items(list: &[Profile], active: &str) -> Vec<Item> {
    list.iter()
        .map(|p| Item {
            kind: "profile".into(),
            key: p.id.clone(),
            title: p.name.clone(),
            detail: format!(
                "{}  ·  {}",
                if p.source.starts_with("http") {
                    tr!("远程订阅", "Subscription")
                } else {
                    tr!("本地文件", "Local file")
                },
                age(p.updated)
            ),
            state: i32::from(p.id == active),
            value: if p.id == active {
                tr!("当前", "Active").into()
            } else {
                String::new()
            },
            ..Default::default()
        })
        .collect()
}
pub fn string(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}
fn seq<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn matches(text: &str, q: &str) -> bool {
    q.is_empty() || text.to_lowercase().contains(q)
}
pub fn connections(v: &Value, q: &str) -> Vec<Item> {
    seq(v, "connections")
        .iter()
        .rev()
        .filter_map(|v| {
            let m = &v["metadata"];
            let h = if string(m, "host").is_empty() {
                string(m, "destinationIP")
            } else {
                string(m, "host")
            };
            let title = format!("{}:{}", h, m["destinationPort"].as_str().unwrap_or("?"));
            let chain = seq(v, "chains")
                .iter()
                .rev()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" → ");
            let detail = format!(
                "{}  ·  {}  ·  {}  {}",
                string(m, "network").to_uppercase(),
                string(v, "rule"),
                chain,
                string(m, "process")
            );
            if !matches(&title, q) && !matches(&detail, q) {
                return None;
            }
            Some(Item {
                key: string(v, "id"),
                kind: "connection".into(),
                title,
                detail,
                value: format!(
                    "↑ {:.1}  ↓ {:.1} KiB",
                    v["upload"].as_u64().unwrap_or(0) as f64 / 1024.,
                    v["download"].as_u64().unwrap_or(0) as f64 / 1024.
                ),
                ..Default::default()
            })
        })
        .collect()
}
pub fn rules(v: &Value, q: &str) -> Vec<Item> {
    seq(v, "rules")
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let mut title = string(r, "payload");
            let badge = string(r, "type");
            let value = string(r, "proxy");
            if title.is_empty() {
                title = badge.clone();
            }
            if !matches(&title, q) && !matches(&badge, q) && !matches(&value, q) {
                return None;
            }
            Some(Item {
                kind: "rule".into(),
                key: i.to_string(),
                badge,
                title,
                value,
                ..Default::default()
            })
        })
        .collect()
}
pub fn log_item(line: &str) -> Item {
    let (tag, body) = line.split_once("] ").unwrap_or(("[info", line));
    let badge = tag.trim_start_matches('[').to_uppercase();
    Item {
        kind: "log".into(),
        title: body.to_string(),
        state: if matches!(badge.as_str(), "WARN" | "WARNING" | "ERROR") {
            2
        } else {
            0
        },
        badge,
        ..Default::default()
    }
}
#[derive(Default)]
pub struct Nodes {
    pub map: Value,
    pub groups: Vec<String>,
    pub delays: HashMap<String, String>,
}
impl Nodes {
    pub fn load(&mut self, v: Value, mode: &str) {
        let m = &v["proxies"];
        let mut groups = vec![];
        let valid = |name: &str| m[name]["all"].is_array() && m[name]["hidden"] != true;
        if mode == "global" {
            groups.push("GLOBAL".to_string());
        }
        for name in seq(&m["GLOBAL"], "all")
            .iter()
            .filter_map(Value::as_str)
            .filter(|n| valid(n))
        {
            if name != "GLOBAL" {
                groups.push(name.to_string());
            }
        }
        for name in m.as_object().into_iter().flat_map(|m| m.keys()) {
            if name != "GLOBAL" && valid(name) && !groups.contains(name) {
                groups.push(name.clone());
            }
        }
        if groups.is_empty() && valid("GLOBAL") {
            groups.push("GLOBAL".into());
        }
        self.map = v;
        self.groups = groups;
    }
    pub fn primary(&self) -> (String, String, Vec<String>) {
        let m = &self.map["proxies"];
        let g = self
            .groups
            .iter()
            .find(|g| m[*g]["type"] == "Selector")
            .or_else(|| self.groups.first())
            .cloned()
            .unwrap_or_default();
        let now = string(&m[&g], "now");
        let names = if m[&g]["type"] == "Selector" {
            seq(&m[&g], "all")
                .iter()
                .filter_map(Value::as_str)
                .take(50)
                .map(String::from)
                .collect()
        } else {
            vec![]
        };
        (g, now, names)
    }
    fn node_item(&self, name: &str, kind: &'static str, group: &str, chosen: bool) -> Item {
        let n = &self.map["proxies"][name];
        let delay = self
            .delays
            .get(name)
            .cloned()
            .or_else(|| {
                seq(n, "history")
                    .last()
                    .and_then(|v| v["delay"].as_u64())
                    .map(|d| {
                        if d == 0 {
                            "超时".into()
                        } else {
                            format!("{d} ms")
                        }
                    })
            })
            .unwrap_or_default();
        let state = if chosen {
            1
        } else if delay == "超时" || delay == "失败" {
            2
        } else {
            0
        };
        let mut detail = string(n, "type");
        if n["udp"] == true {
            detail.push_str("  ·  UDP");
        }
        let badge = match delay.as_str() {
            "超时" | "失败" => "-1".to_owned(),
            _ => delay.strip_suffix(" ms").unwrap_or_default().to_owned(),
        };
        Item {
            badge,
            kind: kind.into(),
            title: name.into(),
            detail,
            key: group.into(),
            state,
            value: match delay.as_str() {
                "超时" => tr!("超时", "Timeout").to_owned(),
                "失败" => tr!("失败", "Failed").to_owned(),
                _ => delay,
            },
            ..Default::default()
        }
    }
    pub fn tests(&self, q: &str) -> Vec<Item> {
        self.map["proxies"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.iter())
            .filter(|(name, n)| {
                !n["all"].is_array()
                    && !matches!(
                        name.as_str(),
                        "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE"
                    )
                    && matches(name, q)
            })
            .map(|(n, _)| self.node_item(n, "test", "", false))
            .collect()
    }
    pub fn members(&self, group: &str) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        seq(&self.map["proxies"][group], "all")
            .iter()
            .filter_map(Value::as_str)
            .filter(|&n| {
                !matches!(n, "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE") && seen.insert(n)
            })
            .map(str::to_owned)
            .collect()
    }
    pub fn rows(&self, expanded: &str, q: &str, sort_delay: bool) -> Vec<Item> {
        let mut out = Vec::new();
        for g in &self.groups {
            let group = &self.map["proxies"][g];
            let members = seq(group, "all");
            let now = string(group, "now");
            let show_all = matches(g, q);
            let found = members
                .iter()
                .filter_map(Value::as_str)
                .filter(|n| show_all || matches(n, q))
                .collect::<Vec<_>>();
            if !show_all && found.is_empty() {
                continue;
            }
            let expanded = g == expanded || !q.is_empty();
            out.push(Item {
                kind: "group".into(),
                key: g.clone(),
                title: g.clone(),
                detail: now.clone(),
                badge: string(group, "type"),
                value: trf!("{} 个节点", "{} nodes", members.len()),
                state: if expanded { 3 } else { 0 },
                ..Default::default()
            });
            if expanded {
                let start = out.len();
                for n in found {
                    out.push(self.node_item(n, "node", g, n == now));
                }
                if sort_delay {
                    // Stable order within each group, keeping unknown and failed nodes last.
                    out[start..].sort_by_key(|r| match r.badge.parse::<i32>() {
                        Ok(ms) if ms >= 0 => ms,
                        Err(_) => i32::MAX - 1,
                        _ => i32::MAX,
                    });
                }
            }
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mode_and_filters() {
        let mut nodes = Nodes::default();
        nodes.load(serde_json::json!({"proxies":{"GLOBAL":{"type":"Selector","all":["选择","一"]},"选择":{"type":"Selector","now":"一","all":["一","二"]},"一":{"type":"Direct"},"二":{"type":"Direct"}}}),"rule");
        assert_eq!(nodes.primary().1, "一");
        assert_eq!(nodes.rows("选择", "", false)[1].state, 1);
        assert_eq!(nodes.rows("", "二", false).len(), 2);
        assert_eq!(nodes.tests("").len(), 2);
        assert_eq!(nodes.members("选择"), vec!["一", "二"]);
        nodes.delays.insert("一".into(), "140 ms".into());
        nodes.delays.insert("二".into(), "29 ms".into());
        assert_eq!(nodes.rows("选择", "", true)[1].title, "二");
        assert_eq!(nodes.rows("选择", "", true)[2].state, 1);
        assert_eq!(nodes.rows("选择", "", false)[1].title, "一");
    }
}

pub fn providers(v: &Value, q: &str, rules: bool) -> Vec<Item> {
    v["providers"]
        .as_object()
        .into_iter()
        .flat_map(|obj| obj.iter())
        .filter_map(|(name, p)| {
            if !matches(name, q) || string(p, "vehicleType").eq_ignore_ascii_case("Compatible") {
                return None;
            }
            let kind = string(p, "vehicleType");
            let count = if rules {
                trf!(
                    "{} 条规则",
                    "{} rules",
                    p["ruleCount"].as_u64().unwrap_or(0)
                )
            } else {
                trf!("{} 个节点", "{} nodes", seq(p, "proxies").len())
            };
            let date = string(p, "updatedAt")
                .chars()
                .take(19)
                .collect::<String>()
                .replace('T', " ");
            Some(Item {
                key: name.clone(),
                title: name.clone(),
                kind: "provider".into(),
                detail: format!("{kind}    {date}"),
                value: count,
                ..Default::default()
            })
        })
        .collect()
}

// One virtualized Slint ListView item per group heading or grid row.
// NodeLine holds offsets only, even for very large subscriptions.
pub fn node_lines(rows: &[Item], cols: usize) -> Vec<NodeLine> {
    let mut lines = Vec::new();
    let mut i = 0;
    let mut selectable = false;
    while i < rows.len() {
        if rows[i].kind == "group" {
            selectable = rows[i].badge == "Selector";
            lines.push(NodeLine {
                start: i as i32,
                count: 0,
                selectable,
            });
            i += 1;
        } else {
            let start = i;
            while i < rows.len() && i - start < cols.max(1) && rows[i].kind != "group" {
                i += 1;
            }
            lines.push(NodeLine {
                start: start as i32,
                count: (i - start) as i32,
                selectable,
            });
        }
    }
    lines
}
// Store the outcome and service ID, not a pre-rendered card. Changing
// language can then re-render past results without issuing any new requests.
pub struct MediaResult {
    pub status: String,
    pub region: String,
    pub checked: String,
}

impl MediaResult {
    pub fn pending() -> Self {
        Self {
            status: "测试中".into(),
            region: String::new(),
            checked: String::new(),
        }
    }
    pub fn is_pending(&self) -> bool {
        self.status == "测试中"
    }
    pub fn row(&self, name: &str) -> Item {
        media_item(
            name,
            &self.status,
            self.region.clone(),
            self.checked.clone(),
        )
    }
}

pub fn media_item(name: &str, status: &str, region: String, checked: String) -> Item {
    render_media(name, status, region, checked, crate::i18n::english())
}

fn render_media(name: &str, status: &str, region: String, checked: String, english: bool) -> Item {
    let (state, zh, en) = match status {
        "" => (0, "未测试", "Not tested"),
        "测试中" => (3, "测试中", "Testing"),
        "可用" => (1, "支持", "Supported"),
        "可用，地区未知" => (1, "支持 · 地区未知", "Supported · Region unknown"),
        "不可用" => (2, "不支持", "Unavailable"),
        "仅限自制内容" => (4, status, "Originals only"),
        "即将上线" => (4, status, "Coming soon"),
        "需人机验证，结果未确定" => (4, status, "Verification required"),
        "未知" => (4, status, "Unknown"),
        "地区不支持" => (2, status, "Region not supported"),
        "网络连接失败" => (2, status, "Connection failed"),
        "当前 IP 受限" => (2, status, "IP restricted"),
        _ => (2, status, "Test failed"),
    };
    let title = match (english, name) {
        (true, "哔哩哔哩大陆") => "Bilibili Mainland",
        (true, "哔哩哔哩港澳台") => "Bilibili HK/MO/TW",
        _ => name,
    };
    Item {
        kind: "media".into(),
        key: name.into(),
        title: title.into(),
        value: if english { en } else { zh }.into(),
        detail: if checked.is_empty() {
            if english {
                "Last tested  —"
            } else {
                "上次测试  —"
            }
            .to_owned()
        } else {
            checked
        },
        badge: if english {
            region
                .replace("（即将上线）", " (soon)")
                .replace("（来自首页）", " (homepage)")
        } else {
            region
        },
        state,
    }
}

#[cfg(test)]
mod card_tests {
    use super::*;
    #[test]
    fn grid_keeps_group_boundaries_and_permissions() {
        let group = |b: &str| Item {
            kind: "group".into(),
            badge: b.into(),
            ..Default::default()
        };
        let n = Item {
            kind: "node".into(),
            ..Default::default()
        };
        let rows = vec![
            group("Selector"),
            n.clone(),
            n.clone(),
            n.clone(),
            group("URLTest"),
            n,
        ];
        let narrow = node_lines(&rows, 2);
        assert_eq!(
            narrow
                .iter()
                .map(|l| (l.start, l.count, l.selectable))
                .collect::<Vec<_>>(),
            vec![
                (0, 0, true),
                (1, 2, true),
                (3, 1, true),
                (4, 0, false),
                (5, 1, false)
            ]
        );
        assert_eq!(node_lines(&rows, 3).len(), 4);
    }
    #[test]
    fn language_changes_preserve_service_actions_and_previous_results() {
        let name = "哔哩哔哩港澳台";
        let mut card = MediaResult::pending();
        assert!(card.is_pending());
        card.status = "可用".into();
        assert!(!card.is_pending());
        for english in [true, false] {
            let r = render_media(name, &card.status, "HK".into(), "12:00".into(), english);
            assert_eq!(r.key, name);
            assert_eq!(r.title, if english { "Bilibili HK/MO/TW" } else { name });
            assert_eq!(r.value, if english { "Supported" } else { "支持" });
            assert_eq!(r.detail, "12:00");
            assert_eq!(r.badge, "HK");
        }
    }
    #[test]
    fn unlock_cards_distinguish_failures_regions_and_partial_results() {
        let r = media_item("Claude", "可用", "US".into(), "2026-01-01 10:15:03".into());
        assert_eq!(
            (r.state, r.value.as_str(), r.badge.as_str()),
            (1, "支持", "US")
        );
        assert_eq!(
            media_item("A", "仅限自制内容", String::new(), String::new()).state,
            4
        );
        assert_eq!(
            media_item("A", "检测失败", String::new(), String::new()).state,
            2
        );
        assert_eq!(
            media_item("A", "测试中", String::new(), String::new()).state,
            3
        );
    }
}
