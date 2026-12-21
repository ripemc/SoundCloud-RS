//! Like confirmation, dislikes and related track exclusions.
use super::*;

impl App {
    pub(super) fn draw_like_view(&mut self, ctx: &egui::Context) {
        if let Some(mut view) = self.like_view.take() {
            if view.epoch == self.backend.epoch() {
                match view.update(ctx) {
                    Ok(false) => self.like_view = Some(view),
                    result => {
                        self.backend
                            .finish_like(view.track, view.like, result.map(|_| ()));
                    }
                }
            } else {
                self.pending_likes.clear();
            }
        }
    }

    pub(super) fn tick_like_view(&mut self, ctx: &egui::Context) {
        if let Some(mut view) = self.like_view.take() {
            if view.epoch == self.backend.epoch() {
                match view.tick(ctx) {
                    Ok(false) => self.like_view = Some(view),
                    result => {
                        if matches!(result, Ok(true))
                            && let Some(session) = view.take_fast_like()
                        {
                            self.api.set_fast_like(session);
                        }
                        self.backend
                            .finish_like(view.track, view.like, result.map(|_| ()));
                    }
                }
            } else {
                self.pending_likes.clear();
            }
        }
    }

    pub(super) fn is_liked(&self, id: u64) -> bool {
        self.pending_likes
            .get(&id)
            .map_or_else(|| self.liked.contains(&id), |(like, _)| *like)
    }

    pub(super) fn is_disliked(&self, id: u64) -> bool {
        self.dislikes.contains(id)
    }

    pub(super) fn save_dislikes(&mut self) {
        if let Err(e) = self.dislikes.save(&self.paths.dislikes_file()) {
            self.toast(
                format!("Не удалось сохранить дизлайки: {e}"),
                ToastKind::Error,
            );
        }
    }

    pub(super) fn ensure_dislike_related(&mut self) {
        for id in self.dislikes.missing_related() {
            if self.dislike_failed.contains(&id) {
                continue;
            }
            if self.dislike_pending.insert(id) {
                self.backend.dislike_related(id);
            }
        }
    }

    pub(super) fn toggle_dislike(&mut self, track: &Track) {
        let id = track.id;
        if !self.pending_likes.is_empty() {
            self.toast("Дождитесь подтверждения лайка", ToastKind::Info);
            return;
        }
        if self.dislikes.contains(id) {
            self.dislikes.remove(id);
            self.dislike_pending.remove(&id);
            self.dislike_failed.remove(&id);
            self.save_dislikes();
            self.toast("Дизлайк снят", ToastKind::Info);
        } else {
            self.dislikes.add(id);
            self.save_dislikes();
            if self.liked.remove(&id) && self.session.is_some() {
                self.pending_likes.insert(id, (false, track.clone()));
                self.backend.like(id, false);
            }
            Rc::make_mut(&mut self.recs.items).retain(|t| t.id != id);
            Rc::make_mut(&mut self.for_you.items).retain(|t| t.id != id);
            if self.dislike_pending.insert(id) {
                self.backend.dislike_related(id);
            }
            self.toast(
                "Дизлайк сохранён — трек больше не рекомендуем",
                ToastKind::Info,
            );
        }
        self.rerank_recs();
    }

    pub(super) fn clear_dislikes(&mut self) {
        self.dislikes.clear();
        self.dislike_pending.clear();
        self.dislike_failed.clear();
        self.save_dislikes();
        self.rerank_recs();
    }

    pub(super) fn toggle_like(&mut self, track: &Track) {
        let id = track.id;
        if self.session.is_none() {
            self.login.open = true;
            return;
        }
        if !self.pending_likes.is_empty() {
            self.toast("Дождитесь подтверждения лайка", ToastKind::Info);
            return;
        }
        let like = !self.liked.contains(&id);
        self.pending_likes.insert(id, (like, track.clone()));
        if like {
            self.liked.insert(id);
        } else {
            self.liked.remove(&id);
        }
        self.backend.like(id, like);
    }
}
