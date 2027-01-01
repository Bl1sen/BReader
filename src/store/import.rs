//! Bringing a backup into the library, and going back to how it was before.

use super::{Category, Progress, Store};
use crate::{
    library::ONLINE,
    mihon::{Backup, Entry, Place},
    mine::{Gone, Mine},
    online::{Chapter, chapter_id},
};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The backup takes the place of the library.
    Replace,
    /// Both are kept, and the furthest place in each chapter.
    Union,
}

/// Written into each copy of the library.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Note {
    /// In milliseconds since 1970.
    at: i64,
    why: String,
    mine: Mine,
}

/// The library as it was once.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub file: PathBuf,
    /// By the clock of this PC.
    pub made: String,
    pub why: String,
    pub series: usize,
    pub folders: usize,
    /// The profile it is about, and its name if there were several.
    pub profile: u32,
    pub name: String,
}

/// What came back with a copy.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Restored {
    pub mine: Mine,
    /// The numbers that its folders have now.
    pub folders: Vec<i64>,
    /// Online series that were in the library anyway, because another profile has them.
    pub there: BTreeSet<String>,
}

/// What came of an import.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    /// These belong into the settings now.
    pub categories: Vec<Category>,
    /// Ids of all series from the backup, and whether the library still had them, in this profile
    /// or another one.
    pub series: Vec<(String, bool)>,
    /// How many of them the profile did not have before.
    pub new: usize,
    /// How many have no chapters yet.
    pub empty: usize,
}

const NOW: &str = "SELECT CAST(unixepoch('subsec') * 1000 AS INTEGER)";

impl Store {
    /// Saves the whole database as it is now into a file of its own in `folder`.
    fn copy(&self, folder: &Path, why: &str, mine: &Mine) -> Result<Note> {
        let copy = || -> Result<Note> {
            std::fs::create_dir_all(folder)?;
            let name: String = self.db.query_row(
                "SELECT strftime('%Y-%m-%d %H.%M.%S', 'now', 'localtime')",
                [],
                |r| r.get(0),
            )?;
            let file = (1..)
                .map(|n| match n {
                    1 => folder.join(format!("{name}.db")),
                    n => folder.join(format!("{name} ({n}).db")),
                })
                .find(|file| !file.exists())
                .context("There are too many copies")?;
            // It gets its name once it is whole.
            let part = file.with_extension("part");
            let _ = std::fs::remove_file(&part);
            self.db
                .execute("VACUUM INTO ?1", [part.to_string_lossy()])?;
            let note = Note {
                at: self.db.query_row(NOW, [], |r| r.get(0))?,
                why: why.to_owned(),
                mine: mine.clone(),
            };
            let db = Connection::open(&part)?;
            db.execute_batch("CREATE TABLE note(value TEXT NOT NULL)")?;
            db.execute(
                "INSERT INTO note VALUES(?1)",
                [serde_json::to_string(&note)?],
            )?;
            db.close().map_err(|(_, error)| error)?;
            std::fs::OpenOptions::new()
                .write(true)
                .open(&part)?
                .sync_all()?;
            std::fs::rename(&part, &file)?;
            Ok(note)
        };
        copy().context("Your library could not be copied first, so nothing was changed")
    }

    /// Brings a backup in, after saving a copy of everything in `copies`. `mine` is what the open
    /// profile has, and `gone` what nobody has without it. Files of books are never touched.
    pub fn import(
        &mut self,
        backup: &Backup,
        way: Way,
        mine: &Mine,
        gone: &Gone,
        copies: &Path,
    ) -> Result<Imported> {
        let why = match way {
            Way::Replace => "Before a backup replaced it",
            Way::Union => "Before a backup was added",
        };
        let before = self.copy(copies, why, mine)?.at;
        let change = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut categories = match way {
            Way::Replace => {
                take_out(&change, gone)?;
                Vec::new()
            }
            Way::Union => mine.categories.clone(),
        };
        let places: Vec<usize> = backup
            .categories
            .iter()
            .map(|name| {
                let same = |c: &Category| c.name.to_lowercase() == name.to_lowercase();
                categories.iter().position(same).unwrap_or_else(|| {
                    categories.push(Category {
                        name: name.clone(),
                        ..Default::default()
                    });
                    categories.len() - 1
                })
            })
            .collect();
        let old: BTreeSet<&String> = mine.online().collect();
        let mut done = Imported::default();
        for entry in &backup.entries {
            let id = entry.series.id();
            if entry.kept {
                let (chapters, there) = save_series(&change, entry, &id)?;
                done.empty += usize::from(chapters == 0);
                done.new += usize::from(!old.contains(&id));
                for &at in &entry.categories {
                    categories[places[at]].picked.insert(id.clone());
                }
                done.series.push((id.clone(), there));
            }
            if way == Way::Replace {
                // "}" comes right after "|", which begins the name of a chapter.
                change
                    .prepare_cached("DELETE FROM books WHERE id >= ?1 || '|' AND id < ?1 || '}'")?
                    .execute([&id])?;
            }
            save_places(&change, entry, &id, before)?;
        }
        give_up_downloads(&change)?;
        change.commit()?;
        done.categories = categories;
        Ok(done)
    }

    /// Makes the profile what it was when this copy was made, after saving another copy of how it
    /// is now. What was read online since then stays.
    pub fn restore(
        &mut self,
        file: &Path,
        mine: &Mine,
        gone: &Gone,
        copies: &Path,
    ) -> Result<Restored> {
        let then = note(file)?;
        self.copy(copies, "Before going back to an older copy", mine)?;
        self.db
            .execute("ATTACH ?1 AS copy", [file.to_string_lossy()])?;
        let result = self.bring_back(then, gone);
        let _ = self.db.execute_batch("DETACH copy");
        result.context("Your library could not be brought back, so nothing was changed")
    }

    fn bring_back(&mut self, then: Note, gone: &Gone) -> Result<Restored> {
        let change = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        take_out(&change, gone)?;
        let mut there = BTreeSet::new();
        let mut series = Vec::new();
        for one in then.mine.online() {
            if has(&change, one)? {
                there.insert(one.clone());
            } else {
                series.push(one);
            }
        }
        let series = serde_json::to_string(&series)?;
        // A single series can be in a profile without its folder.
        let mut wanted: BTreeSet<i64> = then.mine.series.iter().map(|(_, f)| *f).collect();
        wanted.extend(&then.mine.folders);
        wanted.remove(&ONLINE);
        for (table, key) in [("online", "id"), ("chapters", "series")] {
            let columns = columns(&change, table)?.join(", ");
            change.execute(
                &format!(
                    "INSERT OR IGNORE INTO main.{table}({columns})
                     SELECT {columns} FROM copy.{table}
                     WHERE {key} IN (SELECT value FROM json_each(?1))"
                ),
                [&series],
            )?;
        }
        let mut columns = columns(&change, "volumes")?;
        columns.retain(|c| c != "folder");
        let translators = columns.iter().any(|c| c == "translator");
        let columns = columns.join(", ");
        let mut folders = Vec::new();
        for folder in &wanted {
            change.execute(
                "INSERT OR IGNORE INTO main.folders(number, path)
                 SELECT number, path FROM copy.folders WHERE number = ?1",
                [folder],
            )?;
            // It has another number if it was added again since then.
            let now: Option<i64> = change
                .query_row(
                    "SELECT now.number FROM main.folders now JOIN copy.folders old
                     ON now.path = old.path WHERE old.number = ?1",
                    [folder],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(now) = now else { continue };
            change.execute(
                &format!(
                    "INSERT OR IGNORE INTO main.volumes(folder, {columns})
                     SELECT ?2, {columns} FROM copy.volumes WHERE folder = ?1"
                ),
                [*folder, now],
            )?;
            if then.mine.folders.contains(folder) {
                folders.push(now);
            }
        }
        if !translators {
            // The copy is older than these, so such books are opened once more, as after an update.
            change.execute(
                "UPDATE main.volumes SET size = NULL
                 WHERE translator IS NULL AND about IS NOT NULL",
                [],
            )?;
        }
        // An import only changes places in online chapters.
        change.execute(
            "DELETE FROM main.books WHERE id LIKE 'online:%' AND read_at < ?1",
            [then.at],
        )?;
        change.execute_batch(
            "INSERT OR IGNORE INTO main.books(id, progress, read_at)
             SELECT id, progress, read_at FROM copy.books WHERE id LIKE 'online:%'",
        )?;
        give_up_downloads(&change)?;
        change.commit()?;
        Ok(Restored {
            mine: then.mine,
            folders,
            there,
        })
    }
}

/// The copies in this folder, the newest first.
pub fn copies(folder: &Path) -> Vec<Copy> {
    let mut all: Vec<(i64, Copy)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|file| file.extension().is_some_and(|e| e == "db"))
        .filter_map(|file| {
            let note = note(&file).ok()?;
            let db = Connection::open_in_memory().ok()?;
            let made = db.query_row(
                "SELECT strftime('%Y-%m-%d, %H:%M', ?1 / 1000, 'unixepoch', 'localtime')",
                [note.at],
                |r| r.get(0),
            );
            let copy = Copy {
                file,
                made: made.ok()?,
                why: note.why,
                series: note.mine.series.len(),
                folders: note.mine.folders.len(),
                profile: note.mine.profile,
                name: note.mine.name,
            };
            Some((note.at, copy))
        })
        .collect();
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    all.into_iter().map(|(_, copy)| copy).collect()
}

fn note(file: &Path) -> Result<Note> {
    let read = || -> Result<Note> {
        if !file.is_file() {
            bail!("It is not there any more");
        }
        let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let text: String = db.query_row("SELECT value FROM note", [], |r| r.get(0))?;
        Ok(serde_json::from_str(&text)?)
    };
    read().with_context(|| format!("{} could not be read", file.display()))
}

/// Takes series and folders out of the library. Places in books stay, and so do all files.
fn take_out(change: &Transaction<'_>, gone: &Gone) -> Result<()> {
    change.execute(
        "DELETE FROM online WHERE id IN (SELECT value FROM json_each(?1))",
        [serde_json::to_string(&gone.series)?],
    )?;
    change.execute(
        "DELETE FROM folders WHERE number IN (SELECT value FROM json_each(?1))",
        [serde_json::to_string(&gone.folders)?],
    )?;
    Ok(())
}

/// Chapters still to be downloaded need their series in the library. Files that are there stay.
fn give_up_downloads(change: &Transaction<'_>) -> Result<()> {
    change.execute(
        "DELETE FROM downloads WHERE path IS NULL AND series NOT IN (SELECT id FROM online)",
        [],
    )?;
    Ok(())
}

/// Those that the copy has too. It may come from an older version of the app.
fn columns(change: &Transaction<'_>, table: &str) -> Result<Vec<String>> {
    let mut query = change.prepare(
        "SELECT name FROM pragma_table_info(?1, 'main')
         WHERE name IN (SELECT name FROM pragma_table_info(?1, 'copy'))",
    )?;
    let names = query.query_map([table], |r| r.get(0))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

/// Whether an online series is in the library.
fn has(change: &Transaction<'_>, id: &str) -> Result<bool> {
    Ok(change
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM online WHERE id = ?1)")?
        .query_row([id], |r| r.get(0))?)
}

/// Puts a series into the library, or adds the chapters that are missing there. Returns how many
/// it has then, and whether it was there before.
fn save_series(change: &Transaction<'_>, entry: &Entry, id: &str) -> Result<(usize, bool)> {
    let series = &entry.series;
    let there = has(change, id)?;
    change
        .prepare_cached(
            "INSERT OR IGNORE INTO online(id, value, added_at)
             VALUES(?1, ?2, CASE WHEN ?3 > 0 THEN ?3 ELSE unixepoch() END)",
        )?
        .execute(params![id, serde_json::to_string(series)?, entry.added_at])?;
    let old: Vec<String> = change
        .prepare_cached("SELECT id FROM chapters WHERE series = ?1 ORDER BY place")?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let new: Vec<(String, &Chapter, i64)> = series
        .chapters
        .iter()
        .zip(&entry.chapters_added_at)
        .map(|(chapter, &at)| (chapter_id(id, chapter.url()), chapter, at))
        .collect();
    let ids: Vec<&str> = new.iter().map(|(id, ..)| id.as_str()).collect();
    let order = merged(&old.iter().map(String::as_str).collect::<Vec<_>>(), &ids);
    let places: HashMap<&str, i64> = order.iter().copied().zip(0..).collect();
    let mut move_one = change.prepare_cached("UPDATE chapters SET place = ?2 WHERE id = ?1")?;
    for one in &old {
        move_one.execute(params![one, places[one.as_str()]])?;
    }
    let mut save = change.prepare_cached(
        "INSERT OR IGNORE INTO chapters(id, series, place, value, added_at)
         VALUES(?1, ?2, ?3, ?4, CASE WHEN ?5 > 0 THEN ?5 ELSE unixepoch() END)",
    )?;
    for (one, chapter, at) in &new {
        let value = serde_json::to_string(chapter)?;
        save.execute(params![one, id, places[one.as_str()], value, at])?;
    }
    Ok((order.len(), there))
}

/// Two lists in reading order as one. What only the second has follows what it follows there.
fn merged<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<&'a str> {
    let known: BTreeSet<&str> = old.iter().copied().collect();
    let mut first = Vec::new();
    let mut after: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut last = None;
    for &one in new {
        if known.contains(one) {
            last = Some(one);
        } else {
            last.map_or(&mut first, |last| after.entry(last).or_default())
                .push(one);
        }
    }
    let mut all = first;
    for &one in old {
        all.push(one);
        all.extend(after.remove(one).unwrap_or_default());
    }
    all
}

/// Stores how far each chapter was read. Whoever got further wins.
fn save_places(change: &Transaction<'_>, entry: &Entry, id: &str, before: i64) -> Result<()> {
    let mut find =
        change.prepare_cached("SELECT progress, read_at FROM books WHERE id = ?1 LIMIT 1")?;
    let mut save = change
        .prepare_cached("INSERT OR REPLACE INTO books(id, progress, read_at) VALUES(?1, ?2, ?3)")?;
    for chapter in &entry.series.chapters {
        let Some(place) = entry.places.get(chapter.url()) else {
            continue;
        };
        let one = chapter_id(id, chapter.url());
        let old: Option<(String, i64)> = find
            .query_row([&one], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let (old, old_at) = old.map_or((None, 0), |(text, at)| (Some(text), at));
        let known = old.is_some();
        let mut progress: Progress = old
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        join(&mut progress, place);
        if !known {
            let title = entry.series.manga.title();
            progress.title = format!("{title}, {}", chapter.name());
        }
        // A phone whose clock is ahead must not make this look read after the copy was made.
        let read_at = old_at.max(place.read_at.min(before - 1));
        save.execute(params![one, serde_json::to_string(&progress)?, read_at])?;
    }
    Ok(())
}

fn join(progress: &mut Progress, place: &Place) {
    if progress.finished {
        return;
    }
    if place.finished {
        progress.finished = true;
        progress.page = 0;
        progress.within = 0.0;
    } else if place.page > progress.page {
        progress.page = place.page;
        progress.within = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapters_of_two_lists_keep_their_order() {
        assert_eq!(merged(&[], &["1", "2"]), ["1", "2"]);
        assert_eq!(merged(&["2", "4"], &["1", "2", "3"]), ["1", "2", "3", "4"]);
        assert_eq!(merged(&["1", "2"], &[]), ["1", "2"]);
        // The other way around in the backup, and still nothing is lost.
        assert_eq!(merged(&["1", "2"], &["2", "x", "1"]), ["1", "2", "x"]);
    }
}
