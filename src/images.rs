use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use egui::{ColorImage, Context, TextureHandle, TextureOptions};

use crate::backend::Backend;

const MAX_PENDING: usize = 24;
const MAX_FAILURES: usize = 128;
const MAX_TEXTURES: usize = 64;
const MAX_ATTEMPTS: u32 = 5;
const RETRY_AFTER: Duration = Duration::from_secs(5);

struct Failure {
    attempts: u32,
    at: Instant,
}

#[derive(Default)]
pub struct ImageCache {
    textures: HashMap<String, (TextureHandle, egui::Color32)>,
    order: VecDeque<String>,
    pending: HashSet<String>,
    failed: HashMap<String, Failure>,
}

impl ImageCache {
    pub fn get(&mut self, ctx: &Context, url: &str, backend: &Backend) -> Option<TextureHandle> {
        if self.textures.contains_key(url) {
            self.touch(url);
            return self.textures.get(url).map(|p| p.0.clone());
        }
        if self.pending.len() >= MAX_PENDING || self.pending.contains(url) {
            return None;
        }
        if let Some(failure) = self.failed.get(url) {
            // Covers can fail because of a transient network hiccup; retry a few times
            // instead of showing the placeholder for the whole session.
            if failure.attempts >= MAX_ATTEMPTS {
                return None;
            }
            if failure.at.elapsed() < RETRY_AFTER {
                ctx.request_repaint_after(RETRY_AFTER.saturating_sub(failure.at.elapsed()));
                return None;
            }
        }
        self.pending.insert(url.to_string());
        backend.image(url.to_string());

        None
    }

    pub fn insert(&mut self, ctx: &Context, url: String, image: ColorImage) {
        self.pending.remove(&url);
        self.failed.remove(&url);
        let tint = cover_tint(&image);
        let handle = ctx.load_texture(url.clone(), image, TextureOptions::LINEAR);
        if self.textures.insert(url.clone(), (handle, tint)).is_none() {
            self.order.push_back(url);
        }
        self.retain_recent(MAX_TEXTURES);
    }

    pub fn failed(&mut self, url: &str) {
        self.pending.remove(url);
        if self.failed.len() >= MAX_FAILURES
            && !self.failed.contains_key(url)
            && let Some(old) = self
                .failed
                .iter()
                .min_by_key(|(_, v)| v.at)
                .map(|(k, _)| k.clone())
        {
            self.failed.remove(&old);
        }
        let failure = self
            .failed
            .entry(url.to_string())
            .or_insert_with(|| Failure {
                attempts: 0,
                at: Instant::now(),
            });
        failure.attempts += 1;
        failure.at = Instant::now();
    }

    /// Forget transient failures so placeholders can be retried (e.g. on refresh).
    pub fn retry_failed(&mut self) {
        self.failed.clear();
    }

    fn touch(&mut self, url: &str) {
        if let Some(pos) = self.order.iter().position(|u| u == url) {
            if pos + 1 != self.order.len() {
                if let Some(u) = self.order.remove(pos) {
                    self.order.push_back(u);
                }
            }
        }
    }

    pub fn tint(&self, url: &str) -> Option<egui::Color32> {
        self.textures.get(url).map(|p| p.1)
    }
    pub fn ids(&self) -> impl Iterator<Item = egui::TextureId> + '_ {
        self.textures.values().map(|p| p.0.id())
    }

    pub fn background(&mut self, current: Option<&str>) {
        if let Some(url) = current {
            self.touch(url);
        }
        self.retain_recent(8);
    }

    fn retain_recent(&mut self, limit: usize) {
        while self.order.len() > limit {
            if let Some(key) = self.order.pop_front() {
                self.textures.remove(&key);
            }
        }
    }
}

#[test]
fn failed_cover_history_is_bounded() {
    let mut cache = ImageCache::default();
    for id in 0..1000 {
        cache.failed(&id.to_string());
    }
    assert_eq!(cache.failed.len(), MAX_FAILURES);
}

#[test]
fn background_cache_releases_cold_textures() {
    let ctx = Context::default();
    let mut images = ImageCache::default();
    for i in 0..70 {
        images.insert(
            &ctx,
            i.to_string(),
            ColorImage::filled([8, 8], egui::Color32::WHITE),
        );
    }
    assert_eq!(images.textures.len(), MAX_TEXTURES);
    images.background(Some("10"));
    assert_eq!(images.textures.len(), 8);
    assert_eq!(images.ids().collect::<HashSet<_>>().len(), 8);
    assert!(images.textures.contains_key("10"));
    assert!(images.textures.contains_key("69"));
    assert!(!images.textures.contains_key("62"));
}

fn cover_tint(img: &ColorImage) -> egui::Color32 {
    let mut sum = [0u32; 3];
    let mut weight = 0;
    for c in img
        .pixels
        .iter()
        .step_by(img.pixels.len().div_ceil(96).max(1))
    {
        let rgb = [c.r(), c.g(), c.b()];
        let w = 1 + (*rgb.iter().max().unwrap() - *rgb.iter().min().unwrap()) as u32;
        for (v, ch) in sum.iter_mut().zip(rgb) {
            *v += ch as u32 * w;
        }
        weight += w;
    }
    let [r, g, b] = sum.map(|v| (v / weight.max(1)).clamp(44, 220) as u8);
    egui::Color32::from_rgb(r, g, b)
}
#[test]
fn tint_follows_art() {
    let c = cover_tint(&ColorImage::filled([160, 160], egui::Color32::BLUE));
    assert!(c.b() > c.r());
}
