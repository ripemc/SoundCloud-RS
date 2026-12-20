use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn vulkan_shaders() {
    use naga::{ShaderStage, back::spv, valid::*};
    println!("cargo:rerun-if-changed=assets/player.wgsl");
    let source = include_str!("assets/player.wgsl");
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .expect("validate WGSL");
    for (name, stage) in [("vs", ShaderStage::Vertex), ("ps", ShaderStage::Fragment)] {
        let pipeline = spv::PipelineOptions {
            shader_stage: stage,
            entry_point: name.into(),
        };
        let words = spv::write_vec(&module, &info, &Default::default(), Some(&pipeline))
            .expect("write SPIR-V");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        std::fs::write(
            out.join(format!("{name}.spv")),
            words
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
}

fn main() {
    vulkan_shaders();
    println!("cargo:rerun-if-changed=assets/player.hlsl");
    for stage in ["vs", "ps"] {
        let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap())
            .join(format!("{stage}.cso"));
        let status = Command::new("fxc.exe")
            .args([
                "/nologo",
                "/O3",
                "/T",
                &format!("{stage}_4_0"),
                "/E",
                stage,
                "/Fo",
            ])
            .arg(output)
            .arg("assets/player.hlsl")
            .status()
            .expect("Windows SDK fxc.exe via build.cmd");
        assert!(status.success());
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut build_id = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "nogit".into());
    if git(&["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
        build_id.push_str("-dirty");
    }
    println!("cargo:rustc-env=SC_BUILD_ID={build_id}");

    // Rebuild metadata when HEAD or the current branch moves.
    println!("cargo:rerun-if-changed=.git/HEAD");
    if let Ok(head) =
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".git/HEAD"))
    {
        if let Some(rest) = head.trim().strip_prefix("ref: ") {
            println!("cargo:rerun-if-changed=.git/{rest}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set_manifest_file("assets/player.manifest");
        println!("cargo:rerun-if-changed=assets/player.manifest");
        res.set("ProductName", "SoundCloud RS");
        res.set("FileDescription", "Native SoundCloud client");
        res.set("LegalCopyright", "MIT licensed");
        res.set("FileVersion", &version);
        res.set("ProductVersion", &version);
        let parts: Vec<u64> = version.split('.').filter_map(|p| p.parse().ok()).collect();
        let major = parts.first().copied().unwrap_or(0);
        let minor = parts.get(1).copied().unwrap_or(0);
        let patch = parts.get(2).copied().unwrap_or(0);
        let numeric = (major << 16) | (minor << 8) | patch;
        res.set_version_info(winres::VersionInfo::FILEVERSION, numeric);
        res.set_version_info(winres::VersionInfo::PRODUCTVERSION, numeric);
        if let Err(e) = res.compile() {
            println!("cargo:warning=winres: {e}");
        }
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
