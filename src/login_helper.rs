use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use url::Url;
use wry::{WebViewBuilder, WebViewBuilderExtWindows};

#[derive(Debug, Clone)]
enum UserEvent {
    Done,
    Open(String),
}

pub fn run_cli() {
    let args: Vec<String> = std::env::args().collect();
    let mut url = None;
    let mut out = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--url" if i + 1 < args.len() => {
                url = Some(args[i + 1].clone());
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            _ => i += 1,
        }
    }
    let (Some(url), Some(out)) = (url, out) else {
        eprintln!("usage: sc-login --url <authorize-url> --out <result.json>");
        std::process::exit(2);
    };

    if !url.starts_with(&format!("{}?", crate::auth::AUTH_URL)) {
        write_result(&out, json!({"error":"Некорректный адрес входа SoundCloud"}));
        return;
    }
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = match WindowBuilder::new()
        .with_title("Вход в SoundCloud — используйте email, не Google/Apple")
        .with_inner_size(tao::dpi::LogicalSize::new(520.0, 800.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(420.0, 600.0))
        .with_resizable(true)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            write_result(
                &out,
                json!({"error": format!("не удалось создать окно: {e}")}),
            );
            std::process::exit(1);
        }
    };

    let done = Arc::new(AtomicBool::new(false));
    let nav_done = done.clone();
    let nav_out = out.clone();
    let nav_proxy = proxy.clone();
    let popup_proxy = proxy.clone();

    let builder = WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        .with_url(&url)
        .with_new_window_req_handler(move |target, _features| {
            // Instead of a blank child window, open the popup URL in the same
            // webview. This keeps the OAuth callback interceptable.
            if allowed_navigation(&target) {
                let _ = popup_proxy.send_event(UserEvent::Open(target));
            }
            wry::NewWindowResponse::Deny
        })
        .with_navigation_handler(move |target| {
            if let Some(result) = callback_result(&target) {
                if !nav_done.swap(true, Ordering::SeqCst) {
                    write_result(&nav_out, result);
                    let _ = nav_proxy.send_event(UserEvent::Done);
                }
                return false;
            }
            allowed_navigation(&target)
        });

    let builder = if let Some(port) = args.iter().find_map(|s| {
        s.strip_prefix("--proxy-server=http://127.0.0.1:")?
            .parse::<u16>()
            .ok()
    }) {
        builder.with_additional_browser_args(format!("--proxy-server=http://127.0.0.1:{port}"))
    } else {
        builder
    };
    let webview = match builder.build(&window) {
        Ok(w) => w,
        Err(e) => {
            write_result(
                &out,
                json!({"error": format!("WebView2 недоступен: {e}. Установите Microsoft Edge WebView2 Runtime.")}),
            );
            std::process::exit(1);
        }
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Done) => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Open(target)) => {
                let _ = webview.load_url(&target);
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if !done.swap(true, Ordering::SeqCst) {
                    write_result(&out, json!({"error": "вход отменён"}));
                }
                *control_flow = ControlFlow::Exit;
            }
            _ => {
                let _ = &webview;
            }
        }
    });
}

fn callback_result(target: &str) -> Option<serde_json::Value> {
    let u = Url::parse(target).ok()?;
    if u.scheme() != "https"
        || u.port().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.host_str() != Some("secure.soundcloud.com")
        || u.path() != "/oauth2_callback"
    {
        return None;
    }
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for (k, v) in u.query_pairs() {
        match k.as_ref() {
            "code" if code.is_none() && !v.is_empty() => code = Some(v.to_string()),
            "state" if state.is_none() && !v.is_empty() => state = Some(v.to_string()),
            "code" | "state" => error = Some("Некорректный ответ SoundCloud".to_owned()),
            "error" | "error_description" => {
                error = Some("SoundCloud отклонил вход во встроенном окне.".to_owned())
            }
            _ => {}
        }
    }
    if code.is_none() && error.is_none() {
        error = Some("SoundCloud не вернул код авторизации".into());
    }
    Some(json!({
        "code": code,
        "state": state,
        "error": error,
    }))
}

fn allowed_navigation(target: &str) -> bool {
    if target.starts_with("about:") || target.starts_with("data:") {
        return true;
    }
    let Ok(u) = Url::parse(target) else {
        return false;
    };
    if u.scheme() != "https" {
        return false;
    }
    let host = u.host_str().unwrap_or_default();
    host == "secure.soundcloud.com"
        || host == "api-auth.soundcloud.com"
        || host == "soundcloud.com"
        || host.ends_with(".soundcloud.com")
        || host.ends_with(".soundcloud.io")
        || host.ends_with(".sndcdn.com")
        || host.ends_with(".captcha-delivery.com")
        || host.ends_with(".datadome.co")
        || host == "accounts.google.com"
        || host == "www.facebook.com"
        || host == "appleid.apple.com"
        || host == "www.google.com"
        || host == "www.gstatic.com"
}

fn write_result(path: &std::path::Path, value: serde_json::Value) {
    let _ = std::fs::write(path, serde_json::to_vec(&value).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_https_callback_is_accepted() {
        let url = format!("{}?code=ok&state=test", crate::auth::REDIRECT_URI);
        let value = callback_result(&url).unwrap();
        assert_eq!(value["code"], "ok");
        assert_eq!(value["state"], "test");
        assert!(value["error"].is_null());
        for bad in [
            "http://secure.soundcloud.com",
            "https://secure.soundcloud.com.evil.example",
            "https://secure.soundcloud.com:123",
            "https://user@secure.soundcloud.com",
        ] {
            assert!(callback_result(&format!("{bad}/oauth2_callback?code=ok")).is_none());
        }
    }

    #[test]
    fn rejected_or_ambiguous_callback_is_not_success() {
        for query in [
            "error=access_denied",
            "code=",
            "code=x&code=y",
            "code=x&state=a&state=b",
            "state=only",
        ] {
            assert!(callback_result(&format!("{}?{query}",crate::auth::REDIRECT_URI)).unwrap()["error"].is_string());
        }
    }
}
