use super::ui::settings::{Icon, Row, group};
use super::*;
use crate::icons;
use crate::update::{self, Package, Release};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
enum Outcome {
    Checked(Option<Release>),
    Ready(Package),
}
#[derive(Default)]
pub(super) struct Updates {
    rx: Option<Receiver<Result<Outcome, String>>>,
    progress: Arc<AtomicU64>,
    release: Option<Release>,
    ready: Option<Package>,
    next: Option<Instant>,
    hidden: bool,
    notes: bool,
    automatic: bool,
    status: String,
    install_after: Option<Instant>,
    pub(super) minimize: bool,
    pub(super) closing: bool,
}
type Resume = (Vec<Track>, usize, bool, Repeat, bool);
impl App {
    pub(crate) fn take_start_minimized(&mut self) -> bool {
        std::mem::take(&mut self.updates.minimize)
    }
    fn fetch_update(&mut self, ctx: &egui::Context, download: bool, automatic: bool) {
        let u = &mut self.updates;
        if u.rx.is_some() || u.ready.is_some() {
            return;
        }
        u.next = Some(Instant::now() + Duration::from_secs(6 * 3600));
        let warp = if self.settings.update_warp {
            let Some(w) = self.api.update_warp() else {
                u.status = "Включите WARP в настройках сети и перезапустите плеер".into();
                return;
            };
            Some(w)
        } else {
            None
        };
        let release = if download {
            let Some(r) = u.release.clone().filter(|r| r.signed) else {
                return;
            };
            Some(r)
        } else {
            None
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        u.automatic = automatic;
        u.rx = Some(rx);
        u.progress.store(0, Ordering::Relaxed);
        u.status = if download {
            "Загрузка…"
        } else {
            "Проверка…"
        }
        .into();
        let progress = u.progress.clone();
        let ctx = ctx.clone();
        self.backend.update_runtime().spawn(async move {
            let result = if let Some(r) = release {
                update::download(r, warp, |n| progress.store(n, Ordering::Relaxed))
                    .await
                    .map(Outcome::Ready)
            } else {
                update::check(warp).await.map(Outcome::Checked)
            };
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }
    pub(super) fn update_tick(&mut self, ctx: &egui::Context) -> bool {
        if self.updates.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return true;
        }
        if self.updates.minimize && self.logic_frames >= 2 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            self.updates.minimize = false;
        }
        let now = Instant::now();
        let u = &mut self.updates;
        let due = *u.next.get_or_insert(now + Duration::from_secs(6));
        if let Some(result) = u.rx.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(v) => Some(v),
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                Some(Err("Проверка прервана".into()))
            }
            _ => None,
        }) {
            u.rx = None;
            match result {
                Err(e) => u.status = e,
                Ok(Outcome::Checked(r)) => {
                    u.release = r;
                    u.hidden = false;
                    u.status = match &u.release {
                        None => "Установлена последняя версия",
                        Some(r) if !r.signed => "Ожидается подписанный пакет",
                        Some(_) => "Доступно обновление",
                    }
                    .into();
                    if self.settings.auto_update && u.release.as_ref().is_some_and(|r| r.signed) {
                        self.fetch_update(ctx, true, true);
                    }
                }
                Ok(Outcome::Ready(pkg)) => {
                    if u.automatic && !self.settings.auto_update {
                        u.status = "Автообновление отключено".into();
                    } else {
                        u.ready = Some(pkg);
                        u.hidden = false;
                        u.status = if self.audio.is_active() {
                            "Установка после окончания трека"
                        } else {
                            "Обновление готово. Перезапуск…"
                        }
                        .into();
                        u.install_after = Some(now + Duration::from_secs(6));
                    }
                }
            }
        } else if due <= now && u.ready.is_none() && u.rx.is_none() {
            self.fetch_update(ctx, false, true);
        }
        if let Some(next) = self.updates.next.filter(|d| *d > now) {
            ctx.request_repaint_after(next - now);
        }
        if self.updates.ready.is_some()
            && !self.tail_loading()
            && !self.player.loading
            && self.profile.is_none()
            && !self.settings_open
            && !self.login.open
            && !self.login.waiting
            && !self.refreshing
            && self.pending_likes.is_empty()
            && self.like_view.is_none()
            && self.follow_view.is_none()
            && self.follow_pending.is_empty()
            && self.pending_follow.is_none()
            && self.editor.is_none()
            && self.panel_draft.is_none()
        {
            let finished = self.audio.is_active() && self.audio.is_finished();
            let wait = self
                .updates
                .install_after
                .unwrap_or(now)
                .saturating_duration_since(now);
            if should_install(self.audio.is_active(), finished, wait) {
                self.save_settings();
                match self.apply_update(finished) {
                    Ok(()) => {
                        self.updates.closing = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        return true;
                    }
                    Err(e) => {
                        self.updates.status = e.to_string();
                        self.toast(format!("Обновление: {e}"), ToastKind::Error);
                    }
                }
            } else if !wait.is_zero() {
                ctx.request_repaint_after(wait);
            }
        }
        false
    }
    fn apply_update(&mut self, finished: bool) -> anyhow::Result<()> {
        let pkg = self.updates.ready.take().unwrap();
        let token = update::nonce()?;
        let path = self.paths.data.join(format!("resume-{token}.bin"));
        let data = serde_json::to_vec(&(
            &*self.queue,
            self.queue_pos,
            self.shuffle,
            self.repeat,
            finished,
        ))?;
        let sealed = crate::secure::protect(&data)?;
        anyhow::ensure!(sealed.len() <= 32 * 1024 * 1024, "Очередь слишком большая");
        crate::paths::atomic_write(&path, &sealed)?;
        let result = update::install(pkg, &token);
        if result.is_err() {
            let _ = std::fs::remove_file(path);
        }
        result
    }
    pub(super) fn restore_update(&mut self) {
        let Some(token) = std::env::args()
            .skip_while(|a| a != "--resume-update")
            .nth(1)
            .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            return;
        };
        let path = self.paths.data.join(format!("resume-{token}.bin"));
        let resume = (|| -> anyhow::Result<Resume> {
            anyhow::ensure!(path.metadata()?.len() <= 32 * 1024 * 1024, "invalid size");
            Ok(serde_json::from_slice(&crate::secure::unprotect(
                &std::fs::read(&path)?,
            )?)?)
        })();
        let Ok((queue, pos, shuffle, repeat, finished)) = resume else {
            self.toast("Не удалось восстановить очередь", ToastKind::Error);
            return;
        };
        let _ = std::fs::remove_file(path);
        self.queue_pos = pos.min(queue.len().saturating_sub(1));
        self.queue = Rc::new(queue);
        self.shuffle = shuffle;
        self.repeat = repeat;
        self.updates.minimize = true;
        if finished {
            self.next_track(true);
        }
        self.toast(
            concat!("Обновлено до ", env!("CARGO_PKG_VERSION")),
            ToastKind::Ok,
        );
        if let Ok(exe) = std::env::current_exe() {
            let old = exe.with_file_name(format!(".sc-{token}.old"));
            std::thread::spawn(move || {
                for _ in 0..30 {
                    std::thread::sleep(Duration::from_secs(1));
                    if std::fs::remove_file(&old).is_ok() {
                        break;
                    }
                }
            });
        }
    }
    pub(in crate::app) fn update_settings(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            if Row::new(
                Icon::Glyph(icons::REPEAT),
                "Автообновление",
                "Доиграть трек, перенести очередь и запуститься свёрнутым",
            )
            .toggle(ui, &mut self.settings.auto_update)
            {
                self.settings_dirty = true;
                if !self.settings.auto_update
                    && self.updates.automatic
                    && self.updates.ready.take().is_some()
                {
                    self.updates.status = "Автообновление отключено".into();
                }
                if self.settings.auto_update
                    && self.updates.release.as_ref().is_some_and(|r| r.signed)
                {
                    self.fetch_update(ui.ctx(), true, true);
                }
            }
            self.settings_dirty |= Row::new(
                Icon::Glyph(icons::BROADCAST),
                "Обновления через WARP",
                "Для проверки и загрузки нужен активный туннель",
            )
            .toggle(ui, &mut self.settings.update_warp);
        });
        group(ui, |ui| {
            let enabled = self.updates.rx.is_none() && self.updates.ready.is_none();
            let detail = if self.updates.status.is_empty() {
                concat!("Установлена версия ", env!("CARGO_PKG_VERSION"))
            } else {
                self.updates.status.as_str()
            };
            let clicked = ui
                .add_enabled_ui(enabled, |ui| {
                    Row::new(
                        Icon::Glyph(icons::ARROW_CLOCKWISE),
                        "Проверить обновления",
                        detail,
                    )
                    .action(ui)
                })
                .inner;
            if clicked {
                self.fetch_update(ui.ctx(), false, false);
            }
        });
        self.update_controls(ui);
    }
    fn update_controls(&mut self, ui: &mut Ui) {
        let u = &mut self.updates;
        let Some(r) = &u.release else { return };
        let mut start = false;
        if self.settings_open {
            group(ui, |ui| {
                let enabled = r.signed && u.rx.is_none() && u.ready.is_none();
                start = ui
                    .add_enabled_ui(enabled, |ui| {
                        Row::new(
                            Icon::Glyph(icons::DOWN),
                            "Скачать и установить",
                            &format!("Версия {}", r.version),
                        )
                        .action(ui)
                    })
                    .inner;
                if Row::new(
                    Icon::Glyph(icons::INFO),
                    "Что нового",
                    if u.notes {
                        "Скрыть список изменений"
                    } else {
                        "Показать список изменений"
                    },
                )
                .action(ui)
                {
                    u.notes = !u.notes;
                }
            });
        } else {
            ui.horizontal(|ui| {
                let enabled = r.signed && u.rx.is_none() && u.ready.is_none();
                start |= ui
                    .add_enabled(enabled, egui::Button::new(format!("Версия {}", r.version)))
                    .clicked();
                if ui.button("Что нового").clicked() {
                    u.notes = !u.notes;
                }
                start |= ui
                    .add_enabled(enabled, egui::Button::new("↓"))
                    .on_hover_text("Скачать и установить")
                    .clicked();
            });
        }
        if u.rx.is_some() && r.size > 0 {
            ui.add(
                egui::ProgressBar::new(u.progress.load(Ordering::Relaxed) as f32 / r.size as f32)
                    .show_percentage(),
            );
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        if u.notes {
            egui::ScrollArea::vertical()
                .max_height(220.)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(&r.notes).wrap());
                });
        }
        if start {
            self.fetch_update(ui.ctx(), true, false);
        }
    }
    pub(super) fn draw_update(&mut self, ctx: &egui::Context) {
        if self.updates.hidden || self.updates.release.is_none() || self.settings_open {
            return;
        }
        egui::Area::new(Id::unique("release-notice"))
            .order(egui::Order::Foreground)
            .anchor(
                Align2::RIGHT_TOP,
                Vec2::new(-16., self.settings.top_height + 10.),
            )
            .show(ctx, |ui| {
                theme::card().show(ui, |ui| {
                    ui.set_width(268.);
                    ui.horizontal(|ui| {
                        if ui.small_button("×").clicked() {
                            self.updates.hidden = true;
                        }
                        if ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new(&self.updates.status)
                                        .color(theme::ACCENT_SOFT),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .clicked()
                        {
                            self.fetch_update(ctx, true, false);
                        }
                    });
                    self.update_controls(ui);
                });
            });
    }
}

#[test]
fn resume_roundtrip() {
    let track = Track {
        id: 42,
        title: "Проверка".into(),
        ..Default::default()
    };
    let bytes = serde_json::to_vec(&(vec![track], 0, true, Repeat::All, true)).unwrap();
    let buf = crate::secure::protect(&bytes).unwrap();
    let (tracks, pos, shuffle, repeat, finished): Resume =
        serde_json::from_slice(&crate::secure::unprotect(&buf).unwrap()).unwrap();
    assert!(shuffle && repeat == Repeat::All && finished && tracks[pos].id == 42);
    let s: Settings = serde_json::from_str("{}").unwrap();
    assert!(s.restart_enabled && s.space_enabled && !s.auto_update && !s.update_warp);
}

fn should_install(active: bool, finished: bool, wait: Duration) -> bool {
    finished || (!active && wait.is_zero())
}
#[test]
fn wait_for_track_boundary() {
    assert!(!should_install(true, false, Duration::ZERO));
    assert!(!should_install(false, false, Duration::from_secs(1)));
    assert!(should_install(true, true, Duration::from_secs(1)));
    assert!(should_install(false, false, Duration::ZERO));
}
