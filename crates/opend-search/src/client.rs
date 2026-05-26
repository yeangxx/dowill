use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use reqwest::{header, StatusCode};
use tokio::time;
use tracing::debug;
use url::Url;

use crate::{url_policy::validate_fetch_url, SearchRuntimeConfig, UrlPolicyError};

const DEFAULT_RETRIES: usize = 2;

#[derive(Clone, Debug)]
pub struct WebClient {
    client: reqwest::Client,
    config: SearchRuntimeConfig,
    last_access_by_host: BTreeMap<String, Instant>,
}

#[derive(Clone, Debug)]
pub struct FetchRequest {
    pub url: String,
    pub timeout: Duration,
    pub max_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct FetchResponse {
    pub requested_url: String,
    pub final_url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub body: String,
    pub body_truncated: bool,
    pub bytes_read: usize,
    pub byte_limit: usize,
}

impl WebClient {
    pub fn new(config: SearchRuntimeConfig) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .user_agent(config.user_agent.clone())
            .redirect(reqwest::redirect::Policy::limited(8))
            .build()
            .map_err(|error| format!("failed to build web client: {error}"))?;
        Ok(Self {
            client,
            config,
            last_access_by_host: BTreeMap::new(),
        })
    }

    pub async fn fetch(&mut self, request: FetchRequest) -> Result<FetchResponse, String> {
        let started = Instant::now();
        let timeout_message = format!("request timed out after {} ms", request.timeout.as_millis());
        let safe_url = validate_fetch_url(&request.url, self.config.allow_private_network)
            .map_err(url_policy_error_message)?;
        let parsed = Url::parse(&safe_url).map_err(|error| format!("invalid url: {error}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(format!("unsupported url scheme: {}", parsed.scheme()));
        }
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        self.wait_for_host(&host).await;

        let mut last_error = Some(timeout_message.clone());
        for attempt in 0..=DEFAULT_RETRIES {
            let Some(remaining) = remaining_budget(started, request.timeout) else {
                break;
            };
            let result = time::timeout(
                remaining,
                self.client
                    .get(parsed.clone())
                    .header(header::ACCEPT, "text/html,application/xhtml+xml,application/json,application/yaml,text/yaml,text/plain;q=0.9,*/*;q=0.5")
                    .send(),
            )
            .await;
            match result {
                Ok(Ok(response)) => {
                    let status = response.status();
                    let final_url = validate_fetch_url(
                        response.url().as_str(),
                        self.config.allow_private_network,
                    )
                    .map_err(url_policy_error_message)?;
                    let content_type = response
                        .headers()
                        .get(header::CONTENT_TYPE)
                        .and_then(|value| value.to_str().ok())
                        .map(ToOwned::to_owned);
                    if is_retryable_status(status) && attempt < DEFAULT_RETRIES {
                        debug!(
                            url = request.url,
                            attempt,
                            status = status.as_u16(),
                            "retrying web fetch"
                        );
                        if sleep_before_retry(started, request.timeout, attempt).await {
                            continue;
                        }
                    }
                    if !status.is_success() {
                        return Err(format!("http status {} for {}", status.as_u16(), safe_url));
                    }
                    let Some(remaining) = remaining_budget(started, request.timeout) else {
                        last_error = Some(timeout_message.clone());
                        break;
                    };
                    let (bytes, body_truncated, bytes_read) = match time::timeout(
                        remaining,
                        read_limited_body(response, request.max_bytes),
                    )
                    .await
                    {
                        Ok(Ok(body)) => body,
                        Ok(Err(error)) => {
                            last_error = Some(error);
                            if attempt < DEFAULT_RETRIES
                                && sleep_before_retry(started, request.timeout, attempt).await
                            {
                                continue;
                            }
                            break;
                        }
                        Err(_) => {
                            last_error = Some(timeout_message.clone());
                            break;
                        }
                    };
                    let body = String::from_utf8_lossy(&bytes).to_string();
                    return Ok(FetchResponse {
                        requested_url: safe_url,
                        final_url,
                        status: status.as_u16(),
                        content_type,
                        body,
                        body_truncated,
                        bytes_read,
                        byte_limit: request.max_bytes,
                    });
                }
                Ok(Err(error)) => {
                    last_error = Some(format!("http error: {error}"));
                    if attempt < DEFAULT_RETRIES
                        && sleep_before_retry(started, request.timeout, attempt).await
                    {
                        continue;
                    }
                    break;
                }
                Err(_) => {
                    last_error = Some(timeout_message.clone());
                    break;
                }
            }
        }
        Err(last_error.unwrap_or(timeout_message))
    }

    async fn wait_for_host(&mut self, host: &str) {
        if host.is_empty() {
            return;
        }
        if let Some(last_access) = self.last_access_by_host.get(host) {
            let elapsed = last_access.elapsed();
            if elapsed < self.config.rate_limit {
                time::sleep(self.config.rate_limit - elapsed).await;
            }
        }
        self.last_access_by_host
            .insert(host.to_owned(), Instant::now());
    }
}

fn remaining_budget(started: Instant, timeout: Duration) -> Option<Duration> {
    timeout
        .checked_sub(started.elapsed())
        .filter(|value| !value.is_zero())
}

async fn read_limited_body(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool, usize), String> {
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::with_capacity(max_bytes.min(64 * 1024));
    let mut bytes_read = 0usize;
    let mut truncated = false;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("failed to read response body: {error}"))?;
        bytes_read = bytes_read.saturating_add(chunk.len());
        let remaining = max_bytes.saturating_sub(bytes.len());
        if remaining == 0 {
            truncated = true;
            break;
        }
        if chunk.len() > remaining {
            bytes.extend_from_slice(&chunk[..remaining]);
            truncated = true;
            break;
        }
        bytes.extend_from_slice(&chunk);
    }

    Ok((bytes, truncated, bytes_read))
}

fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn retry_delay(attempt: usize) -> Duration {
    Duration::from_millis(500 * (attempt as u64 + 1))
}

async fn sleep_before_retry(started: Instant, timeout: Duration, attempt: usize) -> bool {
    let delay = retry_delay(attempt);
    let Some(remaining) = remaining_budget(started, timeout) else {
        return false;
    };
    if remaining <= delay {
        return false;
    }
    time::sleep(delay).await;
    true
}

fn url_policy_error_message(error: UrlPolicyError) -> String {
    match error {
        UrlPolicyError::InvalidUrl => "invalid url".to_owned(),
        UrlPolicyError::UnsupportedUrlScheme => "unsupported url scheme".to_owned(),
        UrlPolicyError::PrivateNetworkBlocked => {
            "private network URL blocked by search policy".to_owned()
        }
    }
}
