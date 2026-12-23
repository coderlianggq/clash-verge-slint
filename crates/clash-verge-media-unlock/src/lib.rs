//! Adapted from Clash Verge Rev v2.6.0, crates/clash-verge-media-unlock.
//! The service-specific probes are unchanged in purpose. This desktop entry
//! point runs one user-selected check through the local mixed port.
use std::time::Duration;

use reqwest::Client;
use reqwest::Proxy;

mod bahamut;
mod bilibili;
mod chatgpt;
mod claude;
mod disney_plus;
mod gemini;
mod muse;
mod netflix;
mod prime_video;
mod spotify;
mod tiktok;
mod types;
mod utils;
mod youtube;

use types::UnlockItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnlockCheck {
    BilibiliChinaMainland,
    BilibiliHkMcTw,
    ChatGptWeb,
    Claude,
    Gemini,
    MuseAi,
    YouTubePremium,
    BahamutAnime,
    Netflix,
    DisneyPlus,
    PrimeVideo,
    Spotify,
    TikTok,
}

impl UnlockCheck {
    const ALL: &[Self] = &[
        Self::BilibiliChinaMainland,
        Self::BilibiliHkMcTw,
        Self::ChatGptWeb,
        Self::Claude,
        Self::Gemini,
        Self::MuseAi,
        Self::YouTubePremium,
        Self::BahamutAnime,
        Self::Netflix,
        Self::DisneyPlus,
        Self::PrimeVideo,
        Self::Spotify,
        Self::TikTok,
    ];

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|check| check.name() == name)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::BilibiliChinaMainland => bilibili::BILIBILI_CHINA_MAINLAND_NAME,
            Self::BilibiliHkMcTw => bilibili::BILIBILI_HK_MC_TW_NAME,
            Self::ChatGptWeb => chatgpt::CHATGPT_WEB_NAME,
            Self::Claude => claude::CLAUDE_NAME,
            Self::Gemini => gemini::GEMINI_NAME,
            Self::MuseAi => muse::MUSE_AI_NAME,
            Self::YouTubePremium => youtube::YOUTUBE_PREMIUM_NAME,
            Self::BahamutAnime => bahamut::BAHAMUT_ANIME_NAME,
            Self::Netflix => netflix::NETFLIX_NAME,
            Self::DisneyPlus => disney_plus::DISNEY_NAME,
            Self::PrimeVideo => prime_video::PRIME_VIDEO_NAME,
            Self::Spotify => spotify::SPOTIFY_NAME,
            Self::TikTok => tiktok::TIKTOK_NAME,
        }
    }

    async fn check(self, client: &Client) -> UnlockItem {
        match self {
            Self::BilibiliChinaMainland => bilibili::check_bilibili_china_mainland(client).await,
            Self::BilibiliHkMcTw => bilibili::check_bilibili_hk_mc_tw(client).await,
            Self::ChatGptWeb => chatgpt::check_chatgpt(client).await,
            Self::Claude => claude::check_claude(client).await,
            Self::Gemini => gemini::check_gemini(client).await,
            Self::MuseAi => muse::check_muse_ai(client).await,
            Self::YouTubePremium => youtube::check_youtube_premium(client).await,
            Self::BahamutAnime => bahamut::check_bahamut_anime(client).await,
            Self::Netflix => netflix::check_netflix(client).await,
            Self::DisneyPlus => disney_plus::check_disney_plus(client).await,
            Self::PrimeVideo => prime_video::check_prime_video(client).await,
            Self::Spotify => spotify::check_spotify(client).await,
            Self::TikTok => tiktok::check_tiktok(client).await,
        }
    }
}

/// Same display names and order as the upstream Tests page.
pub fn names() -> Vec<String> {
    UnlockCheck::ALL
        .iter()
        .map(|check| check.name().to_owned())
        .collect()
}

fn localized_status(status: &str) -> &'static str {
    match status {
        "Yes" => "可用",
        "No" => "不可用",
        "Soon" => "即将上线",
        "Risky" => "需人机验证，结果未确定",
        "Originals Only" => "仅限自制内容",
        "Unsupported Country/Region" => "地区不支持",
        "Unknown" => "未知",
        "Failed (Network Connection)" => "网络连接失败",
        "No (IP Banned By Netflix)" | "No (IP Banned By Disney+)" => "当前 IP 受限",
        s if s.starts_with("Yes (") => "可用，地区未知",
        s if s.starts_with("No (") => "不可用",
        _ => "检测失败",
    }
}

/// Blocking entry point for the desktop worker. No direct-network fallback.
/// Mihomo itself applies the routing rules selected in the current profile.
pub fn check_local(port: u16, name: &str) -> Result<(String, String), String> {
    if port == 0 {
        return Err("本地代理端口无效".into());
    }
    let check = UnlockCheck::from_name(name).ok_or("未知检测项目")?;
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err("请在独立工作线程执行检测".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .map_err(|_| "无法初始化检测任务")?;
    runtime.block_on(async {
        let proxy = Proxy::all(format!("http://127.0.0.1:{port}"))
            .map_err(|_| "本地代理地址无效")?;
        let client = Client::builder()
            .no_proxy() // Discard platform/HTTP_PROXY settings before installing ours.
            .proxy(proxy)
            .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
            .https_only(true)
            .http1_only()
            .redirect(reqwest::redirect::Policy::limited(5))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36")
            .build()
            .map_err(|_| "无法初始化检测客户端")?;
        let item = tokio::time::timeout(Duration::from_secs(15), check.check(&client))
            .await
            .map_err(|_| "检测超时，请检查本地代理和当前节点")?;
        Ok((localized_status(&item.status).to_owned(), item.region.unwrap_or_default()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_catalog_is_unique() {
        let list = names();
        assert_eq!(list.len(), 13);
        for (index, name) in list.iter().enumerate() {
            assert_eq!(UnlockCheck::from_name(name), Some(UnlockCheck::ALL[index]));
        }
    }

    #[test]
    fn invalid_input_does_not_start_a_probe() {
        assert!(check_local(0, "Netflix").is_err());
        assert!(check_local(7890, "https://example.invalid/").is_err());
    }

    #[test]
    fn distinguishes_partial_and_uncertain_results() {
        assert_eq!(localized_status("Originals Only"), "仅限自制内容");
        assert_eq!(localized_status("Risky"), "需人机验证，结果未确定");
        assert_eq!(localized_status("No (Service Not Available)"), "不可用");
        assert_eq!(UnlockItem::region_label("usa"), "USA");
        assert_eq!(UnlockItem::region_label("a\nb"), "");
    }
}
