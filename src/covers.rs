//! Small pictures of covers and pages, kept in a file of their own so that the library opens fast.
//! The file can be deleted at any time; everything in it can be made again.

use crate::{
    book::{Book, Direction},
    crop::Area,
    picture::{self, Picture, Scaling},
    store::Details,
};
use anyhow::{Context, Result};
use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::HashSet, path::Path, time::Duration};

/// Raised when covers are made differently, so that old ones are made again.
const VERSION: i32 = 1;
/// Sharp at the largest cover size, on a screen at 150 %.
const COVER: u32 = 400;
/// Pages stand in the wide cards under "Continue reading".
const PAGE: u32 = 900;
/// Width of a cover, for a height of 1.
pub const RATIO: f32 = 0.7;

pub struct Covers {
    db: Connection,
}

impl Covers {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
            .with_context(|| format!("{} could not be opened", path.display()))
    }

    fn prepare(mut db: Connection) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let change = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i32 = change.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != VERSION {
            change.execute_batch(&format!(
                "DROP TABLE IF EXISTS covers;
                 CREATE TABLE covers(
                     id TEXT NOT NULL COLLATE NOCASE,
                     page INTEGER NOT NULL,
                     picture BLOB NOT NULL,
                     PRIMARY KEY(id, page)
                 );
                 PRAGMA user_version = {VERSION};"
            ))?;
        }
        change.commit()?;
        Ok(Self { db })
    }

    pub fn get(&self, id: &str, page: usize) -> Result<Option<Picture>> {
        let bytes: Option<Vec<u8>> = self
            .db
            .prepare_cached("SELECT picture FROM covers WHERE id = ?1 AND page = ?2")?
            .query_row(params![id, page as i64], |r| r.get(0))
            .optional()?;
        // A damaged one is as good as none.
        Ok(bytes.and_then(|b| picture::decode(&b).ok()))
    }

    pub fn has(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM covers WHERE id = ?1 AND page = 0)")?
            .query_row([id], |r| r.get(0))?)
    }

    /// Keeps one cover per book, and one page: the one where reading stopped.
    pub fn save(&self, id: &str, page: usize, jpeg: &[u8]) -> Result<()> {
        self.db
            .prepare_cached("DELETE FROM covers WHERE id = ?1 AND (page = 0) = (?2 = 0)")?
            .execute(params![id, page as i64])?;
        self.db
            .prepare_cached("INSERT OR REPLACE INTO covers VALUES(?1, ?2, ?3)")?
            .execute(params![id, page as i64, jpeg])?;
        Ok(())
    }

    /// Forgets the covers of books that are not in the library any more.
    pub fn keep(&self, ids: &HashSet<&str>) -> Result<()> {
        let all: Vec<String> = self
            .db
            .prepare("SELECT id FROM covers WHERE page = 0")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in all.iter().filter(|id| !ids.contains(id.as_str())) {
            self.db.execute("DELETE FROM covers WHERE id = ?1", [id])?;
        }
        Ok(())
    }
}

/// Opens nothing but the first page, and returns the cover as JPEG.
pub fn cover(book: &Book) -> Result<(Details, Vec<u8>)> {
    // Some books begin with a damaged page.
    let first = (0..book.len().min(3)).find_map(|page| book.picture(page).ok());
    let picture = match first {
        Some(picture) => picture,
        // For its explanation.
        None => book.picture(0)?,
    };
    let area = front(&picture, book.direction);
    let details = Details {
        pages: book.len(),
        accent: picture.accent(),
        ..Default::default()
    };
    Ok((details, jpeg(&picture, area, COVER)?))
}

pub fn page(book: &Book, page: usize) -> Result<Vec<u8>> {
    let picture = book.picture(page)?;
    let area = Area {
        // A webtoon page can be many windows high.
        height: picture.height.min(picture.width.saturating_mul(2)),
        ..Area::all(&picture)
    };
    jpeg(&picture, area, PAGE)
}

/// Whether a width, for a height of 1, is about that of a cover. Some sites show a banner instead.
pub fn is_shape(ratio: f32) -> bool {
    (0.55..=0.85).contains(&ratio)
}

/// A cover from the internet, as it is kept.
pub fn shrunk(picture: &Picture) -> Result<Vec<u8>> {
    jpeg(picture, Area::all(picture), COVER)
}

/// The front of an unfolded jacket, or the top of a strip.
fn front(picture: &Picture, direction: Option<Direction>) -> Area {
    let mut area = Area::all(picture);
    if picture.width > picture.height {
        area.width = ((picture.height as f32 * RATIO) as u32).max(1);
        // Japanese books open the other way round, so their front is on the left.
        if direction == Some(Direction::LeftToRight) {
            area.x = picture.width - area.width;
        }
    }
    area.height = area.height.min(area.width.saturating_mul(2));
    area
}

fn jpeg(picture: &Picture, area: Area, widest: u32) -> Result<Vec<u8>> {
    let width = area.width.min(widest);
    let height = (u64::from(area.height) * u64::from(width) / u64::from(area.width)).max(1) as u32;
    let size = (width as usize, height as usize);
    let small = picture.scaled(area, size, 0..size.1, Scaling::Sharp)?;
    let mut bytes = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut bytes, 86);
    if picture.grey {
        let grey: Vec<u8> = small.pixels().iter().map(|c| c.r()).collect();
        encoder.write_image(&grey, width, height, ExtendedColorType::L8)?;
    } else {
        let rgb: Vec<u8> = small
            .pixels()
            .iter()
            .flat_map(|c| [c.r(), c.g(), c.b()])
            .collect();
        encoder.write_image(&rgb, width, height, ExtendedColorType::Rgb8)?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_come_back_and_only_one_page_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let covers = Covers::open(&folder.path().join("covers.db")).unwrap();
        let picture = Picture {
            width: 1000,
            height: 1400,
            grey: true,
            bytes: vec![90; 1_400_000],
        };
        let jpeg = jpeg(&picture, front(&picture, None), COVER).unwrap();
        covers.save("a", 0, &jpeg).unwrap();
        covers.save("a", 5, &jpeg).unwrap();
        covers.save("a", 9, &jpeg).unwrap();
        covers.save("b", 0, &jpeg).unwrap();
        let back = covers.get("A", 0).unwrap().unwrap();
        assert_eq!((back.width, back.height, back.grey), (400, 560, true));
        assert!(covers.get("a", 5).unwrap().is_none());
        assert!(covers.get("a", 9).unwrap().is_some());
        covers.keep(&HashSet::from(["b"])).unwrap();
        assert!(covers.get("a", 9).unwrap().is_none());
        assert!(covers.has("b").unwrap());
    }

    #[test]
    fn the_front_of_a_jacket_is_found() {
        let jacket = Picture {
            width: 2000,
            height: 1000,
            grey: true,
            bytes: Vec::new(),
        };
        let area = front(&jacket, None);
        assert_eq!((area.x, area.width), (0, 700));
        assert_eq!(front(&jacket, Some(Direction::LeftToRight)).x, 1300);
        let strip = Picture {
            width: 800,
            height: 12_000,
            ..jacket
        };
        assert_eq!(front(&strip, None).height, 1600);
    }
}
