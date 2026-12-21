//! Dedicated GitHub transport. Never forwards SoundCloud headers or cookies.
use anyhow::{Context, Result, ensure};
use reqwest::Client;
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

const REPO: &str = "https://github.com/ripemc/SoundCloud-RS";
const LATEST: &str = "https://api.github.com/repos/ripemc/SoundCloud-RS/releases/latest";
const LIMIT: u64 = 96 * 1024 * 1024;
const KEY: &[u8] = include_bytes!("../assets/update-p256.pub");
pub fn host(h: &str) -> bool {
    matches!(
        h,
        "api.github.com"
            | "github.com"
            | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
    )
}
fn allowed(u: &url::Url) -> bool {
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.host_str().is_some_and(host)
}

#[derive(Clone)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    pub size: u64,
    pub signed: bool,
}
impl Release {
    fn name(&self) -> String {
        format!("SoundCloudRS-{}-portable.exe", self.version)
    }
    fn url(&self) -> String {
        format!("{REPO}/releases/download/v{}/{}", self.version, self.name())
    }
}
fn parse(bytes: &[u8], current: &str) -> Result<Option<Release>> {
    let v: serde_json::Value = serde_json::from_slice(bytes)?;
    let tag = v["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .context("Некорректный тег GitHub")?;
    let version = Version::parse(tag)?;
    if v["draft"] != false
        || v["prerelease"] != false
        || !version.pre.is_empty()
        || !version.build.is_empty()
        || version <= Version::parse(current)?
    {
        return Ok(None);
    }
    let mut rel = Release {
        version,
        notes: v["body"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(24000)
            .collect(),
        size: 0,
        signed: false,
    };
    let assets = v["assets"].as_array().context("Нет файлов релиза")?;
    let asset = |name: &str| {
        assets
            .iter()
            .find(|a| a["name"] == name && a["state"] == "uploaded")
            .and_then(|a| a["size"].as_u64())
            .unwrap_or_default()
    };
    rel.size = asset(&rel.name());
    rel.signed = asset(&format!("{}.sig", rel.name())) == 64 && (1..=LIMIT).contains(&rel.size);
    Ok(Some(rel))
}

struct Transport {
    http: Client,
    proxy: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Transport {
    fn drop(&mut self) {
        if let Some(h) = self.proxy.take() {
            h.abort();
        }
    }
}
impl Transport {
    async fn new(warp: Option<Arc<crate::warp::WarpManager>>) -> Result<Self> {
        let mut builder = Client::builder()
            .user_agent(concat!("SoundCloud-RS/", env!("CARGO_PKG_VERSION")))
            .referer(false)
            .https_only(true)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(180))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.previous().len() < 5 && allowed(a.url()) {
                    a.follow()
                } else {
                    a.stop()
                }
            }));
        let proxy = if let Some(w) = warp {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            builder = builder.proxy(reqwest::Proxy::https(format!(
                "http://{}",
                l.local_addr()?
            ))?);
            Some(tokio::spawn(crate::bypass::update_proxy(l, w)))
        } else {
            None
        };
        Ok(Self {
            http: builder.build()?,
            proxy,
        })
    }
    async fn get(&self, url: &str) -> Result<reqwest::Response> {
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Не удалось подключиться к GitHub")?;
        ensure!(
            response.status() == 200,
            "GitHub вернул HTTP {}",
            response.status()
        );
        Ok(response)
    }
}
pub async fn check(warp: Option<Arc<crate::warp::WarpManager>>) -> Result<Option<Release>> {
    let t = Transport::new(warp).await?;
    let body = crate::api::bounded_body(t.get(LATEST).await?, 1024 * 1024)
        .await
        .context("Не удалось прочитать релиз")?;
    parse(&body, env!("CARGO_PKG_VERSION"))
}
fn digest_hex(hash: Sha256) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(64);
    for b in hash.finalize() {
        write!(s, "{b:02x}").unwrap();
    }
    s
}
fn verify(key: &[u8], name: &str, hash: &str, sig: &[u8]) -> Result<()> {
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, key)
        .verify(format!("{name} {hash}").as_bytes(), sig)
        .map_err(|_| anyhow::anyhow!("Подпись обновления недействительна"))
}
pub struct Package {
    file: PathBuf,
    hash: String,
}
impl Drop for Package {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
    }
}
pub fn nonce() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|_| anyhow::anyhow!("Не удалось создать временный файл"))?;
    Ok(format!("{:032x}", u128::from_le_bytes(b)))
}
pub async fn download(
    rel: Release,
    warp: Option<Arc<crate::warp::WarpManager>>,
    progress: impl Fn(u64),
) -> Result<Package> {
    ensure!(rel.signed, "Нет подписанного EXE");
    let t = Transport::new(warp).await?;
    let sig = crate::api::bounded_body(t.get(&format!("{}.sig", rel.url())).await?, 64)
        .await
        .context("Повреждена подпись")?;
    let mut response = t.get(&rel.url()).await?;
    let path = std::env::current_exe()?.with_file_name(format!(".sc-{}.part", nonce()?));
    let mut file = fs::File::create_new(&path).context("Нет доступа к папке плеера")?;
    let mut pkg = Package {
        file: path,
        hash: String::new(),
    };
    let mut hasher = Sha256::new();
    let mut size = 0;
    while let Some(chunk) = response.chunk().await.context("Загрузка прервана")? {
        size += chunk.len() as u64;
        ensure!(size <= rel.size, "Превышен размер файла");
        file.write_all(&chunk)?;
        hasher.update(&chunk);
        progress(size);
    }
    ensure!(size == rel.size, "Неполная загрузка");
    pkg.hash = digest_hex(hasher);
    verify(KEY, &rel.name(), &pkg.hash, &sig)?;
    file.sync_all()?;
    drop(file);
    Ok(pkg)
}

pub fn install(pkg: Package, token: &str) -> Result<()> {
    let exe = std::env::current_exe()?;
    let backup = exe.with_file_name(format!(".sc-{token}.old"));
    ensure!(!backup.exists(), "Путь резервной копии занят");
    fs::rename(&exe, &backup).context("Нельзя переименовать работающий EXE")?;
    let mut swapped = false;
    let result = (|| -> Result<()> {
        fs::rename(&pkg.file, &exe).context("Не удалось заменить EXE")?;
        swapped = true;
        use std::os::windows::fs::OpenOptionsExt;
        let mut locked = fs::OpenOptions::new().read(true).share_mode(1).open(&exe)?;
        let mut sha = Sha256::new();
        let mut buf = [0; 65536];
        loop {
            let n = locked.read(&mut buf)?;
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
        }
        ensure!(digest_hex(sha) == pkg.hash, "Файл изменился после проверки");
        std::process::Command::new(&exe)
            .arg("--resume-update")
            .arg(token)
            .spawn()
            .context("Не удалось запустить обновление")?;
        Ok(())
    })();
    if result.is_err() {
        if swapped {
            fs::rename(&exe, &pkg.file)?;
        }
        fs::rename(&backup, &exe)
            .context("Восстановите старый EXE из файла .old рядом с плеером")?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_contract() {
        let mut value = serde_json::json!({"tag_name":"v1.2.3","draft":false,"prerelease":false,"body":"список","assets":[{"state":"uploaded","size":12,"name":"SoundCloudRS-1.2.3-portable.exe"},{"state":"uploaded","size":64,"name":"SoundCloudRS-1.2.3-portable.exe.sig"}]});
        let read = |v: &serde_json::Value, current: &str| {
            parse(&serde_json::to_vec(v).unwrap(), current).unwrap()
        };
        let r = read(&value, "0.1.1").unwrap();
        assert!(r.signed);
        assert_eq!(r.notes, "список");
        assert!(read(&value, "1.2.3").is_none());
        assert!(read(&value, "2.0.0").is_none());
        value["assets"][1]["size"] = 0.into();
        assert!(!read(&value, "0.1.1").unwrap().signed);
        value["prerelease"] = true.into();
        assert!(read(&value, "0.1.1").is_none());
    }
    #[test]
    fn github_only() {
        for s in [
            "https://github.com.evil.example/a",
            "http://github.com",
            "https://user@github.com",
            "https://api.github.com:3000",
        ] {
            assert!(!allowed(&s.parse().unwrap()));
        }
        assert!(allowed(
            &"https://release-assets.githubusercontent.com/a"
                .parse()
                .unwrap()
        ));
    }
    #[test]
    fn verify_signature_binds_name_and_bytes() {
        use ring::{rand::SystemRandom, signature::*};
        let rng = SystemRandom::new();
        let alg = &ECDSA_P256_SHA256_FIXED_SIGNING;
        let key = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(alg, key.as_ref(), &rng).unwrap();
        let sig = key.sign(&rng, b"file abc").unwrap();
        let pk = key.public_key().as_ref();
        assert!(verify(pk, "file", "abc", sig.as_ref()).is_ok());
        assert!(verify(pk, "file", "abd", sig.as_ref()).is_err());
        assert!(verify(pk, "other", "abc", sig.as_ref()).is_err());
        assert!(verify(KEY, "file", "abc", sig.as_ref()).is_err());
    }
    #[test]
    #[ignore = "live public GitHub"]
    fn live_update_check() {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(check(None))
            .unwrap();
    }
    #[test]
    #[ignore = "disposable copy of test harness only"]
    fn local_update_swap() {
        let root = std::env::current_exe().unwrap();
        assert_eq!(root.file_name().unwrap(), "swap-test.exe");
        let dir = root.parent().unwrap();
        assert!(
            dir.join("isolated-test").exists()
                && dir == std::path::Path::new(&std::env::var("SC_DATA_DIR").unwrap())
        );
        let file = dir.join("fixture.part");
        let mut sha = Sha256::new();
        sha.update(fs::read(&file).unwrap());
        let hash = digest_hex(sha);
        verify(
            KEY,
            "SoundCloudRS-0.1.1-portable.exe",
            &hash,
            &fs::read(dir.join("fixture.sig")).unwrap(),
        )
        .unwrap();
        let token = nonce().unwrap();
        let plain = br#"[[{"id":123,"title":"fixture"}],0,false,"Off",false]"#;
        fs::write(
            dir.join(format!("resume-{token}.bin")),
            crate::secure::protect(plain).unwrap(),
        )
        .unwrap();
        install(Package { file, hash }, &token).unwrap();
    }
}
