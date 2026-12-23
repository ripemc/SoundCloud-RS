//! Connectivity diagnostics for the external services the app depends on.
use crate::api::ApiClient;
use std::time::{Duration, Instant};

struct Target {
    host: &'static str,
    url: &'static str,
    purpose: &'static str,
}

const TARGETS: &[Target] = &[
    Target {
        host: "api-v2.soundcloud.com",
        url: "https://api-v2.soundcloud.com/",
        purpose: "API: поиск, треки, плейлисты, лайки",
    },
    Target {
        host: "secure.soundcloud.com",
        url: "https://secure.soundcloud.com/",
        purpose: "OAuth: вход и обновление сессии",
    },
    Target {
        host: "api.soundcloud.com",
        url: "https://api.soundcloud.com/",
        purpose: "Публичный API SoundCloud",
    },
    Target {
        host: "api-auth.soundcloud.com",
        url: "https://api-auth.soundcloud.com/",
        purpose: "Авторизация SoundCloud",
    },
    Target {
        host: "soundcloud.com",
        url: "https://soundcloud.com/",
        purpose: "Страницы треков, лайки и подписки (WebView2)",
    },
    Target {
        host: "a-v2.sndcdn.com",
        url: "https://a-v2.sndcdn.com/",
        purpose: "Скрипты веб-страниц SoundCloud (WebView2)",
    },
    Target {
        host: "js.datadome.co",
        url: "https://js.datadome.co/tags.js",
        purpose: "DataDome: защита лайков и подписок",
    },
    Target {
        host: "geo.captcha-delivery.com",
        url: "https://geo.captcha-delivery.com/",
        purpose: "DataDome: CAPTCHA-проверка",
    },
    Target {
        host: "i1.sndcdn.com",
        url: "https://i1.sndcdn.com/",
        purpose: "Обложки треков и аватары",
    },
    Target {
        host: "cf-media.sndcdn.com",
        url: "https://cf-media.sndcdn.com/",
        purpose: "Аудиопотоки MP3",
    },
    Target {
        host: "cf-hls-media.sndcdn.com",
        url: "https://cf-hls-media.sndcdn.com/",
        purpose: "Аудиопотоки HLS",
    },
];

#[derive(Clone)]
pub struct CheckResult {
    pub host: String,
    pub purpose: String,
    pub route: String,
    pub ok: bool,
    pub detail: String,
    pub latency_ms: u64,
}

#[derive(Clone)]
pub struct NetReport {
    pub mode: String,
    pub warp_note: Option<String>,
    pub results: Vec<CheckResult>,
}

impl NetReport {
    pub fn failures(&self) -> usize {
        self.results.iter().filter(|r| !r.ok).count()
    }

    pub fn ok_count(&self) -> usize {
        self.results.iter().filter(|r| r.ok).count()
    }
}

fn status_reachable(status: u16) -> bool {
    status != 407 && status < 500
}

fn error_detail(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "таймаут".into()
    } else if err.is_connect() {
        "нет соединения (DNS/TCP/TLS)".into()
    } else {
        err.to_string().chars().take(120).collect()
    }
}

async fn probe(
    client: reqwest::Client,
    host: &'static str,
    url: &'static str,
    purpose: &'static str,
    route: String,
) -> CheckResult {
    let started = Instant::now();
    let request = client
        .get(url)
        .header("Cache-Control", "no-cache")
        .header("Pragma", "no-cache");
    let outcome = tokio::time::timeout(Duration::from_secs(10), request.send()).await;
    let latency_ms = started.elapsed().as_millis() as u64;
    match outcome {
        Ok(Ok(resp)) => {
            let status = resp.status().as_u16();
            drop(resp);
            let ok = status_reachable(status);
            CheckResult {
                host: host.into(),
                purpose: purpose.into(),
                route,
                ok,
                detail: if ok {
                    format!("адрес доступен · HTTP {status}")
                } else {
                    format!("HTTP {status}")
                },
                latency_ms,
            }
        }
        Ok(Err(err)) => CheckResult {
            host: host.into(),
            purpose: purpose.into(),
            route,
            ok: false,
            detail: error_detail(&err),
            latency_ms,
        },
        Err(_) => CheckResult {
            host: host.into(),
            purpose: purpose.into(),
            route,
            ok: false,
            detail: "таймаут 10 с".into(),
            latency_ms,
        },
    }
}

pub async fn check(api: &ApiClient, bypass: bool, warp_requested: bool) -> NetReport {
    let warp_enabled = bypass && warp_requested;
    let mut warp_ready = !warp_enabled;
    if warp_enabled {
        for _ in 0..40 {
            if api
                .warp_status()
                .is_some_and(|status| status.contains("подключён"))
            {
                warp_ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    let route = if !bypass {
        "напрямую".to_string()
    } else if warp_requested {
        if warp_ready {
            "WARP (встроенный прокси)".to_string()
        } else {
            "WARP/DPI-прокси (WARP не готов, fallback напрямую)".to_string()
        }
    } else {
        "DPI-прокси".to_string()
    };
    let mode = if !bypass {
        "Режим: напрямую (включая WebView2)".to_string()
    } else if warp_requested {
        if warp_ready {
            "Режим: API, медиа и WebView2 — через WARP".to_string()
        } else {
            "Режим: WARP не готов — API, медиа и WebView2 идут через прямой fallback".to_string()
        }
    } else {
        "Режим: API, медиа и WebView2 — через DPI-прокси".to_string()
    };
    let warp_note = warp_enabled.then(|| {
        api.warp_status()
            .unwrap_or_else(|| "WARP: статус недоступен".into())
    });

    let client = api.http().clone();
    // Keep concurrent TLS handshakes bounded during initial library loading.
    let permits = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
    let mut handles = Vec::with_capacity(TARGETS.len());
    for target in TARGETS {
        let client = client.clone();
        let route = route.clone();
        let host = target.host;
        let url = target.url;
        let purpose = target.purpose;
        let permits = permits.clone();
        handles.push(tokio::spawn(async move {
            let _permit = permits.acquire().await.expect("private semaphore");
            probe(client, host, url, purpose, route).await
        }));
    }
    let mut results = Vec::with_capacity(handles.len());
    for handle in handles {
        match handle.await {
            Ok(result) => results.push(result),
            Err(err) => results.push(CheckResult {
                host: "?".into(),
                purpose: "проверка не выполнена".into(),
                route: String::new(),
                ok: false,
                detail: err.to_string(),
                latency_ms: 0,
            }),
        }
    }
    NetReport {
        mode,
        warp_note,
        results,
    }
}

#[test]
fn core_services_are_covered() {
    for host in [
        "api-v2.soundcloud.com",
        "soundcloud.com",
        "secure.soundcloud.com",
        "js.datadome.co",
        "geo.captcha-delivery.com",
        "i1.sndcdn.com",
        "cf-media.sndcdn.com",
        "cf-hls-media.sndcdn.com",
    ] {
        assert!(TARGETS.iter().any(|t| t.host == host), "missing {host}");
    }
}

#[test]
fn reachability_status_classification() {
    assert!(status_reachable(200));
    assert!(status_reachable(401));
    assert!(status_reachable(403));
    assert!(status_reachable(404));
    assert!(!status_reachable(407));
    assert!(!status_reachable(500));
    assert!(!status_reachable(503));
}
