use super::*;
const FOLLOW_STATE_SCRIPT: &str = r#"(function(){
try{
  const b = Array.from(document.querySelectorAll('.sc-button-follow')).find(x =>
    x.classList.contains('sc-button-primary') &&
    /^(follow|unfollow)$/i.test((x.getAttribute('aria-label') || '').trim())
  );
  if (!b) return JSON.stringify({found:false});
  const aria = String(b.getAttribute('aria-label') || '').toLowerCase();
  const selected = String(b.className || '').split(/\s+/).includes('sc-button-selected');
  const following = selected || aria.includes('unfollow');
  return JSON.stringify({found:true, following:following});
}catch(e){return JSON.stringify({error:String(e)});}
})()"#;

fn follow_click_script(follow: bool) -> String {
    format!(
        r#"(function(){{
try{{
  const b = Array.from(document.querySelectorAll('.sc-button-follow')).find(x =>
    x.classList.contains('sc-button-primary') &&
    /^(follow|unfollow)$/i.test((x.getAttribute('aria-label') || '').trim())
  );
  if (!b) return JSON.stringify({{clicked:false}});
  const aria = String(b.getAttribute('aria-label') || '').toLowerCase();
  const selected = String(b.className || '').split(/\s+/).includes('sc-button-selected');
  const following = selected || aria.includes('unfollow');
  if (following === {follow}) return JSON.stringify({{clicked:false, matched:true}});
  b.click();
  return JSON.stringify({{clicked:true}});
}}catch(e){{return JSON.stringify({{clicked:false, error:String(e)}});}}
}})()"#
    )
}

enum FollowMsg {
    Loaded(String),
    PageState(String),
    Challenge,
}

pub struct FollowView {
    view: wry::WebView,
    _profile: wry::WebContext,
    rx: mpsc::Receiver<FollowMsg>,
    tx: mpsc::Sender<FollowMsg>,
    deadline: Instant,
    loaded_at: Option<Instant>,
    ready_since: Option<Instant>,
    matched_since: Option<Instant>,
    next_poll: Instant,
    last_click: Option<Instant>,
    eval_pending: bool,
    clicked: bool,
    pub user: crate::model::User,
    pub follow: bool,
    pub epoch: u64,
}

impl FollowView {
    pub fn start(
        frame: &impl raw_window_handle::HasWindowHandle,
        api: &ApiClient,
        epoch: u64,
        user: crate::model::User,
        follow: bool,
    ) -> Result<Self> {
        let token = api
            .token()
            .ok_or_else(|| anyhow::anyhow!("Нужен вход в аккаунт SoundCloud."))?;
        if token.is_empty() || token.chars().any(char::is_control) {
            bail!("Invalid session");
        }
        let profile_url = user
            .permalink_url
            .clone()
            .or_else(|| {
                user.permalink
                    .as_ref()
                    .map(|p| format!("https://soundcloud.com/{p}"))
            })
            .filter(|url| trusted(url, false))
            .ok_or_else(|| anyhow::anyhow!("Не удалось открыть страницу артиста."))?;
        let (tx, rx) = mpsc::channel();
        let load = tx.clone();
        let ipc = tx.clone();
        let mut profile = wry::WebContext::new(Some(
            crate::paths::AppPaths::discover().webview.join("follows"),
        ));
        let view = WebViewBuilder::new_with_web_context(&mut profile)
            .with_devtools(false)
            .with_incognito(true)
            .with_additional_browser_args(webview_browser_args(api))
            .with_navigation_handler(|s| {
                trusted(&s, false) || trusted(&s, true) || s == "about:blank"
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = load.send(FollowMsg::Loaded(url));
                }
            })
            .with_ipc_handler(move |r| {
                let uri = r.uri().to_string();
                if trusted(&uri, true) {
                    let _ = ipc.send(FollowMsg::Challenge);
                }
            })
            .with_initialization_script(SILENCE_SCRIPT)
            .with_initialization_script(IPC_CAPTURE_SCRIPT)
            .with_initialization_script(CAPTURE_SCRIPT)
            .with_initialization_script(BRIDGE_SCRIPT)
            .with_visible(false)
            .with_focused(false)
            .build_as_child(frame)?;
        let cookie = auth_cookie(token);
        view.set_cookie(&cookie)
            .map_err(|e| anyhow::anyhow!("Не удалось открыть сессию SoundCloud: {e}"))?;
        park_offscreen(&view)?;
        view.load_url(&profile_url)?;
        let now = Instant::now();
        Ok(Self {
            view,
            _profile: profile,
            rx,
            tx,
            deadline: now + Duration::from_secs(40),
            loaded_at: None,
            ready_since: None,
            matched_since: None,
            next_poll: now,
            last_click: None,
            eval_pending: false,
            clicked: false,
            user,
            follow,
            epoch,
        })
    }

    fn eval_state(&self) -> Result<()> {
        let tx = self.tx.clone();
        self.view
            .evaluate_script_with_callback(FOLLOW_STATE_SCRIPT, move |raw| {
                let _ = tx.send(FollowMsg::PageState(raw));
            })?;
        Ok(())
    }

    fn click(&mut self, now: Instant) -> Result<()> {
        self.clicked = true;
        self.last_click = Some(now);
        self.matched_since = None;
        self.next_poll = now + Duration::from_millis(300);
        self.deadline = now + Duration::from_secs(18);
        self.view
            .evaluate_script(&follow_click_script(self.follow))?;
        Ok(())
    }

    pub fn update(&mut self, ctx: &egui::Context) -> Result<bool> {
        let now = Instant::now();
        if now >= self.deadline {
            bail!("Истекло время ожидания SoundCloud.");
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                FollowMsg::Loaded(url) if trusted(&url, false) => {
                    if self.loaded_at.is_none() {
                        self.loaded_at = Some(now);
                        self.ready_since = None;
                        self.next_poll = now + Duration::from_millis(700);
                        self.deadline = now + Duration::from_secs(35);
                    }
                }
                FollowMsg::Loaded(url) if trusted(&url, true) => {
                    bail!("SoundCloud запросил проверку. Попробуйте ещё раз.");
                }
                FollowMsg::Challenge => {
                    bail!("SoundCloud запросил проверку. Попробуйте ещё раз.");
                }
                FollowMsg::Loaded(_) => {}
                FollowMsg::PageState(raw) => {
                    self.eval_pending = false;
                    let inner = serde_json::from_str::<String>(&raw).unwrap_or(raw);
                    let Ok(value) = serde_json::from_str::<Value>(&inner) else {
                        continue;
                    };
                    if value.get("error").is_some() {
                        continue;
                    }
                    let found = value["found"].as_bool().unwrap_or(false);
                    let following = value["following"].as_bool();
                    if !self.clicked {
                        if !found {
                            self.ready_since = None;
                            continue;
                        }
                        let loaded_at = self.loaded_at.unwrap_or(now);
                        let ready_since = *self.ready_since.get_or_insert(now);
                        let settled = now.duration_since(loaded_at) >= Duration::from_millis(2400)
                            && now.duration_since(ready_since) >= Duration::from_millis(600);
                        if !settled {
                            continue;
                        }
                        if following == Some(self.follow) {
                            return Ok(true);
                        }
                        self.click(now)?;
                    } else {
                        if !found {
                            self.matched_since = None;
                            continue;
                        }
                        if following == Some(self.follow) {
                            let matched = *self.matched_since.get_or_insert(now);
                            if now.duration_since(matched) >= Duration::from_millis(400) {
                                return Ok(true);
                            }
                        } else {
                            self.matched_since = None;
                            if self
                                .last_click
                                .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(3))
                                && self.last_click.is_some()
                            {
                                self.last_click = Some(now + Duration::from_secs(3600));
                                self.view
                                    .evaluate_script(&follow_click_script(self.follow))?;
                            }
                        }
                    }
                }
            }
        }
        if self.loaded_at.is_some() && !self.eval_pending && now >= self.next_poll {
            self.eval_pending = true;
            self.next_poll = now + Duration::from_millis(250);
            self.eval_state()?;
        }
        ctx.request_repaint_after(Duration::from_millis(80));
        Ok(false)
    }
}
