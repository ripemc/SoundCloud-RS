use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::model::UserLite;

pub const REDIRECT_URI: &str = "https://secure.soundcloud.com/oauth2_callback";
pub const AUTH_URL: &str = "https://secure.soundcloud.com/authorize";
pub const TOKEN_URL: &str = "https://secure.soundcloud.com/oauth/token";
const MAGIC: &[u8; 4] = b"SCR1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub access_token: String,
    #[serde(default)]
    pub paired: bool,
    #[serde(default)]
    pub browser_client: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: i64,
    #[serde(default)]
    pub user: Option<UserLite>,
}

impl Session {
    pub fn zeroize(&mut self) {
        use zeroize::Zeroize;
        self.access_token.zeroize();
        if let Some(t) = &mut self.refresh_token {
            t.zeroize();
        }
    }

    fn refresh_client_id(&self) -> &str {
        self.browser_client
            .as_deref()
            .unwrap_or(crate::client_id::OAUTH_CLIENT_ID)
    }

    pub fn needs_refresh(&self) -> bool {
        !self.paired && self.refresh_token.is_some() && now_unix() + 90 >= self.expires_at
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let plain = Zeroizing::new(serde_json::to_vec(self)?);
        let cipher = crate::secure::protect(&plain)?;
        let mut out = Vec::with_capacity(4 + cipher.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&cipher);
        crate::paths::atomic_write(path, &out)
    }

    pub fn load(path: &Path) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        if data.len() < 5 || &data[..4] != MAGIC {
            return None;
        }
        let plain = Zeroizing::new(crate::secure::unprotect(&data[4..]).ok()?);
        serde_json::from_slice(&plain).ok()
    }

    pub fn clear_file(path: &Path) -> std::io::Result<()> {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoginAttempt {
    pub auth_url: String,
    pub verifier: String,
    pub state: String,
}

pub fn begin_login(client_id: &str) -> Result<LoginAttempt> {
    begin_with_redirect(client_id, REDIRECT_URI)
}
pub fn begin_with_redirect(client_id: &str, redirect: &str) -> Result<LoginAttempt> {
    let mut verifier_bytes = [0u8; 32];
    getrandom::fill(&mut verifier_bytes).map_err(|e| anyhow!("random: {e}"))?;
    let verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));

    let mut state_bytes = [0u8; 16];
    getrandom::fill(&mut state_bytes).map_err(|e| anyhow!("random: {e}"))?;
    let state = URL_SAFE_NO_PAD.encode(state_bytes);

    let mut url = url::Url::parse(AUTH_URL)?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("client_id", client_id);
        q.append_pair("redirect_uri", redirect);
        q.append_pair("response_type", "code");
        q.append_pair("code_challenge", &challenge);
        q.append_pair("code_challenge_method", "S256");
        q.append_pair("state", &state);
        q.append_pair("origin", "soundcloud");
        q.append_pair("tracking", "local");
    }
    Ok(LoginAttempt {
        auth_url: url.to_string(),
        verifier,
        state,
    })
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct LoginResultFile {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

pub fn helper_path() -> Result<PathBuf> {
    std::env::current_exe().context("current exe")
}

/// Blocking: spawns the WebView2 login helper (this same executable with
/// `--login-helper`) and waits for it.
pub fn run_login_helper(
    auth_url: &str,
    out_file: &Path,
    proxy: Option<String>,
) -> Result<LoginResultFile> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| anyhow!("random: {e}"))?;
    let out_file = &out_file.with_extension(format!("{}.json", URL_SAFE_NO_PAD.encode(nonce)));
    let helper = helper_path()?;
    let mut command = Command::new(&helper);
    if let Some(arg) = proxy {
        command.arg(arg);
    }
    let mut child = command
        .arg("--login-helper")
        .arg("--url")
        .arg(auth_url)
        .arg("--out")
        .arg(out_file)
        .spawn()
        .with_context(|| format!("launch {}", helper.display()))?;

    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().context("wait for login window")? {
            break status;
        }
        if started.elapsed() >= Duration::from_secs(600) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(out_file);
            return Err(anyhow!("Истекло время ожидания входа. Попробуйте снова."));
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let result = std::fs::read(out_file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LoginResultFile>(&bytes).ok());
    let _ = std::fs::remove_file(out_file);

    match result {
        Some(r) if r.error.is_none() && r.code.is_some() => Ok(r),
        Some(r) => Err(anyhow!(r.error.unwrap_or_else(|| "login cancelled".into()))),
        None if status.success() => Err(anyhow!("login window closed without a result")),
        None => Err(anyhow!("login window closed")),
    }
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}

#[derive(Debug)]
pub struct InvalidGrant;
impl std::fmt::Display for InvalidGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Авторизация отклонена")
    }
}
impl std::error::Error for InvalidGrant {}

async fn request_token(http: &Client, form: &[(&str, String)]) -> Result<TokenResponse> {
    let resp = http
        .post(TOKEN_URL)
        .header("Accept", "application/json")
        .header("Origin", "https://secure.soundcloud.com")
        .header("Referer", "https://secure.soundcloud.com/")
        .form(form)
        .send()
        .await
        .context("token endpoint")?;
    let status = resp.status();
    let text = crate::api::bounded_body(resp, 65536).await?;
    if !status.is_success() {
        if status.as_u16() == 401
            || (status.as_u16() == 400
                && serde_json::from_slice::<serde_json::Value>(&text)
                    .ok()
                    .is_some_and(|v| v["error"] == "invalid_grant"))
        {
            return Err(InvalidGrant.into());
        }
        return Err(anyhow!("Сервер авторизации вернул HTTP {status}"));
    }
    serde_json::from_slice(&text).context("decode token response")
}

pub async fn exchange_code(
    http: &Client,
    client_id: &str,
    attempt: &LoginAttempt,
    code: &str,
) -> Result<Session> {
    exchange(http, client_id, attempt, code, REDIRECT_URI, None).await
}

pub async fn exchange(
    http: &Client,
    client_id: &str,
    attempt: &LoginAttempt,
    code: &str,
    redirect: &str,
    secret: Option<&str>,
) -> Result<Session> {
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("client_id", client_id.to_string()),
        ("redirect_uri", redirect.to_string()),
        ("code_verifier", attempt.verifier.clone()),
        ("code", code.to_string()),
    ];
    if let Some(secret) = secret {
        form.push(("client_secret", secret.to_owned()));
    }
    let token = request_token(http, &form).await?;
    let expires_in = token.expires_in.unwrap_or(3600).clamp(60, 7 * 24 * 3600);
    Ok(Session {
        paired: false,
        browser_client: secret.map(|_| client_id.to_owned()),
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        expires_at: now_unix() + expires_in,
        user: None,
    })
}

pub async fn refresh_session(http: &Client, old: &Session) -> Result<Session> {
    if old.paired {
        return Err(anyhow!("Нужен повторный вход через OAuth."));
    }
    let client_id = old.refresh_client_id();
    let refresh = old
        .refresh_token
        .as_ref()
        .ok_or_else(|| anyhow!("no refresh token"))?;
    let mut form = vec![
        ("grant_type", "refresh_token".to_string()),
        ("client_id", client_id.to_string()),
        ("refresh_token", refresh.clone()),
    ];
    if old.browser_client.is_some() {
        let app = crate::browser_login::Registration::load()?;
        if app.client_id != client_id {
            return Err(anyhow!("Изменилась регистрация OAuth. Войдите заново."));
        }
        form.push(("client_secret", app.client_secret));
    }
    let token = request_token(http, &form).await?;
    let expires_in = token.expires_in.unwrap_or(3600).clamp(60, 7 * 24 * 3600);
    Ok(Session {
        paired: old.paired,
        browser_client: old.browser_client.clone(),
        access_token: token.access_token,
        refresh_token: token.refresh_token.or_else(|| old.refresh_token.clone()),
        expires_at: now_unix() + expires_in,
        user: old.user.clone(),
    })
}

pub fn session_from_input(input: &str, user: Option<UserLite>) -> Result<Session> {
    let (access, refresh, expires_in) = parse_token_input(input)?;
    let access = access.trim();
    if access.len() < 16 || access.chars().any(|c| c.is_whitespace()) {
        return Err(anyhow!("token looks invalid"));
    }
    // A pasted browser oauth_token is long-lived, but its real expiry is
    // server-side. If it stops working the UI asks the user to sign in again.
    let lifetime = expires_in
        .unwrap_or(30 * 24 * 3600)
        .clamp(60, 365 * 24 * 3600);
    Ok(Session {
        paired: false,
        browser_client: None,
        access_token: access.to_string(),
        refresh_token: refresh,
        expires_at: now_unix() + lifetime,
        user,
    })
}

pub fn parse_token_input(input: &str) -> Result<(String, Option<String>, Option<i64>)> {
    let trimmed = input.trim();
    if trimmed.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(trimmed).context("invalid JSON")?;
        let access = v
            .get("access_token")
            .or_else(|| v.get("oauth_token"))
            .and_then(|x| x.as_str())
            .ok_or_else(|| anyhow!("access_token not found"))?;
        let refresh = v
            .get("refresh_token")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        let expires = v.get("expires_in").and_then(|x| x.as_i64());
        return Ok((access.to_string(), refresh, expires));
    }
    // Accept a raw Cookie header as well: "oauth_token=...; other=...".
    if let Some(pos) = trimmed.find("oauth_token=") {
        let rest = &trimmed[pos + "oauth_token=".len()..];
        let end = rest
            .find(|c: char| c == ';' || c.is_whitespace())
            .unwrap_or(rest.len());
        let token = rest[..end].trim().trim_matches('"');
        if token.len() >= 16 {
            return Ok((token.to_string(), None, None));
        }
    }
    Ok((trimmed.to_string(), None, None))
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_shape() {
        let a = begin_login("test-client-id").unwrap();
        assert_eq!(a.verifier.len(), 43);
        assert!(a.auth_url.contains("code_challenge_method=S256"));
        assert!(
            a.auth_url
                .contains("redirect_uri=https%3A%2F%2Fsecure.soundcloud.com%2Foauth2_callback")
        );
    }

    #[test]
    fn parses_json_token() {
        let (a, r, e) = parse_token_input(
            r#"{"access_token":"abcdefghijklmnop","refresh_token":"x","expires_in":3600}"#,
        )
        .unwrap();
        assert_eq!(a, "abcdefghijklmnop");
        assert_eq!(r.as_deref(), Some("x"));
        assert_eq!(e, Some(3600));
    }

    #[test]
    fn parses_cookie_header() {
        let (a, _, _) =
            parse_token_input("Cookie: foo=bar; oauth_token=abcdefghijklmnop; x=y").unwrap();
        assert_eq!(a, "abcdefghijklmnop");
    }
}

#[test]
fn refresh_uses_oauth_registration_independently_of_metadata() {
    let mut session: Session = serde_json::from_str(r#"{"access_token":"test"}"#).unwrap();
    assert_eq!(
        session.refresh_client_id(),
        crate::client_id::OAUTH_CLIENT_ID
    );
    assert_ne!(
        session.refresh_client_id(),
        crate::client_id::FALLBACK_CLIENT_ID
    );
    session.browser_client = Some("registered".into());
    assert_eq!(session.refresh_client_id(), "registered");
}

#[test]
fn paired_sessions_do_not_start_unsupported_refresh() {
    let mut session: Session =
        serde_json::from_str(r#"{"access_token":"test","refresh_token":"test","expires_at":1}"#)
            .unwrap();
    assert!(session.needs_refresh());
    session.paired = true;
    assert!(!session.needs_refresh());
}
