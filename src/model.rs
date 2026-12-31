use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};

fn de_u64<'de, D>(d: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    use serde::de::Error;
    let v = serde_json::Value::deserialize(d)?;
    match v {
        serde_json::Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_i64().map(|i| i.max(0) as u64))
            .ok_or_else(|| Error::custom("invalid number")),
        serde_json::Value::String(s) => s.parse::<u64>().map_err(Error::custom),
        serde_json::Value::Null => Ok(0),
        other => Err(Error::custom(format!("expected id, got {other}"))),
    }
}

fn de_opt_u64<'de, D>(d: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    use serde::de::Error;
    let v = Option::<serde_json::Value>::deserialize(d)?;
    match v {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Number(n)) => Ok(n.as_u64()),
        Some(serde_json::Value::String(s)) => Ok(s.parse::<u64>().ok()),
        Some(other) => Err(Error::custom(format!("expected optional id, got {other}"))),
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Collection<T> {
    #[serde(default)]
    pub collection: Vec<T>,
    #[serde(default)]
    pub next_href: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct UserVisual {
    #[serde(default)]
    pub visual_url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct UserVisuals {
    #[serde(default)]
    pub visuals: Vec<UserVisual>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct User {
    #[serde(default, deserialize_with = "de_u64")]
    pub id: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub full_name: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub permalink_url: Option<String>,
    #[serde(default)]
    pub permalink: Option<String>,
    #[serde(default)]
    pub followers_count: Option<u64>,
    #[serde(default)]
    pub track_count: Option<u64>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub visuals: Option<UserVisuals>,
}

impl User {
    pub fn name(&self) -> &str {
        if self.username.is_empty() {
            self.full_name.as_deref().unwrap_or("Unknown artist")
        } else {
            &self.username
        }
    }

    pub fn cover_url(&self) -> Option<&str> {
        self.visuals
            .as_ref()
            .and_then(|v| v.visuals.first())
            .and_then(|v| v.visual_url.as_deref())
            .filter(|url| url.starts_with("https://"))
            .or_else(|| {
                self.avatar_url
                    .as_deref()
                    .filter(|u| u.starts_with("https://"))
            })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct UserLite {
    pub id: u64,
    pub username: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub permalink_url: Option<String>,
    #[serde(default)]
    pub followers_count: Option<u64>,
    #[serde(default)]
    pub track_count: Option<u64>,
}

impl From<&User> for UserLite {
    fn from(u: &User) -> Self {
        Self {
            id: u.id,
            username: u.username.clone(),
            avatar_url: u.avatar_url.clone(),
            permalink_url: u.permalink_url.clone(),
            followers_count: u.followers_count,
            track_count: u.track_count,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct TranscodingFormat {
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub mime_type: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Transcoding {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub preset: String,
    #[serde(default)]
    pub format: TranscodingFormat,
}

impl Transcoding {
    pub fn is_progressive_mp3(&self) -> bool {
        self.format.protocol == "progressive" && self.format.mime_type == "audio/mpeg"
    }

    pub fn is_hls_mp3(&self) -> bool {
        // `audio/mpegurl` is the adaptive (ABR) master playlist; its media endpoint
        // answers 404, so only accept real MP3 segments here.
        self.format.protocol == "hls" && self.format.mime_type == "audio/mpeg"
    }

    pub fn is_hls_aac(&self) -> bool {
        matches!(
            self.format.protocol.as_str(),
            "hls" | "ctr-encrypted-hls" | "cbc-encrypted-hls"
        ) && (self.format.mime_type.contains("mp4") || self.format.mime_type.contains("aac"))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Media {
    #[serde(default)]
    pub transcodings: Vec<Transcoding>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PublisherMetadata {
    #[serde(default)]
    pub artist: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Track {
    #[serde(default, deserialize_with = "de_u64")]
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "de_opt_u64")]
    pub duration: Option<u64>,
    #[serde(default)]
    pub full_duration: Option<u64>,
    #[serde(default)]
    pub waveform_url: Option<Box<str>>,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub permalink_url: Option<String>,
    #[serde(default)]
    pub streamable: Option<bool>,
    #[serde(default)]
    pub access: Option<String>,
    #[serde(default)]
    pub policy: Option<String>,
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub media: Option<Media>,
    #[serde(default)]
    pub likes_count: Option<u64>,
    #[serde(default)]
    pub playback_count: Option<u64>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub display_date: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub track_authorization: Option<String>,
    #[serde(default)]
    pub publisher_metadata: Option<PublisherMetadata>,
}

impl Track {
    pub fn title(&self) -> &str {
        if self.title.is_empty() {
            "Untitled"
        } else {
            &self.title
        }
    }

    pub fn artist(&self) -> &str {
        if let Some(u) = &self.user {
            let n = u.name();
            if !n.is_empty() && n != "Unknown artist" {
                return n;
            }
        }
        self.publisher_metadata
            .as_ref()
            .and_then(|p| p.artist.as_deref())
            .unwrap_or("Unknown artist")
    }

    pub fn cover_url(&self) -> Option<&str> {
        self.artwork_url
            .as_deref()
            .or_else(|| self.user.as_ref().and_then(|u| u.avatar_url.as_deref()))
            .filter(|u| u.starts_with("https://"))
    }

    pub fn duration(&self) -> Duration {
        Duration::from_millis(self.duration.or(self.full_duration).unwrap_or(0))
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration.or(self.full_duration).unwrap_or(0)
    }

    pub fn release_timestamp(&self) -> i64 {
        let raw = self
            .display_date
            .as_deref()
            .or(self.release_date.as_deref())
            .or(self.created_at.as_deref())
            .or(self.last_modified.as_deref())
            .unwrap_or("");
        parse_iso_timestamp(raw)
    }

    /// Large SoundCloud collections may contain bare-id stubs instead of full
    /// track objects; such entries have no title, media or uploader.
    pub fn is_placeholder(&self) -> bool {
        self.title.is_empty() && self.media.is_none() && self.user.is_none()
    }

    pub fn is_playable(&self) -> bool {
        if self.access.as_deref() == Some("blocked") || self.policy.as_deref() == Some("BLOCK") {
            return false;
        }
        if self.streamable == Some(false) {
            return false;
        }
        self.media.as_ref().is_some_and(|m| {
            m.transcodings
                .iter()
                .any(|t| t.is_progressive_mp3() || t.is_hls_mp3() || t.is_hls_aac())
        })
    }
    pub fn cache_key(&self) -> String {
        let modified: String = self
            .last_modified
            .as_deref()
            .unwrap_or("0")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(24)
            .collect();
        format!("{}-{}.mp3", self.id, modified)
    }

    pub fn choose_transcoding(&self) -> Option<&Transcoding> {
        self.supported_transcodings().into_iter().next()
    }

    /// All transcodings we know how to download, best first.
    ///
    /// Some tracks answer `404` for one rendition (e.g. the 160 kbps AAC) while
    /// another one works, so callers should try them in order.
    pub fn supported_transcodings(&self) -> Vec<&Transcoding> {
        let Some(media) = &self.media else {
            return Vec::new();
        };
        let list = &media.transcodings;
        let mut aac: Vec<&Transcoding> = list.iter().filter(|t| t.is_hls_aac()).collect();
        aac.sort_by_key(|t| {
            let preset = match t.preset.as_str() {
                "aac_160k" => 0u8,
                "aac_96k" => 1,
                _ => 2,
            };
            // Prefer clear HLS, then CENC (ctr) which Windows PlayReady handles
            // natively; cbcs/FairPlay-only playlists are the last resort.
            let proto = match t.format.protocol.as_str() {
                "hls" => 0u8,
                "ctr-encrypted-hls" => 1,
                "cbc-encrypted-hls" => 2,
                _ => 3,
            };
            (preset, proto)
        });
        let mut out: Vec<&Transcoding> = Vec::new();
        out.extend(aac);
        out.extend(list.iter().filter(|t| t.is_progressive_mp3()));
        out.extend(list.iter().filter(|t| t.is_hls_mp3()));
        out
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct LikeItem {
    #[serde(default)]
    pub track: Option<Track>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Playlist {
    #[serde(default, deserialize_with = "de_opt_u64")]
    pub likes_count: Option<u64>,
    #[serde(default)]
    pub sharing: Option<String>,
    #[serde(default, deserialize_with = "de_u64")]
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub track_count: Option<u64>,
    #[serde(default, deserialize_with = "de_opt_u64")]
    pub duration: Option<u64>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub is_album: Option<bool>,
    #[serde(default)]
    pub set_type: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub display_date: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

impl Playlist {
    pub fn stats(&self) -> String {
        let mut bits = Vec::new();
        if let Some(n) = self
            .track_count
            .or_else(|| (!self.tracks.is_empty()).then_some(self.tracks.len() as u64))
        {
            let unit = match (n % 100, n % 10) {
                (11..=14, _) => "треков",
                (_, 1) => "трек",
                (_, 2..=4) => "трека",
                _ => "треков",
            };
            bits.push(format!("{n} {unit}"));
        }
        if let Some(n) = self.likes_count {
            bits.push(format!("♥ {}", format_count(n)));
        }
        bits.join(" · ")
    }
    pub fn title(&self) -> &str {
        if self.title.is_empty() {
            "Untitled playlist"
        } else {
            &self.title
        }
    }

    pub fn cover_url(&self) -> Option<&str> {
        self.artwork_url
            .as_deref()
            .filter(|u| u.starts_with("https://"))
            .or_else(|| {
                self.tracks.iter().find_map(|t| {
                    t.artwork_url
                        .as_deref()
                        .filter(|u| u.starts_with("https://"))
                })
            })
            .or_else(|| self.user.as_ref().and_then(|u| u.avatar_url.as_deref()))
            .filter(|u| u.starts_with("https://"))
    }

    pub fn duration(&self) -> Duration {
        Duration::from_millis(self.duration.unwrap_or(0))
    }

    pub fn release_timestamp(&self) -> i64 {
        let raw = self
            .release_date
            .as_deref()
            .or(self.display_date.as_deref())
            .or(self.created_at.as_deref())
            .or(self.last_modified.as_deref())
            .unwrap_or("");
        parse_iso_timestamp(raw)
    }
}

pub fn parse_iso_timestamp(raw: &str) -> i64 {
    let bytes = raw.as_bytes();
    let num = |start: usize, len: usize| -> Option<i64> {
        let slice = bytes.get(start..start + len)?;
        std::str::from_utf8(slice).ok()?.parse().ok()
    };
    let (Some(year), Some(month), Some(day)) = (num(0, 4), num(5, 2), num(8, 2)) else {
        return 0;
    };
    let hour = num(11, 2).unwrap_or(0);
    let min = num(14, 2).unwrap_or(0);
    let sec = num(17, 2).unwrap_or(0);
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + hour * 3600 + min * 60 + sec
}

#[derive(Clone, Debug, Default)]
pub struct LatestRelease {
    pub title: String,
    pub is_album: bool,
    pub playlist_id: Option<u64>,
    pub track_id: Option<u64>,
    pub timestamp: i64,
}

#[derive(Clone, Debug, Default)]
pub struct UserProfileData {
    pub user: User,
    pub latest: Vec<Track>,
    pub popular: Vec<Track>,
    pub albums: Vec<Playlist>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Me {
    #[serde(default, deserialize_with = "de_u64")]
    pub id: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub permalink_url: Option<String>,
    #[serde(default)]
    pub followers_count: Option<u64>,
    #[serde(default)]
    pub track_count: Option<u64>,
}

impl Me {
    pub fn name(&self) -> &str {
        if self.username.is_empty() {
            "SoundCloud user"
        } else {
            &self.username
        }
    }

    pub fn to_user(&self) -> User {
        User {
            id: self.id,
            username: self.username.clone(),
            avatar_url: self.avatar_url.clone(),
            permalink_url: self.permalink_url.clone(),
            followers_count: self.followers_count,
            track_count: self.track_count,
            ..Default::default()
        }
    }
}

pub fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn format_count(n: u64) -> String {
    if n >= 1_000_000 {
        let v = n as f64 / 1_000_000.0;
        format!("{v:.1}M")
    } else if n >= 1_000 {
        let v = n as f64 / 1_000.0;
        format!("{v:.1}K")
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod placeholder_tests {
    use super::Track;

    #[test]
    fn bare_id_stub_is_placeholder() {
        let t: Track =
            serde_json::from_str(r#"{"id":480200517,"kind":"track","policy":"ALLOW"}"#).unwrap();
        assert!(t.is_placeholder());
    }

    #[test]
    fn full_track_is_not_placeholder() {
        let t: Track = serde_json::from_str(r#"{"id":1,"title":"Song"}"#).unwrap();
        assert!(!t.is_placeholder());
    }

    #[test]
    fn iso_release_dates_parse_and_sort() {
        assert_eq!(
            super::parse_iso_timestamp("2026-12-07T21:00:00Z"),
            super::parse_iso_timestamp("2026-12-07T21:00:00Z")
        );
        assert!(
            super::parse_iso_timestamp("2026-12-07T21:00:00Z")
                > super::parse_iso_timestamp("2026-12-07T14:11:52Z")
        );
        assert_eq!(super::parse_iso_timestamp(""), 0);
    }
}

#[test]
fn playlist_prefers_track_art_before_avatar() {
    let p = Playlist {
        artwork_url: Some(String::new()),
        tracks: vec![Track {
            artwork_url: Some("https://example.invalid/track".into()),
            ..Default::default()
        }],
        user: Some(User {
            avatar_url: Some("https://example.invalid/avatar".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(p.cover_url(), Some("https://example.invalid/track"));
}

#[derive(Default, Deserialize)]
pub(crate) struct ReleaseAlbum {
    #[serde(default, deserialize_with = "de_u64")]
    id: u64,
    #[serde(default)]
    title: String,
    is_album: Option<bool>,
    created_at: Option<String>,
    display_date: Option<String>,
    release_date: Option<String>,
    last_modified: Option<String>,
}

impl ReleaseAlbum {
    pub fn into_album(self) -> Option<Playlist> {
        if self.is_album == Some(false) {
            return None;
        }
        Some(Playlist {
            id: self.id,
            title: self.title,
            created_at: self.created_at,
            display_date: self.display_date,
            release_date: self.release_date,
            last_modified: self.last_modified,
            is_album: self.is_album,
            ..Default::default()
        })
    }
}

#[test]
fn release_album_skips_nested_tracks_and_keeps_timestamp() {
    let raw = r#"{"id":"17","title":"EP","is_album":true,"display_date":"2025-01-02","release_date":"2024-12-01","tracks":[{"id":1}]}"#;
    let full: Playlist = serde_json::from_str(raw).unwrap();
    let slim = serde_json::from_str::<ReleaseAlbum>(raw)
        .unwrap()
        .into_album()
        .unwrap();
    assert!(slim.tracks.is_empty());
    assert_eq!(
        (slim.id, slim.title(), slim.release_timestamp()),
        (full.id, full.title(), full.release_timestamp())
    );
}

#[test]
fn playlist_counts() {
    for (n, word) in [(1, "трек"), (22, "трека"), (111, "треков"), (0, "треков")]
    {
        let p: Playlist =
            serde_json::from_value(serde_json::json!({"track_count":n,"likes_count":3})).unwrap();
        assert_eq!(p.stats(), format!("{n} {word} · ♥ 3"));
    }
}

#[derive(Debug, Clone)]
pub struct ArtistLink {
    pub url: url::Url,
    pub label: String,
}
impl ArtistLink {
    pub fn parse(data: serde_json::Value) -> Vec<Self> {
        let mut links = Vec::new();
        for row in data.as_array().into_iter().flatten() {
            let Some(raw) = row["url"].as_str() else {
                continue;
            };
            if raw.len() > 2048
                || raw
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '"' | '\\'))
            {
                continue;
            }
            let Ok(url) = url::Url::parse(raw) else {
                continue;
            };
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
                || url.domain().is_none()
            {
                continue;
            }
            if links.iter().any(|l: &Self| l.url == url) {
                continue;
            }
            let host = url
                .host_str()
                .unwrap_or_default()
                .trim_start_matches("www.");
            let label = row["title"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(host)
                .chars()
                .filter(|c| !c.is_control())
                .take(96)
                .collect();
            links.push(Self { url, label });
        }
        links
    }
}
#[test]
fn artist_links_preserve_order_and_reject_invalid_targets() {
    let links = ArtistLink::parse(serde_json::json!([
        {"url":"http://instagram.com/demo","title":"inst"},
        {"url":"javascript:alert(1)"},{"url":"file:///a"},{"url":"https://artist@fake.example/"},
        {"url":"https://vk.com/demo","title":null},{"url":"https://vk.com/demo"},
        {"url":"https://t.me/demo","title":"тг"},{}
    ]));
    assert_eq!(
        links.iter().map(|l| l.label.as_str()).collect::<Vec<_>>(),
        ["inst", "vk.com", "тг"]
    );
}
