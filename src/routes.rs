//! One event-driven Windows subscription. Never run network code inside an OS callback.
use std::{ffi::c_void, time::Duration};
use tokio::sync::watch;

type Handle = *mut c_void;
#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn NotifyRouteChange2(
        family: u16,
        callback: unsafe extern "system" fn(Handle, Handle, i32),
        context: Handle,
        initial: u8,
        handle: *mut Handle,
    ) -> u32;
    fn CancelMibChangeNotify2(handle: Handle) -> u32;
}
static ROUTES: std::sync::OnceLock<watch::Sender<u64>> = std::sync::OnceLock::new();
unsafe extern "system" fn changed(_: Handle, _: Handle, _: i32) {
    if let Some(tx) = ROUTES.get() {
        tx.send_modify(|n| *n = n.wrapping_add(1));
    }
}
struct Registration(usize);
impl Drop for Registration {
    fn drop(&mut self) {
        // The callback owns no borrowed state and never waits on the runtime.
        unsafe {
            CancelMibChangeNotify2(self.0 as Handle);
        }
    }
}
async fn settled(rx: &mut watch::Receiver<u64>) -> bool {
    if rx.changed().await.is_err() {
        return false;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let until = deadline.min(tokio::time::Instant::now() + Duration::from_millis(450));
        match tokio::time::timeout_at(until, rx.changed()).await {
            Err(_) => return true,
            Ok(Err(_)) => return false,
            Ok(Ok(())) if tokio::time::Instant::now() >= deadline => return true,
            _ => {}
        }
    }
}
pub async fn monitor(api: crate::api::ApiClient, notify: impl Fn()) {
    let mut rx = ROUTES.get_or_init(|| watch::channel(0).0).subscribe();
    let registration = {
        let mut h = std::ptr::null_mut();
        if unsafe { NotifyRouteChange2(0, changed, std::ptr::null_mut(), 0, &mut h) } != 0 {
            return;
        }
        Registration(h as usize)
    };
    while settled(&mut rx).await {
        api.route_changed().await;
        notify();
    }
    drop(registration);
}
#[tokio::test]
async fn route_burst_is_coalesced() {
    let (tx, mut rx) = watch::channel(0);
    tx.send_replace(1);
    tx.send_replace(2);
    assert!(settled(&mut rx).await);
    assert!(!rx.has_changed().unwrap());
}

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn invalidate_addresses() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
}
pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

#[tokio::test]
async fn windows_route_subscription_releases_handle() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let api = crate::api::ApiClient::new("test".into(), false, None).unwrap();
    let tx = std::sync::Mutex::new(Some(tx));
    let task = tokio::spawn(monitor(api, move || {
        if let Some(tx) = tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }));
    tokio::task::yield_now().await;
    // Exercise the real registration and send a notification without changing OS routes.
    unsafe {
        changed(std::ptr::null_mut(), std::ptr::null_mut(), 0);
    }
    tokio::time::timeout(Duration::from_secs(4), rx)
        .await
        .unwrap()
        .unwrap();
    task.abort();
    let _ = task.await;
}
