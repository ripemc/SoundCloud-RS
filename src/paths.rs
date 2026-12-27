use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const APP_DIR_NAME: &str = "SoundCloudRS";
pub const DEFAULT_DATA_DIR: &str = r"C:\SoundCloud";

fn local_app_base() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData/Local")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Legacy fixed data directory (`%LOCALAPPDATA%\SoundCloudRS`); also holds the
/// tiny pointer file that remembers the user's chosen storage directory.
pub fn legacy_data_dir() -> PathBuf {
    local_app_base().join(APP_DIR_NAME)
}

fn storage_pointer_file() -> PathBuf {
    legacy_data_dir().join("storage.txt")
}

fn simplify_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

/// Root directory chosen by the user (or `SC_DATA_DIR` override for tests).
pub fn selected_root() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("SC_DATA_DIR") {
        let text = value.to_string_lossy();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let text = fs::read_to_string(storage_pointer_file()).ok()?;
    let trimmed = text.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

pub fn save_selected_root(root: &Path) -> Result<()> {
    atomic_write(&storage_pointer_file(), root.to_string_lossy().as_bytes())
}

/// Default directory for a fresh install, falling back to the legacy location
/// if `C:\SoundCloud` cannot be created.
fn default_root_candidate() -> PathBuf {
    let target = PathBuf::from(DEFAULT_DATA_DIR);
    if fs::create_dir_all(&target).is_ok() {
        target
    } else {
        legacy_data_dir()
    }
}

fn migrate_legacy_data(new_root: &Path) {
    let legacy =
        simplify_path(fs::canonicalize(legacy_data_dir()).unwrap_or_else(|_| legacy_data_dir()));
    let target =
        simplify_path(fs::canonicalize(new_root).unwrap_or_else(|_| new_root.to_path_buf()));
    if legacy == target {
        return;
    }
    for name in [
        "settings.json",
        "session.bin",
        "warp.bin",
        "dislikes.json",
        "fast_like.bin",
    ] {
        let src = legacy.join(name);
        let dst = target.join(name);
        if src.is_file() && !dst.exists() {
            let _ = fs::copy(&src, &dst);
        }
    }
}

fn prompt_for_root() -> PathBuf {
    let default = default_root_candidate();
    let _ = fs::create_dir_all(&default);
    let picked = rfd::FileDialog::new()
        .set_title("SoundCloud RS — выберите папку для кеша и данных")
        .set_directory(&default)
        .pick_folder();
    let mut root = picked.unwrap_or_else(|| default.clone());
    if root.as_os_str().is_empty() {
        root = default;
    }
    if fs::create_dir_all(&root).is_err() {
        root = legacy_data_dir();
        let _ = fs::create_dir_all(&root);
    }
    let root = simplify_path(fs::canonicalize(&root).unwrap_or(root));
    migrate_legacy_data(&root);
    let _ = AppPaths::with_root(root.clone()).ensure();
    root
}

/// First-run storage selection: asks the user for a folder (default
/// `C:\SoundCloud`) and remembers it in the pointer file.
pub fn ensure_storage_selected() -> PathBuf {
    if let Some(root) = selected_root() {
        if fs::create_dir_all(&root).is_ok() {
            let paths = AppPaths::with_root(root);
            let _ = paths.ensure();
            return paths.data;
        }
    }
    let root = prompt_for_root();
    let _ = save_selected_root(&root);
    let paths = AppPaths::with_root(root);
    let mut settings = Settings::load(&paths.settings_file());
    let prompt = concat!(
        "Включить автоматические обновления с GitHub?\n\n",
        "Плеер скачает подписанную версию, дождётся конца трека и продолжит очередь в свёрнутом окне. ",
        "Если выбрать «Нет», останутся только уведомления."
    );
    settings.auto_update = rfd::MessageDialog::new()
        .set_title("SoundCloud RS · Обновления")
        .set_description(prompt)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes;
    let _ = settings.save(&paths.settings_file());
    paths.data
}

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub data: PathBuf,
    pub cache: PathBuf,
    pub audio: PathBuf,
    pub images: PathBuf,
    pub webview: PathBuf,
}

impl AppPaths {
    pub fn with_root(data: PathBuf) -> Self {
        let cache = data.join("cache");
        let images = cache.join("images");
        let audio = cache.join("audio");
        let webview = data.join("webview");
        let paths = Self {
            data,
            cache,
            audio,
            images,
            webview,
        };
        let _ = paths.ensure();
        paths
    }

    pub fn discover() -> Self {
        let root = selected_root().unwrap_or_else(default_root_candidate);
        Self::with_root(root)
    }

    pub fn ensure(&self) -> Result<()> {
        for p in [&self.data, &self.cache, &self.audio, &self.images] {
            fs::create_dir_all(p).with_context(|| format!("create {}", p.display()))?;
        }
        Ok(())
    }

    pub fn settings_file(&self) -> PathBuf {
        self.data.join("settings.json")
    }

    pub fn session_file(&self) -> PathBuf {
        self.data.join("session.bin")
    }

    pub fn dislikes_file(&self) -> PathBuf {
        self.data.join("dislikes.json")
    }

    pub fn login_result_file(&self) -> PathBuf {
        self.data.join("login-result.json")
    }

    pub fn warp_file(&self) -> PathBuf {
        self.data.join("warp.bin")
    }

    pub fn fast_like_file(&self) -> PathBuf {
        self.data.join("fast_like.bin")
    }
}

fn default_warp_enabled() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub top_height: f32,
    pub player_height: f32,
    pub background_fps: u8,
    pub comments_left: bool,
    pub comment_interval_ms: u32,
    pub show_player_button: bool,
    pub volume: f32,
    pub cache_limit_mb: u64,
    pub client_id: Option<String>,
    pub client_id_at: i64,
    pub start_page: String,
    pub bypass: bool,
    /// Built-in Cloudflare WARP tunnel (userspace WireGuard + smoltcp).
    #[serde(default = "default_warp_enabled")]
    pub warp: bool,
    pub restart_hotkey: String,
    pub restart_enabled: bool,
    pub space_enabled: bool,
    pub space_hotkey: String,
    pub auto_update: bool,
    pub update_warp: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            top_height: 64.,
            player_height: 96.,
            background_fps: 5,
            comments_left: false,
            comment_interval_ms: 3000,
            show_player_button: false,
            volume: 0.75,
            cache_limit_mb: 1024,
            client_id: None,
            client_id_at: 0,
            start_page: "home".into(),
            bypass: true,
            warp: true,
            restart_hotkey: "Ctrl+R".into(),
            restart_enabled: true,
            space_enabled: true,
            space_hotkey: "Space".into(),
            auto_update: false,
            update_warp: false,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        let mut s: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        s.top_height = s.top_height.clamp(56., 180.);
        s.background_fps = s.background_fps.clamp(1, 30);
        s.comment_interval_ms = s.comment_interval_ms.min(10000);
        s.player_height = s.player_height.clamp(80., 240.);
        s.volume = s
            .volume
            .clamp(crate::audio::VOLUME_MIN, crate::audio::VOLUME_MAX);
        if s.volume <= 0.0005 {
            s.volume = 0.0;
        }
        s.cache_limit_mb = s.cache_limit_mb.clamp(64, 16 * 1024);
        if s.restart_hotkey.trim().is_empty() {
            s.restart_hotkey = Self::default().restart_hotkey;
        }
        s
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write(path, &bytes)
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| anyhow::anyhow!("Нет источника случайных чисел"))?;
    let tmp = path.with_extension(format!("tmp-{:032x}", u128::from_le_bytes(nonce)));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        #[cfg(test)]
        if path.file_name().is_some_and(|n| n == "crash.json")
            && std::env::var_os("SC_TEST_INTERRUPT").as_deref() == Some(path.as_os_str())
        {
            std::process::exit(73);
        }
        fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    if let Ok(read) = fs::read_dir(path) {
        for entry in read.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    total += meta.len();
                } else if meta.is_dir() {
                    total += dir_size(&entry.path());
                }
            }
        }
    }
    total
}

/// Delete least-recently-modified cached audio until `max_bytes` is respected.
pub fn trim_audio_cache(dir: &Path, max_bytes: u64) {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("part") {
            // A live transfer owns its partial file. Reclaim abandoned ones after a day.
            if entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() > 86400)
            {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                files.push((modified, meta.len(), path));
            }
        }
    }
    let mut total: u64 = files.iter().map(|(_, len, _)| *len).sum();
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(m, _, _)| *m);
    for (_, len, path) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sc041-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }
    #[test]
    fn corrupted_settings_use_defaults() {
        let d = scratch("bad");
        let p = d.join("settings.json");
        fs::write(&p, b"{").unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.volume, Settings::default().volume);
        assert_eq!(s.cache_limit_mb, Settings::default().cache_limit_mb);
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn cleanup_while_downloading() {
        let d = scratch("cache");
        let p = d.join("1-a.part");
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(b"first").unwrap();
        fs::write(d.join("old.mp3"), b"old").unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| trim_audio_cache(&d, 0));
            f.write_all(b"last").unwrap();
        });
        drop(f);
        assert_eq!(fs::read(&p).unwrap(), b"firstlast");
        assert!(!d.join("old.mp3").exists());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn parallel_settings_writes() {
        let d = scratch("parallel");
        let p = d.join("settings.json");
        std::thread::scope(|scope| {
            for i in 1..=8 {
                let p = &p;
                scope.spawn(move || {
                    let s = Settings {
                        cache_limit_mb: 100 * i,
                        ..Default::default()
                    };
                    s.save(p).unwrap();
                });
            }
        });
        let s: Settings = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert!((100..=800).contains(&s.cache_limit_mb));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn interrupted_save_keeps_previous_file() {
        if let Some(p) = std::env::var_os("SC_TEST_INTERRUPT") {
            atomic_write(Path::new(&p), b"new").unwrap();
            panic!();
        }
        let d = scratch("crash");
        let p = d.join("crash.json");
        fs::write(&p, b"old").unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "paths::tests::interrupted_save_keeps_previous_file",
            ])
            .env("SC_TEST_INTERRUPT", &p)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        assert_eq!(fs::read(&p).unwrap(), b"old");
        atomic_write(&p, b"next").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"next");
        fs::remove_dir_all(d).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn locked_destination_keeps_original() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = scratch("locked");
        let p = d.join("settings.json");
        fs::write(&p, b"old").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&p)
            .unwrap();
        assert!(atomic_write(&p, b"new").is_err());
        drop(lock);
        assert_eq!(fs::read(&p).unwrap(), b"old");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn root_layout_keeps_everything_under_selected_dir() {
        let dir = std::env::temp_dir().join(format!("sc-paths-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let paths = AppPaths::with_root(dir.clone());
        assert_eq!(paths.settings_file(), dir.join("settings.json"));
        assert_eq!(paths.session_file(), dir.join("session.bin"));
        assert_eq!(paths.dislikes_file(), dir.join("dislikes.json"));
        assert_eq!(paths.warp_file(), dir.join("warp.bin"));
        assert_eq!(paths.fast_like_file(), dir.join("fast_like.bin"));
        assert_eq!(paths.audio, dir.join("cache").join("audio"));
        assert_eq!(paths.images, dir.join("cache").join("images"));
        assert!(paths.audio.is_dir());
        assert!(paths.images.is_dir());
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn panel_sizes_round_trip() {
    let p = std::env::temp_dir().join(format!("panels-test-{}.json", std::process::id()));
    fs::write(&p, b"{}").unwrap();
    let mut s = Settings::load(&p);
    assert_eq!((s.top_height, s.player_height), (64., 96.));
    s.top_height = 85.;
    s.player_height = 121.;
    s.save(&p).unwrap();
    let t = Settings::load(&p);
    assert_eq!((t.top_height, t.player_height), (85., 121.));
    fs::remove_file(p).unwrap();
}

#[test]
fn old_settings_keep_player_defaults() {
    let mut s: Settings = serde_json::from_str("{}").unwrap();
    assert!(!s.comments_left && !s.show_player_button && s.comment_interval_ms == 3000);
    assert_eq!(s.background_fps, 5);
    s.background_fps = 17;
    s.comments_left = true;
    s.show_player_button = true;
    s.comment_interval_ms = 0;
    let copy: Settings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert_eq!(copy.background_fps, 17);
    assert!(copy.comments_left && copy.show_player_button && copy.comment_interval_ms == 0);
}
