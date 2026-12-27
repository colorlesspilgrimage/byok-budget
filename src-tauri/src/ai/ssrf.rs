//! SSRF validation and DNS-pinned HTTP client construction for LLM endpoints.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use reqwest::Client;
use tokio::net::lookup_host;
use url::Url;

use super::AiError;

#[derive(Debug, Clone)]
pub struct ValidatedEndpoint {
    pub normalized_url: String,
    pub url: Url,
    pub host: String,
    pub port: u16,
    pub socket_addrs: Vec<SocketAddr>,
    pub is_local: bool,
    pub is_loopback: bool,
    pub is_private: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IpClass {
    Loopback,
    Private,
    Cgnat,
    Public,
    BlockedAlways(&'static str),
}

fn classify_ipv4(ip: Ipv4Addr) -> IpClass {
    if ip.is_loopback() {
        return IpClass::Loopback;
    }
    if ip.is_unspecified() {
        return IpClass::BlockedAlways("unspecified IPv4 address");
    }
    if ip.is_broadcast() || ip.is_multicast() {
        return IpClass::BlockedAlways("broadcast or multicast IPv4 address");
    }
    if ip.is_link_local() {
        return IpClass::BlockedAlways("link-local / cloud metadata IPv4 address");
    }
    if ip == Ipv4Addr::new(100, 100, 100, 200) {
        return IpClass::BlockedAlways("Alibaba cloud metadata address");
    }
    if ip.is_private() {
        return IpClass::Private;
    }
    let octets = ip.octets();
    if octets[0] == 100 && (64..=127).contains(&octets[1]) {
        return IpClass::Cgnat;
    }
    IpClass::Public
}

fn classify_ip(raw: IpAddr) -> IpClass {
    let ip = raw.to_canonical();
    match ip {
        IpAddr::V4(v4) => classify_ipv4(v4),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return IpClass::Loopback;
            }
            if v6.is_unspecified() {
                return IpClass::BlockedAlways("unspecified IPv6 address");
            }
            let seg = v6.segments();
            if (seg[0] & 0xffc0) == 0xfe80 {
                return IpClass::BlockedAlways("link-local IPv6 address");
            }
            if v6.is_multicast() {
                return IpClass::BlockedAlways("multicast IPv6 address");
            }
            // Reject IPv4-compatible (non-mapped) IPv6 literals to avoid filter bypasses.
            if seg[..5].iter().all(|s| *s == 0) {
                return IpClass::BlockedAlways("IPv4-compatible IPv6 literal");
            }
            if (seg[0] & 0xfe00) == 0xfc00 {
                return IpClass::Private;
            }
            IpClass::Public
        }
    }
}

/// Synchronous URL syntax validation (used at save time and by egress preview).
/// Returns normalized base URL string with trailing slash removed.
pub fn validate_base_url_syntax(raw: &str) -> Result<(Url, String), AiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AiError::Config("base URL must not be empty".to_string()));
    }
    let mut url = Url::parse(trimmed)
        .map_err(|e| AiError::Config(format!("invalid base URL syntax: {e}")))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(AiError::Config(format!(
                "base URL scheme '{other}' is not http/https"
            )))
        }
    }
    if url.host_str().is_none() || url.host_str() == Some("") {
        return Err(AiError::Config("base URL must include a host".to_string()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AiError::Config(
            "credentials are not allowed in base URL; use API key field".to_string(),
        ));
    }
    if url.query().is_some() {
        return Err(AiError::Config(
            "query strings are not allowed on a base URL".to_string(),
        ));
    }
    if url.fragment().is_some() {
        return Err(AiError::Config(
            "URL fragments are not allowed on a base URL".to_string(),
        ));
    }
    let clean_path = url.path().trim_end_matches('/').to_string();
    url.set_path(&clean_path);
    let normalized = url.as_str().trim_end_matches('/').to_string();
    Ok((url, normalized))
}

pub fn is_loopback_host_literal(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => ip.to_canonical().is_loopback(),
        Err(_) => false,
    }
}

pub fn is_private_or_local_host_literal(host: &str) -> bool {
    if is_loopback_host_literal(host) {
        return true;
    }
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => matches!(classify_ip(ip), IpClass::Private | IpClass::Cgnat),
        Err(_) => false,
    }
}

/// Full DNS-resolving SSRF guard. Every resolved address is checked and pinned later on the client.
pub async fn validate_llm_base_url(
    raw: &str,
    allow_private_network: bool,
) -> Result<ValidatedEndpoint, AiError> {
    validate_llm_base_url_with_options(raw, allow_private_network, false).await
}

pub async fn validate_llm_base_url_with_options(
    raw: &str,
    allow_private_network: bool,
    local_only_mode: bool,
) -> Result<ValidatedEndpoint, AiError> {
    let (url, normalized_url) = validate_base_url_syntax(raw)?;
    let scheme = url.scheme();
    let host = url
        .host_str()
        .ok_or_else(|| AiError::Config("base URL missing host".to_string()))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| AiError::Config("base URL missing port".to_string()))?;

    let resolved: Vec<IpAddr> = if let Ok(literal) = host.parse::<IpAddr>() {
        vec![literal]
    } else {
        lookup_host((host.as_str(), port))
            .await
            .map_err(|e| AiError::Network(format!("DNS lookup failed for LLM host {host}: {e}")))?
            .map(|sa| sa.ip())
            .collect()
    };
    if resolved.is_empty() {
        return Err(AiError::Network(format!(
            "DNS lookup returned no addresses for host {host}"
        )));
    }

    let mut socket_addrs = Vec::new();
    let mut has_public = false;
    let mut all_loopback = true;
    let mut all_private_only = true;

    for ip in resolved {
        let ip_canon = ip.to_canonical();
        let class = classify_ip(ip_canon);
        match class {
            IpClass::Loopback => {
                all_private_only = false;
            }
            IpClass::Private | IpClass::Cgnat => {
                if !allow_private_network {
                    return Err(AiError::SsrfBlocked(format!(
                        "private network address {ip_canon} requires allow_private_network"
                    )));
                }
                all_loopback = false;
            }
            IpClass::Public => {
                has_public = true;
                all_loopback = false;
                all_private_only = false;
            }
            IpClass::BlockedAlways(reason) => {
                return Err(AiError::SsrfBlocked(format!("{reason} ({ip_canon})")));
            }
        }
        if local_only_mode && class == IpClass::Public {
            return Err(AiError::SsrfBlocked(
                "local-only mode forbids public/non-private endpoints".to_string(),
            ));
        }
        socket_addrs.push(SocketAddr::new(ip_canon, port));
    }

    if has_public && scheme != "https" {
        return Err(AiError::SsrfBlocked(
            "plain HTTP is only allowed for loopback or explicitly allowed private networks"
                .to_string(),
        ));
    }

    socket_addrs.sort();
    socket_addrs.dedup();
    let is_local = !has_public;

    Ok(ValidatedEndpoint {
        normalized_url,
        url,
        host,
        port,
        socket_addrs,
        is_local,
        is_loopback: all_loopback && is_local,
        is_private: all_private_only && is_local,
    })
}

/// Build a reqwest client with redirect following disabled and DNS pinned to validated IPs.
pub fn build_pinned_client(
    endpoint: &ValidatedEndpoint,
    local_timeout: bool,
) -> Result<Client, AiError> {
    let timeout = if local_timeout || endpoint.is_local {
        Duration::from_secs(300)
    } else {
        Duration::from_secs(120)
    };
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("byok-budget/0.1");
    // Pin hostname resolution to the exact validated socket addresses (TOCTOU / DNS rebinding guard).
    builder = builder.resolve_to_addrs(&endpoint.host, &endpoint.socket_addrs);
    builder
        .build()
        .map_err(|e| AiError::Network(format!("failed to build HTTP client: {}", e.without_url())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn metadata_and_link_local_always_blocked() {
        for url in [
            "http://169.254.169.254/latest/meta-data",
            "http://100.100.100.200/v1",
            "http://0.0.0.0/v1",
        ] {
            assert!(validate_llm_base_url(url, true).await.is_err(), "{url}");
        }
        assert!(validate_llm_base_url("http://[fe80::1]/v1", true)
            .await
            .is_err());
        assert!(
            validate_llm_base_url("http://[::ffff:169.254.169.254]/v1", true)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn private_requires_flag_and_loopback_http_allowed() {
        assert!(validate_llm_base_url("http://127.0.0.1:11434/v1", false)
            .await
            .is_ok());
        assert!(validate_llm_base_url("http://[::1]:11434/v1", false)
            .await
            .is_ok());
        assert!(validate_llm_base_url("http://192.168.1.50:11434/v1", false)
            .await
            .is_err());
        let ep = validate_llm_base_url("http://192.168.1.50:11434/v1", true)
            .await
            .unwrap();
        assert!(ep.is_local && ep.is_private);
        assert!(validate_llm_base_url("http://100.64.1.5/v1", false)
            .await
            .is_err());
        assert!(validate_llm_base_url("http://100.64.1.5/v1", true)
            .await
            .is_ok());
    }

    #[test]
    fn credentials_and_query_and_fragment_rejected() {
        for url in [
            "http://user:pass@127.0.0.1:11434/v1",
            "http://127.0.0.1/v1?token=abc",
            "http://127.0.0.1/v1#frag",
            "ftp://127.0.0.1/v1",
        ] {
            assert!(validate_base_url_syntax(url).is_err(), "{url}");
        }
        let (_, norm) = validate_base_url_syntax("http://127.0.0.1:11434/v1///").unwrap();
        assert_eq!(norm, "http://127.0.0.1:11434/v1");
    }

    #[tokio::test]
    async fn public_http_rejected_and_local_only_blocks_https() {
        assert!(validate_llm_base_url("http://1.1.1.1/v1", true)
            .await
            .is_err());
        let pub_ip = validate_llm_base_url("https://1.1.1.1/v1", false)
            .await
            .unwrap();
        assert!(!pub_ip.is_local);
        assert!(
            validate_llm_base_url_with_options("https://1.1.1.1/v1", false, true)
                .await
                .is_err()
        );
        assert!(validate_llm_base_url("http://[::ffff:1.1.1.1]/v1", true)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn dns_pin_client_and_localhost_resolution() {
        let ep = validate_llm_base_url("http://localhost:12345/v1", false)
            .await
            .unwrap();
        assert!(!ep.socket_addrs.is_empty());
        assert!(ep.is_loopback);
        let _client = build_pinned_client(&ep, true).unwrap();
    }
}
