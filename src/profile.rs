//! Edits only the currently authenticated SoundCloud profile.
use crate::{api::ApiClient, model::User};
use anyhow::{Result, ensure};
use base64::Engine;
use serde_json::json;
use std::path::PathBuf;

pub struct Edit {
    pub name: String,
    pub description: String,
    pub avatar: Option<PathBuf>,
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
        let jpeg = if let Some(path) = edit.avatar.clone() {
            Some(tokio::task::spawn_blocking(move || crate::playlist::cover_bytes(&path)).await??)
        } else {
            None
        };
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
                .post(self.url_with_client_id("/me/profile/avatar", &[])?)
                .header("Authorization", format!("OAuth {token}"))
                .json(&json!({"image_data":base64::engine::general_purpose::STANDARD.encode(data)}))
                .send()
                .await?;
            ensure!(
                response.status().is_success(),
                "Аватар не загружен ({}). Проверьте сохранённые поля.",
                response.status().as_u16()
            );
            let updated = self.user(id).await?;
            ensure!(
                updated.id == id && updated.avatar_url != current.avatar_url,
                "Обновление аватара пока не подтверждено"
            );
            current = updated;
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
