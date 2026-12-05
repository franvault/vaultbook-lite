use std::fmt;
use url::{Host, Url};

/// Strictly allowlisted official Polymarket read-only hosts.
/// Any outbound HTTP or WebSocket connection targeting a host outside this
/// compile-time list is rejected before a socket is ever opened.
pub const ALLOWED_HTTPS_HOSTS: &[&str] = &["clob.polymarket.com", "gamma-api.polymarket.com"];

pub const ALLOWED_WSS_HOSTS: &[&str] = &[
    "ws-subscriptions-clob.polymarket.com",
    "ws-live-data.polymarket.com",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllowlistError {
    InvalidUrl(String),
    ForbiddenScheme(String),
    CredentialsNotAllowed,
    IpAddressNotAllowed(String),
    HostNotAllowlisted(String),
    NonStandardPort(u16),
}

impl fmt::Display for AllowlistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(e) => write!(f, "invalid URL: {e}"),
            Self::ForbiddenScheme(s) => {
                write!(f, "forbidden URL scheme: {s} (only https/wss allowed)")
            }
            Self::CredentialsNotAllowed => write!(
                f,
                "URL userinfo/credentials are strictly forbidden in Lite mode"
            ),
            Self::IpAddressNotAllowed(ip) => write!(f, "direct IP egress is forbidden: {ip}"),
            Self::HostNotAllowlisted(h) => write!(f, "egress host rejected by allowlist: {h}"),
            Self::NonStandardPort(p) => write!(f, "non-standard port rejected by allowlist: {p}"),
        }
    }
}

impl std::error::Error for AllowlistError {}

/// Validates an outbound HTTPS URL against the strict Polymarket read-only allowlist.
pub fn validate_https_url(raw: &str) -> Result<Url, AllowlistError> {
    let url = Url::parse(raw).map_err(|e| AllowlistError::InvalidUrl(e.to_string()))?;
    if url.scheme() != "https" {
        return Err(AllowlistError::ForbiddenScheme(url.scheme().to_string()));
    }
    validate_common(&url, ALLOWED_HTTPS_HOSTS)
}

/// Validates an outbound WSS URL against the strict Polymarket WebSocket allowlist.
pub fn validate_wss_url(raw: &str) -> Result<Url, AllowlistError> {
    let url = Url::parse(raw).map_err(|e| AllowlistError::InvalidUrl(e.to_string()))?;
    if url.scheme() != "wss" {
        return Err(AllowlistError::ForbiddenScheme(url.scheme().to_string()));
    }
    validate_common(&url, ALLOWED_WSS_HOSTS)
}

fn validate_common(url: &Url, allowed_hosts: &[&str]) -> Result<Url, AllowlistError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AllowlistError::CredentialsNotAllowed);
    }

    if let Some(port) = url.port() {
        if port != 443 {
            return Err(AllowlistError::NonStandardPort(port));
        }
    }

    let domain = match url.host() {
        Some(Host::Domain(d)) => d.to_ascii_lowercase(),
        Some(Host::Ipv4(ip)) => return Err(AllowlistError::IpAddressNotAllowed(ip.to_string())),
        Some(Host::Ipv6(ip)) => return Err(AllowlistError::IpAddressNotAllowed(ip.to_string())),
        None => return Err(AllowlistError::InvalidUrl("missing host".to_string())),
    };

    if allowed_hosts.iter().any(|allowed| *allowed == domain) {
        Ok(url.clone())
    } else {
        Err(AllowlistError::HostNotAllowlisted(domain))
    }
}

/// Read-only HTTP client wrapper that enforces host allowlisting and disables redirects
/// so a compromised upstream redirect can never bounce traffic to an unauthorized host.
#[derive(Clone)]
pub struct SafeHttpClient {
    inner: reqwest::Client,
}

impl SafeHttpClient {
    pub fn new() -> Result<Self, String> {
        let inner = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("vaultbook-lite/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .map_err(|e| format!("failed to build SafeHttpClient: {e}"))?;
        Ok(Self { inner })
    }

    /// Executes an allowlist-verified HTTPS GET request.
    pub async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        raw_url: &str,
    ) -> Result<T, String> {
        let url = validate_https_url(raw_url).map_err(|e| e.to_string())?;
        let resp = self
            .inner
            .get(url)
            .send()
            .await
            .map_err(|e| format!("HTTP GET error: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("HTTP status {}", resp.status()));
        }

        resp.json::<T>()
            .await
            .map_err(|e| format!("JSON decode error: {e}"))
    }
}
