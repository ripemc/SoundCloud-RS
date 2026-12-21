#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod audio;
mod auth;
mod backend;
#[cfg(feature = "playback-bench")]
mod bench;
mod bypass;
mod client_id;
mod clipboard;
mod d3d;
mod datadome;
mod dislikes;
mod firefox;
mod hls;
mod icons;
mod images;
mod like_window;
mod login_helper;
mod native;
mod update;

mod browser_login;
mod model;
mod netcheck;
mod paths;
mod playlist;
mod profile;
mod secure;
mod shell;
mod smtc;
mod taskbar;
mod theme;
mod vulkan;
mod warp;
mod window_style;

use api::ApiClient;
use client_id::FALLBACK_CLIENT_ID;
use eframe::egui;

// An explicit renderer is strict: a benchmark must never silently use another API.
fn renderer_flag<'a>(args: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    args.filter(|a| matches!(*a, "--glow" | "--d3d11" | "--vulkan"))
        .last()
}

#[test]
fn explicit_renderer_selection() {
    assert_eq!(renderer_flag(["--route", "search:music"].into_iter()), None);
    for flag in ["--d3d11", "--vulkan", "--glow"] {
        assert_eq!(
            renderer_flag(["--route", "search", flag].into_iter()),
            Some(flag)
        );
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--gl-warm") {
        return run_gl_warm();
    }
    if args.iter().any(|a| a == "--login-helper") {
        login_helper::run_cli();
        return Ok(());
    }
    if args.iter().any(|a| a == "--smoke") {
        return run_smoke();
    }
    if args.iter().any(|a| a == "--net-check") {
        return run_net_check();
    }
    if args.iter().any(|a| a == "--warp-check") {
        match warp::run_check() {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("warp check failed: {e:#}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--login-test") {
        return run_login_test();
    }
    if let Some(path) = args.iter().position(|a| a == "--import-token") {
        if let Some(file) = args.get(path + 1) {
            return run_import_token(file);
        }
    }
    if args.iter().any(|a| a == "--ff-cookie-test") {
        return run_firefox_import();
    }

    // First GUI launch: ask where to keep settings and cache (default C:\SoundCloud).
    paths::ensure_storage_selected();

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([920.0, 600.0])
        .with_decorations(false)
        .with_title("SoundCloud")
        .with_app_id("soundcloud-rs")
        .with_window_level(egui::WindowLevel::Normal);
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        centered: true,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };

    let open_login = std::env::args().any(|a| a == "--open-login");
    let mut start_route = None;
    if let Some(idx) = args.iter().position(|a| a == "--route") {
        start_route = args.get(idx + 1).cloned();
    }
    #[cfg(feature = "playback-bench")]
    bench::sample("startup");
    let renderer = renderer_flag(args.iter().skip(1).map(String::as_str));
    if renderer != Some("--glow") {
        let vulkan = renderer.map_or(cfg!(feature = "vulkan-default"), |flag| flag == "--vulkan");
        match native::run(options.viewport, open_login, start_route, vulkan) {
            Ok(()) => return Ok(()),
            Err(error) if renderer.is_some() => {
                return Err(eframe::Error::AppCreation(error.into()));
            }
            Err(error) => {
                // Winit only supports one event loop per process. Recover from
                // device creation or presentation failures without a restart loop.
                let launch = std::env::current_exe().and_then(|exe| {
                    std::process::Command::new(exe)
                        .args(args.iter().skip(1))
                        .arg(if vulkan { "--d3d11" } else { "--glow" })
                        .spawn()
                });
                return launch
                    .map(|_| ())
                    .map_err(|_| eframe::Error::AppCreation(error.into()));
            }
        }
    }
    ensure_warm_shader_cache();
    eframe::run_native(
        "SoundCloud",
        options,
        Box::new(move |cc| {
            let mut app = app::App::new(cc, &cc.egui_ctx);
            if open_login {
                app.open_login();
            }
            if let Some(route) = start_route.as_deref() {
                app.open_route(route);
            }
            Ok(Box::new(app) as Box<dyn eframe::App>)
        }),
    )
}

fn gl_cache_dir() -> std::path::PathBuf {
    if let Some(value) = std::env::var_os("__GL_SHADER_DISK_CACHE_PATH") {
        let text = value.to_string_lossy();
        if !text.trim().is_empty() {
            return std::path::PathBuf::from(text.trim());
        }
    }
    let paths = paths::AppPaths::discover();
    let dir = paths.cache.join("gl");
    let _ = std::fs::create_dir_all(&dir);
    // SAFETY: called on the main thread before any worker threads or the GL
    // context are created; the variable is only read by the GL driver during
    // context/shader initialization.
    unsafe {
        std::env::set_var("__GL_SHADER_DISK_CACHE_PATH", &dir);
    }
    dir
}

type ShaderBin = (std::path::PathBuf, u64, std::time::SystemTime);

fn shader_bins(dir: &std::path::Path) -> Vec<ShaderBin> {
    fn visit(
        root: &std::path::Path,
        dir: &std::path::Path,
        depth: usize,
        out: &mut Vec<ShaderBin>,
    ) {
        if depth > 5 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(root, &path, depth + 1, out);
            } else if path.extension().is_some_and(|e| e == "bin")
                && let Ok(meta) = entry.metadata()
                && meta.len() > 1024
                && let Ok(modified) = meta.modified()
                && let Ok(relative) = path.strip_prefix(root)
            {
                out.push((relative.to_path_buf(), meta.len(), modified));
            }
        }
    }
    let mut out = Vec::new();
    visit(dir, dir, 0, &mut out);
    out
}

fn gl_warm_tag() -> String {
    format!(
        "{}:{}",
        env!("CARGO_PKG_VERSION"),
        option_env!("SC_BUILD_ID").unwrap_or("local")
    )
}

fn warm_marker_path(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join(".warmed")
}

fn warm_cache_ready(dir: &std::path::Path, tag: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(warm_marker_path(dir)) else {
        return false;
    };
    let mut lines = text.lines();
    if lines.next() != Some(tag) {
        return false;
    }
    let Some(relative) = lines.next() else {
        return false;
    };
    let path = dir.join(relative);
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.len() > 1024)
            .unwrap_or(false)
}

/// On a cold NVIDIA OpenGL shader cache the driver's in-process compiler keeps
/// ~50 MiB committed for the lifetime of the process (base memory jumps from
/// ~50 to ~100 MiB). Warm the shader cache once in a short-lived hidden
/// instance of this executable, then start the real window against the warm
/// cache so the main process stays at the normal memory level.
fn is_nvidia_opengl() -> bool {
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    if root.join(r"System32\nvoglv64.dll").is_file() {
        return true;
    }
    let repo = root.join(r"System32\DriverStore\FileRepository");
    let Ok(entries) = std::fs::read_dir(repo) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        name.starts_with("nv_") && entry.path().join("nvoglv64.dll").is_file()
    })
}

fn ensure_warm_shader_cache() {
    if std::env::var_os("SC_SKIP_GL_WARM").is_some() || !is_nvidia_opengl() {
        return;
    }
    let dir = gl_cache_dir();
    let tag = gl_warm_tag();
    if warm_cache_ready(&dir, &tag) {
        return;
    }
    let before = shader_bins(&dir);
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Ok(mut child) = std::process::Command::new(exe)
        .arg("--gl-warm")
        .env("__GL_SHADER_DISK_CACHE_PATH", &dir)
        .spawn()
    else {
        return;
    };
    let start = std::time::Instant::now();
    let mut success = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                success = status.success();
                break;
            }
            Ok(None) if start.elapsed() < std::time::Duration::from_secs(8) => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    if !success {
        return;
    }
    let after = shader_bins(&dir);
    let fresh = after
        .iter()
        .filter(|(path, len, modified)| {
            !before.iter().any(|(old_path, old_len, old_modified)| {
                old_path == path && old_len == len && old_modified == modified
            })
        })
        .max_by_key(|(_, _, modified)| *modified)
        .or_else(|| after.iter().max_by_key(|(_, _, modified)| *modified));
    if let Some((path, _, _)) = fresh {
        let content = format!("{tag}\n{}\n", path.to_string_lossy());
        let _ = std::fs::write(warm_marker_path(&dir), content);
    }
}

struct GlWarmApp {
    frames: u32,
}

impl eframe::App for GlWarmApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ui.label("SoundCloud");
        let rect = egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(120.0, 30.0));
        ui.painter()
            .rect_filled(rect, 8.0, egui::Color32::from_rgb(255, 85, 0));
        ui.painter()
            .circle_filled(egui::pos2(60.0, 60.0), 12.0, egui::Color32::WHITE);
        ui.painter().line_segment(
            [egui::pos2(0.0, 80.0), egui::pos2(100.0, 80.0)],
            egui::Stroke::new(2.0, egui::Color32::WHITE),
        );
        self.frames += 1;
        ctx.request_repaint();
        if self.frames >= 5 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn run_gl_warm() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([160.0, 120.0])
            .with_visible(false)
            .with_decorations(false)
            .with_taskbar(false),
        renderer: eframe::Renderer::Glow,
        centered: false,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };
    eframe::run_native(
        "SoundCloud GL warm",
        options,
        Box::new(|_cc| Ok(Box::new(GlWarmApp { frames: 0 }))),
    )
}

fn app_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn run_firefox_import() -> eframe::Result {
    match firefox::read_oauth_token() {
        Ok(token) => run_import_token_value(token),
        Err(e) => {
            println!("Firefox cookie import failed: {e:#}");
            std::process::exit(1);
        }
    }
}

fn run_import_token(file: &str) -> eframe::Result {
    let token = match std::fs::read_to_string(file) {
        Ok(t) => t.trim().to_string(),
        Err(e) => {
            println!("cannot read token file: {e}");
            std::process::exit(1);
        }
    };
    let _ = std::fs::remove_file(file);
    run_import_token_value(token)
}

fn run_import_token_value(token: String) -> eframe::Result {
    let paths = paths::AppPaths::discover();
    let settings = paths::Settings::load(&paths.settings_file());
    let client_id = settings
        .client_id
        .filter(|id| id.len() >= 20)
        .unwrap_or_else(|| FALLBACK_CLIENT_ID.to_string());
    if token.len() < 16 {
        println!("token is too short");
        std::process::exit(1);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let api = ApiClient::new(
        client_id,
        settings.bypass,
        settings.warp.then(|| paths.warp_file()),
    )
    .expect("api");
    api.set_token(Some(token.clone()));
    let me = match rt.block_on(api.me()) {
        Ok(m) => m,
        Err(e) => {
            println!("token rejected by /me: {e:#}");
            std::process::exit(1);
        }
    };
    let session = match auth::session_from_input(&token, Some(model::UserLite::from(&me.to_user())))
    {
        Ok(s) => s,
        Err(e) => {
            println!("session: {e:#}");
            std::process::exit(1);
        }
    };
    if let Err(e) = session.save(&paths.session_file()) {
        println!("save session failed: {e:#}");
        std::process::exit(1);
    }
    println!("session saved for {}", me.name());
    match rt.block_on(api.likes_tracks(None)) {
        Ok(p) => println!("likes: {} items", p.collection.len()),
        Err(e) => println!("likes failed: {e:#}"),
    }
    match rt.block_on(api.my_playlists(None)) {
        Ok(p) => println!("playlists: {} items", p.collection.len()),
        Err(e) => println!("playlists failed: {e:#}"),
    }
    std::process::exit(0);
}
fn run_login_test() -> eframe::Result {
    let paths = paths::AppPaths::discover();
    let settings = paths::Settings::load(&paths.settings_file());
    let client_id = settings
        .client_id
        .filter(|id| id.len() >= 20)
        .unwrap_or_else(|| FALLBACK_CLIENT_ID.to_string());

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let api = ApiClient::new(
        client_id,
        settings.bypass,
        settings.warp.then(|| paths.warp_file()),
    )
    .expect("api");
    let mut session = match rt.block_on(browser_login::login(api.http(), shell::Browser::default()))
    {
        Ok(s) => s,
        Err(e) => {
            println!("{}", backend::human_error(&e));
            std::process::exit(1);
        }
    };
    api.set_token(Some(session.access_token.clone()));
    let me = match rt.block_on(api.verify_login(&session)) {
        Ok(m) => m,
        Err(e) => {
            println!("profile: {}", backend::human_error(&e));
            std::process::exit(1);
        }
    };
    session.user = Some(model::UserLite::from(&me.to_user()));
    if let Err(e) = session.save(&paths.session_file()) {
        println!("save session failed: {e:#}");
        std::process::exit(1);
    }
    println!("logged in as {}", me.name());
    match rt.block_on(api.likes_tracks(None)) {
        Ok(p) => println!("likes: {} items", p.collection.len()),
        Err(e) => println!("likes failed: {e:#}"),
    }
    match rt.block_on(api.my_playlists(None)) {
        Ok(p) => println!("playlists: {} items", p.collection.len()),
        Err(e) => println!("playlists failed: {e:#}"),
    }
    std::process::exit(0);
}
fn run_net_check() -> eframe::Result {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let paths = paths::AppPaths::discover();
    let settings = paths::Settings::load(&paths.settings_file());
    let api = ApiClient::new(
        settings
            .client_id
            .clone()
            .unwrap_or_else(|| FALLBACK_CLIENT_ID.to_string()),
        settings.bypass,
        settings.warp.then(|| paths.warp_file()),
    )
    .expect("api");
    let report = rt.block_on(netcheck::check(&api, settings.bypass, settings.warp));
    println!("{}", report.mode);
    if let Some(note) = &report.warp_note {
        println!("{note}");
    }
    for r in &report.results {
        println!(
            "[{}] {} — {} ({}, {} мс) {}",
            if r.ok { "OK" } else { "FAIL" },
            r.host,
            r.purpose,
            r.route,
            r.latency_ms,
            r.detail
        );
    }
    let failed = report.failures();
    println!("доступно: {}, недоступно: {}", report.ok_count(), failed);
    std::process::exit(if failed == 0 { 0 } else { 1 });
}

fn run_smoke() -> eframe::Result {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let result: anyhow::Result<()> = rt.block_on(async {
        let http = reqwest::Client::builder()
            .user_agent(api::USER_AGENT)
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        let cid = match client_id::discover(&http).await {
            Ok(id) => {
                println!("discovered client_id: {id}");
                id
            }
            Err(e) => {
                println!("client_id discovery failed: {e}; using fallback");
                FALLBACK_CLIENT_ID.to_string()
            }
        };
        let paths = paths::AppPaths::discover();
        let warp_file = std::env::var_os("SC_WARP")
            .is_some()
            .then(|| paths.warp_file());
        let api = ApiClient::new(cid, true, warp_file)?;
        let session = if std::env::var_os("SC_ANON").is_some() {
            None
        } else {
            auth::Session::load(&paths.session_file())
        };
        if let Some(s) = &session {
            println!("using saved session");
            api.set_token(Some(s.access_token.clone()));
        }
        backend::smoke(&api).await
    });
    let ok = result.is_ok();
    match result {
        Ok(()) => println!("smoke ok"),
        Err(e) => println!("smoke failed: {}", backend::human_error(&e)),
    }
    std::process::exit(if ok { 0 } else { 1 });
}

#[cfg(test)]
mod warm_cache_tests {
    use super::*;

    #[test]
    fn shader_warm_marker_tracks_exact_cache() {
        let dir = std::env::temp_dir().join(format!("sc-gl-warm-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("GLCache")).unwrap();
        let bin = dir.join("GLCache").join("shader.bin");
        std::fs::write(&bin, vec![1u8; 2048]).unwrap();
        let relative = bin.strip_prefix(&dir).unwrap();
        std::fs::write(
            warm_marker_path(&dir),
            format!("v1\n{}\n", relative.to_string_lossy()),
        )
        .unwrap();
        assert!(warm_cache_ready(&dir, "v1"));
        assert!(!warm_cache_ready(&dir, "v2"));
        std::fs::remove_file(&bin).unwrap();
        assert!(!warm_cache_ready(&dir, "v1"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
