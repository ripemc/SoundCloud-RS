//! Transient notifications and their display queue.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastKind {
    Info,
    Ok,
    Error,
}

pub(super) struct Toast {
    pub(super) track_url: Option<String>,
    pub(super) text: String,
    pub(super) kind: ToastKind,
    pub(super) at: Instant,
    pub(super) ttl: Duration,
}

impl App {
    pub(super) fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toasts.push(Toast {
            text: text.into(),
            track_url: None,
            kind,
            at: Instant::now(),
            ttl: Duration::from_secs(if kind == ToastKind::Error { 7 } else { 4 }),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }
}
