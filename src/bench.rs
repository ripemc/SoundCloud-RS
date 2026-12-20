//! Allocation sampling for instrumented builds only. No account data is logged.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    io::Write,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
static LIVE: AtomicUsize = AtomicUsize::new(0);
struct Meter;
#[global_allocator]
static ALLOC: Meter = Meter;
// SAFETY: layouts, pointers and failure semantics are forwarded unchanged to System.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            LIVE.fetch_add(l.size(), Relaxed);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            LIVE.fetch_add(l.size(), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            LIVE.fetch_add(n.wrapping_sub(l.size()), Relaxed);
        }
        q
    }
}
pub fn sample(stage: &str) {
    let live = LIVE.load(Relaxed);
    let Some(root) = std::env::var_os("SC_DATA_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    if !root.join("bench.flag").is_file() {
        return;
    }
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut mem = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = std::mem::size_of_val(&mem) as u32;
    unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut mem).cast(), size);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("stages.csv"))
    {
        let _ = writeln!(
            f,
            "{},{},{},{},{}",
            stage, live, mem.PrivateWorkingSetSize, mem.WorkingSetSize, mem.PrivateUsage
        );
    }
}

#[derive(serde::Deserialize)]
struct ReplayItem {
    id: u64,
    duration: u64,
}
pub fn cached_tracks(root: &std::path::Path) -> Option<Vec<crate::model::Track>> {
    use crate::model::{Media, Track, Transcoding, TranscodingFormat};
    let entries: Vec<ReplayItem> =
        serde_json::from_slice(&std::fs::read(root.join("replay.json")).ok()?).ok()?;
    let mut tracks = Vec::new();
    for item in entries {
        let track = Track {
            id: item.id,
            title: format!("Audio test {}", item.id),
            duration: Some(item.duration),
            media: Some(Media {
                transcodings: vec![Transcoding {
                    format: TranscodingFormat {
                        protocol: "progressive".into(),
                        mime_type: "audio/mpeg".into(),
                    },
                    ..Default::default()
                }],
            }),
            ..Default::default()
        };
        if root
            .join("cache/audio")
            .join(track.cache_key())
            .metadata()
            .ok()?
            .len()
            <= 1024
        {
            return None;
        }
        tracks.push(track);
    }
    (!tracks.is_empty()).then_some(tracks)
}

pub fn isolate() -> bool {
    static ISOLATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ISOLATED.get_or_init(|| {
        std::env::var_os("SC_PLAYBACK_BENCH").is_some()
            && std::env::var_os("SC_DATA_DIR").is_some_and(|p| {
                let root = std::path::PathBuf::from(p);
                root.join("bench.flag").is_file()
                    && root.join("isolate.flag").is_file()
                    && !root.join("session.bin").exists()
            })
    })
}

pub fn scrolling() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| isolate() && std::env::var_os("SC_BENCH_SCROLL").is_some())
}

pub fn scroll_offset(ctx: &egui::Context) -> f32 {
    use std::{cell::RefCell, io::BufWriter, time::Instant};
    struct Timeline {
        start: Instant,
        stamps: Vec<u64>,
        frame: Option<u64>,
        done: bool,
    }
    thread_local! {
        static LOG: RefCell<Timeline>=RefCell::new(Timeline{start:Instant::now(),stamps:Vec::new(),frame:None,done:false});
    }
    LOG.with_borrow_mut(|log| {
        let elapsed = log.start.elapsed();
        if !log.done {
            let frame = ctx.cumulative_frame_nr();
            if log.frame != Some(frame) {
                log.frame = Some(frame);
                log.stamps.push(elapsed.as_micros() as u64);
            }
            if elapsed.as_secs() >= 18 {
                log.done = true;
                if let Some(path) = std::env::var_os("SC_DATA_DIR")
                    && let Ok(f) =
                        std::fs::File::create(std::path::PathBuf::from(path).join("frames.csv"))
                {
                    let mut out = BufWriter::new(f);
                    for stamp in &log.stamps {
                        let _ = writeln!(out, "{stamp}");
                    }
                }
            } else {
                ctx.request_repaint();
            }
        }
        let t = elapsed.as_secs_f32();
        2400. * (1. - (t * std::f32::consts::TAU / 6.).cos())
    })
}

pub fn test_cover(i: usize) -> egui::ColorImage {
    let mut cover = egui::ColorImage::filled([153 + i, 160], egui::Color32::WHITE);
    for (n, p) in cover.pixels.iter_mut().enumerate() {
        *p = egui::Color32::from_rgb(i as u8, n as u8, (n / 251) as u8);
    }
    cover
}

pub fn verify_covers(delta: &egui::TexturesDelta) -> anyhow::Result<()> {
    anyhow::ensure!(delta.set.len() == 8);
    let mut seen = [false; 8];
    for updates in delta.set.values() {
        let egui::ImageData::Color(img) = &updates[0].image;
        let i = img.pixels[0].r() as usize;
        anyhow::ensure!(i < 8 && **img == test_cover(i));
        seen[i] = true;
    }
    anyhow::ensure!(seen.into_iter().all(|v| v));
    sample("covers_verified");
    Ok(())
}
