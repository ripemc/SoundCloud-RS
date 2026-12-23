use crate::api::{ApiClient, bounded_body};
use crate::model::Playlist;
use anyhow::{Result, anyhow, ensure};
use reqwest::Method;
use serde_json::json;

pub enum Change {
    New {
        title: String,
        public: bool,
        track: Option<u64>,
    },
    Add {
        id: u64,
        track: u64,
    },
    Edit {
        id: u64,
        title: String,
        public: bool,
        original: Vec<u64>,
        tracks: Vec<u64>,
    },
}

fn complete(p: &Playlist) -> Result<Vec<u64>> {
    ensure!(
        p.track_count.is_none_or(|n| n == p.tracks.len() as u64)
            && p.tracks.iter().all(|t| t.id > 0),
        "Получен неполный состав плейлиста. Обновите страницу."
    );
    Ok(p.tracks.iter().map(|t| t.id).collect())
}

impl Change {
    fn payload(self, old: Option<&Playlist>) -> Result<serde_json::Value> {
        let meta = |title: String, public: bool| -> Result<serde_json::Value> {
            let title = title.trim();
            ensure!(
                !title.is_empty() && title.chars().count() <= 100,
                "Название должно содержать от 1 до 100 символов."
            );
            Ok(json!({"title":title,"sharing":if public{"public"}else{"private"}}))
        };
        let body = match self {
            Self::New {
                title,
                public,
                track,
            } => {
                let mut p = meta(title, public)?;
                p["tracks"] = json!(track.into_iter().collect::<Vec<_>>());
                p
            }
            Self::Add { track, .. } => {
                let mut ids = complete(old.ok_or_else(|| anyhow!("Плейлист не найден"))?)?;
                ensure!(
                    track > 0 && !ids.contains(&track),
                    "Трек уже есть в плейлисте."
                );
                ids.push(track);
                json!({"tracks":ids})
            }
            Self::Edit {
                title,
                public,
                original,
                tracks,
                ..
            } => {
                let mut p = meta(title, public)?;
                if tracks != original {
                    let ids = complete(old.ok_or_else(|| anyhow!("Плейлист не найден"))?)?;
                    ensure!(ids == original, "Плейлист изменился. Откройте его заново.");
                    p["tracks"] = json!(tracks);
                }
                p
            }
        };
        Ok(json!({"playlist":body}))
    }
}

impl ApiClient {
    fn playlist_request(&self, id: u64, method: Method) -> Result<reqwest::RequestBuilder> {
        let path = if id == 0 {
            "/playlists".to_owned()
        } else {
            format!("/playlists/{id}")
        };
        let token = self
            .token()
            .ok_or_else(|| anyhow!("Войдите в SoundCloud"))?;
        Ok(self
            .http()
            .request(method, self.url_with_client_id(&path, &[])?)
            .header("Authorization", format!("OAuth {token}"))
            .header("Accept", "application/json"))
    }
    pub async fn write_playlist(&self, op: Change) -> Result<u64> {
        let id = match &op {
            Change::New { .. } => 0,
            Change::Add { id, .. } | Change::Edit { id, .. } => {
                ensure!(*id > 0, "Нет идентификатора плейлиста");
                *id
            }
        };
        let owner = self.current_user_id().await?;
        let old = if id > 0 {
            let p: Playlist = self.get_json(&format!("/playlists/{id}"), &[]).await?;
            ensure!(
                p.id == id && owner != 0 && p.user.as_ref().is_some_and(|u| u.id == owner),
                "Можно менять только свои плейлисты."
            );
            Some(p)
        } else {
            None
        };
        let data = op.payload(old.as_ref())?;
        let resp = self
            .playlist_request(id, if id == 0 { Method::POST } else { Method::PUT })?
            .json(&data)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await.into());
        }
        if id != 0 {
            return Ok(id);
        }
        let p: Playlist = serde_json::from_slice(&bounded_body(resp, 4 * 1024 * 1024).await?)?;
        ensure!(
            p.id != 0 && p.user.as_ref().is_some_and(|u| u.id == owner),
            "Сверьте созданный плейлист с библиотекой."
        );
        Ok(p.id)
    }
    pub async fn set_playlist_art(&self, id: u64, jpeg: &[u8]) -> Result<()> {
        ensure!(id != 0, "Нет идентификатора плейлиста");
        use base64::Engine;
        let url = self.url_with_client_id(
            &format!("/playlists/soundcloud:playlists:{id}/artwork"),
            &[],
        )?;
        let token = self
            .token()
            .ok_or_else(|| anyhow!("Войдите в SoundCloud"))?;
        let r = self
            .http()
            .put(url)
            .header("Authorization", format!("OAuth {token}"))
            .json(&json!({"image_data":base64::engine::general_purpose::STANDARD.encode(jpeg)}))
            .send()
            .await?;
        if !r.status().is_success() {
            return Err(self.api_error(r).await.into());
        }
        Ok(())
    }
}

pub fn cover_bytes(path: &std::path::Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| anyhow!("Не удалось открыть изображение"))?
        .take(10 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 10 * 1024 * 1024, "Изображение больше 10 МБ");
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|_| anyhow!("Используйте JPEG или PNG размером до 6000×6000"))?;
    let side = img.width().min(img.height()).clamp(800, 1200);
    let square = img
        .resize_to_fill(side, side, image::imageops::FilterType::Triangle)
        .into_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&square)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;
    fn list() -> Playlist {
        Playlist {
            track_count: Some(2),
            tracks: vec![
                Track {
                    id: 9,
                    ..Default::default()
                },
                Track {
                    id: 31,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }
    #[test]
    fn new_private_playlist() {
        let data = Change::New {
            title: " test ".into(),
            public: false,
            track: Some(12),
        }
        .payload(None)
        .unwrap();
        assert_eq!(
            data,
            json!({"playlist":{"title":"test","sharing":"private","tracks":[12]}})
        );
    }
    #[test]
    fn append_preserves_unavailable_and_blocks_duplicates() {
        let mut p = list();
        let add = |track| Change::Add { id: 1, track };
        assert_eq!(
            add(42).payload(Some(&p)).unwrap(),
            json!({"playlist":{"tracks":[9,31,42]}})
        );
        assert!(add(9).payload(Some(&p)).is_err());
        p.track_count = Some(3);
        assert!(add(42).payload(Some(&p)).is_err());
    }
    #[test]
    fn edit_checks_server_order() {
        let p = list();
        let edit = |tracks| Change::Edit {
            id: 1,
            title: "test".into(),
            original: vec![31, 9],
            tracks,
            public: false,
        };
        assert!(edit(vec![9]).payload(Some(&p)).is_err());
        assert!(
            edit(vec![31, 9]).payload(Some(&p)).unwrap()["playlist"]
                .get("tracks")
                .is_none()
        );
    }
    #[test]
    fn cover_crops_to_square() {
        let path = std::env::temp_dir().join(format!("playlist-cover-{}.png", std::process::id()));
        image::RgbImage::new(900, 800).save(&path).unwrap();
        let bytes = cover_bytes(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (800, 800));
    }
}

fn validate_delete(p: &Playlist, id: u64, owner: u64, expected_title: &str) -> Result<()> {
    ensure!(
        id != 0 && owner != 0 && p.id == id && p.user.as_ref().is_some_and(|u| u.id == owner),
        "Удалять можно только свои плейлисты."
    );
    ensure!(
        p.title == expected_title,
        "Название изменилось. Откройте плейлист заново."
    );
    Ok(())
}
impl ApiClient {
    pub(crate) async fn delete_playlist(&self, id: u64, expected_title: &str) -> Result<()> {
        ensure!(id > 0, "Нет идентификатора плейлиста");
        let owner = self.me().await?.id;
        let p: Playlist = self.get_json(&format!("/playlists/{id}"), &[]).await?;
        validate_delete(&p, id, owner, expected_title)?;
        let response = self.playlist_request(id, Method::DELETE)?.send().await?;
        if !response.status().is_success() {
            return Err(self.api_error(response).await.into());
        }
        Ok(())
    }
}
#[test]
fn delete_requires_matching_owner_title_and_id() {
    let p = Playlist {
        id: 2,
        title: "A".into(),
        user: Some(crate::model::User {
            id: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(validate_delete(&p, 2, 1, "A").is_ok());
    for (id, owner, title) in [
        (0, 1, "A"),
        (2, 0, "A"),
        (3, 1, "A"),
        (2, 3, "A"),
        (2, 1, "B"),
    ] {
        assert!(validate_delete(&p, id, owner, title).is_err());
    }
}
#[tokio::test]
#[ignore = "explicit approval required: creates and deletes one temporary private playlist"]
async fn private_playlist_roundtrip() {
    let path =
        std::env::var_os("SC_TEST_PLAYLIST_SESSION").expect("explicit test session required");
    let session =
        crate::auth::Session::load(std::path::Path::new(&path)).expect("session unavailable");
    let api = ApiClient::new(crate::client_id::FALLBACK_CLIENT_ID.into(), false, None).unwrap();
    api.set_token(Some(session.access_token.clone()));
    let title = format!("SC-RS test {}", crate::update::nonce().unwrap());
    let owner = api.current_user_id().await.expect("cannot verify owner");
    let id = api
        .write_playlist(Change::New {
            title: title.clone(),
            public: false,
            track: None,
        })
        .await
        .expect("creation failed");
    println!("Created id={id} marker={title}");
    let p: Playlist = api
        .get_json(&format!("/playlists/{id}"), &[])
        .await
        .expect("cannot read test playlist");
    validate_delete(&p, id, owner, &title).unwrap();
    let private = p.sharing.as_deref() == Some("private");
    println!("Owner and title confirmed, private={private}");
    api.delete_playlist(id, &title)
        .await
        .expect("delete failed");
    println!("Delete accepted");
    for _ in 0..5 {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let missing = api
            .get_json::<Playlist>(&format!("/playlists/{id}"), &[])
            .await
            .err()
            .is_some_and(|e| crate::api::status_of(&e) == Some(404));
        let mut next = None;
        let mut absent = true;
        for _ in 0..100 {
            let page = api
                .my_playlists(next.as_deref())
                .await
                .expect("list failed");
            if page.collection.iter().any(|p| p.id == id) {
                absent = false;
                break;
            }
            next = page.next_href.filter(|s| !s.is_empty());
            if next.is_none() {
                break;
            }
        }
        if missing && absent && next.is_none() {
            println!("Confirmed HTTP 404 and absent from library");
            assert!(private);
            return;
        }
    }
    panic!("Deletion not confirmed")
}
