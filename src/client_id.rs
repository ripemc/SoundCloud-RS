use anyhow::{Context, Result, anyhow};
use reqwest::Client;
use url::Url;

pub const FALLBACK_CLIENT_ID: &str = "cmBYJoehwPPHLkKD9pjZXL0lIPgeYNb2";
const AUTH_HOST: &str = "https://secure.soundcloud.com";

/// The web player's public client id is embedded in SoundCloud's auth bundle.
/// Fetch it at runtime instead of baking a value that may rotate.
pub async fn discover(client: &Client) -> Result<String> {
    let mut last_err = None;
    for page in ["/signin", "/authorize"] {
        match discover_from_page(client, page).await {
            Ok(id) => return Ok(id),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("client_id not found")))
}

async fn discover_from_page(client: &Client, page: &str) -> Result<String> {
    let url = format!("{AUTH_HOST}{page}");
    let html = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?
        .error_for_status()?;

    let html = String::from_utf8(crate::api::bounded_body(html, 1024 * 1024).await?)?;
    let mut scripts = Vec::new();
    for src in script_sources(&html) {
        let Ok(u) = Url::parse(&src) else { continue };
        if u.scheme() != "https" {
            continue;
        }
        let host_ok = u
            .host_str()
            .is_some_and(|h| h == "secure.sndcdn.com" || h == "secure.soundcloud.com");
        if !host_ok {
            continue;
        }
        let path = u.path();
        if path.contains("app-") || path.contains("web_auth-") {
            scripts.push(u);
        }
    }

    for script in scripts {
        let js = client
            .get(script.as_str())
            .send()
            .await
            .with_context(|| format!("GET {script}"))?
            .error_for_status()?;
        let js = String::from_utf8(crate::api::bounded_body(js, 8 * 1024 * 1024).await?)?;
        if let Some(id) = extract_client_id(&js) {
            return Ok(id);
        }
    }
    Err(anyhow!("client_id not found on {page}"))
}

fn script_sources(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("src=\"") {
        rest = &rest[pos + 5..];
        if let Some(end) = rest.find('"') {
            out.push(rest[..end].to_string());
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    out
}

fn extract_client_id(js: &str) -> Option<String> {
    for needle in ["client_id:\"", "client_id=\"", "client_id=", "clientId:\""] {
        let mut rest = js;
        while let Some(pos) = rest.find(needle) {
            rest = &rest[pos + needle.len()..];
            let candidate: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            if (20..=64).contains(&candidate.len()) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_id() {
        let js = r#"fetch("https://secure.soundcloud.com/oauth/token",{client_id:"cmBYJoehwPPHLkKD9pjZXL0lIPgeYNb2"})"#;
        assert_eq!(
            extract_client_id(js).as_deref(),
            Some("cmBYJoehwPPHLkKD9pjZXL0lIPgeYNb2")
        );
    }

    #[test]
    fn parses_scripts() {
        let html = r#"<script crossorigin src="https://secure.sndcdn.com/app-123.js"></script>"#;
        assert_eq!(
            script_sources(html),
            vec!["https://secure.sndcdn.com/app-123.js"]
        );
    }
}
