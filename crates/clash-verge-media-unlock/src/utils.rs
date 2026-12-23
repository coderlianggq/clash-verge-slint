use reqwest::{Client, StatusCode};

pub(crate) async fn get_text(client: &Client, url: &str) -> Option<String> {
    client.get(url).send().await.ok()?.limited_text().await.ok()
}

pub(crate) async fn get_trace_location(client: &Client, url: &str) -> Option<String> {
    get_text(client, url)
        .await?
        .lines()
        .find_map(|line| line.strip_prefix("loc="))
        .map(str::to_owned)
}

pub(crate) fn extract_quoted_field<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let (_, rest) = body.split_once(&format!(r#""{key}""#))?;
    let value = rest.split_once(':')?.1.trim_start();
    let value = value.strip_prefix('"')?;

    Some(value.split_once('"')?.0)
}

pub(crate) fn classify_restricted_status(status: StatusCode) -> Option<&'static str> {
    if matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS
    ) {
        Some("No")
    } else if !status.is_success() {
        Some("Failed")
    } else {
        None
    }
}

// A test runs in the application process. Cap the bytes retained from a site
// even for streamed HTML and responses without a Content-Length header.
pub(crate) trait LimitedBody {
    async fn limited_text(self) -> Result<String, ()>;
    async fn limited_json<T: serde::de::DeserializeOwned>(self) -> Result<T, ()>;
}

impl LimitedBody for reqwest::Response {
    async fn limited_text(self) -> Result<String, ()> {
        String::from_utf8(read_body(self).await?).map_err(|_| ())
    }

    async fn limited_json<T: serde::de::DeserializeOwned>(self) -> Result<T, ()> {
        serde_json::from_slice(&read_body(self).await?).map_err(|_| ())
    }
}

async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, ()> {
    const LIMIT: usize = 4 * 1024 * 1024;
    if response.content_length().is_some_and(|n| n > LIMIT as u64) {
        return Err(());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
        if chunk.len() > LIMIT - bytes.len() {
            return Err(());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
