//! Moving a series from one source to another, with what was read and bookmarked in it.

use super::Series;
use crate::store::Progress;
use std::collections::HashMap;

/// What goes over to the chapters of the series at its new source.
#[derive(Debug, Default, PartialEq)]
pub struct Carried {
    /// Progress by the new chapters' ids, and when they were read, in milliseconds since 1970.
    pub progress: Vec<(String, Progress, i64)>,
    /// Bookmark notes by the new chapters' ids.
    pub bookmarks: Vec<(String, String)>,
}

/// What of `old` goes over to `new`: each chapter of `new` gets what was known of a chapter of
/// `old` with the same number, or with the same name if neither has a number. Of several old ones,
/// one read to its end, then the one read last, goes over. `progress` is by chapter id, as the
/// library has it, and `bookmarks` by chapter id in small letters.
pub fn carry(
    old: &Series,
    new: &Series,
    progress: &HashMap<String, (Progress, i64)>,
    bookmarks: &HashMap<String, String>,
) -> Carried {
    let mut best: HashMap<String, &(Progress, i64)> = HashMap::new();
    let mut marked: HashMap<String, &String> = HashMap::new();
    for chapter in &old.chapters {
        let id = old.chapter_id(chapter);
        let key = key(chapter);
        if let Some(read) = progress.get(&id) {
            let better =
                |known: &&(Progress, i64)| (read.0.finished, read.1) > (known.0.finished, known.1);
            if best.get(&key).is_none_or(better) {
                best.insert(key.clone(), read);
            }
        }
        if let Some(note) = bookmarks.get(&id.to_lowercase()) {
            marked.entry(key).or_insert(note);
        }
    }
    let mut carried = Carried::default();
    for chapter in &new.chapters {
        let (id, key) = (new.chapter_id(chapter), key(chapter));
        if let Some((progress, read_at)) = best.remove(&key) {
            carried
                .progress
                .push((id.clone(), progress.clone(), *read_at));
        }
        if let Some(note) = marked.remove(&key) {
            carried.bookmarks.push((id, note.clone()));
        }
    }
    carried
}

/// What makes chapters of two sources the same: their number, or else their name.
fn key(chapter: &super::Chapter) -> String {
    match chapter.number() {
        Some(number) => format!("{number}"),
        None => format!("name:{}", chapter.name().trim().to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::{Chapter, Manga};
    use serde_json::json;

    fn series(source: &str, chapters: &[(Option<f64>, &str)]) -> Series {
        let chapter = |(at, (number, name)): (usize, &(Option<f64>, &str))| {
            let mut json = json!({"url": format!("/{source}/{at}"), "name": name});
            if let Some(number) = number {
                json["chapterNumber"] = json!(number);
            }
            Chapter(json)
        };
        Series {
            source: source.into(),
            site: source.into(),
            manga: Manga(json!({"url": "/m", "title": "Some"})),
            chapters: chapters.iter().enumerate().map(chapter).collect(),
        }
    }

    #[test]
    fn what_was_read_goes_to_chapters_of_the_same_number() {
        let old = series(
            "a",
            &[
                (Some(1.0), "One"),
                (Some(2.0), "Two"),
                (Some(2.0), "Two again"),
                (None, "Extra"),
            ],
        );
        let new = series(
            "b",
            &[
                (Some(1.0), "Ch 1"),
                (Some(2.0), "Ch 2"),
                (Some(3.0), "Ch 3"),
                (None, "extra"),
            ],
        );
        let id = |s: &Series, at: usize| s.chapter_id(&s.chapters[at]);
        let read = |finished: bool, page: usize| Progress {
            finished,
            page,
            pages: 10,
            ..Default::default()
        };
        let progress = HashMap::from([
            (id(&old, 0), (read(true, 9), 100)),
            (id(&old, 1), (read(false, 3), 300)),
            (id(&old, 2), (read(true, 9), 200)),
            (id(&old, 3), (read(false, 1), 50)),
        ]);
        let bookmarks = HashMap::from([(id(&old, 0).to_lowercase(), "good".to_owned())]);
        let carried = carry(&old, &new, &progress, &bookmarks);
        assert_eq!(
            carried.progress,
            [
                (id(&new, 0), read(true, 9), 100),
                // The one read to its end wins.
                (id(&new, 1), read(true, 9), 200),
                (id(&new, 3), read(false, 1), 50),
            ]
        );
        assert_eq!(carried.bookmarks, [(id(&new, 0), "good".to_owned())]);
    }
}
