//! Rust-native client for Google's public Digital Asset Links API.
//!
//! This module performs public website-to-asset relationship lookups only.
//! It does not authenticate Google accounts, inspect private Drive data, or
//! access undocumented Google endpoints.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::time::Duration;

const API_ENDPOINT: &str = "https://digitalassetlinks.googleapis.com/v1/statements:list";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DalStatement {
    pub source: serde_json::Value,
    pub relation: String,
    pub target: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DalResponse {
    #[serde(default)]
    pub statements: Vec<DalStatement>,
    #[serde(rename = "maxAge")]
    pub max_age: String,
}

/// Validate a DNS hostname. Accepts ASCII DNS labels, including punycode,
/// and deliberately rejects schemes, paths, ports, credentials and IP literals.
pub fn validate_domain(domain: &str) -> Result<(), &'static str> {
    if domain.is_empty()
        || domain.len() > 253
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("://")
        || domain
            .bytes()
            .any(|byte| matches!(byte, b'/' | b'?' | b'#' | b'@' | b':' | b'%' | 0x5c))
        || domain.parse::<std::net::IpAddr>().is_ok()
    {
        return Err("provide a DNS hostname without a scheme, path, port or IP literal");
    }

    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2
        || labels.iter().any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err("invalid DNS hostname");
    }
    Ok(())
}

fn encode_query_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn request_url(domain: &str, api_key: &str) -> String {
    let source = format!("https://{domain}");
    let relation = "delegate_permission/common.handle_all_urls";
    format!(
        "{API_ENDPOINT}?source.web.site={}&relation={}&key={}",
        encode_query_component(&source),
        encode_query_component(relation),
        encode_query_component(api_key),
    )
}

/// List public Digital Asset Links statements published by a website.
///
/// The API key must be supplied by the caller (normally from the
/// GOOGLE_API_KEY environment variable). It is never included in returned
/// data or error messages. Redirects are disabled and the response is bounded.
pub fn list_web_statements(domain: &str, api_key: &str) -> Result<DalResponse, String> {
    validate_domain(domain).map_err(str::to_owned)?;
    if api_key.is_empty() || api_key.len() > 512 || api_key.chars().any(char::is_control) {
        return Err("GOOGLE_API_KEY is missing or invalid".into());
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout_read(READ_TIMEOUT)
        .redirects(0)
        .build();

    // Do not log this URL: Google API keys are query parameters.
    let response = match agent.get(&request_url(domain, api_key)).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, _)) => {
            return Err(format!(
                "Google Digital Asset Links API returned HTTP {status}"
            ));
        }
        Err(_) => return Err("Google Digital Asset Links request failed".into()),
    };

    if response.status() != 200 {
        return Err(format!(
            "Google Digital Asset Links API returned HTTP {}",
            response.status()
        ));
    }
    let content_type = response.header("Content-Type").unwrap_or("");
    if !content_type
        .to_ascii_lowercase()
        .starts_with("application/json")
    {
        return Err("Google Digital Asset Links API returned a non-JSON response".into());
    }

    let mut body = Vec::new();
    response
        .into_reader()
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .map_err(|_| "failed to read Google Digital Asset Links response")?;
    if body.len() > MAX_RESPONSE_BYTES {
        return Err("Google Digital Asset Links response exceeds 1 MiB".into());
    }

    serde_json::from_slice(&body)
        .map_err(|_| "Google Digital Asset Links response was invalid JSON".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_dns_hostnames_and_rejects_url_or_ip_input() {
        assert!(validate_domain("example.com").is_ok());
        assert!(validate_domain("sub.example.co.uk").is_ok());
        assert!(validate_domain("xn--bcher-kva.example").is_ok());
        for invalid in [
            "",
            "localhost",
            "https://example.com",
            "example.com/path",
            "example.com:443",
            "user@example.com",
            "127.0.0.1",
            "example..com",
            "-bad.example",
            "bad-.example",
            "bad_name.example",
        ] {
            assert!(validate_domain(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn query_components_are_percent_encoded() {
        assert_eq!(
            encode_query_component("https://example.com"),
            "https%3A%2F%2Fexample.com"
        );
        assert_eq!(
            encode_query_component("delegate_permission/common.handle_all_urls"),
            "delegate_permission%2Fcommon.handle_all_urls"
        );
    }

    #[test]
    fn request_url_contains_only_encoded_query_values() {
        let url = request_url("example.com", "key+/=");
        assert!(url.starts_with(API_ENDPOINT));
        assert!(url.contains("source.web.site=https%3A%2F%2Fexample.com"));
        assert!(url.contains("relation=delegate_permission%2Fcommon.handle_all_urls"));
        assert!(url.ends_with("key=key%2B%2F%3D"));
    }

    #[test]
    fn parses_google_statement_response() -> Result<(), Box<dyn std::error::Error>> {
        let input = br#"{
            "statements": [{
                "source": {"web": {"site": "https://example.com"}},
                "relation": "delegate_permission/common.handle_all_urls",
                "target": {"android_app": {"package_name": "org.example.app"}}
            }],
            "maxAge": "3600s"
        }"#;
        let response: DalResponse = serde_json::from_slice(input)?;
        assert_eq!(response.statements.len(), 1);
        assert_eq!(response.max_age, "3600s");
        assert_eq!(
            response.statements[0].relation,
            "delegate_permission/common.handle_all_urls"
        );
        Ok(())
    }

    #[test]
    fn parses_empty_statement_response() -> Result<(), Box<dyn std::error::Error>> {
        let response: DalResponse = serde_json::from_slice(br#"{"statements":[],"maxAge":"60s"}"#)?;
        assert!(response.statements.is_empty());
        assert_eq!(response.max_age, "60s");
        Ok(())
    }
}
