//! Desktop OAuth with a user-supplied application registration. No bundled secrets.
use crate::{auth, shell::Browser};
use anyhow::{Context, Result, anyhow, bail};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::{Duration, timeout},
};

#[derive(serde::Deserialize)]
pub struct Registration {
    pub client_id: String,
    pub client_secret: String,
    redirect_uri: String,
}

pub fn configured() -> bool {
    std::env::var_os("SC_OAUTH_CONFIG").is_some_and(|p| !p.is_empty())
}

impl Registration {
    pub fn load() -> Result<Self> {
        let path = std::env::var_os("SC_OAUTH_CONFIG")
            .context("Не задан файл регистрации OAuth (SC_OAUTH_CONFIG).")?;
        let file = std::fs::File::open(path).context("Не удалось открыть настройки OAuth.")?;
        let app: Self = serde_json::from_reader(std::io::Read::take(file, 16384))
            .map_err(|_| anyhow!("Проверьте формат настроек OAuth."))?;
        if app.client_id.trim().is_empty() || app.client_secret.trim().is_empty() {
            bail!("Не задана регистрация OAuth.");
        }
        app.port()?;
        Ok(app)
    }
    fn port(&self) -> Result<u16> {
        let port = self
            .redirect_uri
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.strip_suffix("/callback"))
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|p| {
                *p >= 1024 && self.redirect_uri == format!("http://127.0.0.1:{p}/callback")
            });
        port.context("Нужен redirect_uri вида http://127.0.0.1:17824/callback.")
    }
}

fn callback(line: &str, state: &str) -> Option<Result<String>> {
    let mut parts = line.split_ascii_whitespace();
    if parts.next() != Some("GET") {
        return None;
    }
    let query = parts.next()?.strip_prefix("/callback?")?;
    if !matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")) || parts.next().is_some() {
        return None;
    }
    let (mut code, mut nonce, mut denied) = (None, None, false);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "state" if nonce.is_none() => nonce = Some(value),
            "code" if code.is_none() => code = Some(value),
            "state" | "code" => return None,
            "error" => denied = true,
            _ => {}
        }
    }
    if nonce.as_deref() != Some(state) {
        return None;
    }
    if denied {
        return Some(Err(anyhow!("Доступ к SoundCloud не предоставлен.")));
    }
    Some(
        code.filter(|s| !s.trim().is_empty())
            .map(|s| s.into_owned())
            .context("SoundCloud не вернул код."),
    )
}

async fn wait(listener: TcpListener, state: &str) -> Result<String> {
    loop {
        let (mut socket, _) = listener.accept().await?;
        let mut line = String::new();
        let read = async {
            BufReader::new((&mut socket).take(8192))
                .read_line(&mut line)
                .await
        };
        if !matches!(timeout(Duration::from_secs(2), read).await, Ok(Ok(_)))
            || !line.ends_with('\n')
        {
            continue;
        }
        let result = callback(&line, state);
        let (status, msg) = match &result {
            Some(Ok(_)) => ("200 OK", "Вернитесь в SoundCloud RS для проверки входа."),
            Some(Err(_)) => ("400 Bad Request", "Вход отменён."),
            None => ("400 Bad Request", "Неверный запрос."),
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{msg}"
        );
        let _ = socket.write_all(response.as_bytes()).await;
        if let Some(result) = result {
            return result;
        }
    }
}

pub async fn login(http: &reqwest::Client, browser: Browser) -> Result<auth::Session> {
    let app = Registration::load()?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, app.port()?))
        .await
        .context("Не удалось открыть локальный порт OAuth. Возможно, уже выполняется вход.")?;
    let attempt = auth::begin_with_redirect(&app.client_id, &app.redirect_uri)?;
    if !browser.open(&attempt.auth_url) {
        bail!("Не удалось открыть браузер. Выберите другой.");
    }
    let code = timeout(Duration::from_secs(600), wait(listener, &attempt.state))
        .await
        .context("Время ожидания входа истекло.")??;
    let mut session = auth::exchange(
        http,
        &app.client_id,
        &attempt,
        &code,
        &app.redirect_uri,
        Some(&app.client_secret),
    )
    .await?;
    let response = http
        .get("https://api.soundcloud.com/me")
        .header("Authorization", format!("OAuth {}", session.access_token))
        .send()
        .await
        .context("Не удалось связаться с публичным API SoundCloud.")?;
    if !response.status().is_success() {
        bail!(
            "Публичный API не подтвердил профиль ({}).",
            response.status()
        );
    }
    let me: crate::model::Me =
        serde_json::from_slice(&crate::api::bounded_body(response, 1024 * 1024).await?)?;
    if me.id == 0 {
        bail!("Нет идентификатора профиля SoundCloud.");
    }
    session.user = Some(crate::model::UserLite::from(&me.to_user()));
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_only() {
        for uri in [
            "http://localhost:5000/callback",
            "http://127.0.0.1:0/callback",
            "http://127.0.0.1:5000/callback?x",
            "http://0.0.0.0:5000/callback",
            "http://127.0.0.1:5000/callback",
        ] {
            let app = Registration {
                client_id: "test".into(),
                client_secret: "test".into(),
                redirect_uri: uri.into(),
            };
            assert_eq!(app.port().is_ok(), uri == "http://127.0.0.1:5000/callback");
        }
    }
    #[test]
    fn callback_validation() {
        for query in [
            "code=x",
            "state=a&state=b&code=x",
            "state=a&code=x&code=y",
            "state=b&code=x",
        ] {
            assert!(callback(&format!("GET /callback?{query} HTTP/1.1"), "a").is_none());
        }
        assert!(
            callback("GET /callback?state=a&error=access_denied HTTP/1.1", "a")
                .unwrap()
                .is_err()
        );
        assert!(
            callback("GET /callback?state=a&code= HTTP/1.1", "a")
                .unwrap()
                .is_err()
        );
    }
    #[tokio::test]
    async fn stale_then_valid_callback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(wait(listener, "right"));
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        for (nonce, status) in [("wrong", 400), ("right", 200)] {
            let r = http
                .get(format!(
                    "http://{address}/callback?state={nonce}&code=abc%2Bz"
                ))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), status);
            assert!(!r.text().await.unwrap().contains("abc"));
        }
        assert_eq!(task.await.unwrap().unwrap(), "abc+z");
        assert!(TcpListener::bind(address).await.is_ok());
    }
}
