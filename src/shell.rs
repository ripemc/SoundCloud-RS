#![allow(unsafe_code)]
use std::path::PathBuf;

#[derive(Clone)]
pub struct Browser {
    pub name: &'static str,
    exe: Option<PathBuf>,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            name: "По умолчанию в Windows",
            exe: None,
        }
    }
}

impl Browser {
    pub fn installed() -> Vec<Self> {
        let mut list = vec![Self::default()];
        let roots: Vec<_> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .collect();
        for (name, path) in [
            ("Google Chrome", "Google/Chrome/Application/chrome.exe"),
            ("Microsoft Edge", "Microsoft/Edge/Application/msedge.exe"),
            ("Mozilla Firefox", "Mozilla Firefox/firefox.exe"),
            ("Brave", "BraveSoftware/Brave-Browser/Application/brave.exe"),
            (
                "Яндекс Браузер",
                "Yandex/YandexBrowser/Application/browser.exe",
            ),
            ("Vivaldi", "Vivaldi/Application/vivaldi.exe"),
            ("Chromium", "Chromium/Application/chrome.exe"),
            ("Opera", "Programs/Opera/launcher.exe"),
            ("Opera", "Opera/launcher.exe"),
            ("Opera GX", "Programs/Opera GX/launcher.exe"),
            ("Opera GX", "Opera GX/launcher.exe"),
        ] {
            if !list.iter().any(|b| b.name == name)
                && let Some(exe) = roots.iter().map(|r| r.join(path)).find(|p| p.is_file())
            {
                list.push(Self {
                    name,
                    exe: Some(exe),
                });
            }
        }
        list
    }

    pub fn open(&self, url: &str) -> bool {
        if !url.starts_with("https://secure.soundcloud.com/authorize?")
            || url.chars().any(|c| c.is_control() || c == '"')
        {
            return false;
        }
        if let Some(exe) = &self.exe {
            return std::process::Command::new(exe).arg(url).spawn().is_ok();
        }
        open_url(url)
    }
}

#[test]
fn rejects_non_oauth_urls() {
    for url in [
        "file:///C:/test",
        "https://secure.soundcloud.com/activate/abcd?foo",
        "https://secure.soundcloud.com/activate/../test",
    ] {
        assert!(!Browser::default().open(url));
    }
}

fn open_url(url: &str) -> bool {
    #[cfg(not(windows))]
    {
        false
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            (ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            ) as isize)
                > 32
        }
    }
}

pub(crate) fn track_link(link: &str) -> bool {
    link.starts_with("https://soundcloud.com/")
        && !link
            .chars()
            .any(|c| c.is_control() || c == '"' || c == '\\')
        && url::Url::parse(link).is_ok_and(|u| {
            u.host_str() == Some("soundcloud.com")
                && u.path().split('/').filter(|p| !p.is_empty()).count() == 2
                && u.query().is_none()
                && u.fragment().is_none()
        })
}
pub(crate) fn open_track(link: &str) -> bool {
    track_link(link) && open_url(link)
}
#[test]
fn only_track_links() {
    assert!(track_link(
        "https://soundcloud.com/ondaandar-music/coraline"
    ));
    for url in [
        "file:///tmp/test",
        "https://soundcloud.com.evil.invalid/a/b",
        "https://soundcloud.com/a/b?token=hidden",
        "https://soundcloud.com/a/b/s-private",
    ] {
        assert!(!track_link(url));
    }
}

pub(crate) fn open_artist_link(link: &crate::model::ArtistLink) -> bool {
    matches!(link.url.scheme(), "http" | "https") && open_url(link.url.as_str())
}
