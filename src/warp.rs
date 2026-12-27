//! Built-in Cloudflare WARP client (userspace WireGuard + smoltcp).
//!
//! Implements the pieces needed for a self-contained WARP connection without
//! admin rights, TUN devices or external tools:
//! - device registration against the Cloudflare client API (with the
//!   `zero-trust-client.cloudflareclient.com` host that stays reachable when
//!   the old `api.cloudflareclient.com` endpoint is blocked);
//! - endpoint scanning over the Cloudflare WARP pools;
//! - AmneziaWG-style first-packet masks + junk datagrams before the WireGuard
//!   handshake so DPI does not classify the flow as WireGuard;
//! - userspace WireGuard + TCP/IP stack provided by the MIT-licensed
//!   `wgproxyrs` crate (boringtun + smoltcp).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use wgproxyrs::config::{Cidr, DEFAULT_MTU};
use wgproxyrs::keys::generate_keypair;
use wgproxyrs::stack::{self, EngineConfig, EngineHandle, PeerTunnel};
use wgproxyrs::tunnel::{Transport, WgTunnel};

const CF_UA: &str = "okhttp/3.12.1";
const CF_VER: &str = "a-6.11-2223";

const REG_HOSTS: &[(&str, &str)] = &[
    ("zero-trust-client.cloudflareclient.com", "/v0a4005/reg"),
    ("api.cloudflareclient.com", "/v0a4005/reg"),
    ("api.cloudflareclient.com", "/v0a2158/reg"),
    ("edge-client-api.vercel.app", "/v0a4005/reg"),
];

const POOLS: &[&str] = &[
    "162.159.192.",
    "162.159.193.",
    "162.159.195.",
    "188.114.96.",
    "188.114.97.",
    "188.114.98.",
    "188.114.99.",
    "8.34.70.",
    "8.34.146.",
    "8.39.214.",
    "8.39.204.",
    "8.6.112.",
    "8.35.211.",
    "8.39.125.",
    "8.47.69.",
];
const PORTS: &[u16] = &[2408, 500, 1701, 4500];

const HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(1800);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WarpRegistration {
    pub id: String,
    pub token: String,
    pub private_key: String,
    pub public_key: String,
    pub peer_public_key: String,
    pub address_v4: String,
    #[serde(default)]
    pub address_v6: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
}

const MAGIC_PROTECTED: &[u8] = b"SCWARP1";
const MAGIC_PLAIN: &[u8] = b"SCWARP0";

pub fn load_registration(path: &Path) -> Result<Option<WarpRegistration>> {
    let bytes = match std::fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let legacy = !bytes.starts_with(MAGIC_PROTECTED);
    let json = if let Some(rest) = bytes.strip_prefix(MAGIC_PROTECTED) {
        crate::secure::unprotect(rest)?
    } else if let Some(rest) = bytes.strip_prefix(MAGIC_PLAIN) {
        rest.to_vec()
    } else {
        bytes
    };
    let reg: WarpRegistration = serde_json::from_slice(&json)?;
    if reg.private_key.is_empty() || reg.peer_public_key.is_empty() || reg.address_v4.is_empty() {
        bail!("Некорректная регистрация WARP");
    }
    if legacy {
        save_registration(path, &reg)?;
    }
    Ok(Some(reg))
}

pub fn save_registration(path: &Path, reg: &WarpRegistration) -> Result<()> {
    save_protected(path, reg, crate::secure::protect)
}
fn save_protected(
    path: &Path,
    reg: &WarpRegistration,
    protect: impl FnOnce(&[u8]) -> Result<Vec<u8>>,
) -> Result<()> {
    let json = zeroize::Zeroizing::new(serde_json::to_vec(reg)?);
    let mut blob = MAGIC_PROTECTED.to_vec();
    blob.extend(protect(&json)?);
    crate::paths::atomic_write(path, &blob)
}

fn warp_http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(CF_UA)
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(18))
        .no_proxy()
        .build()
        .context("warp http client")
}

fn utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

fn parse_registration(
    value: &serde_json::Value,
    private_key: &str,
    public_key: &str,
) -> Result<WarpRegistration> {
    let root = value.get("result").unwrap_or(value);
    let id = root
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("no id"))?
        .to_string();
    let token = root
        .get("token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("no token"))?
        .to_string();
    let config = root.get("config").ok_or_else(|| anyhow!("no config"))?;
    let peer = config
        .pointer("/peers/0")
        .ok_or_else(|| anyhow!("no peers"))?;
    let peer_public_key = peer
        .get("public_key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("no peer public_key"))?
        .to_string();
    let endpoint = peer
        .get("endpoint")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let interface = config
        .get("interface")
        .ok_or_else(|| anyhow!("no interface"))?;
    let address_v4 = interface
        .pointer("/addresses/v4")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("no addresses.v4"))?
        .to_string();
    let address_v6 = interface
        .pointer("/addresses/v6")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let client_id = config
        .get("client_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    Ok(WarpRegistration {
        id,
        token,
        private_key: private_key.to_string(),
        public_key: public_key.to_string(),
        peer_public_key,
        address_v4,
        address_v6,
        client_id,
        endpoint,
    })
}

async fn enable_device(
    client: &reqwest::Client,
    host: &str,
    path: &str,
    reg: &WarpRegistration,
) -> Result<()> {
    let url = format!("https://{host}{path}/{}", reg.id);
    let resp = client
        .patch(&url)
        .header("CF-Client-Version", CF_VER)
        .header("Authorization", format!("Bearer {}", reg.token))
        .header("Content-Type", "application/json")
        .json(&serde_json::json!({"warp_enabled": true}))
        .send()
        .await
        .context("enable request")?;
    let status = resp.status();
    let bytes = resp.bytes().await.unwrap_or_default();
    if !status.is_success() {
        bail!(
            "HTTP {status}: {}",
            String::from_utf8_lossy(&bytes[..bytes.len().min(160)])
        );
    }
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
        let root = v.get("result").unwrap_or(&v);
        let enabled = root
            .get("warp_enabled")
            .and_then(|x| x.as_bool())
            .or_else(|| root.get("warp_enabled").and_then(|x| x.as_bool()));
        if enabled == Some(false) {
            bail!("warp_enabled=false");
        }
    }
    Ok(())
}

async fn register_warp() -> Result<WarpRegistration> {
    let client = warp_http()?;
    let kp = generate_keypair();
    let body = serde_json::json!({
        "key": kp.public_key_b64,
        "install_id": "",
        "fcm_token": "",
        "tos": utc_timestamp(),
        "model": "PC",
        "type": "Android",
        "locale": "en_US",
    });
    let mut errors = Vec::new();
    for (host, path) in REG_HOSTS {
        let url = format!("https://{host}{path}");
        let resp = match client
            .post(&url)
            .header("CF-Client-Version", CF_VER)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!("{host}: {e}"));
                continue;
            }
        };
        let status = resp.status();
        let bytes = resp.bytes().await.unwrap_or_default();
        if !status.is_success() {
            errors.push(format!("{host}{path}: HTTP {status}"));
            continue;
        }
        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{host}: json: {e}"));
                continue;
            }
        };
        let reg = match parse_registration(&value, &kp.private_key_b64, &kp.public_key_b64) {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!(
                    "{host}: {e} (body: {})",
                    String::from_utf8_lossy(&bytes[..bytes.len().min(220)])
                ));
                continue;
            }
        };
        match enable_device(&client, host, path, &reg).await {
            Ok(()) => return Ok(reg),
            Err(e) => {
                errors.push(format!("{host}: enable: {e}"));
                continue;
            }
        }
    }
    bail!("не удалось зарегистрировать WARP: {}", errors.join("; "))
}

pub async fn load_or_register(path: &Path) -> Result<WarpRegistration> {
    if let Some(reg) = load_registration(path)? {
        return Ok(reg);
    }
    let reg = register_warp().await?;
    save_registration(path, &reg)?;
    Ok(reg)
}

// ---------------------------------------------------------------------------
// Obfuscation masks (AmneziaWG-style junk + first packet)
// ---------------------------------------------------------------------------

fn random_bytes(len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    let _ = getrandom::fill(&mut v);
    v
}

fn random_range(lo: usize, hi: usize) -> usize {
    if hi <= lo {
        return lo;
    }
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    lo + (u64::from_le_bytes(b) as usize) % (hi - lo + 1)
}

/// QUIC Initial-looking long-header packet.
fn mask_quic(variant: u8) -> Vec<u8> {
    let len = if variant == 0 { 900 } else { 1150 };
    let mut p = random_bytes(len);
    p[0] = if variant == 0 { 0xce } else { 0xc1 };
    p[1..5].copy_from_slice(&[0x00, 0x00, 0x00, 0x01]);
    p[5] = 8;
    p[15] = 0; // SCID length
    p[16] = 0; // token length
    p[17] = 0x44;
    p[18] = 0xd0;
    p
}

/// DNS A query with EDNS OPT and random padding.
fn mask_dns() -> Vec<u8> {
    let hosts = [
        "www.apple.com",
        "www.google.com",
        "www.microsoft.com",
        "cdn.jsdelivr.net",
    ];
    let host = hosts[random_range(0, hosts.len() - 1)];
    let mut p = Vec::with_capacity(160);
    let id = random_bytes(2);
    p.extend_from_slice(&id);
    p.extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]);
    for label in host.split('.') {
        p.push(label.len() as u8);
        p.extend_from_slice(label.as_bytes());
    }
    p.push(0);
    p.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]); // A IN
    p.extend_from_slice(&[
        0x00, 0x00, 0x29, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ]);
    let pad = random_range(60, 180);
    p.extend_from_slice(&random_bytes(pad));
    p
}

/// STUN Binding Request with a SOFTWARE attribute.
fn mask_stun() -> Vec<u8> {
    let body = random_range(16, 32);
    let mut p = Vec::with_capacity(20 + 4 + body);
    p.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42]);
    p.extend_from_slice(&random_bytes(12));
    let total = (4 + body) as u16;
    p[2..4].copy_from_slice(&total.to_be_bytes());
    p.extend_from_slice(&[0x80, 0x22]);
    p.extend_from_slice(&(body as u16).to_be_bytes());
    let alnum = b"abcdefghijklmnopqrstuvwxyz0123456789";
    for _ in 0..body {
        let i = random_range(0, alnum.len() - 1);
        p.push(alnum[i]);
    }
    p
}

/// SIP OPTIONS datagram.
fn mask_sip() -> Vec<u8> {
    let hosts = [
        "www.apple.com",
        "www.google.com",
        "www.microsoft.com",
        "cdn.jsdelivr.net",
    ];
    let h = hosts[random_range(0, hosts.len() - 1)];
    let rnd = |n: usize| -> String {
        let alnum = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut s = String::with_capacity(n);
        for _ in 0..n {
            s.push(alnum[random_range(0, alnum.len() - 1)] as char);
        }
        s
    };
    format!(
        "OPTIONS sip:{h} SIP/2.0\r\nVia: SIP/2.0/UDP 192.168.{}.{}:5060;branch=z9hG4bK{}\r\nFrom: <sip:{}@{h}>;tag={}\r\nTo: <sip:{h}>\r\nCall-ID: {}@{h}\r\nCSeq: {} OPTIONS\r\nMax-Forwards: 70\r\nUser-Agent: PJSIP/2.13\r\nContent-Length: 0\r\n\r\n",
        random_range(0, 255),
        random_range(2, 254),
        rnd(10),
        rnd(8),
        random_range(100_000, 999_999),
        rnd(16),
        random_range(1000, 9999)
    )
    .into_bytes()
}

fn build_masks() -> Vec<Vec<u8>> {
    vec![
        mask_quic(0),
        mask_quic(1),
        mask_dns(),
        mask_stun(),
        mask_sip(),
    ]
}

// ---------------------------------------------------------------------------
// WireGuard transport with WARP obfuscation
// ---------------------------------------------------------------------------

struct WarpTransport {
    socket: UdpSocket,
    peer: SocketAddr,
    masks: Vec<Vec<u8>>,
    mask_index: usize,
    last_mask: Option<Instant>,
    obfuscate: bool,
}

impl WarpTransport {
    fn new(peer: SocketAddr, obfuscate: bool, mask_start: usize) -> Result<Self> {
        let socket = UdpSocket::bind("0.0.0.0:0").context("bind warp UDP socket")?;
        socket.set_nonblocking(true)?;
        let masks = build_masks();
        Ok(Self {
            socket,
            peer,
            mask_index: mask_start % masks.len(),
            masks,
            last_mask: None,
            obfuscate,
        })
    }

    fn send_obfuscation(&mut self) {
        // First packet looks like QUIC/DNS/STUN/SIP, then a few junk datagrams,
        // then the real WireGuard handshake initiation. The WARP endpoint
        // ignores the leading datagrams; DPI sees a non-WireGuard flow.
        if let Some(mask) = self.masks.get(self.mask_index).cloned() {
            let _ = self.socket.send_to(&mask, self.peer);
        }
        for _ in 0..4 {
            let len = random_range(40, 70);
            let junk = random_bytes(len);
            let _ = self.socket.send_to(&junk, self.peer);
        }
    }
}

impl Transport for WarpTransport {
    fn send(&mut self, packet: &[u8]) -> std::io::Result<()> {
        if self.obfuscate && packet.first() == Some(&1) {
            let now = Instant::now();
            let should_mask = self
                .last_mask
                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(1500));
            if should_mask {
                self.send_obfuscation();
                self.last_mask = Some(now);
            }
        }
        self.socket.send_to(packet, self.peer).map(|_| ())
    }

    fn recv(&mut self, buf: &mut [u8]) -> std::io::Result<Option<usize>> {
        loop {
            match self.socket.recv_from(buf) {
                Ok((n, src)) => {
                    if src == self.peer {
                        return Ok(Some(n));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
}

fn decode_key(b64: &str) -> Result<[u8; 32]> {
    let raw = B64.decode(b64.trim()).context("base64 key")?;
    raw.try_into()
        .map_err(|_| anyhow!("WARP key must be 32 bytes"))
}

fn probe_endpoint(
    reg: &WarpRegistration,
    addr: SocketAddr,
    mask_start: usize,
    obfuscate: bool,
) -> Result<Duration> {
    let private = decode_key(&reg.private_key)?;
    let peer_public = decode_key(&reg.peer_public_key)?;
    let transport = WarpTransport::new(addr, obfuscate, mask_start)?;
    let mut tunnel = WgTunnel::new(private, peer_public, None, Some(25), Box::new(transport));
    let start = Instant::now();
    tunnel.initiate_handshake();
    let mut inbound = Vec::new();
    while start.elapsed() < HANDSHAKE_TIMEOUT {
        tunnel.poll(&mut inbound);
        if tunnel.is_up() {
            return Ok(start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Err(anyhow!("handshake timeout"))
}

fn candidate_ips() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for pool in POOLS {
        let ip = format!("{pool}1").parse::<Ipv4Addr>().ok();
        if let Some(ip) = ip {
            if seen.insert(ip) {
                out.push(ip);
            }
        }
    }
    for _ in 0..16 {
        let pool = POOLS[random_range(0, POOLS.len() - 1)];
        let last = random_range(2, 254);
        if let Ok(ip) = format!("{pool}{last}").parse::<Ipv4Addr>() {
            if seen.insert(ip) {
                out.push(ip);
            }
        }
    }
    out
}

pub fn scan_endpoints(reg: &WarpRegistration, mask_start: usize) -> Result<SocketAddr> {
    let ips = candidate_ips();
    for &port in PORTS {
        let endpoints: Vec<SocketAddr> = ips
            .iter()
            .map(|ip| SocketAddr::new(IpAddr::V4(*ip), port))
            .collect();
        if let Some(found) = probe_batch(reg, &endpoints, mask_start) {
            return Ok(found);
        }
        // Full sweep on secondary ports only for the well-known `.1` hosts.
        if port != PORTS[0] {
            continue;
        }
    }
    bail!("не найдена рабочая точка входа WARP")
}

fn probe_batch(
    reg: &WarpRegistration,
    endpoints: &[SocketAddr],
    mask_start: usize,
) -> Option<SocketAddr> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let found: Mutex<Option<(Duration, SocketAddr)>> = Mutex::new(None);
    let stop = AtomicBool::new(false);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&addr) = endpoints.get(i) else {
                        break;
                    };
                    if let Ok(rtt) = probe_endpoint(reg, addr, mask_start, true) {
                        let mut slot = found.lock().unwrap();
                        if slot.is_none_or(|(cur, _)| rtt < cur) {
                            *slot = Some((rtt, addr));
                        }
                    }
                }
            });
        }
    });
    found.into_inner().unwrap().map(|(_, addr)| addr)
}

// ---------------------------------------------------------------------------
// Engine management
// ---------------------------------------------------------------------------

fn spawn_engine_for(
    reg: &WarpRegistration,
    endpoint: SocketAddr,
    mask_start: usize,
) -> Result<EngineHandle> {
    let private = decode_key(&reg.private_key)?;
    let peer_public = decode_key(&reg.peer_public_key)?;
    let transport = WarpTransport::new(endpoint, true, mask_start)?;
    let tunnel = WgTunnel::new(private, peer_public, None, Some(25), Box::new(transport));

    let v4: Ipv4Addr = reg.address_v4.trim().parse().context("WARP IPv4 address")?;
    let mut addresses = vec![Cidr::new(IpAddr::V4(v4), 32)?];
    if let Some(v6) = &reg.address_v6 {
        if let Ok(v6) = v6.trim().parse::<Ipv6Addr>() {
            if let Ok(cidr) = Cidr::new(IpAddr::V6(v6), 128) {
                addresses.push(cidr);
            }
        }
    }
    let allowed = vec![
        Cidr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)?,
        Cidr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)?,
    ];
    let peer = PeerTunnel {
        tunnel,
        allowed_ips: allowed,
        endpoint: endpoint.to_string(),
    };
    let cfg = EngineConfig {
        addresses,
        dns_servers: vec![IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))],
        mtu: DEFAULT_MTU as usize,
    };
    let (handle, _join) = stack::spawn_engine(vec![peer], cfg);
    Ok(handle)
}

pub struct WarpManager {
    engine: RwLock<Option<EngineHandle>>,
    status: Mutex<String>,
    dns_cache: Mutex<HashMap<String, (IpAddr, Instant)>>,
}

impl WarpManager {
    pub fn start(path: PathBuf) -> Arc<Self> {
        let manager = Arc::new(Self {
            engine: RwLock::new(None),
            status: Mutex::new("WARP: запуск…".into()),
            dns_cache: Mutex::new(HashMap::new()),
        });
        let bg = manager.clone();
        let _ = std::thread::Builder::new()
            .name("sc-warp".into())
            .spawn(move || manager_loop(bg, path));
        manager
    }

    pub(crate) fn network_changed(&self) {
        if let Ok(mut cache) = self.dns_cache.lock() {
            cache.clear();
        }
        let old = self.engine.write().ok().and_then(|mut slot| slot.take());
        if let Some(old) = old {
            old.stop();
        }
    }

    pub fn status_text(&self) -> String {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn set_status(&self, text: impl Into<String>) {
        if let Ok(mut s) = self.status.lock() {
            *s = text.into();
        }
    }

    fn engine_handle(&self) -> Option<EngineHandle> {
        self.engine.read().ok().and_then(|g| g.clone())
    }

    async fn resolve_cached(&self, engine: &EngineHandle, host: &str) -> Result<IpAddr> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(ip);
        }
        if let Ok(cache) = self.dns_cache.lock() {
            if let Some((ip, at)) = cache.get(host) {
                if at.elapsed() < Duration::from_secs(300) {
                    return Ok(*ip);
                }
            }
        }
        let ip = match engine.resolve(host).await {
            Ok(ip) => ip,
            Err(e) => {
                // Fall back to system DNS if the in-tunnel resolver fails.
                let addrs = tokio::time::timeout(
                    Duration::from_secs(4),
                    tokio::net::lookup_host((host, 443)),
                )
                .await
                .map_err(|_| anyhow!("DNS timeout"))?
                .with_context(|| format!("DNS {host}"))?;
                addrs
                    .map(|a| a.ip())
                    .find(|ip| ip.is_ipv4())
                    .ok_or_else(|| anyhow!("DNS failed for {host}: {e}"))?
            }
        };
        if let Ok(mut cache) = self.dns_cache.lock() {
            cache.insert(host.to_string(), (ip, Instant::now()));
        }
        Ok(ip)
    }

    /// Open a tunneled TCP stream and send the already-read TLS ClientHello.
    /// Errors here happen before any byte is written to the app's client, so
    /// the loopback proxy may safely fall back to the direct path.
    pub async fn prepare(&self, host: &str, port: u16, hello: &[u8]) -> Result<WarpTunnelStream> {
        let engine = self
            .engine_handle()
            .ok_or_else(|| anyhow!("WARP не готов"))?;
        if !engine.is_up() {
            bail!("WARP-туннель не поднят");
        }
        let ip = self.resolve_cached(&engine, host).await?;
        let target = SocketAddr::new(ip, port);
        let (tx, rx) = engine
            .open_stream(target)
            .await
            .map_err(|e| anyhow!("WARP connect {target}: {e}"))?;
        tx.send(hello.to_vec())
            .await
            .map_err(|_| anyhow!("WARP stream closed"))?;
        Ok(WarpTunnelStream {
            tx,
            rx,
            first: None,
        })
    }
}

pub struct WarpTunnelStream {
    first: Option<Vec<u8>>,
    tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
}

impl WarpTunnelStream {
    // Wait for a real response before committing the downstream connection.
    pub(crate) async fn ready(mut self) -> Result<Self> {
        while let Some(bytes) = self.rx.recv().await {
            if !bytes.is_empty() {
                self.first = Some(bytes);
                return Ok(self);
            }
        }
        bail!("WARP stream closed before first response")
    }
    pub async fn attach(self, client: &mut TcpStream) -> Result<()> {
        let WarpTunnelStream { tx, mut rx, first } = self;
        if let Some(data) = first {
            client.write_all(&data).await?;
        }
        let (mut cr, mut cw) = client.split();
        let to_tunnel = async move {
            let mut buf = [0u8; 16 * 1024];
            loop {
                let n = cr.read(&mut buf).await?;
                if n == 0 {
                    drop(tx);
                    return Ok::<(), anyhow::Error>(());
                }
                if tx.send(buf[..n].to_vec()).await.is_err() {
                    return Ok(());
                }
            }
        };
        let from_tunnel = async move {
            while let Some(data) = rx.recv().await {
                if !data.is_empty() {
                    cw.write_all(&data).await?;
                }
            }
            let _ = cw.shutdown().await;
            Ok::<(), anyhow::Error>(())
        };
        tokio::select! {
            r = to_tunnel => r,
            r = from_tunnel => r,
        }
    }
}

use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn manager_loop(manager: Arc<WarpManager>, path: PathBuf) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            manager.set_status(format!("WARP: ошибка runtime: {e}"));
            return;
        }
    };
    let mut mask_round: usize = 0;
    loop {
        manager.set_status("WARP: регистрация…");
        let reg = match rt.block_on(load_or_register(&path)) {
            Ok(r) => r,
            Err(e) => {
                manager.set_status(format!("WARP: ошибка регистрации: {e}"));
                std::thread::sleep(Duration::from_secs(45));
                continue;
            }
        };
        manager.set_status("WARP: поиск точки входа…");
        let endpoint = match scan_endpoints(&reg, mask_round) {
            Ok(ep) => ep,
            Err(e) => {
                manager.set_status(format!("WARP: {e}"));
                mask_round = mask_round.wrapping_add(1);
                std::thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        manager.set_status(format!("WARP: подключение к {endpoint}…"));
        let engine = match spawn_engine_for(&reg, endpoint, mask_round) {
            Ok(e) => e,
            Err(e) => {
                manager.set_status(format!("WARP: ошибка туннеля: {e}"));
                mask_round = mask_round.wrapping_add(1);
                std::thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        let mut up = false;
        for _ in 0..100 {
            if engine.is_up() {
                up = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !up {
            manager.set_status("WARP: рукопожатие не прошло, меняю точку…");
            engine.stop();
            mask_round = mask_round.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        manager.set_status(format!("WARP: подключён ({endpoint})"));
        if let Ok(mut eng) = manager.engine.write() {
            *eng = Some(engine.clone());
        }
        if let Ok(mut cache) = manager.dns_cache.lock() {
            cache.clear();
        }

        loop {
            std::thread::sleep(Duration::from_secs(5));
            if manager.engine_handle().is_none() {
                break;
            }
            if engine.is_up() {
                continue;
            }
            let mut recovered = false;
            for _ in 0..24 {
                if manager.engine_handle().is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
                if engine.is_up() {
                    recovered = true;
                    break;
                }
            }
            if recovered {
                continue;
            }
            manager.set_status("WARP: соединение потеряно, переподключаюсь…");
            if let Ok(mut eng) = manager.engine.write() {
                *eng = None;
            }
            engine.stop();
            mask_round = mask_round.wrapping_add(1);
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

// ---------------------------------------------------------------------------
// Diagnostics (--warp-check)
// ---------------------------------------------------------------------------

pub fn run_check() -> Result<()> {
    let paths = crate::paths::AppPaths::discover();
    let path = paths.warp_file();
    println!("WARP registration file: {}", path.display());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let reg = rt.block_on(load_or_register(&path))?;
    let start = Instant::now();
    let endpoint = scan_endpoints(&reg, 0)?;
    println!(
        "endpoint: {endpoint} (scan {:.1}s)",
        start.elapsed().as_secs_f32()
    );
    let engine = spawn_engine_for(&reg, endpoint, 0)?;
    let start = Instant::now();
    while !engine.is_up() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
    }
    if !engine.is_up() {
        engine.stop();
        bail!("WARP handshake did not come up");
    }
    println!("engine up in {:.2}s", start.elapsed().as_secs_f32());
    let ip = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(10), engine.resolve("cp.cloudflare.com"))
            .await
            .map_err(|_| anyhow!("DNS timeout"))?
            .map_err(|e| anyhow!("DNS: {e}"))
    })?;
    println!("DNS cp.cloudflare.com -> {ip}");
    let result = rt.block_on(async {
        let target = SocketAddr::new(ip, 80);
        let (tx, mut rx) = engine
            .open_stream(target)
            .await
            .map_err(|e| anyhow!("open_stream: {e}"))?;
        tx.send(b"GET /generate_204 HTTP/1.0\r\nHost: cp.cloudflare.com\r\n\r\n".to_vec())
            .await
            .map_err(|_| anyhow!("stream closed"))?;
        let first = tokio::time::timeout(Duration::from_secs(8), rx.recv())
            .await
            .map_err(|_| anyhow!("HTTP timeout"))?
            .ok_or_else(|| anyhow!("stream closed before response"))?;
        Ok::<String, anyhow::Error>(
            String::from_utf8_lossy(&first[..first.len().min(120)]).into_owned(),
        )
    });
    engine.stop();
    match result {
        Ok(head) => {
            println!(
                "tunnel HTTP response: {}",
                head.lines().next().unwrap_or("")
            );
            Ok(())
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_looks_iso() {
        let ts = utc_timestamp();
        assert_eq!(ts.len(), 24);
        assert!(ts.ends_with(".000Z"));
        assert!(ts.starts_with("20"));
    }

    #[test]
    fn masks_are_non_empty_and_distinct() {
        let masks = build_masks();
        assert_eq!(masks.len(), 5);
        assert!(masks.iter().all(|m| m.len() > 20));
        // Randomized prefixes can coincide. Compare every pair of complete packets.
        for (i, packet) in masks.iter().enumerate() {
            assert!(!masks[..i].contains(packet));
        }
    }

    #[test]
    fn transport_send_filters_and_obfuscates() {
        // Bind a mock UDP peer and check that an initiation triggers extra
        // datagrams before the real handshake packet.
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        let peer_addr = peer.local_addr().unwrap();
        peer.set_nonblocking(true).unwrap();
        let mut t = WarpTransport::new(peer_addr, true, 0).unwrap();
        let handshake = [1u8, 2, 3, 4];
        t.send(&handshake).unwrap();
        let mut packets = Vec::new();
        let mut buf = [0u8; 2048];
        while let Ok((n, _)) = peer.recv_from(&mut buf) {
            packets.push(buf[..n].to_vec());
        }
        assert_eq!(packets.len(), 6); // mask + 4 junk + handshake
        assert_eq!(packets.last().unwrap(), &handshake.to_vec());
        // Data packet (type 4) is sent without extra datagrams.
        packets.clear();
        t.send(&[4u8, 1, 2]).unwrap();
        while let Ok((n, _)) = peer.recv_from(&mut buf) {
            packets.push(buf[..n].to_vec());
        }
        assert_eq!(packets.len(), 1);
    }

    #[test]
    #[ignore]
    fn live_warp_manager_and_proxy() {
        let paths = crate::paths::AppPaths::discover();
        assert!(
            load_registration(&paths.warp_file()).unwrap().is_some(),
            "Live check needs an existing test registration"
        );
        let manager = WarpManager::start(paths.warp_file());
        let start = Instant::now();
        while !manager.status_text().contains("подключён")
            && start.elapsed() < Duration::from_secs(25)
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        let status = manager.status_text();
        println!("status: {status}");
        assert!(
            status.contains("подключён"),
            "WARP did not connect: {status}"
        );
        let addr = crate::bypass::start(Some(manager)).expect("proxy");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let body = rt.block_on(async {
            let client = reqwest::Client::builder()
                .proxy(reqwest::Proxy::all(format!("http://{addr}")).unwrap())
                .build()
                .unwrap();
            let resp = client
                .get("https://api-v2.soundcloud.com/search/tracks?q=test&limit=1&client_id=cmBYJoehwPPHLkKD9pjZXL0lIPgeYNb2")
                .send()
                .await
                .expect("request through WARP proxy");
            println!("api status: {}", resp.status());
            resp.text().await.unwrap_or_default()
        });

        assert!(body.contains("collection") || body.contains("errors"));
    }
}

#[cfg(all(test, windows))]
#[test]
fn registration_migration_and_protection_failure() {
    let path = std::env::temp_dir().join(format!("sc-warp-test-{}.bin", std::process::id()));
    let reg = WarpRegistration {
        id: "test".into(),
        token: "fixture".into(),
        private_key: "fixture".into(),
        public_key: "key".into(),
        peer_public_key: "peer".into(),
        address_v4: "127.0.0.1".into(),
        address_v6: None,
        client_id: None,
        endpoint: None,
    };
    assert!(save_protected(&path, &reg, |_| bail!("DPAPI test")).is_err());
    assert!(!path.exists());
    let mut old = MAGIC_PLAIN.to_vec();
    old.extend(serde_json::to_vec(&reg).unwrap());
    std::fs::write(&path, old).unwrap();
    assert!(load_registration(&path).unwrap().is_some());
    let protected = std::fs::read(&path).unwrap();
    assert!(protected.starts_with(MAGIC_PROTECTED));
    assert!(save_protected(&path, &reg, |_| bail!("DPAPI test")).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), protected);
    assert_eq!(load_registration(&path).unwrap().unwrap().id, "test");
    std::fs::write(&path, b"broken").unwrap();
    assert!(load_registration(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn closed_tunnel_is_not_ready() {
    let (tx, _outbound) = tokio::sync::mpsc::channel(1);
    let (inbound, rx) = tokio::sync::mpsc::channel(1);
    drop(inbound);
    assert!(
        WarpTunnelStream {
            tx,
            rx,
            first: None
        }
        .ready()
        .await
        .is_err()
    );
}
