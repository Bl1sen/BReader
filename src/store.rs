//! Settings and reading progress, in one SQLite file.

use crate::{book::Direction, pairing::Fixes, picture::Scaling};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

const VERSION: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Single,
    Double,
    Strip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    Page,
    Width,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Behind {
    Cover,
    Black,
    Grey,
    Paper,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub direction: Direction,
    pub layout: Layout,
    pub spot_webtoons: bool,
    pub fit: Fit,
    pub crop: bool,
    pub scaling: Scaling,
    pub behind: Behind,
    /// Points between two pages.
    pub gap: f32,
    /// Percent.
    pub brightness: f32,
    pub warmth: f32,
    pub strip_width: f32,
    /// From 1 to 10.
    pub scroll_speed: f32,
    /// Shortcuts that differ from the usual ones, as action and key names.
    pub keys: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            direction: Direction::RightToLeft,
            layout: Layout::Double,
            spot_webtoons: true,
            fit: Fit::Page,
            crop: false,
            scaling: Scaling::Sharp,
            behind: Behind::Cover,
            gap: 0.0,
            brightness: 100.0,
            warmth: 0.0,
            strip_width: 62.0,
            scroll_speed: 3.0,
            keys: BTreeMap::new(),
        }
    }
}

/// What is remembered about one book.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub title: String,
    pub page: usize,
    /// How far down the page, from 0 to 1. Matters for webtoons.
    pub within: f32,
    pub pages: usize,
    pub finished: bool,
    /// Only set when chosen for this book.
    pub layout: Option<Layout>,
    pub direction: Option<Direction>,
    pub fixes: Fixes,
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("{} could not be created", folder.display()))?;
        }
        Self::prepare(Connection::open(path)?)
            .with_context(|| format!("{} could not be opened", path.display()))
    }

    /// For when the real one cannot be opened: reading still works, but nothing is remembered.
    pub fn in_memory() -> Self {
        Connection::open_in_memory()
            .map_err(Into::into)
            .and_then(Self::prepare)
            .expect("SQLite works in memory")
    }

    fn prepare(mut db: Connection) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // With WAL this can lose the last page turn in a power cut, but never damages the file.
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let change = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i32 = change.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > VERSION {
            bail!("It was made by a newer version of this app");
        }
        if version < 1 {
            change.execute_batch(
                "CREATE TABLE settings(one INTEGER PRIMARY KEY CHECK(one = 1), value TEXT NOT NULL);
                 CREATE TABLE books(
                     id TEXT PRIMARY KEY COLLATE NOCASE,
                     progress TEXT NOT NULL,
                     read_at INTEGER NOT NULL
                 ) WITHOUT ROWID;
                 CREATE INDEX books_by_time ON books(read_at DESC);",
            )?;
        }
        change.pragma_update(None, "user_version", VERSION)?;
        change.commit()?;
        Ok(Self { db })
    }

    pub fn settings(&self) -> Result<Settings> {
        let text: Option<String> = self
            .db
            .query_row("SELECT value FROM settings", [], |r| r.get(0))
            .optional()?;
        text.map_or(Ok(Settings::default()), |t| {
            serde_json::from_str(&t).context("Your settings could not be read")
        })
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.db
            .prepare_cached("INSERT OR REPLACE INTO settings VALUES(1, ?1)")?
            .execute([serde_json::to_string(settings)?])?;
        Ok(())
    }

    pub fn progress(&self, id: &str) -> Result<Option<Progress>> {
        let text: Option<String> = self
            .db
            .prepare_cached("SELECT progress FROM books WHERE id = ?1")?
            .query_row([id], |r| r.get(0))
            .optional()?;
        text.map(|t| serde_json::from_str(&t).context("The place you stopped could not be read"))
            .transpose()
    }

    pub fn save_progress(&self, id: &str, progress: &Progress) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT OR REPLACE INTO books VALUES(?1, ?2, CAST(unixepoch('subsec') * 1000 AS INTEGER))",
            )?
            .execute(params![id, serde_json::to_string(progress)?])?;
        Ok(())
    }

    /// The books read last, newest first.
    pub fn recent(&self, most: usize) -> Result<Vec<(String, Progress)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, progress FROM books ORDER BY read_at DESC LIMIT ?1")?;
        let rows = query.query_map([most as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut found = Vec::new();
        for row in rows {
            let (id, text) = row?;
            // One damaged entry should not hide the others.
            if let Ok(progress) = serde_json::from_str(&text) {
                found.push((id, progress));
            }
        }
        Ok(found)
    }
}

/// Where the app keeps its own file.
pub fn usual_place() -> PathBuf {
    let from = |name| std::env::var_os(name).map(PathBuf::from);
    let base = from("LOCALAPPDATA")
        .or_else(|| from("XDG_DATA_HOME"))
        .or_else(|| from("HOME").map(|home| home.join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("Manga Reader").join("manga-reader.db")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pairing::Fix;

    #[test]
    fn progress_and_settings_come_back() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("new folder/reader.db");
        let mut progress = Progress {
            title: "Volume 1".into(),
            page: 7,
            layout: Some(Layout::Strip),
            ..Default::default()
        };
        progress.fixes.insert(3, Fix::Alone);
        let settings = Settings {
            crop: true,
            ..Default::default()
        };
        {
            let store = Store::open(&file).unwrap();
            assert_eq!(store.settings().unwrap(), Settings::default());
            store.save_settings(&settings).unwrap();
            store.save_progress(r"D:\Manga\a.cbz", &progress).unwrap();
        }
        let store = Store::open(&file).unwrap();
        assert_eq!(store.settings().unwrap(), settings);
        // Windows ignores letter case in paths.
        assert_eq!(
            store.progress(r"d:\manga\A.CBZ").unwrap(),
            Some(progress.clone())
        );
        store.save_progress(r"d:\manga\A.cbz", &progress).unwrap();
        assert_eq!(store.recent(10).unwrap().len(), 1);
    }

    #[test]
    fn a_newer_file_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("reader.db");
        drop(Store::open(&file).unwrap());
        Connection::open(&file)
            .unwrap()
            .pragma_update(None, "user_version", VERSION + 1)
            .unwrap();
        assert!(Store::open(&file).is_err());
    }

    #[test]
    fn settings_from_an_older_version_still_open() {
        let settings: Settings = serde_json::from_str(r#"{"crop":true}"#).unwrap();
        assert!(settings.crop && settings.spot_webtoons);
    }
}
