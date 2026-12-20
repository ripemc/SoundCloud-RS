//! WebView2 child surface owned by the egui window. Only challenges cover the native UI.
use crate::{
    api::{ApiClient, FastLikeSession},
    datadome, theme,
};
use anyhow::{Result, bail};
use base64::Engine as _;
use egui::{Id, RichText, Vec2};
use serde_json::{Value, json};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use url::Url;
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::*, *,
};
use windows::core::{BOOL, HSTRING, Interface, PWSTR};
use wry::{PageLoadEvent, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

const WEBVIEW_ARGS: &str = "--disable-features=CalculateNativeWinOcclusion,msWebOOUI,msPdfOOUI --disable-background-timer-throttling --disable-backgrounding-occluded-windows --disable-renderer-backgrounding --disable-background-networking --autoplay-policy=document-user-activation-required --mute-audio";

fn webview_browser_args(api: &ApiClient) -> String {
    let mut args = WEBVIEW_ARGS.to_string();
    if let Some(proxy) = api.webview_proxy_arg() {
        args.push(' ');
        args.push_str(&proxy);
    }
    args
}

const SILENCE_SCRIPT: &str = r#"(() => {
  try {
    const media = HTMLMediaElement.prototype;
    const pauseMedia = function (el) {
      try { el.muted = true; el.volume = 0; media.pause.call(el); } catch (_) {}
    };
    media.play = function () {
      pauseMedia(this);
      return Promise.resolve();
    };
    document.addEventListener('DOMContentLoaded', () => {
      try {
        document.querySelectorAll('audio,video').forEach(pauseMedia);
        const observer = new MutationObserver((items) => {
          for (const item of items) {
            for (const node of item.addedNodes) {
              if (!node || node.nodeType !== 1) continue;
              if (node.tagName === 'AUDIO' || node.tagName === 'VIDEO') pauseMedia(node);
              if (node.querySelectorAll) node.querySelectorAll('audio,video').forEach(pauseMedia);
            }
          }
        });
        observer.observe(document.documentElement || document, { childList: true, subtree: true });
      } catch (_) {}
    });
    try {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (AC) {
        const suspend = AC.prototype.suspend;
        AC.prototype.resume = function () {
          try { suspend.call(this); } catch (_) {}
          return Promise.resolve();
        };
      }
    } catch (_) {}
  } catch (_) {}
})();"#;

const PAGE_STATE_SCRIPT: &str = r#"(function(){
try{
  let dd=false, ddv='';
  try{const v=localStorage.getItem('ddSession_datadome');dd=!!(v&&v!=='.keep');ddv=String(v||'');}catch(e){}
  let fsrc='';
  try{const fs=document.querySelectorAll('iframe');for(const f of fs){const src=String(f.src||'');if(src.includes('captcha-delivery')||src.includes('datadome')){fsrc=src;break;}}}catch(e){}
  const b = selectLike();
  if (!b) return JSON.stringify({found:false, dd:dd, ddv:ddv, fsrc:fsrc});
  const aria = String(b.getAttribute('aria-label') || '').toLowerCase();
  const cls = String(b.className || '');
  const liked = cls.split(/\s+/).includes('sc-button-selected') || aria.includes('unlike');
  return JSON.stringify({found:true, liked:liked, dd:dd, ddv:ddv, fsrc:fsrc});
}catch(e){return JSON.stringify({error:String(e)});}
})()"#;

#[link(name = "shlwapi")]
unsafe extern "system" {
    fn SHCreateMemStream(pbinit: *const u8, cbinit: u32) -> *mut core::ffi::c_void;
}

unsafe fn request_headers(req: &ICoreWebView2WebResourceRequest) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(headers) = (unsafe { req.Headers() }) else {
        return out;
    };
    let Ok(it) = (unsafe { headers.GetIterator() }) else {
        return out;
    };
    unsafe {
        loop {
            let mut has = BOOL(0);
            let _ = it.HasCurrentHeader(&mut has);
            if !has.as_bool() {
                break;
            }
            let mut name = PWSTR::null();
            let mut value = PWSTR::null();
            if it.GetCurrentHeader(&mut name, &mut value).is_ok() {
                out.push((take_pwstr(name), take_pwstr(value)));
            }
            let mut next = BOOL(0);
            let _ = it.MoveNext(&mut next);
            if !next.as_bool() {
                break;
            }
        }
    }
    out
}

/// Speeds up the hidden SoundCloud page and keeps its footer player on the
/// target track: heavy media/decoration and third-party hosts are dropped, as
/// is the play-history fetch that otherwise replaces the page track with the
/// account's last played track. Also reports the HTTP status of like requests
/// so the flow only succeeds after the server accepted the change, and reads
/// the page's own `track_likes/ids` response so the button is only pressed
/// after the page has hydrated the real liked state.
fn install_page_optimizer(view: &wry::WebView, track: u64, tx: mpsc::Sender<Msg>) -> Result<()> {
    let core = view.webview();
    let core2 = core.cast::<ICoreWebView2_2>()?;
    let env = unsafe { core2.Environment()? };
    unsafe {
        core.AddWebResourceRequestedFilter(
            &HSTRING::from("*"),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        )?;
        let mut token = 0i64;
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                let _ = args.ResourceContext(&mut ctx);
                let req = args.Request()?;
                let mut uri_ptr = PWSTR::null();
                req.Uri(&mut uri_ptr)?;
                let uri = take_pwstr(uri_ptr);
                let lower = uri.to_ascii_lowercase();
                let host = Url::parse(&uri)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                    .unwrap_or_default();
                // DataDome challenge pages need their own styles/images/fonts to
                // lay out the slider; only strip decoration from SoundCloud pages.
                let challenge_host =
                    host.ends_with(".captcha-delivery.com") || host.ends_with(".datadome.co");
                let decorative = !challenge_host
                    && matches!(
                        ctx,
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE
                            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT
                            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET
                            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK
                            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING
                    );
                let third_party = !(host.is_empty()
                    || host == "soundcloud.com"
                    || host.ends_with(".soundcloud.com")
                    || host.ends_with(".soundcloud.cloud")
                    || host.ends_with(".sndcdn.com")
                    || host.ends_with(".captcha-delivery.com")
                    || host.ends_with(".datadome.co"));
                let history = lower.contains("play-history") || lower.contains("play_history");
                if decorative || third_party || history {
                    let bytes: [u8; 0] = [];
                    let raw = SHCreateMemStream(bytes.as_ptr(), 0);
                    if raw.is_null() {
                        return Ok(());
                    }
                    let stream: windows::Win32::System::Com::IStream = Interface::from_raw(raw);
                    let resp = env.CreateWebResourceResponse(
                        &stream,
                        204,
                        &HSTRING::from("No Content"),
                        &HSTRING::from(""),
                    )?;
                    args.SetResponse(&resp)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        let mut token2 = 0i64;
        let marker = format!("/track_likes/{track}");
        core2.add_WebResourceResponseReceived(
            &WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let req = args.Request()?;
                let mut method_ptr = PWSTR::null();
                req.Method(&mut method_ptr)?;
                let method = take_pwstr(method_ptr);
                let mut uri_ptr = PWSTR::null();
                req.Uri(&mut uri_ptr)?;
                let uri = take_pwstr(uri_ptr);
                let resp = args.Response()?;
                let mut status = 0i32;
                resp.StatusCode(&mut status)?;
                if (method == "PUT" || method == "DELETE") && uri.contains(&marker) {
                    let capture = if (200..300).contains(&status) {
                        Some((uri.clone(), request_headers(&req)))
                    } else {
                        None
                    };
                    let _ = tx.send(Msg::ApiStatus {
                        status: status as u16,
                        capture,
                    });
                } else if method == "GET" && uri.contains("/me/track_likes/ids") {
                    let tx2 = tx.clone();
                    let _ = resp.GetContent(
                        &WebResourceResponseViewGetContentCompletedHandler::create(Box::new(
                            move |code, stream| {
                                if code.is_ok()
                                    && let Some(stream) = stream
                                {
                                    let bytes = read_stream(&stream);
                                    let ok = serde_json::from_slice::<Value>(&bytes).ok();
                                    let info = ok.as_ref().map(|v| likes_page_contains(v, track));
                                    let _ = tx2.send(Msg::LikesInfo(
                                        info.map(|(found, _)| found),
                                        status as u16,
                                        info.map(|(_, complete)| complete).unwrap_or(false),
                                    ));
                                }
                                Ok(())
                            },
                        )),
                    );
                }
                Ok(())
            })),
            &mut token2,
        )?;
    }
    Ok(())
}

fn click_script(like: bool) -> String {
    format!(
        r#"(function(){{
try{{
  const b = selectLike();
  if (!b) return JSON.stringify({{clicked:false}});
  const aria = String(b.getAttribute('aria-label') || '').toLowerCase();
  const cls = String(b.className || '');
  const liked = cls.split(/\s+/).includes('sc-button-selected') || aria.includes('unlike');
  if (liked === {like}) return JSON.stringify({{clicked:false, matched:true}});
  b.click();
  return JSON.stringify({{clicked:true}});
}}catch(e){{return JSON.stringify({{clicked:false, error:String(e)}});}}
}})()"#
    )
}

const IPC_CAPTURE_SCRIPT: &str = r#"(() => {
  try {
    const wv = window.chrome && window.chrome.webview;
    if (wv && typeof wv.postMessage === 'function') {
      const post = wv.postMessage.bind(wv);
      Object.defineProperty(window, '__scPost', {
        value: post,
        enumerable: false,
        configurable: false,
        writable: false
      });
      try {
        Object.defineProperty(window.chrome, 'webview', {
          value: undefined,
          enumerable: false,
          configurable: true
        });
      } catch (_) {}
    }
  } catch (_) {}
})();"#;

const CAPTURE_SCRIPT: &str = r#"(() => {
  try {
    if (location.protocol !== 'https:') return;
    const h = location.hostname;
    if (!(h.endsWith('.captcha-delivery.com') || h.endsWith('.datadome.co'))) return;
    if (window.__scDdCaptureInstalled) return;
    window.__scDdCaptureInstalled = true;
    const open = XMLHttpRequest.prototype.open;
    const send = XMLHttpRequest.prototype.send;
    XMLHttpRequest.prototype.open = function(method, url) {
      this.__scUrl = String(url || '');
      return open.apply(this, arguments);
    };
    XMLHttpRequest.prototype.send = function(body) {
      try {
        this.addEventListener('load', () => {
          try {
            const u = this.__scUrl || '';
            if (!u.includes('/captcha/check')) return;
            if (this.status < 200 || this.status >= 400) return;
            const data = JSON.parse(this.responseText || 'null');
            if (!data || typeof data.cookie !== 'string' || !data.cookie.startsWith('datadome=')) return;
            (window.__scPost || window.ipc.postMessage)(JSON.stringify({kind: 'dd_cookie', cookie: data.cookie}));
          } catch (_) {}
        });
      } catch (_) {}
      return send.apply(this, arguments);
    };
  } catch (_) {}
})();"#;

const BRIDGE_SCRIPT: &str = r#"(() => {
  try {
    if (location.protocol !== 'https:') return;
    const h = location.hostname;
    if (!(h.endsWith('.captcha-delivery.com') || h.endsWith('.datadome.co'))) return;
    if (window.__scDdBridgeInstalled) return;
    window.__scDdBridgeInstalled = true;
    window.addEventListener('message', (e) => {
      try {
        if (typeof e.data !== 'string') return;
        const d = JSON.parse(e.data);
        if (!d || d.eventType !== 'passed' || typeof d.cookie !== 'string') return;
        (window.__scPost || window.ipc.postMessage)(JSON.stringify({kind: 'dd_cookie', cookie: d.cookie}));
      } catch (_) {}
    });
  } catch (_) {}
})();"#;

const STATE_SCRIPT: &str = r#"(function(){
try{
  const s = document.querySelector('.slider');
  let slider = null;
  if (s) {
    const r = s.getBoundingClientRect();
    if (r.width > 0 && r.height > 0) slider = {x: r.x, y: r.y, w: r.width, h: r.height};
  }
  const noPuzzle = !!(window.ddm && window.ddm.noPuzzle);
  const opts = window.captcha && captcha.options ? captcha.options : null;
  const width = opts && opts.width ? opts.width : (((document.querySelector('.sliderContainer') || {}).clientWidth) || 0);
  const cls = ((document.getElementById('captcha__element') || {}).className) || '';
  let ready = false;
  if (slider && width > 0) {
    if (noPuzzle) ready = true;
    else if (window.captcha && captcha.img && captcha.img.complete && captcha.img.naturalWidth > 0) {
      const b = document.querySelector('#captcha__puzzle .block');
      if (b) {
        try {
          const d = b.getContext('2d').getImageData(0, 0, b.width, b.height).data;
          for (let i = 3; i < d.length; i += 4 * 29) if (d[i] > 10) { ready = true; break; }
        } catch (_) { ready = true; }
      }
    }
  }
  return JSON.stringify({ready: ready, noPuzzle: noPuzzle, width: width, slider: slider, cls: cls});
} catch (e) { return JSON.stringify({error: String(e)}); }
})()"#;

const IMAGES_SCRIPT: &str = r#"(function(){
try{
  const noPuzzle = !!(window.ddm && window.ddm.noPuzzle);
  const opts = window.captcha && captcha.options ? captcha.options : null;
  const width = opts && opts.width ? opts.width : (((document.querySelector('.sliderContainer') || {}).clientWidth) || 0);
  const s = document.querySelector('.slider');
  let slider = null;
  if (s) { const r = s.getBoundingClientRect(); slider = {x: r.x, y: r.y, w: r.width, h: r.height}; }
  let bg = null, frag = null;
  if (!noPuzzle) {
    const c = document.querySelector('#captcha__puzzle canvas');
    const b = document.querySelector('#captcha__puzzle .block');
    if (!c || !b) return JSON.stringify({error: 'no_canvas'});
    bg = c.toDataURL('image/png');
    frag = b.toDataURL('image/png');
  }
  return JSON.stringify({noPuzzle: noPuzzle, width: width, slider: slider, bg: bg, frag: frag});
} catch (e) { return JSON.stringify({error: String(e)}); }
})()"#;

#[cfg(test)]
struct Action {
    user: u64,
    track: u64,
    like: bool,
    client: String,
    token: String,
}
#[cfg(test)]
impl Drop for Action {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.token);
    }
}
#[cfg(test)]
impl Action {
    fn target(&self) -> (String, String) {
        let (method, path) = crate::api::like_target(self.user, self.track, self.like);
        let mut url = Url::parse(crate::api::API_BASE).unwrap();
        url.set_path(&path);
        url.query_pairs_mut().append_pair("client_id", &self.client);
        (method.to_string(), url.to_string())
    }
}
fn trusted(url: &str, challenge: bool) -> bool {
    let Ok(u) = Url::parse(url) else { return false };
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
    {
        return false;
    }
    let h = u.host_str().unwrap_or("");
    if challenge {
        h.ends_with(".captcha-delivery.com") || h.ends_with(".datadome.co")
    } else {
        h == "soundcloud.com"
    }
}
#[cfg(test)]
fn challenge_url(reply: &serde_json::Value) -> Option<&str> {
    reply["challenge"].as_str().filter(|s| trusted(s, true))
}

fn park_offscreen(view: &wry::WebView) -> Result<()> {
    view.set_bounds(wry::Rect {
        position: wry::dpi::PhysicalPosition::new(-10000, -10000).into(),
        size: wry::dpi::PhysicalSize::new(900, 700).into(),
    })?;
    view.set_visible(true)?;
    Ok(())
}

enum Msg {
    Loaded(String),
    Challenge(String),
    Eval(String),
    PageState(String),
    ApiStatus {
        status: u16,
        capture: Option<(String, Vec<(String, String)>)>,
    },
    LikesInfo(Option<bool>, u16, bool),
}

fn likes_page_contains(value: &Value, track: u64) -> (bool, bool) {
    let items = value.as_array().or_else(|| value["collection"].as_array());
    let mut found = false;
    if let Some(items) = items {
        for item in items {
            let id = item.as_u64().or_else(|| {
                item.as_str()
                    .and_then(|s| s.rsplit(':').next())
                    .and_then(|s| s.parse().ok())
            });
            if id == Some(track) {
                found = true;
                break;
            }
        }
    }
    let more = value["next_href"].as_str().is_some_and(|s| !s.is_empty());
    (found, !more)
}

fn read_stream(stream: &windows::Win32::System::Com::IStream) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let mut read = 0u32;
        let hr = unsafe {
            stream.Read(
                chunk.as_mut_ptr() as *mut core::ffi::c_void,
                chunk.len() as u32,
                Some(&mut read),
            )
        };
        if hr.is_err() || read == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read as usize]);
        if out.len() > 4 * 1024 * 1024 {
            break;
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EvalKind {
    State,
    Images,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AutoStage {
    NeedViewport,
    LoadingPage,
    WaitReady,
    NeedImages,
    Dragging,
    AwaitResult,
}

struct AutoDrag {
    start: Instant,
    points: Vec<datadome::DragPoint>,
    next: usize,
}

struct AutoSolve {
    stage: AutoStage,
    deadline: Instant,
    stage_deadline: Instant,
    next_poll: Instant,
    eval: Option<EvalKind>,
    drag: Option<AutoDrag>,
}

impl AutoSolve {
    fn new(now: Instant) -> Self {
        Self {
            stage: AutoStage::NeedViewport,
            deadline: now + Duration::from_secs(35),
            stage_deadline: now + Duration::from_secs(35),
            next_poll: now,
            eval: None,
            drag: None,
        }
    }
}

pub struct LikeView {
    view: wry::WebView,
    _profile: wry::WebContext,
    rx: mpsc::Receiver<Msg>,
    tx: mpsc::Sender<Msg>,
    deadline: Instant,
    phase: Phase,
    challenge_url: Option<String>,
    track_url: String,
    auto: Option<AutoSolve>,
    started_at: Instant,
    loaded_at: Option<Instant>,
    dd_seen: bool,
    page_liked: Option<bool>,
    known_liked: Option<bool>,
    dd_value: String,
    dd_changed_at: Option<Instant>,
    dd_changes_after_fail: u8,
    click_dd: String,
    frame_url: Option<String>,
    promote_url: Option<String>,
    fast_like: Option<FastLikeSession>,
    api_ok: bool,
    last_api_fail: Option<Instant>,
    ready_since: Option<Instant>,
    next_poll: Instant,
    last_click: Option<Instant>,
    eval_pending: bool,
    clicks: u8,
    pub epoch: u64,
    pub track: u64,
    pub like: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Loading,
    Clicking,
    Auto,
    Attention,
    Challenge,
    Manual,
}

impl Phase {
    fn shows_window(&self) -> bool {
        matches!(self, Self::Challenge | Self::Manual)
    }
    fn verification(url: &str) -> Self {
        if Url::parse(url).is_ok_and(|u| u.path().split('/').any(|p| p == "captcha")) {
            Self::Challenge
        } else {
            // Unknown verification type: let the user choose when to open it.
            Self::Attention
        }
    }
}

fn decode_data_url(url: &str) -> Option<image::RgbaImage> {
    let data = url.split_once(',')?.1;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some(image::load_from_memory(&bytes).ok()?.to_rgba8())
}

impl LikeView {
    pub fn shows_window(&self) -> bool {
        self.phase.shows_window()
    }
    pub fn needs_attention(&self) -> bool {
        self.phase == Phase::Attention
    }
    pub fn open_verification(&mut self) {
        if self.needs_attention() {
            self.phase = Phase::Challenge;
        }
    }
    pub(crate) fn take_fast_like(&mut self) -> Option<FastLikeSession> {
        self.fast_like.take()
    }

    pub fn start(
        frame: &impl raw_window_handle::HasWindowHandle,
        api: &ApiClient,
        epoch: u64,
        _user: u64,
        track: u64,
        like: bool,
        actual_liked: Option<bool>,
        page: Option<&str>,
    ) -> Result<Self> {
        let token = zeroize::Zeroizing::new(
            api.token()
                .ok_or_else(|| anyhow::anyhow!("Нужен вход в аккаунт SoundCloud."))?,
        );
        if token.is_empty() || token.chars().any(char::is_control) {
            bail!("Invalid session");
        }
        let (tx, rx) = mpsc::channel();
        let load = tx.clone();
        let ipc = tx.clone();
        let mut profile = wry::WebContext::new(Some(
            crate::paths::AppPaths::discover().webview.join("likes"),
        ));
        let view = WebViewBuilder::new_with_web_context(&mut profile)
            .with_devtools(false)
            .with_incognito(true)
            .with_additional_browser_args(webview_browser_args(api))
            .with_navigation_handler(|s| {
                trusted(&s, false)
                    || trusted(&s, true)
                    || s == "about:blank"
                    || (s.starts_with("https://secure.soundcloud.com/")
                        || s.starts_with("https://api-auth.soundcloud.com/"))
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = load.send(Msg::Loaded(url));
                }
            })
            .with_ipc_handler(move |r| {
                let uri = r.uri().to_string();
                let body = r.body().clone();
                if body.len() >= 65536 {
                    return;
                }
                if trusted(&uri, true) {
                    let _ = ipc.send(Msg::Challenge(body));
                }
            })
            .with_initialization_script(SILENCE_SCRIPT)
            .with_initialization_script(IPC_CAPTURE_SCRIPT)
            .with_initialization_script(CAPTURE_SCRIPT)
            .with_initialization_script(BRIDGE_SCRIPT)
            .with_visible(false)
            .with_focused(false)
            .build_as_child(frame)?;
        install_page_optimizer(&view, track, tx.clone())?;
        let cookie = auth_cookie(token.to_string());
        view.set_cookie(&cookie)
            .map_err(|_| anyhow::anyhow!("Не удалось открыть сессию SoundCloud."))?;
        let track_url = page
            .filter(|p| trusted(p, false))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://soundcloud.com/tracks/{track}"));
        park_offscreen(&view)?;
        view.load_url(&track_url)?;
        let now = Instant::now();

        Ok(Self {
            view,
            _profile: profile,
            rx,
            tx,
            deadline: now + Duration::from_secs(60),
            phase: Phase::Loading,
            challenge_url: None,
            track_url,
            auto: None,
            started_at: now,
            loaded_at: None,
            dd_seen: false,
            page_liked: None,
            known_liked: actual_liked,
            dd_value: String::new(),
            dd_changed_at: None,
            dd_changes_after_fail: 0,
            click_dd: String::new(),
            frame_url: None,
            promote_url: None,
            fast_like: None,
            api_ok: false,
            last_api_fail: None,
            ready_since: None,
            next_poll: now,
            last_click: None,
            eval_pending: false,
            clicks: 0,
            epoch,
            track,
            like,
        })
    }
    fn reset_page_tracking(&mut self, now: Instant, timeout: u64) {
        self.phase = Phase::Loading;
        self.loaded_at = None;
        self.ready_since = None;
        self.eval_pending = false;
        self.clicks = 0;
        self.last_click = None;
        self.api_ok = false;
        self.last_api_fail = None;
        self.page_liked = None;
        self.dd_changed_at = None;
        self.dd_changes_after_fail = 0;
        self.click_dd.clear();
        self.frame_url = None;
        self.promote_url = None;
        self.next_poll = now;
        self.deadline = now + Duration::from_secs(timeout);
    }
    fn retry(&mut self) -> Result<()> {
        self.auto = None;
        self.challenge_url = None;
        self.reset_page_tracking(Instant::now(), 60);
        park_offscreen(&self.view)?;
        self.view.load_url(&self.track_url)?;
        Ok(())
    }
    fn begin_click(&mut self, now: Instant) -> Result<()> {
        self.phase = Phase::Clicking;
        self.api_ok = false;
        self.last_api_fail = None;
        self.dd_changes_after_fail = 0;
        self.click_dd = self.dd_value.clone();
        self.frame_url = None;
        self.promote_url = None;
        self.clicks += 1;
        self.last_click = Some(now);
        self.next_poll = now + Duration::from_millis(300);
        self.deadline = now + Duration::from_secs(40);
        self.view
            .evaluate_script(&self.target_script(&click_script(self.like)))?;
        Ok(())
    }
    fn apply_cookie(&self, value: &str) -> Result<()> {
        for url in ["https://soundcloud.com/", "https://api-v2.soundcloud.com/"] {
            if let Ok(list) = self.view.cookies_for_url(url) {
                for old in list {
                    if old.name() == "datadome" {
                        let _ = self.view.delete_cookie(&old);
                    }
                }
            }
        }
        let cookie = wry::cookie::Cookie::build(("datadome", value.to_owned()))
            .domain(".soundcloud.com")
            .path("/")
            .secure(true)
            .same_site(wry::cookie::SameSite::Lax)
            .max_age(wry::cookie::time::Duration::days(365))
            .build();
        self.view
            .set_cookie(&cookie)
            .map_err(|e| anyhow::anyhow!("Не удалось сохранить проверку: {e}"))?;
        Ok(())
    }
    fn eval_async(&self, js: &str) -> Result<()> {
        let tx = self.tx.clone();
        self.view.evaluate_script_with_callback(js, move |raw| {
            let _ = tx.send(Msg::Eval(raw));
        })?;
        Ok(())
    }
    fn target_script(&self, script: &str) -> String {
        let url = serde_json::to_string(&self.track_url).expect("serialize URL");
        format!(
            "(function(){{ {} const selectLike=()=>targetLikeButton(\"{}\",{});return {}; }})()",
            include_str!("like_window/target.js"),
            self.track,
            url,
            script
        )
    }
    fn eval_page(&self) -> Result<()> {
        let tx = self.tx.clone();
        self.view.evaluate_script_with_callback(
            &self.target_script(PAGE_STATE_SCRIPT),
            move |raw| {
                let _ = tx.send(Msg::PageState(raw));
            },
        )?;
        Ok(())
    }
    fn handle_page_state(&mut self, raw: String, now: Instant) -> Result<bool> {
        self.eval_pending = false;
        let inner = serde_json::from_str::<String>(&raw).unwrap_or(raw);
        let Ok(value) = serde_json::from_str::<Value>(&inner) else {
            return Ok(false);
        };
        if value.get("error").is_some() {
            return Ok(false);
        }
        let found = value["found"].as_bool().unwrap_or(false);
        let liked = value["liked"].as_bool();
        let dd = value["dd"].as_bool().unwrap_or(false);
        if let Some(f) = value["fsrc"].as_str()
            && !f.is_empty()
            && trusted(f, true)
        {
            self.frame_url = Some(f.to_owned());
        }
        let ddv = value["ddv"].as_str().unwrap_or("");
        if ddv != self.dd_value {
            if !ddv.is_empty() {
                self.dd_changed_at = Some(now);
                if self.phase == Phase::Clicking && self.last_api_fail.is_some() {
                    self.dd_changes_after_fail = self.dd_changes_after_fail.saturating_add(1);
                }
            }
            self.dd_value = ddv.to_owned();
        }
        if dd {
            self.dd_seen = true;
        }
        match self.phase {
            Phase::Loading => {
                if !found {
                    self.ready_since = None;
                    return Ok(false);
                }
                let Some(expected_liked) = self.page_liked.or(self.known_liked) else {
                    return Ok(false);
                };
                if liked != Some(expected_liked) {
                    self.ready_since = None;
                    return Ok(false);
                }
                let ready_since = *self.ready_since.get_or_insert(now);
                let settle_ms = if self.page_liked.is_some() { 250 } else { 1200 };
                let settled = self.dd_seen
                    && now.duration_since(ready_since) >= Duration::from_millis(settle_ms)
                    && self.started_at.elapsed() >= Duration::from_millis(800);
                if !settled {
                    return Ok(false);
                }
                if liked == Some(self.like) {
                    return Ok(true);
                }
                self.begin_click(now)?;
            }
            Phase::Clicking => {
                if self.promote_url.is_some() {
                    return Ok(false);
                }
                if !found {
                    return Ok(false);
                }
                if liked != Some(self.like) && !self.api_ok {
                    let fail_age = self
                        .last_api_fail
                        .map(|t| now.saturating_duration_since(t))
                        .unwrap_or_default();
                    let since_click = self
                        .last_click
                        .map(|t| now.saturating_duration_since(t))
                        .unwrap_or_default();
                    // DataDome's interstitial iframe updates its session token twice
                    // before the next write is accepted: once with the challenge id,
                    // then with the passed token. Retry as soon as that settled token
                    // arrives, or after the legacy cooldown when no refresh happened.
                    let token_fresh = self.last_api_fail.is_some()
                        && !self.click_dd.is_empty()
                        && self.dd_value != self.click_dd
                        && self.dd_changes_after_fail >= 2
                        && self.dd_changed_at.is_some_and(|t| {
                            now.saturating_duration_since(t) >= Duration::from_millis(350)
                        })
                        && fail_age >= Duration::from_millis(1800);
                    let cooldown = since_click >= Duration::from_secs(6) || token_fresh;
                    // Some challenges do not pass in the hidden iframe at all; hand
                    // the same interstitial to the normal challenge flow instead of
                    // silently retrying until the timeout.
                    let promote = self.last_api_fail.is_some()
                        && fail_age >= Duration::from_millis(5200)
                        && self.frame_url.as_deref().is_some_and(|u| trusted(u, true));
                    if promote && self.clicks < 5 {
                        let url = self.frame_url.clone().unwrap();
                        self.promote_url = Some(url.clone());
                        let _ = self.view.load_url(&url);
                    } else if self.clicks < 5 && cooldown {
                        self.begin_click(now)?;
                    }
                }
            }
            _ => {}
        }
        Ok(false)
    }
    fn accept_cookie(&mut self, value: &str) -> Result<()> {
        self.apply_cookie(value)?;
        self.auto = None;
        self.challenge_url = None;
        self.reset_page_tracking(Instant::now(), 60);
        park_offscreen(&self.view)?;
        self.view.load_url(&self.track_url)?;
        Ok(())
    }
    fn fallback_auto(&mut self) {
        self.auto = None;
        let _ = self.view.set_visible(false);
        self.deadline = Instant::now() + Duration::from_secs(270);
        if let Some(url) = self.challenge_url.clone() {
            self.phase = Phase::verification(&url);
        } else {
            self.phase = Phase::Manual;
        }
    }
    fn dispatch_mouse(&self, p: &datadome::DragPoint) -> Result<()> {
        let button = if p.kind == datadome::DragKind::Move {
            "none"
        } else {
            "left"
        };
        let click = if p.kind == datadome::DragKind::Move {
            0
        } else {
            1
        };
        let params = json!({
            "type": p.kind.cdp_type(),
            "x": p.x,
            "y": p.y,
            "button": button,
            "buttons": p.buttons,
            "clickCount": click,
            "pointerType": "mouse",
        });
        let core = self.view.webview();
        let method = HSTRING::from("Input.dispatchMouseEvent");
        let json = HSTRING::from(params.to_string());
        // SAFETY: callbacks execute on the WebView2 STA; mouse input coordinates are
        // relative to the challenge page viewport.
        unsafe {
            core.CallDevToolsProtocolMethod(
                &method,
                &json,
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
            )?;
        }
        Ok(())
    }
    fn handle_auto_eval(&mut self, raw: String) {
        let Some(kind) = self.auto.as_mut().and_then(|a| a.eval.take()) else {
            return;
        };
        if self.phase != Phase::Auto {
            return;
        }
        let inner = serde_json::from_str::<String>(&raw).unwrap_or(raw);
        let Ok(value) = serde_json::from_str::<Value>(&inner) else {
            self.fallback_auto();
            return;
        };
        if value.get("error").is_some() {
            self.fallback_auto();
            return;
        }
        let now = Instant::now();
        match kind {
            EvalKind::State => self.handle_auto_state(value, now),
            EvalKind::Images => self.handle_auto_images(value, now),
        }
    }
    fn handle_auto_state(&mut self, value: Value, now: Instant) {
        let cls = value["cls"].as_str().unwrap_or("");
        if cls.contains("captcha-error") {
            self.fallback_auto();
            return;
        }
        let Some(auto) = self.auto.as_mut() else {
            return;
        };
        match auto.stage {
            AutoStage::WaitReady => {
                if value["ready"].as_bool() == Some(true) {
                    auto.stage = AutoStage::NeedImages;
                    auto.stage_deadline = now + Duration::from_secs(4);
                    auto.next_poll = now;
                    auto.eval = None;
                } else {
                    auto.next_poll = now + Duration::from_millis(250);
                    auto.eval = None;
                }
            }
            AutoStage::Dragging | AutoStage::AwaitResult => {
                if cls.contains("captcha-success") {
                    auto.stage = AutoStage::AwaitResult;
                    if auto.stage_deadline < now + Duration::from_secs(2) {
                        auto.stage_deadline = now + Duration::from_secs(2);
                    }
                } else if auto.stage == AutoStage::AwaitResult {
                    auto.next_poll = now + Duration::from_millis(250);
                }
                auto.eval = None;
            }
            _ => {
                auto.eval = None;
            }
        }
    }
    fn handle_auto_images(&mut self, value: Value, now: Instant) {
        let no_puzzle = value["noPuzzle"].as_bool().unwrap_or(false);
        let width = value["width"].as_f64().unwrap_or(0.0);
        let slider = &value["slider"];
        let (Some(sx), Some(sy), Some(sw), Some(sh)) = (
            slider["x"].as_f64(),
            slider["y"].as_f64(),
            slider["w"].as_f64(),
            slider["h"].as_f64(),
        ) else {
            self.fallback_auto();
            return;
        };
        if !(sw > 0.0 && sh > 0.0 && sx.is_finite() && sy.is_finite()) {
            self.fallback_auto();
            return;
        }
        let delta = if no_puzzle {
            datadome::slider_delta(true, width, None)
        } else {
            let (Some(bg), Some(frag)) = (
                value["bg"].as_str().and_then(decode_data_url),
                value["frag"].as_str().and_then(decode_data_url),
            ) else {
                self.fallback_auto();
                return;
            };
            let gap = datadome::find_puzzle_gap(&bg, &frag);
            datadome::slider_delta(false, width, gap)
        };
        let Some(delta) = delta else {
            self.fallback_auto();
            return;
        };
        let points = datadome::drag_path(sx + sw / 2.0, sy + sh / 2.0, delta, None);
        if points.is_empty() {
            self.fallback_auto();
            return;
        }
        if let Some(auto) = self.auto.as_mut() {
            auto.drag = Some(AutoDrag {
                start: now,
                points,
                next: 0,
            });
            auto.stage = AutoStage::Dragging;
            auto.stage_deadline = now + Duration::from_secs(6);
            auto.eval = None;
        }
    }
    fn drive_auto(&mut self, ctx: &egui::Context) -> Result<()> {
        let now = Instant::now();
        let Some(auto) = self.auto.as_ref() else {
            return Ok(());
        };
        if self.phase != Phase::Auto {
            return Ok(());
        }
        if now >= auto.deadline || now >= auto.stage_deadline {
            self.fallback_auto();
            return Ok(());
        }
        let stage = auto.stage;
        match stage {
            AutoStage::NeedViewport => {
                let Some(url) = self.challenge_url.clone() else {
                    self.fallback_auto();
                    return Ok(());
                };
                let ppp = ctx.pixels_per_point().max(0.5);
                let w = (520.0 * ppp).round() as u32;
                let h = (720.0 * ppp).round() as u32;
                self.view.set_bounds(wry::Rect {
                    position: wry::dpi::PhysicalPosition::new(-10000, -10000).into(),
                    size: wry::dpi::PhysicalSize::new(w, h).into(),
                })?;
                self.view.set_visible(true)?;
                self.view.load_url(&url)?;
                if let Some(auto) = self.auto.as_mut() {
                    auto.stage = AutoStage::LoadingPage;
                    auto.stage_deadline = now + Duration::from_secs(15);
                    auto.eval = None;
                }
            }
            AutoStage::LoadingPage => {}
            AutoStage::NeedImages => {
                let need = self.auto.as_ref().is_some_and(|a| a.eval.is_none());
                if need {
                    if let Some(auto) = self.auto.as_mut() {
                        auto.eval = Some(EvalKind::Images);
                    }
                    if self.eval_async(IMAGES_SCRIPT).is_err() {
                        self.fallback_auto();
                    }
                }
            }
            AutoStage::WaitReady | AutoStage::AwaitResult => {
                let due = self
                    .auto
                    .as_ref()
                    .is_some_and(|a| a.eval.is_none() && now >= a.next_poll);
                if due {
                    if let Some(auto) = self.auto.as_mut() {
                        auto.eval = Some(EvalKind::State);
                        auto.next_poll = now + Duration::from_millis(220);
                    }
                    if self.eval_async(STATE_SCRIPT).is_err() {
                        self.fallback_auto();
                    }
                }
            }
            AutoStage::Dragging => {
                let mut due = Vec::new();
                let complete = if let Some(auto) = self.auto.as_mut() {
                    if let Some(drag) = auto.drag.as_mut() {
                        while drag.next < drag.points.len()
                            && now
                                >= drag.start
                                    + Duration::from_millis(drag.points[drag.next].at_ms as u64)
                        {
                            due.push(drag.points[drag.next]);
                            drag.next += 1;
                        }
                        drag.next >= drag.points.len()
                    } else {
                        true
                    }
                } else {
                    false
                };
                for p in &due {
                    if self.dispatch_mouse(p).is_err() {
                        self.fallback_auto();
                        return Ok(());
                    }
                }
                if complete {
                    if let Some(auto) = self.auto.as_mut() {
                        auto.drag = None;
                        auto.stage = AutoStage::AwaitResult;
                        auto.stage_deadline = now + Duration::from_secs(6);
                        auto.next_poll = now + Duration::from_millis(150);
                        auto.eval = None;
                    }
                }
            }
        }
        if self.phase == Phase::Auto {
            let dragging = self
                .auto
                .as_ref()
                .is_some_and(|a| a.stage == AutoStage::Dragging);
            ctx.request_repaint_after(Duration::from_millis(if dragging { 12 } else { 60 }));
        }
        Ok(())
    }
    fn poll(&mut self) -> Result<bool> {
        let now = Instant::now();
        if now >= self.deadline {
            if self.phase == Phase::Auto {
                self.fallback_auto();
                return Ok(false);
            }
            bail!("Истекло время ожидания SoundCloud.")
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Loaded(url) if self.phase == Phase::Loading && trusted(&url, false) => {
                    if !self.view.url().is_ok_and(|s| trusted(&s, false)) {
                        continue;
                    }
                    if self.loaded_at.is_none() {
                        self.loaded_at = Some(now);
                        self.ready_since = None;
                        self.next_poll = now + Duration::from_millis(900);
                        self.deadline = now + Duration::from_secs(40);
                    }
                }
                Msg::Loaded(url) if trusted(&url, true) => {
                    self.promote_url = None;
                    if matches!(self.phase, Phase::Loading | Phase::Clicking) {
                        self.challenge_url = Some(url.clone());
                        if datadome::challenge_supported(&url) {
                            self.phase = Phase::Auto;
                            self.auto = Some(AutoSolve::new(now));
                            self.deadline = now + Duration::from_secs(40);
                            self.eval_pending = false;
                        } else {
                            self.phase = Phase::verification(&url);
                            self.deadline = now + Duration::from_secs(270);
                            continue;
                        }
                    } else if self.phase != Phase::Auto {
                        continue;
                    } else if !datadome::challenge_supported(&url) {
                        self.challenge_url = Some(url.clone());
                        self.fallback_auto();
                        continue;
                    }
                    if self.phase == Phase::Auto {
                        self.challenge_url = Some(url.clone());
                    }
                    if let Some(auto) = self.auto.as_mut() {
                        auto.stage = AutoStage::WaitReady;
                        auto.stage_deadline = now + Duration::from_secs(15);
                        auto.next_poll = now;
                        auto.eval = None;
                        auto.drag = None;
                    }
                }
                Msg::Challenge(data) => {
                    let Ok(value) = serde_json::from_str::<Value>(&data) else {
                        continue;
                    };
                    if value["kind"].as_str() != Some("dd_cookie") {
                        continue;
                    }
                    let Some(cookie) = value["cookie"].as_str() else {
                        continue;
                    };
                    let Some(cookie_value) = datadome::parse_cookie(cookie) else {
                        continue;
                    };
                    if !matches!(self.phase, Phase::Auto | Phase::Challenge) {
                        continue;
                    }
                    self.accept_cookie(&cookie_value)?;
                }
                Msg::Eval(raw) => {
                    self.handle_auto_eval(raw);
                }
                Msg::PageState(raw) => {
                    if self.handle_page_state(raw, now)? {
                        return Ok(true);
                    }
                }
                Msg::LikesInfo(found, status, complete) => {
                    if status == 401 {
                        bail!("Нужен вход в аккаунт SoundCloud.");
                    }
                    if (200..300).contains(&status) {
                        if found == Some(true) {
                            self.page_liked = Some(true);
                        } else if complete && self.page_liked != Some(true) {
                            self.page_liked = Some(false);
                        }
                    }
                }
                Msg::ApiStatus { status, capture } => {
                    if (200..300).contains(&status) {
                        if self.phase == Phase::Clicking {
                            if let Some((url, headers)) = capture {
                                let cookies = self
                                    .view
                                    .cookies_for_url("https://api-v2.soundcloud.com/")
                                    .unwrap_or_default()
                                    .into_iter()
                                    .map(|c| (c.name().to_owned(), c.value().to_owned()))
                                    .collect();
                                self.fast_like = FastLikeSession::capture(&url, &headers, cookies);
                            }
                            return Ok(true);
                        }
                        self.api_ok = true;
                    } else if status == 401 {
                        bail!("Нужен вход в аккаунт SoundCloud.");
                    } else if self.phase == Phase::Clicking {
                        self.api_ok = false;
                        self.last_api_fail = Some(now);
                        self.dd_changes_after_fail = 0;
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }
    pub fn update(&mut self, ctx: &egui::Context) -> Result<bool> {
        self.advance(ctx, true)
    }

    /// Advances the hidden like flow without drawing modal UI. Used from
    /// `App::logic` so taskbar likes complete even while minimized.
    pub fn tick(&mut self, ctx: &egui::Context) -> Result<bool> {
        self.advance(ctx, false)
    }

    fn advance(&mut self, ctx: &egui::Context, allow_ui: bool) -> Result<bool> {
        if self.poll().map_err(|e| {
            if e.is::<wry::Error>() {
                anyhow::anyhow!("Ошибка WebView2 при загрузке страницы.")
            } else {
                e
            }
        })? {
            return Ok(true);
        }
        if matches!(self.phase, Phase::Loading | Phase::Clicking) {
            let now = Instant::now();
            if (self.loaded_at.is_some()
                || now.duration_since(self.started_at) >= Duration::from_millis(300))
                && !self.eval_pending
                && now >= self.next_poll
            {
                self.eval_pending = true;
                self.next_poll = now + Duration::from_millis(250);
                if let Err(e) = self.eval_page() {
                    return Err(e);
                }
            }
            ctx.request_repaint_after(Duration::from_millis(80));
            return Ok(false);
        }
        if self.phase == Phase::Auto {
            self.drive_auto(ctx)?;
            return Ok(false);
        }
        if !self.shows_window() || !allow_ui {
            return Ok(false);
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let manual = self.phase == Phase::Manual;

        let mut separate = false;
        let mut cancel = false;
        let mut resume = false;
        let mut bounds = None;
        let size = ctx.content_rect().size();
        let width = (size.x - 90.).clamp(280., if manual { 880. } else { 560. });
        let modal_id = Id::unique("like-verification");
        let title = match self.phase {
            Phase::Challenge => "Проверка SoundCloud",
            Phase::Manual => "Измените лайк на странице трека",
            _ => return Ok(false),
        };
        let area =
            egui::Modal::default_area(modal_id).default_size(Vec2::new(width + 32., size.y - 44.));
        egui::Modal::new(modal_id).area(area).frame(theme::card()).show(ctx,|ui|{
            ui.set_width(width);
            ui.horizontal(|ui|{
                ui.label(RichText::new("♥").color(theme::ACCENT).size(21.));
                ui.label(RichText::new(title).font(theme::semibold(16.)));
            });
            {
                let hint=if manual{
                    "SoundCloud повторно вернул 403. Войдите в тот же аккаунт, измените лайк и нажмите «Сверить»."
                }else if self.challenge_url.is_some(){
                    "Пройдите проверку и нажмите «Продолжить». Если задания нет, нажмите «Открыть проверку»."
                }else{
                    "После проверки нажмите «Продолжить»."
                };
                ui.label(RichText::new(hint).color(theme::MUTED));
                let size=Vec2::new(width,(size.y-200.).clamp(240.,500.));
                bounds=Some(ui.allocate_exact_size(size,egui::Sense::hover()).0);
            }
            ui.horizontal(|ui|{
                cancel=ui.button("Отмена").clicked();
                if !manual && self.challenge_url.is_some(){
                    separate=ui.button("Открыть проверку").clicked();
                }
                let layout=egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(layout,|ui|{
                    let text=if manual{"Сверить"}else{"Продолжить"};
                    let button=egui::Button::new(RichText::new(text).color(egui::Color32::WHITE))
                        .fill(theme::ACCENT).corner_radius(10.);
                    resume=ui.add(button).clicked();
                });
            });
        });
        if separate && let Some(url) = self.challenge_url.take() {
            self.view
                .load_url(&url)
                .map_err(|_| anyhow::anyhow!("Проверка не загрузилась."))?;
        }
        if resume && manual {
            return Ok(true);
        }
        if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            bail!("Подтверждение отменено.");
        }
        if resume {
            self.retry()?;
        } else if let Some(rect) = bounds {
            let p = ctx.pixels_per_point();
            self.view.set_bounds(wry::Rect {
                position: wry::dpi::PhysicalPosition::new(
                    (rect.left() * p).round() as i32,
                    (rect.top() * p).round() as i32,
                )
                .into(),
                size: wry::dpi::PhysicalSize::new(
                    (rect.width() * p) as u32,
                    (rect.height() * p) as u32,
                )
                .into(),
            })?;
            self.view.set_visible(true)?;
        }
        Ok(false)
    }
}

mod follow;
pub use follow::FollowView;
#[test]
fn restricted_navigation() {
    assert!(trusted("https://geo.captcha-delivery.com/captcha/", true));
    assert!(trusted("https://soundcloud.com/", false));
    for s in [
        "https://soundcloud.com.evil.test",
        "http://soundcloud.com/",
        "https://soundcloud.com@invalid.com",
        "https://soundcloud.com:123/",
        "file:///etc",
    ] {
        assert!(!trusted(s, false));
        assert!(!trusted(s, true));
    }
}

#[test]
fn webview_like_target_keeps_secrets_out_of_url() {
    let mut action = Action {
        user: 11,
        track: 32,
        like: true,
        client: "test".into(),
        token: "private".into(),
    };
    for (like, verb) in [(true, "PUT"), (false, "DELETE")] {
        action.like = like;
        assert_eq!(
            action.target(),
            (
                verb.into(),
                "https://api-v2.soundcloud.com/users/11/track_likes/32?client_id=test".into()
            )
        );
    }
}
#[test]
fn challenge_navigation_rejects_other_origins() {
    for host in [
        "soundcloud.com",
        "geo.captcha-delivery.com.evil.example",
        "evil.example",
    ] {
        let reply = serde_json::json!({"challenge":format!("https://{host}/check")});
        assert!(challenge_url(&reply).is_none());
    }
    assert!(
        challenge_url(&serde_json::json!({"challenge":"https://geo.captcha-delivery.com/check"}))
            .is_some()
    );
}

#[test]
fn normal_like_never_opens_modal() {
    for phase in [
        Phase::Loading,
        Phase::Clicking,
        Phase::Auto,
        Phase::Attention,
    ] {
        assert!(!phase.shows_window());
    }
    assert!(Phase::verification("https://geo.captcha-delivery.com/captcha/?x=1").shows_window());
    assert!(
        !Phase::verification("https://geo.captcha-delivery.com/check?next=captcha").shows_window()
    );
    assert!(Phase::Manual.shows_window());
}

#[test]
fn likes_page_parses_numeric_and_urn_ids_and_cursor() {
    let page = serde_json::json!({
        "collection": [111, "222", "soundcloud:tracks:333"],
        "next_href": "https://api-v2.soundcloud.com/me/track_likes/ids?offset=x"
    });
    assert_eq!(likes_page_contains(&page, 111), (true, false));
    assert_eq!(likes_page_contains(&page, 222), (true, false));
    assert_eq!(likes_page_contains(&page, 333), (true, false));
    assert_eq!(likes_page_contains(&page, 444), (false, false));

    let last = serde_json::json!({"collection": [111], "next_href": null});
    assert_eq!(likes_page_contains(&last, 444), (false, true));
    assert_eq!(likes_page_contains(&last, 111), (true, true));

    let array = serde_json::json!([111, 555]);
    assert_eq!(likes_page_contains(&array, 555), (true, true));
    assert_eq!(
        likes_page_contains(&serde_json::json!([]), 1),
        (false, true)
    );
}

// SoundCloud's own web app reads this cookie to initialize its API session.
// Keep WebView2 private and the cookie session-only.
fn auth_cookie(token: String) -> wry::cookie::Cookie<'static> {
    wry::cookie::Cookie::build(("oauth_token", token))
        .domain(".soundcloud.com")
        .path("/")
        .secure(true)
        .http_only(false)
        .same_site(wry::cookie::SameSite::Lax)
        .build()
}
#[test]
fn web_session_cookie_is_script_visible_but_temporary() {
    let c = auth_cookie("dummy".into());
    assert_eq!(c.http_only(), Some(false));
    assert_eq!(c.secure(), Some(true));
    assert_eq!(c.domain(), Some("soundcloud.com"));
    assert!(c.max_age().is_none());
    assert!(c.expires().is_none());
}
