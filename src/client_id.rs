use anyhow::{Context, Result, anyhow};
use reqwest::Client;
use serde::Deserialize;

pub const FALLBACK_CLIENT_ID: &str = "QhVEWrrJKvW4uSU5u5EoI0FTXYUGzy5k";
/// OAuth client id used by SoundCloud's authorize/token endpoints. It is
/// separate from the expiring web API client id above: the web client id
/// returns the modern AAC/CENC metadata, while this id owns the
/// `secure.soundcloud.com/oauth2_callback` redirect registration.
pub const OAUTH_CLIENT_ID: &str = "cmBYJoehwPPHLkKD9pjZXL0lIPgeYNb2";
/// Old API client id from 0.1.0. SoundCloud now answers it with legacy
/// metadata that omits the CENC AAC transcodings, so stored API ids must be
/// refreshed instead of reused.
pub const LEGACY_CLIENT_ID: &str = OAUTH_CLIENT_ID;
const WEB_HOME: &str = "https://soundcloud.com/";

pub fn stored_or_fallback(id: Option<&str>) -> String {
    id.filter(|v| v.len() >= 20 && *v != LEGACY_CLIENT_ID)
        .unwrap_or(FALLBACK_CLIENT_ID)
        .to_string()
}

/// Fetches the current public web API client id from SoundCloud's page
/// hydration. This is the id that exposes AAC/CENC transcodings in track
/// metadata and stream resolution.
pub async fn discover(client: &Client) -> Result<String> {
    discover_from_hydration(client).await
}

async fn discover_from_hydration(client: &Client) -> Result<String> {
    let html = client
        .get(WEB_HOME)
        .send()
        .await
        .with_context(|| format!("GET {WEB_HOME}"))?
        .error_for_status()?;
    let html = String::from_utf8(crate::api::bounded_body(html, 2 * 1024 * 1024).await?)?;
    extract_hydration_client_id(&html)
        .ok_or_else(|| anyhow!("apiClient id not found in web hydration"))
}

fn extract_hydration_client_id(html: &str) -> Option<String> {
    let marker = "window.__sc_hydration";
    let pos = html.find(marker)?;
    let rest = &html[pos + marker.len()..];
    let start = rest.find('[')?;
    let mut de = serde_json::Deserializer::from_str(&rest[start..]);
    let value = serde_json::Value::deserialize(&mut de).ok()?;
    for item in value.as_array()? {
        if item.get("hydratable").and_then(|v| v.as_str()) != Some("apiClient") {
            continue;
        }
        let id = item
            .get("data")
            .and_then(|v| v.get("id"))
            .and_then(|v| v.as_str())?;
        if (20..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Some(id.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hydration() {
        let html = r#"<script>window.__sc_hydration = [{"hydratable":"apiClient","data":{"id":"QhVEWrrJKvW4uSU5u5EoI0FTXYUGzy5k","isExpiring":true}}];</script>"#;
        assert_eq!(
            extract_hydration_client_id(html).as_deref(),
            Some("QhVEWrrJKvW4uSU5u5EoI0FTXYUGzy5k")
        );
    }

    #[test]
    fn stored_legacy_api_id_is_not_reused() {
        assert_eq!(
            stored_or_fallback(Some(OAUTH_CLIENT_ID)),
            FALLBACK_CLIENT_ID
        );
        assert_eq!(
            stored_or_fallback(Some(FALLBACK_CLIENT_ID)),
            FALLBACK_CLIENT_ID
        );
    }
}
