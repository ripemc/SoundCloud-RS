//! In-process DPI bypass for SoundCloud traffic.
//!
//! The app routes its HTTPS requests through a loopback proxy started on
//! 127.0.0.1. The proxy only accepts `CONNECT` for trusted SoundCloud hosts and
//! DataDome hosts on port 443, then splits the TLS ClientHello into two TCP
//! segments (1 byte, short pause, the rest). The hidden WebView2 likes/follows
//! flows are pointed at the same proxy via `--proxy-server`. The TLS session
//! itself is *not* intercepted: the bytes are forwarded untouched, only the
//! write pattern changes.
//!
//! Nothing is installed into the system: no drivers, services, routes or
//! firewall rules. When the process exits the proxy disappears with it.

use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener as StdListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::warp::WarpManager;

type IpCache = Arc<Mutex<HashMap<String, std::net::SocketAddr>>>;

const SPLIT_DELAY: Duration = Duration::from_millis(35);
const FAST_HELLO_TIMEOUT: Duration = Duration::from_millis(800);
const SPLIT_HELLO_TIMEOUT: Duration = Duration::from_millis(1000);
const HEAD_TIMEOUT: Duration = Duration::from_secs(8);
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// Start the loopback proxy and return its address. When a WARP manager is
/// supplied, CONNECT tunnels try the Cloudflare WARP tunnel first and fall
/// back to the direct SNI-split path when WARP is not ready/fails.
pub fn start(warp: Option<Arc<WarpManager>>) -> Result<SocketAddr> {
    let listener = StdListener::bind(("127.0.0.1", 0)).context("bind DPI bypass listener")?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr().context("bypass local address")?;
    let ip_cache: IpCache = Arc::new(Mutex::new(HashMap::new()));

    std::thread::Builder::new()
        .name("sc-dpi-bypass".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                let Ok(listener) = TcpListener::from_std(listener) else {
                    return;
                };
                let mut generation = crate::routes::generation();
                loop {
                    match listener.accept().await {
                        Ok((client, _)) => {
                            let next = crate::routes::generation();
                            if generation != next {
                                generation = next;
                                if let Ok(mut cache) = ip_cache.lock() {
                                    cache.clear();
                                }
                            }
                            tokio::spawn(handle(client, ip_cache.clone(), warp.clone()));
                        }
                        Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                    }
                }
            });
        })
        .context("spawn DPI bypass thread")?;

    Ok(addr)
}

async fn handle(mut client: TcpStream, ip_cache: IpCache, warp: Option<Arc<WarpManager>>) {
    let _ = client.set_nodelay(true);
    let _ = serve(&mut client, &ip_cache, warp.as_deref(), false).await;
}

async fn serve(
    client: &mut TcpStream,
    ip_cache: &IpCache,
    warp: Option<&WarpManager>,
    updates: bool,
) -> Result<()> {
    let mut head = Vec::with_capacity(1024);
    let mut buf = [0u8; 2048];
    loop {
        let n = tokio::time::timeout(HEAD_TIMEOUT, client.read(&mut buf))
            .await
            .map_err(|_| anyhow!("proxy header timeout"))??;
        if n == 0 {
            return Err(anyhow!("client closed before CONNECT"));
        }
        head.extend_from_slice(&buf[..n]);
        if head.windows(4).any(|w| w == b"\r\n\r\n") || head.len() > 8192 {
            break;
        }
    }

    let (header, tail) = split_head(&head);
    let text = String::from_utf8_lossy(header);
    let request = text
        .lines()
        .next()
        .ok_or_else(|| anyhow!("empty CONNECT"))?;
    let mut parts = request.split_whitespace();
    if !parts.next().unwrap_or("").eq_ignore_ascii_case("CONNECT") {
        return Err(anyhow!("only CONNECT is supported"));
    }
    let target = parts
        .next()
        .ok_or_else(|| anyhow!("missing CONNECT target"))?;
    let (host, port) = parse_target(target)?;
    let host = host.to_ascii_lowercase();
    if port != 443
        || !(if updates {
            crate::update::host(&host)
        } else {
            host_allowed(&host)
        })
    {
        return Err(anyhow!("CONNECT target is not an allowed host"));
    }

    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    client.flush().await?;

    let hello = read_client_hello(client, tail).await?;

    if updates {
        return warp
            .ok_or_else(|| anyhow!("WARP unavailable"))?
            .prepare(&host, port, &hello)
            .await?
            .attach(client)
            .await;
    }
    if let Some(warp) = warp {
        // The updates-only branch above must never fall back to another route.
        let attempt = async { warp.prepare(&host, port, &hello).await?.ready().await };
        if let Ok(Ok(stream)) = tokio::time::timeout(Duration::from_secs(3), attempt).await {
            return stream.attach(client).await;
        }
    }

    // Establish the upstream side. Hosts that needed fragmentation before go
    // straight to it, so playback does not pay the 1.5 s probe on every
    // Fast path first. Only when no ServerHello arrives at any address do we
    // retry with TLS fragmentation. Keeping the split out of the hot path is
    // important: it is a slow, probabilistic fallback.
    let (upstream, first) = match fast_attempt(&host, &hello, ip_cache).await {
        Ok(ok) => ok,
        Err(_) => split_attempt(&host, &hello, ip_cache).await?,
    };
    let mut upstream = upstream;
    client.write_all(&first).await?;
    client.flush().await?;

    let _ = tokio::io::copy_bidirectional(client, &mut upstream).await;
    Ok(())
}

async fn fast_attempt(
    host: &str,
    hello: &[u8],
    ip_cache: &IpCache,
) -> Result<(TcpStream, Vec<u8>)> {
    // Prefer the address that already worked for this host.
    if let Some(addr) = ip_cache.lock().ok().and_then(|m| m.get(host).copied()) {
        if let Ok(mut upstream) = connect_addr(addr).await {
            if let Ok(bytes) = fast_server_hello(&mut upstream, hello).await {
                return Ok((upstream, bytes));
            }
        }
    }

    // Some CDN IPs are individually blocked. Try all addresses in parallel and
    // take the first that completes the handshake, instead of waiting for the
    // dead ones one by one.
    let addrs = resolve_host(host).await?;
    let mut set = tokio::task::JoinSet::new();
    for addr in addrs {
        let hello = hello.to_vec();
        set.spawn(async move {
            let mut upstream = connect_addr(addr).await.ok()?;
            let bytes = fast_server_hello(&mut upstream, hello.as_slice())
                .await
                .ok()?;
            Some((upstream, bytes, addr))
        });
    }
    while let Some(joined) = set.join_next().await {
        if let Ok(Some((upstream, bytes, addr))) = joined {
            set.abort_all();
            if let Ok(mut cache) = ip_cache.lock() {
                cache.insert(host.to_string(), addr);
            }
            return Ok((upstream, bytes));
        }
    }
    Err(anyhow!("no reachable address completed TLS"))
}

async fn split_attempt(
    host: &str,
    hello: &[u8],
    ip_cache: &IpCache,
) -> Result<(TcpStream, Vec<u8>)> {
    // Different DPI boxes reassemble or parse different amounts of the
    // ClientHello. Try a few split points/delays; the first working one wins.
    let plan = split_plan(host, hello);
    for addr in resolve_host(host).await?.iter().take(2) {
        for (at, delay) in plan.iter().take(2) {
            if *at == 0 || *at >= hello.len() {
                continue;
            }
            let Ok(mut upstream) = connect_addr(*addr).await else {
                continue;
            };
            upstream.write_all(&hello[..*at]).await?;
            upstream.flush().await?;
            tokio::time::sleep(*delay).await;
            upstream.write_all(&hello[*at..]).await?;
            upstream.flush().await?;
            if let Ok(bytes) = read_server_bytes(&mut upstream, SPLIT_HELLO_TIMEOUT).await {
                if let Ok(mut cache) = ip_cache.lock() {
                    cache.insert(host.to_string(), *addr);
                }
                return Ok((upstream, bytes));
            }
        }
    }
    Err(anyhow!("all TLS fragmentation strategies failed"))
}

fn split_plan(host: &str, hello: &[u8]) -> Vec<(usize, Duration)> {
    let mut plan = vec![
        (1, SPLIT_DELAY),
        (5, Duration::from_millis(120)),
        (1, Duration::from_millis(220)),
    ];
    // Split right inside the SNI host name: DPIs that need a complete
    // hostname to match give up on the first segment.
    if let Some(pos) = hello.windows(host.len()).position(|w| w == host.as_bytes()) {
        plan.insert(1, (pos + 1, Duration::from_millis(100)));
    }
    plan
}

async fn resolve_host(host: &str) -> Result<Vec<std::net::SocketAddr>> {
    let addrs = tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((host, 443)))
        .await
        .map_err(|_| anyhow!("dns timeout"))??;
    let mut out: Vec<std::net::SocketAddr> = Vec::new();
    for addr in addrs {
        if !out.contains(&addr) {
            out.push(addr);
        }
        if out.len() >= 6 {
            break;
        }
    }
    if out.is_empty() {
        return Err(anyhow!("host resolved to no addresses"));
    }
    Ok(out)
}

async fn connect_addr(addr: std::net::SocketAddr) -> Result<TcpStream> {
    let stream = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr))
        .await
        .map_err(|_| anyhow!("connect timeout"))??;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn read_client_hello(client: &mut TcpStream, tail: &[u8]) -> Result<Vec<u8>> {
    let mut hello = tail.to_vec();
    let mut buf = [0u8; 4096];
    loop {
        if !hello.is_empty() {
            if hello[0] != 0x16 {
                return Ok(hello);
            }
            if hello.len() >= 5 {
                let len = u16::from_be_bytes([hello[3], hello[4]]) as usize;
                let total = 5 + len;
                if total > 64 * 1024 {
                    return Err(anyhow!("TLS ClientHello too large"));
                }
                if hello.len() >= total {
                    return Ok(hello);
                }
            }
        }
        let n = tokio::time::timeout(HELLO_TIMEOUT, client.read(&mut buf))
            .await
            .map_err(|_| anyhow!("TLS hello timeout"))??;
        if n == 0 {
            return Err(anyhow!("client closed before TLS hello"));
        }
        hello.extend_from_slice(&buf[..n]);
        if hello.len() > 64 * 1024 {
            return Err(anyhow!("TLS ClientHello too large"));
        }
    }
}

async fn fast_server_hello(up: &mut TcpStream, hello: &[u8]) -> Result<Vec<u8>> {
    up.write_all(hello).await?;
    up.flush().await?;
    read_server_bytes(up, FAST_HELLO_TIMEOUT).await
}

async fn read_server_bytes(up: &mut TcpStream, wait: Duration) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; 16384];
    let n = tokio::time::timeout(wait, up.read(&mut buf))
        .await
        .map_err(|_| anyhow!("no ServerHello"))??;
    if n == 0 {
        return Err(anyhow!("upstream closed during handshake"));
    }
    buf.truncate(n);
    Ok(buf)
}

fn split_head(buf: &[u8]) -> (&[u8], &[u8]) {
    match buf.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(pos) => {
            let end = pos + 4;
            (&buf[..end], &buf[end..])
        }
        None => (buf, &[]),
    }
}

fn host_allowed(host: &str) -> bool {
    crate::api::is_trusted_host(host)
        || host == "captcha-delivery.com"
        || host.ends_with(".captcha-delivery.com")
        || host == "datadome.co"
        || host.ends_with(".datadome.co")
}

fn parse_target(target: &str) -> Result<(String, u16)> {
    let (host, port) = target
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("CONNECT target has no port"))?;
    let port: u16 = port.parse().context("CONNECT port")?;
    let host = host.trim_matches(|c| c == '[' || c == ']').to_string();
    if host.is_empty() {
        return Err(anyhow!("CONNECT target has no host"));
    }
    Ok((host, port))
}

#[test]
fn connect_allowlist_covers_webview_dependency_hosts() {
    for host in [
        "soundcloud.com",
        "api-v2.soundcloud.com",
        "a-v2.sndcdn.com",
        "i1.sndcdn.com",
        "cf-media.sndcdn.com",
        "js.datadome.co",
        "geo.captcha-delivery.com",
        "static.captcha-delivery.com",
    ] {
        assert!(host_allowed(host), "expected allowed: {host}");
    }
    for host in [
        "evil.example",
        "soundcloud.com.evil.test",
        "notdatadome.co",
        "captcha-delivery.com.evil.test",
    ] {
        assert!(!host_allowed(host), "expected rejected: {host}");
    }
}

pub(crate) async fn update_proxy(listener: TcpListener, warp: Arc<WarpManager>) {
    let mut connections = tokio::task::JoinSet::new();
    let cache = IpCache::default();
    while let Ok((mut client, _)) = listener.accept().await {
        while connections.try_join_next().is_some() {}
        if connections.len() >= 6 {
            continue;
        }
        let warp = warp.clone();
        let cache = cache.clone();
        connections.spawn(async move {
            let _ = serve(&mut client, &cache, Some(&warp), true).await;
        });
    }
}
