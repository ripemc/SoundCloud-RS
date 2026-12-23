//! Edits only the currently authenticated SoundCloud profile.
use crate::{api::ApiClient, model::User};
use anyhow::{Result, ensure};
use base64::Engine;
use serde_json::json;
use std::{path::Path, sync::Arc};

pub struct Avatar {
    pub jpeg: Arc<Vec<u8>>,
    pub preview: egui::ColorImage,
}

pub fn prepare_avatar(path: &Path) -> Result<Avatar> {
    let jpeg = crate::playlist::cover_bytes(path)?;
    let small = image::load_from_memory(&jpeg)?
        .thumbnail(144, 144)
        .into_rgb8();
    Ok(Avatar {
        jpeg: Arc::new(jpeg),
        preview: egui::ColorImage::from_rgb(
            [small.width() as usize, small.height() as usize],
            small.as_raw(),
        ),
    })
}

fn avatar_link(body: &[u8], old: Option<&str>) -> Option<String> {
    let data: serde_json::Value = serde_json::from_slice(body).ok()?;
    let link = data.get("avatar_url")?.as_str()?;
    let url = url::Url::parse(link).ok()?;
    (Some(link) != old && url.scheme() == "https" && crate::api::is_trusted_host(url.host_str()?))
        .then(|| link.to_owned())
}

pub struct Edit {
    pub name: String,
    pub description: String,
    pub avatar: Option<Arc<Vec<u8>>>,
    pub original: User,
}
fn fields(edit: &Edit, current: &User) -> Result<serde_json::Value> {
    ensure!(
        edit.original.id != 0 && edit.original.id == current.id,
        "Аккаунт изменился"
    );
    let mut body = json!({});
    let name = edit.name.trim();
    ensure!(!name.is_empty(), "Введите имя");
    if edit.original.username != name && current.username != name {
        ensure!(
            current.username == edit.original.username,
            "Имя изменилось. Откройте редактор заново"
        );
        body["username"] = json!(name);
    }
    if edit.original.description.as_deref().unwrap_or_default() != edit.description
        && current.description.as_deref().unwrap_or_default() != edit.description
    {
        ensure!(
            current.description == edit.original.description,
            "Описание изменилось. Откройте редактор заново"
        );
        body["description"] = json!(edit.description);
    }
    Ok(body)
}
impl ApiClient {
    pub async fn own_profile(&self, id: u64) -> Result<User> {
        ensure!(id != 0 && self.me().await?.id == id, "Аккаунт изменился");
        let u = self.user(id).await?;
        ensure!(u.id == id, "Неверный профиль");
        Ok(u)
    }
    pub async fn save_profile(&self, id: u64, edit: Edit) -> Result<User> {
        let jpeg = edit.avatar.as_ref();
        let mut current = self.own_profile(id).await?;
        let body = fields(&edit, &current)?;
        let token = self
            .token()
            .ok_or_else(|| anyhow::anyhow!("Войдите в SoundCloud"))?;
        if jpeg.is_some() {
            ensure!(
                current.avatar_url == edit.original.avatar_url,
                "Аватар изменился. Откройте редактор заново"
            );
        }
        if body != json!({}) {
            let response = self
                .http()
                .put(self.url_with_client_id(&format!("/users/soundcloud:users:{id}"), &[])?)
                .header("Authorization", format!("OAuth {token}"))
                .json(&body)
                .send()
                .await?;
            if !response.status().is_success() {
                return Err(self.api_error(response).await.into());
            }
            current = self.user(id).await?;
            ensure!(
                fields(&edit, &current)? == json!({}),
                "SoundCloud не подтвердил изменения профиля"
            );
        }
        if let Some(data) = jpeg {
            let response = self
                .http()
                .put(self.url_with_client_id("/me/profile/avatar", &[])?)
                .header("Authorization", format!("OAuth {token}"))
                .json(&json!({"image_data":base64::engine::general_purpose::STANDARD.encode(data.as_slice())}))
                .send()
                .await?;
            if !response.status().is_success() {
                return Err(self.api_error(response).await.into());
            }
            // Only retry reads. The user endpoint can lag behind the upload.
            let bytes = crate::api::bounded_body(response, 256 * 1024)
                .await
                .unwrap_or_default();
            if let Some(link) = avatar_link(&bytes, current.avatar_url.as_deref()) {
                current.avatar_url = Some(link);
                return Ok(current);
            }
            for delay in [0, 350, 900] {
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                let updated = self.user(id).await?;
                ensure!(updated.id == id, "Аккаунт изменился");
                if updated.avatar_url.as_deref().is_some_and(|s| !s.is_empty())
                    && updated.avatar_url != current.avatar_url
                {
                    return Ok(updated);
                }
            }
            anyhow::bail!(
                "Фото отправлено. SoundCloud пока не подтвердил обновление. Проверьте профиль позже."
            )
        }
        Ok(current)
    }
}
#[test]
fn edit_only_own_changed_fields() {
    let mut original = User {
        id: 1,
        username: "name".into(),
        ..Default::default()
    };
    let edit = Edit {
        original: original.clone(),
        name: "name".into(),
        description: "new".into(),
        avatar: None,
    };
    assert_eq!(
        fields(&edit, &original).unwrap(),
        json!({"description":"new"})
    );
    original.description = Some("external".into());
    assert!(fields(&edit, &original).is_err());
    original.id = 2;
    assert!(fields(&edit, &original).is_err());
}

#[test]
fn avatar_confirmation() {
    let b = br#"{"avatar_url":"https://i1.sndcdn.com/new.jpg"}"#;
    assert!(avatar_link(b, None).is_some());
    assert!(avatar_link(b, Some("https://i1.sndcdn.com/new.jpg")).is_none());
    assert!(avatar_link(br#"{"avatar_url":"https://example.org/new.jpg"}"#, None).is_none());
    assert!(avatar_link(b"", None).is_none());
}

#[test]
fn avatar_preview_uses_saved_bytes() {
    let path = std::env::temp_dir().join(format!("avatar-test-{}.png", std::process::id()));
    image::RgbImage::new(900, 800).save(&path).unwrap();
    let photo = prepare_avatar(&path).unwrap();
    std::fs::write(&path, b"invalid").unwrap();
    assert!(prepare_avatar(&path).is_err());
    std::fs::remove_file(path).unwrap();
    assert_eq!(photo.preview.size, [144, 144]);
    assert!(image::load_from_memory(&photo.jpeg).is_ok());
}
