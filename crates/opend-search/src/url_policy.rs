use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::search::canonicalize_http_url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UrlPolicyError {
    InvalidUrl,
    UnsupportedUrlScheme,
    PrivateNetworkBlocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicyDecision {
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<UrlPolicyError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub fn normalize_url(url: &str) -> Option<String> {
    canonicalize_http_url(url)
}

pub fn validate_fetch_url(
    url: &str,
    allow_private_network: bool,
) -> Result<String, UrlPolicyError> {
    let canonical = canonicalize_fetch_url(url).ok_or(UrlPolicyError::InvalidUrl)?;
    let parsed = Url::parse(&canonical).map_err(|_| UrlPolicyError::InvalidUrl)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(UrlPolicyError::UnsupportedUrlScheme);
    }
    let decision = classify_url_policy(&parsed, allow_private_network);
    if decision.allowed {
        Ok(canonical)
    } else {
        Err(decision.error.unwrap_or(UrlPolicyError::InvalidUrl))
    }
}

fn canonicalize_fetch_url(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || url.starts_with("//") {
        return None;
    }
    let mut parsed = Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    parsed.set_fragment(None);
    Some(parsed.to_string())
}

pub fn classify_url_policy(url: &Url, allow_private_network: bool) -> NetworkPolicyDecision {
    if !matches!(url.scheme(), "http" | "https") {
        return NetworkPolicyDecision {
            allowed: false,
            error: Some(UrlPolicyError::UnsupportedUrlScheme),
            reason: Some(format!("unsupported URL scheme: {}", url.scheme())),
        };
    }
    if allow_private_network {
        return NetworkPolicyDecision {
            allowed: true,
            error: None,
            reason: None,
        };
    }
    let Some(host) = url.host_str() else {
        return NetworkPolicyDecision {
            allowed: false,
            error: Some(UrlPolicyError::InvalidUrl),
            reason: Some("URL host is required".to_owned()),
        };
    };
    if is_private_host(host) {
        return NetworkPolicyDecision {
            allowed: false,
            error: Some(UrlPolicyError::PrivateNetworkBlocked),
            reason: Some(format!("private or local network host is blocked: {host}")),
        };
    }
    NetworkPolicyDecision {
        allowed: true,
        error: None,
        reason: None,
    }
}

pub fn allowed_by_domains(url: &str, allowed_domains: &[String]) -> bool {
    if allowed_domains.is_empty() {
        return true;
    }
    let Some(host) = host_of(url) else {
        return false;
    };
    allowed_domains.iter().any(|domain| {
        let domain = domain.trim().trim_start_matches("*.").to_ascii_lowercase();
        !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
    })
}

pub fn is_private_host(host: &str) -> bool {
    let host = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host == "metadata.google.internal"
        || host == "169.254.169.254"
    {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(is_private_ip)
}

pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_private_ipv4(ip),
        IpAddr::V6(ip) => is_private_ipv6(ip),
    }
}

fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.octets()[0] == 0
        || ip.octets() == [100, 100, 100, 200]
}

fn is_private_ipv6(ip: Ipv6Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.segments()[0] & 0xffc0 == 0xfe80
        || ip.segments()[0] & 0xfe00 == 0xfc00
}

fn host_of(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(|host| host.to_ascii_lowercase()))
}
