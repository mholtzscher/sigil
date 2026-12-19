// Adapted from anomalyco/hex (MIT, Copyright (c) 2026 Christopher Langton)
use super::{
    feed::{Channel, DEV_URL, MAX_SIZE, STABLE_URL, Target},
    running_version,
};
use std::time::Duration;

pub use super::UpdateError as NetError;

#[derive(Debug)]
pub enum FeedResponse {
    NotModified,
    Missing,
    Body(Vec<u8>, Option<String>),
}

fn network(error: ureq::Error) -> NetError {
    format!("Couldn't reach GitHub: {error}").into()
}

fn agent(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .user_agent(format!("sigil/{}", running_version()))
        .build()
        .into()
}

pub fn fetch_feed(channel: Channel, etag: Option<&str>) -> Result<FeedResponse, NetError> {
    let mut request = agent(30).get(match channel {
        Channel::Stable => STABLE_URL,
        Channel::Dev => DEV_URL,
    });
    if let Some(tag) = etag {
        request = request.header("If-None-Match", tag)
    }
    let mut response = match request.call() {
        Err(ureq::Error::StatusCode(404)) => return Ok(FeedResponse::Missing),
        result => result.map_err(network)?,
    };
    if response.status() == 304 {
        return Ok(FeedResponse::NotModified);
    }
    if response.status() != 200 {
        return Err("GitHub returned an unexpected response to the update check".into());
    }
    let tag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(network)?;
    Ok(FeedResponse::Body(bytes, tag))
}

pub fn fetch_artifact(t: &Target) -> Result<Vec<u8>, NetError> {
    if t.size > MAX_SIZE {
        return Err("The update exceeds the download size limit".into());
    }
    let mut response = agent(600).get(&t.url).call().map_err(network)?;
    if response.status() != 200 {
        return Err("GitHub returned an unexpected response to the download".into());
    }
    response
        .body_mut()
        .with_config()
        .limit(t.size + 1)
        .read_to_vec()
        .map_err(network)
}
