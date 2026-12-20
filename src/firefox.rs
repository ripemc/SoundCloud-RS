use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// Reads only the SoundCloud `oauth_token` cookie from the user's Firefox
/// profile. Firefox's cookie DB is copied to a private temp directory first,
/// because the browser keeps it open. Nothing else from the profile is read.
pub fn read_oauth_token() -> Result<String> {
    let profiles = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("Mozilla/Firefox/Profiles"))
        .ok_or_else(|| anyhow!("APPDATA is not set"))?;
    let mut dbs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(read) = std::fs::read_dir(&profiles) {
        for entry in read.flatten() {
            let db = entry.path().join("cookies.sqlite");
            if db.is_file() {
                let modified = db
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                dbs.push((modified, db));
            }
        }
    }
    dbs.sort_by_key(|(m, _)| std::cmp::Reverse(*m));
    let mut last_err = None;
    for (_, db) in dbs {
        match read_from_db(&db) {
            Ok(token) => return Ok(token),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("Firefox profile with cookies.sqlite not found")))
}

fn read_from_db(db: &Path) -> Result<String> {
    let tmp = std::env::temp_dir().join(format!("sc-ffcookies-{}", std::process::id()));
    if tmp.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    std::fs::create_dir_all(&tmp)?;
    let copied = tmp.join("cookies.sqlite");
    std::fs::copy(db, &copied).with_context(|| format!("copy {}", db.display()))?;
    for suffix in ["-wal", "-shm"] {
        let src = PathBuf::from(format!("{}{suffix}", db.display()));
        if src.is_file() {
            let _ = std::fs::copy(&src, tmp.join(format!("cookies.sqlite{suffix}")));
        }
    }

    let result = (|| -> Result<String> {
        let conn = Connection::open_with_flags(&copied, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let token: Option<String> = conn
            .query_row(
                "SELECT value FROM moz_cookies \
                 WHERE name = 'oauth_token' AND host LIKE '%soundcloud%' \
                 ORDER BY lastAccessed DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        token
            .filter(|t| t.len() >= 100)
            .ok_or_else(|| anyhow!("SoundCloud oauth_token not found in {}", db.display()))
    })();

    let _ = std::fs::remove_dir_all(&tmp);
    match result {
        Ok(token) => Ok(token),
        Err(e) => {
            if db.is_file() {
                Err(e)
            } else {
                bail!("cookie db disappeared: {e}")
            }
        }
    }
}
