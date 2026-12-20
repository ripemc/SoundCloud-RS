//! Offline helpers for DataDome's `t=fe` slider challenge.
//!
//! The challenge page itself performs the request signing and submits
//! `/captcha/check`; we only need to locate the puzzle gap (or slide to the
//! end in simple mode) and feed browser-level mouse input through WebView2.
use std::time::{SystemTime, UNIX_EPOCH};

use url::Url;

/// Width of the slider handle in the DataDome challenge script.
pub const HANDLE_WIDTH: f64 = 63.0;
/// Horizontal inset used when mapping the slider to the puzzle piece.
pub const BLOCK_INSET: f64 = 20.0;
/// Extra travel allowed by the challenge script at the right edge.
pub const DRAG_SLACK: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragKind {
    Move,
    Press,
    Release,
}

impl DragKind {
    pub fn cdp_type(self) -> &'static str {
        match self {
            Self::Move => "mouseMoved",
            Self::Press => "mousePressed",
            Self::Release => "mouseReleased",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DragPoint {
    pub at_ms: u32,
    pub x: f64,
    pub y: f64,
    pub kind: DragKind,
    pub buttons: u32,
}

/// True when the challenge URL is a slider/puzzle page we can solve
/// automatically (t=fe/cp), as opposed to a t=bv interstitial.
pub fn challenge_supported(url: &str) -> bool {
    let Ok(u) = Url::parse(url) else {
        return false;
    };
    if u.scheme() != "https" {
        return false;
    }
    let host = u.host_str().unwrap_or("");
    if !(host.ends_with(".captcha-delivery.com") || host.ends_with(".datadome.co")) {
        return false;
    }
    let t = u
        .query_pairs()
        .find(|(k, _)| k == "t")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    if u.path().starts_with("/captcha") {
        return matches!(t.as_str(), "fe" | "cp" | "");
    }
    if u.path().starts_with("/interstitial") {
        return matches!(t.as_str(), "it" | "");
    }
    false
}

/// Extract and validate the `datadome` value from the challenge result cookie.
pub fn parse_cookie(cookie: &str) -> Option<String> {
    let rest = cookie.trim_start().strip_prefix("datadome=")?;
    let value = rest.split(';').next()?;
    valid_datadome_value(value).then(|| value.to_string())
}

pub fn valid_datadome_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4096
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'~' | b'-' | b'.' | b'='))
}

/// Compute the horizontal slider travel for the requested puzzle gap.
pub fn slider_delta(no_puzzle: bool, width: f64, gap: Option<u32>) -> Option<f64> {
    if !width.is_finite() || width < HANDLE_WIDTH + 1.0 {
        return None;
    }
    let max_delta = (width - HANDLE_WIDTH + DRAG_SLACK).max(0.0);
    if no_puzzle {
        return Some(max_delta);
    }
    let gap = gap? as f64;
    let track = width - HANDLE_WIDTH;
    let scale = (track - BLOCK_INSET) / track;
    if scale <= 0.0 {
        return None;
    }
    let max_block = (scale * max_delta).round();
    if gap > max_block + 0.5 {
        return None;
    }
    let mut b = (gap / scale).clamp(0.0, max_delta);
    for _ in 0..8 {
        let block = (scale * b).round();
        if (block - gap).abs() < 0.5 {
            return Some(b);
        }
        b = (b + (gap - block) / scale).clamp(0.0, max_delta);
    }
    (((scale * b).round() - gap).abs() < 0.5).then_some(b)
}

/// Find the x offset of the puzzle cutout by matching edge features of the
/// transparent piece image against the background image.
pub fn find_puzzle_gap(bg: &image::RgbaImage, piece: &image::RgbaImage) -> Option<u32> {
    let (bw, bh) = bg.dimensions();
    let (pw, ph) = piece.dimensions();
    if bw < pw || bh != ph || pw == 0 || ph == 0 {
        return None;
    }
    let (w, h) = (bw as usize, bh as usize);
    let (pw, ph) = (pw as usize, ph as usize);
    let mut bg_gray = vec![0.0f32; w * h];
    for (i, p) in bg.pixels().enumerate() {
        bg_gray[i] = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
    }
    let bg_sob = sobel(&bg_gray, w, h);

    let mut min_y = ph;
    let mut max_y = 0usize;
    for y in 0..ph {
        for x in 0..pw {
            if piece.get_pixel(x as u32, y as u32)[3] > 20 {
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if min_y >= max_y {
        return None;
    }
    let y0 = min_y.saturating_sub(2);
    let y1 = (max_y + 2).min(ph - 1);
    let th = y1 - y0 + 1;

    let mut pc_gray = vec![0.0f32; pw * th];
    let mut pc_alpha = vec![0.0f32; pw * th];
    for y in 0..th {
        for x in 0..pw {
            let p = piece.get_pixel(x as u32, (y + y0) as u32);
            let a = p[3] as f32 / 255.0;
            pc_gray[y * pw + x] =
                (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) * a;
            pc_alpha[y * pw + x] = a;
        }
    }
    let p_sob = sobel(&pc_gray, pw, th);
    let mut idx = Vec::new();
    for y in 1..th.saturating_sub(1) {
        for x in 1..pw.saturating_sub(1) {
            let i = y * pw + x;
            if p_sob[i] > 8.0 && pc_alpha[i] > 0.02 {
                idx.push(i);
            }
        }
    }
    if idx.len() < 10 {
        return None;
    }
    let mut tvals = Vec::with_capacity(idx.len());
    let mut tmean = 0.0f32;
    for &i in &idx {
        tvals.push(p_sob[i]);
        tmean += p_sob[i];
    }
    tmean /= tvals.len() as f32;
    let mut tnorm = 0.0f32;
    for v in &mut tvals {
        *v -= tmean;
        tnorm += *v * *v;
    }
    tnorm = tnorm.sqrt();
    if tnorm <= 1e-6 {
        return None;
    }

    let max_x = w - pw;
    let mut best = (f32::MIN, 0usize);
    let mut rvals = vec![0.0f32; idx.len()];
    for off in 0..=max_x {
        let mut rmean = 0.0f32;
        for (k, &i) in idx.iter().enumerate() {
            let tx = i % pw;
            let ty = i / pw;
            let v = bg_sob[(ty + y0) * w + tx + off];
            rvals[k] = v;
            rmean += v;
        }
        rmean /= rvals.len() as f32;
        let mut dot = 0.0f32;
        let mut rnorm = 0.0f32;
        for (k, &v) in rvals.iter().enumerate() {
            let r = v - rmean;
            dot += r * tvals[k];
            rnorm += r * r;
        }
        let score = dot / (rnorm.sqrt() * tnorm + 1e-6);
        if score > best.0 {
            best = (score, off);
        }
    }
    (best.0 > 0.12).then_some(best.1 as u32)
}

fn sobel(gray: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let gx = (gray[y * w + x + 1] - gray[y * w + x - 1]) * 0.5;
            let gy = (gray[(y + 1) * w + x] - gray[(y - 1) * w + x]) * 0.5;
            out[y * w + x] = (gx * gx + gy * gy).sqrt();
        }
    }
    out
}

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        ((self.next() >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
}

fn fresh_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x5eed)
}

/// Build a human-paced drag over the slider handle: approach, press, eased
/// movement with small overshoot and vertical wobble, settle and release.
pub fn drag_path(handle_x: f64, handle_y: f64, delta: f64, seed: Option<u64>) -> Vec<DragPoint> {
    if !delta.is_finite() || delta < 0.0 || !handle_x.is_finite() || !handle_y.is_finite() {
        return Vec::new();
    }
    let mut rng = Rng::new(seed.unwrap_or_else(fresh_seed));
    let mut points = Vec::new();
    let mut ms = 0.0f64;

    let start_x = handle_x + rng.range(-68.0, -30.0);
    let start_y = handle_y + rng.range(20.0, 52.0);
    let approach = rng.range(170.0, 320.0);
    let bend = rng.range(-0.14, 0.14);
    let approach_start = ms;
    let mut elapsed = 0.0f64;
    while elapsed < approach {
        let t = (elapsed / approach).clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        let side = (std::f64::consts::PI * t).sin() * bend;
        let x = start_x + (handle_x - start_x) * eased - (handle_y - start_y) * side;
        let y = start_y + (handle_y - start_y) * eased + (handle_x - start_x) * side;
        points.push(DragPoint {
            at_ms: (approach_start + elapsed) as u32,
            x,
            y,
            kind: DragKind::Move,
            buttons: 0,
        });
        elapsed += rng.range(15.0, 24.0);
    }
    ms = approach_start + approach;
    points.push(DragPoint {
        at_ms: ms as u32,
        x: handle_x,
        y: handle_y,
        kind: DragKind::Move,
        buttons: 0,
    });

    let press_off_x = rng.range(-7.0, 7.0);
    let press_off_y = rng.range(-5.0, 5.0);
    let px = handle_x + press_off_x;
    let py = handle_y + press_off_y;
    let press_ms = ms + rng.range(90.0, 200.0);
    points.push(DragPoint {
        at_ms: press_ms as u32,
        x: px,
        y: py,
        kind: DragKind::Press,
        buttons: 1,
    });

    let drag_start = press_ms + rng.range(90.0, 180.0);
    let duration = rng.range(1150.0, 1900.0);
    let overshoot = rng.range(4.0, 9.0);
    let wobble = rng.range(1.4, 3.2);
    let phase = rng.range(0.0, std::f64::consts::TAU);
    let mut elapsed = 0.0f64;
    while elapsed < duration {
        let t = (elapsed / duration).clamp(0.0, 1.0);
        let eased = t - (2.0 * std::f64::consts::PI * t).sin() / (2.0 * std::f64::consts::PI);
        let x = px + (delta + overshoot) * eased;
        let y = py + (t * 2.6 + phase).sin() * wobble + rng.range(-0.6, 0.6);
        points.push(DragPoint {
            at_ms: (drag_start + elapsed) as u32,
            x,
            y,
            kind: DragKind::Move,
            buttons: 1,
        });
        let pause = if rng.unit() < 0.04 {
            rng.range(35.0, 60.0)
        } else {
            0.0
        };
        elapsed += rng.range(16.0, 30.0) + pause;
    }
    let mut settle_ms = drag_start + duration;
    for step in 1..=4 {
        let frac = step as f64 / 4.0;
        settle_ms += rng.range(32.0, 58.0);
        let x = px + delta + overshoot * (1.0 - frac);
        let y = py + rng.range(-0.8, 0.8);
        points.push(DragPoint {
            at_ms: settle_ms as u32,
            x,
            y,
            kind: DragKind::Move,
            buttons: 1,
        });
    }
    let release_ms = settle_ms + rng.range(120.0, 260.0);
    points.push(DragPoint {
        at_ms: release_ms as u32,
        x: px + delta,
        y: py,
        kind: DragKind::Release,
        buttons: 0,
    });
    points.sort_by_key(|p| p.at_ms);
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn cookie_value_is_validated() {
        assert_eq!(
            parse_cookie(
                "datadome=abc_123~XYZ-9.q; Max-Age=31536000; Domain=.soundcloud.com; Path=/; Secure"
            ),
            Some("abc_123~XYZ-9.q".into())
        );
        for bad in [
            "",
            "datadome=",
            "other=abc",
            "datadome=ab cd",
            "datadome=abc\r\nX-Test: 1",
            " datadome=abc\n",
        ] {
            assert!(parse_cookie(bad).is_none(), "{bad:?}");
        }
        // Attributes after the first pair are ignored; only the value is used.
        assert_eq!(parse_cookie("datadome=abc; evil"), Some("abc".into()));
    }

    #[test]
    fn challenge_url_gating() {
        assert!(challenge_supported(
            "https://geo.captcha-delivery.com/captcha/?cid=x&t=fe"
        ));
        assert!(challenge_supported(
            "https://geo.captcha-delivery.com/captcha/?cid=x&t=cp"
        ));
        assert!(challenge_supported(
            "https://geo.captcha-delivery.com/interstitial/?cid=x&t=it"
        ));
        assert!(!challenge_supported(
            "https://geo.captcha-delivery.com/interstitial/?cid=x&t=bv"
        ));
        assert!(!challenge_supported(
            "https://geo.captcha-delivery.com/captcha/?cid=x&t=bv"
        ));
        assert!(!challenge_supported(
            "https://geo.captcha-delivery.com/interstitial/?cid=x&t=fe"
        ));
        assert!(!challenge_supported(
            "https://geo.captcha-delivery.com.evil.test/captcha/?t=fe"
        ));
        assert!(!challenge_supported(
            "http://geo.captcha-delivery.com/captcha/?t=fe"
        ));
    }

    #[test]
    fn slider_delta_matches_challenge_math() {
        let scale = (280.0 - HANDLE_WIDTH - BLOCK_INSET) / (280.0 - HANDLE_WIDTH);
        assert_eq!(slider_delta(true, 280.0, None), Some(222.0));
        for gap in [0u32, 1, 89, 125, 199, 202] {
            let b = slider_delta(false, 280.0, Some(gap)).unwrap();
            assert!((scale * b).round() as u32 == gap, "gap={gap} b={b}");
        }
        assert!(slider_delta(false, 280.0, None).is_none());
        assert!(slider_delta(false, 280.0, Some(230)).is_none());
        assert!(slider_delta(true, 40.0, None).is_none());
    }

    #[test]
    fn drag_path_is_ordered_and_hits_target() {
        let points = drag_path(124.0, 303.0, 222.0, Some(7));
        assert!(points.len() > 30);
        assert!(points.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
        assert_eq!(points[0].kind, DragKind::Move);
        assert_eq!(points[0].buttons, 0);
        let press = points
            .iter()
            .position(|p| p.kind == DragKind::Press)
            .unwrap();
        assert!(press > 5);
        let press_x = points[press].x;
        let release = points.last().unwrap();
        assert_eq!(release.kind, DragKind::Release);
        assert!((release.x - press_x - 222.0).abs() < 0.01);
        assert!((release.y - points[press].y).abs() < 0.01);
        assert!(points[press..].iter().all(|p| p.x >= press_x - 1.0));
    }

    #[test]
    fn finds_synthetic_puzzle_gap() {
        let w = 280u32;
        let h = 155u32;
        let gap_x = 121u32;
        let mut bg = image::RgbaImage::from_pixel(w, h, Rgba([70, 80, 95, 255]));
        // Smooth low-contrast gradient so the background is not an empty fill.
        for y in 0..h {
            for x in 0..w {
                let v = ((x + y) / 24) as u8;
                let p = bg.get_pixel_mut(x, y);
                p[0] = p[0].saturating_add(v);
                p[1] = p[1].saturating_add(v);
                p[2] = p[2].saturating_add(v);
            }
        }
        // Dark puzzle-shaped cutout.
        for y in 18..74 {
            for x in gap_x..gap_x + 52 {
                *bg.get_pixel_mut(x, y) = Rgba([18, 22, 28, 255]);
            }
        }
        let mut piece = image::RgbaImage::from_pixel(63, h, Rgba([0, 0, 0, 0]));
        for y in 18..74 {
            for x in 8..60 {
                *piece.get_pixel_mut(x, y) = Rgba([190, 170, 110, 255]);
            }
        }
        // The template is the whole 63px block, so the matched offset is the
        // block's left edge: gap left (121) minus the piece's x inside the block (8).
        assert_eq!(find_puzzle_gap(&bg, &piece), Some(gap_x - 8));
    }
}
