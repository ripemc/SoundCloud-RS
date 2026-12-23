//! Followings, release scan batches, retry policy and display ordering.
use super::*;

impl App {
    pub(super) fn draw_follow_view(
        &mut self,
        ctx: &egui::Context,
        frame: &impl raw_window_handle::HasWindowHandle,
    ) {
        if self.follow_view.is_none()
            && let Some((user, follow)) = self.pending_follow.take()
        {
            match crate::like_window::FollowView::start(
                frame,
                &self.api,
                self.backend.epoch(),
                user.clone(),
                follow,
            ) {
                Ok(view) => {
                    self.follow_view = Some(view);
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
                Err(e) => {
                    self.follow_pending.remove(&user.id);
                    let msg = e.to_string();
                    self.toast(
                        format!("Не удалось изменить подписку: {msg}"),
                        ToastKind::Error,
                    );
                    if msg.contains("Нужен вход") {
                        self.handle_auth_error(&msg);
                    }
                }
            }
        }
        if let Some(mut view) = self.follow_view.take() {
            if view.epoch == self.backend.epoch() {
                match view.update(ctx) {
                    Ok(false) => {
                        self.follow_view = Some(view);
                    }
                    Ok(true) => {
                        self.follow_pending.remove(&view.user.id);
                        if view.follow {
                            self.following_ids.insert(view.user.id);
                            if !self
                                .subscriptions
                                .users
                                .iter()
                                .any(|u| u.id == view.user.id)
                            {
                                self.subscriptions.users.insert(0, view.user.clone());
                            }
                        } else {
                            self.following_ids.remove(&view.user.id);
                            self.subscriptions.users.retain(|u| u.id != view.user.id);
                            self.subscriptions.latest.remove(&view.user.id);
                            self.subscriptions.checked.remove(&view.user.id);
                            self.subscriptions.failed.remove(&view.user.id);
                        }
                        self.sort_subscriptions();
                        self.toast(
                            if view.follow {
                                "Вы подписались на артиста"
                            } else {
                                "Подписка отменена"
                            },
                            ToastKind::Ok,
                        );
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        self.follow_pending.remove(&view.user.id);
                        let msg = e.to_string();
                        self.toast(
                            format!("Не удалось изменить подписку: {msg}"),
                            ToastKind::Error,
                        );
                        if msg.contains("Нужен вход") {
                            self.handle_auth_error(&msg);
                        }
                        ctx.request_repaint();
                    }
                }
            } else {
                self.follow_pending.clear();
            }
        }
    }

    pub(super) fn ensure_followings(&mut self) {
        if self.route.needs_followings() && !self.subscriptions.loaded && !self.refreshing {
            self.load_followings();
        }
    }

    pub(super) fn load_followings(&mut self) {
        if self.session.is_none() || self.subscriptions.loading {
            return;
        }
        self.subscriptions.loading = true;
        self.subscriptions.error = None;
        self.backend.followings();
    }

    pub(super) fn sort_subscriptions(&mut self) {
        self.subscriptions.sort();
        self.subscriptions.pending.clear();
        self.subscriptions.next_scan = None;
    }
}

impl SubscriptionsState {
    // Keep SoundCloud's subscription order intact. Only recent releases get a date key.
    fn key(
        latest: &HashMap<u64, Option<LatestRelease>>,
        user: &User,
        index: usize,
        now: i64,
    ) -> (std::cmp::Reverse<i64>, usize) {
        let date = latest
            .get(&user.id)
            .and_then(Option::as_ref)
            .map(|r| r.timestamp)
            .filter(|&t| Self::recent(t, now))
            .unwrap_or(0);
        (std::cmp::Reverse(date), index)
    }

    fn sort(&mut self) {
        let now = crate::auth::now_unix();
        self.display.clear();
        self.display.extend(0..self.users.len());
        self.display
            .sort_unstable_by_key(|&i| Self::key(&self.latest, &self.users[i], i, now));
    }
    pub(super) fn recent(timestamp: i64, now: i64) -> bool {
        timestamp > 0 && now.saturating_sub(timestamp) <= 30 * 24 * 3600
    }

    pub(super) fn next_batch(&mut self, now: Instant) -> Vec<u64> {
        if self.in_flight.len() >= 3
            || self.loading
            || self.rate_limited_until.is_some_and(|t| t > now)
        {
            return vec![];
        }
        if self.pending.is_empty() {
            if !self.in_flight.is_empty() || self.next_scan.is_some_and(|t| now < t) {
                return vec![];
            }
            self.sort();
            self.pending = self
                .users
                .iter()
                .filter(|u| self.needs_release(u.id, now))
                .map(|u| u.id)
                .collect();
            self.next_scan = Some(now + Duration::from_secs(60));
        }
        let batch: Vec<_> = self
            .pending
            .drain(..self.pending.len().min(3 - self.in_flight.len()))
            .collect();
        self.in_flight.extend(batch.iter().copied());
        batch
    }

    pub(super) fn apply_releases(
        &mut self,
        updates: Vec<(u64, Option<LatestRelease>, bool)>,
        following: &HashSet<u64>,
        now: Instant,
    ) {
        for (id, latest, complete) in updates {
            self.in_flight.remove(&id);
            if !following.contains(&id) {
                continue;
            }
            self.checked.insert(id, now);
            let old = self
                .latest
                .get(&id)
                .and_then(Option::as_ref)
                .map_or(0, |r| r.timestamp);
            let new = latest.as_ref().map_or(0, |r| r.timestamp);
            if complete {
                self.failed.remove(&id);
            } else {
                self.failed.insert(id);
                if new <= old {
                    continue;
                }
            }
            self.latest.insert(id, latest);
            let unix = crate::auth::now_unix();
            if old != new && (Self::recent(old, unix) || Self::recent(new, unix)) {
                if self.display.len() != self.users.len() {
                    self.sort();
                    continue;
                }
                if let Some(pos) = self.display.iter().position(|&i| self.users[i].id == id) {
                    let i = self.display.remove(pos);
                    let key = Self::key(&self.latest, &self.users[i], i, unix);
                    let at = self.display.partition_point(|&j| {
                        Self::key(&self.latest, &self.users[j], j, unix) < key
                    });
                    self.display.insert(at, i);
                }
            }
        }
    }

    fn needs_release(&self, id: u64, now: Instant) -> bool {
        let ttl = if self.latest.contains_key(&id) && !self.failed.contains(&id) {
            900
        } else {
            60
        };
        self.checked
            .get(&id)
            .is_none_or(|t| now.saturating_duration_since(*t) >= Duration::from_secs(ttl))
    }
}

#[test]
fn releases_reorder_immediately_without_skipping_offscreen_artists() {
    let now = Instant::now();
    let mut state = SubscriptionsState::default();
    let following: HashSet<_> = (1..=503).collect();
    state.users = (1..=503)
        .map(|id| User {
            id,
            username: format!("artist {id:03}"),
            ..Default::default()
        })
        .collect();
    let mut checked = HashSet::new();
    loop {
        let ids = state.next_batch(now);
        if ids.is_empty() {
            break;
        }
        assert!(ids.len() <= 3 && state.next_batch(now).is_empty());

        let updates = ids
            .into_iter()
            .map(|id| {
                assert!(checked.insert(id));
                (
                    id,
                    Some(LatestRelease {
                        timestamp: if id % 2 == 0 {
                            crate::auth::now_unix() - id as i64
                        } else {
                            1
                        },
                        ..Default::default()
                    }),
                    true,
                )
            })
            .collect();
        state.apply_releases(updates, &following, now);
        assert_eq!(state.users[state.display[0]].id, 2);
    }
    assert_eq!(checked, following);
    assert_eq!(
        state
            .display
            .iter()
            .map(|&i| state.users[i].id)
            .collect::<Vec<_>>(),
        (2..=502)
            .step_by(2)
            .chain((1..=503).step_by(2))
            .collect::<Vec<_>>()
    );
}

#[test]
fn release_slots_refill_without_waiting_for_other_artists() {
    let mut state = SubscriptionsState::default();
    let now = Instant::now();
    state.users = (1..=5)
        .map(|id| User {
            id,
            ..Default::default()
        })
        .collect();
    assert_eq!(state.next_batch(now), [1, 2, 3]);
    state.apply_releases(vec![(2, None, true)], &HashSet::from([1, 2, 3, 4, 5]), now);
    assert_eq!(state.next_batch(now), [4]);
    state.rate_limited_until = Some(now + Duration::from_secs(60));
    state.apply_releases(vec![(3, None, false)], &HashSet::from([1, 2, 3, 4, 5]), now);
    assert!(state.next_batch(now).is_empty());
    assert_eq!(state.next_batch(now + Duration::from_secs(60)), [5]);
}

#[test]
fn release_order_uses_dates_then_original_subscription_order() {
    let now = crate::auth::now_unix();
    let mut sub = SubscriptionsState::default();
    let ids = [98, 32, 1, 77, 5, 111, 15];
    sub.users = ids
        .into_iter()
        .map(|id| User {
            id,
            ..Default::default()
        })
        .collect();
    sub.sort();
    let following = ids.into_iter().collect();
    for (id, age) in [
        (15, 40),
        (77, 100),
        (111, 40),
        (32, 30),
        (1, 32 * 86400),
        (98, 90 * 86400),
    ] {
        sub.apply_releases(
            vec![(
                id,
                Some(LatestRelease {
                    timestamp: now - age,
                    ..Default::default()
                }),
                true,
            )],
            &following,
            Instant::now(),
        );
    }
    for _ in 0..2 {
        assert_eq!(
            sub.display
                .iter()
                .map(|&i| sub.users[i].id)
                .collect::<Vec<_>>(),
            [32, 111, 15, 77, 98, 1, 5]
        );
        sub.sort();
    }
}

#[test]
fn partial_release_keeps_newest_and_retries_only_failed_artists() {
    let now = Instant::now();
    let mut state = SubscriptionsState::default();
    let following = HashSet::from([1, 2]);
    state.users = vec![
        User {
            id: 1,
            ..Default::default()
        },
        User {
            id: 2,
            ..Default::default()
        },
    ];
    let base = crate::auth::now_unix() - 20;
    let release = |timestamp| {
        Some(LatestRelease {
            timestamp: base + timestamp,
            ..Default::default()
        })
    };
    state.apply_releases(
        vec![
            (1, None, true),
            (2, release(10), false),
            (3, release(20), true),
        ],
        &following,
        now,
    );
    assert_eq!(state.users[state.display[0]].id, 2);
    assert!(!state.latest.contains_key(&3));
    let later = now + Duration::from_secs(60);
    assert_eq!(state.next_batch(later), vec![2]);
    state.apply_releases(vec![(2, release(5), false)], &following, later);
    assert_eq!(state.latest[&2].as_ref().unwrap().timestamp, base + 10);
    state.apply_releases(vec![(2, None, true)], &following, later);
    assert!(state.failed.is_empty());
    assert!(state.latest[&2].is_none());
}

#[test]
fn release_cache_has_backoff_and_expiry() {
    let mut state = SubscriptionsState::default();
    let now = Instant::now();
    assert!(state.needs_release(1, now));
    state.checked.insert(1, now);
    assert!(!state.needs_release(1, now));
    assert!(state.needs_release(1, now + Duration::from_secs(60)));
    state.latest.insert(1, None);
    assert!(!state.needs_release(1, now + Duration::from_secs(60)));
    assert!(state.needs_release(1, now + Duration::from_secs(900)));
}

#[test]
#[ignore = "read-only public SoundCloud timing, direct network only"]
fn time_public_releases() {
    let ids = [
        856062, 203410014, 177989887, 28899140, 91082187, 990088180, 7421335, 12025, 1761196392,
        1285025987, 166354982, 311524472,
    ];
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut backend = Backend::new(
        ApiClient::new(client_id::FALLBACK_CLIENT_ID.to_owned(), false, None).unwrap(),
        tx,
        egui::Context::default(),
        AppPaths::with_root(std::env::temp_dir()),
    )
    .unwrap();
    let mut sub = SubscriptionsState::default();
    let following = ids.into_iter().collect();
    sub.users = ids
        .into_iter()
        .map(|id| User {
            id,
            ..Default::default()
        })
        .collect();
    let start = Instant::now();
    while sub.checked.len() < ids.len() {
        let batch = sub.next_batch(Instant::now());
        if !batch.is_empty() {
            backend.subscription_releases(batch);
        }
        if let (_, AppEvent::SubscriptionReleases(updates)) =
            rx.recv_timeout(Duration::from_secs(50)).unwrap()
        {
            for (id, r, ok) in &updates {
                println!(
                    "release {} {} {} {}",
                    start.elapsed().as_millis(),
                    id,
                    ok,
                    r.as_ref().map_or(0, |x| x.timestamp)
                );
            }
            sub.apply_releases(updates, &following, Instant::now());
        }
    }
}
