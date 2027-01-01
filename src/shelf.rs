//! Works out which files and folders belong together as one series, from their places and names.

use crate::book::{self, natural};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// Author, series, volume and chapter, with one to spare. Also ends loops in linked folders.
const DEEPEST: usize = 5;

/// One book in a library folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The same as `Book::id` once it is opened.
    pub id: String,
    /// Names the series. Two folders with the same title are still two series.
    pub series: String,
    pub series_title: String,
    pub label: String,
    /// Changes when the file does.
    pub stamp: i64,
}

/// What a file or folder name says.
#[derive(Debug, Default, PartialEq)]
struct Name {
    series: String,
    /// "Volume 3", if there is a number.
    label: Option<String>,
}

struct Item {
    path: PathBuf,
    stamp: i64,
}

struct Folder {
    item: Item,
    books: Vec<Item>,
    pictures: bool,
    inside: Vec<Folder>,
}

impl Folder {
    fn read(path: &Path, stamp: i64, depth: usize) -> std::io::Result<Self> {
        let mut folder = Self {
            item: Item {
                path: path.to_owned(),
                stamp,
            },
            books: Vec::new(),
            pictures: false,
            inside: Vec::new(),
        };
        for entry in std::fs::read_dir(path)?.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if depth > 0
                    && !entry.file_name().to_string_lossy().starts_with('.')
                    // One locked folder should not hide the others.
                    && let Ok(inside) = Self::read(&path, stamp_of(&entry), depth - 1)
                    && !inside.is_empty()
                {
                    folder.inside.push(inside);
                }
            } else if book::is_book(&path) {
                folder.books.push(Item {
                    stamp: stamp_of(&entry),
                    path,
                });
            } else if !folder.pictures {
                folder.pictures = book::is_picture(&path.to_string_lossy());
            }
        }
        Ok(folder)
    }

    fn is_empty(&self) -> bool {
        self.books.is_empty() && self.inside.is_empty() && !self.pictures
    }

    /// Only pictures, so it is a book by itself.
    fn is_book(&self) -> bool {
        self.pictures && self.books.is_empty() && self.inside.is_empty()
    }

    fn name(&self) -> String {
        book::title(&self.item.path)
    }

    /// "Volume 3" or "Chapter 12" without a title, so it belongs to the folder around it.
    fn is_part(&self) -> bool {
        let name = parse(&self.name());
        name.series.is_empty() && name.label.is_some()
    }

    /// The books in a folder that is itself one part of a series.
    fn into_books(self) -> Vec<Item> {
        if self.books.is_empty() && !self.inside.iter().any(|f| !f.books.is_empty()) {
            // Chapters of pictures. The reader opens them as one book.
            return vec![self.item];
        }
        let inside = self.inside.into_iter().flat_map(Self::into_books);
        self.books.into_iter().chain(inside).collect()
    }
}

fn stamp_of(entry: &std::fs::DirEntry) -> i64 {
    let Ok(about) = entry.metadata() else {
        return 0;
    };
    let changed = about
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |t| t.as_millis() as i64);
    changed.wrapping_mul(31).wrapping_add(about.len() as i64)
}

/// Every book in a library folder, in reading order. Fails only if the folder itself is not there.
pub fn find(root: &Path) -> Result<Vec<Found>> {
    let folder = Folder::read(root, 0, DEEPEST)
        .with_context(|| format!("{} could not be read", root.display()))?;
    let mut found = Vec::new();
    let title = tidy(&folder.name());
    if folder.is_book() {
        add(&mut found, root, &title, vec![folder.item]);
    } else {
        // In the library folder itself, only names tell what belongs together.
        let mut loose = folder.books;
        let mut parts = Vec::new();
        for inside in folder.inside {
            if inside.is_part() {
                parts.extend(inside.into_books());
            } else if inside.is_book() {
                loose.push(inside.item);
            } else {
                place(inside, &mut found);
            }
        }
        let key = root.to_string_lossy();
        for item in loose {
            let series = parse(&book::title(&item.path)).series;
            if series.is_empty() {
                parts.push(item);
            } else {
                let key = format!("{key}|{}", series.to_lowercase());
                found.push(one(item, key, &series));
            }
        }
        add(&mut found, root, &title, parts);
    }
    found.sort_by(|a, b| natural(&a.id, &b.id));
    Ok(found)
}

fn place(folder: Folder, found: &mut Vec<Found>) {
    let title = tidy(&folder.name());
    let path = folder.item.path;
    let mut books = folder.books;
    for inside in folder.inside {
        if inside.is_book() || inside.is_part() {
            books.extend(inside.into_books());
        } else {
            place(inside, found);
        }
    }
    add(found, &path, &title, books);
}

fn add(found: &mut Vec<Found>, series: &Path, title: &str, items: Vec<Item>) {
    let key = series.to_string_lossy();
    found.extend(items.into_iter().map(|i| one(i, key.to_string(), title)));
}

fn one(item: Item, series: String, title: &str) -> Found {
    Found {
        label: label(&book::title(&item.path), title),
        id: item.path.to_string_lossy().into_owned(),
        series,
        series_title: title.to_owned(),
        stamp: item.stamp,
    }
}

/// What to call a book on the page of its series.
fn label(name: &str, series: &str) -> String {
    if let Some(label) = parse(name).label {
        return label;
    }
    let whole = tidy(name);
    let rest = whole
        .get(..series.len())
        .filter(|start| start.eq_ignore_ascii_case(series))
        .map_or("", |_| whole[series.len()..].trim_matches([' ', '-', ',']));
    if rest.is_empty() {
        whole
    } else {
        rest.to_owned()
    }
}

/// Without "[Group]" and "(Digital)", unless nothing else is left.
fn tidy(name: &str) -> String {
    let mut open = 0_usize;
    let mut kept = String::new();
    for c in name.chars() {
        match c {
            '[' | '(' | '{' => open += 1,
            ']' | ')' | '}' => {
                open = open.saturating_sub(1);
                kept.push(' ');
            }
            '_' => kept.push(' '),
            c if open == 0 => kept.push(c),
            _ => {}
        }
    }
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let kept = kept.trim_matches([' ', '-', ',']);
    if kept.is_empty() {
        name.trim().to_owned()
    } else {
        kept.to_owned()
    }
}

const VOLUME: [&str; 5] = ["volume", "vol.", "vol", "v.", "v"];
const CHAPTER: [&str; 7] = ["chapter", "chap.", "chap", "ch.", "ch", "c", "#"];

fn parse(name: &str) -> Name {
    let tidy = tidy(name);
    let words: Vec<&str> = tidy.split(' ').collect();
    let mut volume = None;
    let mut chapter = None;
    let mut split = None;
    let mut first = words.len();
    let mut at = 0;
    while at < words.len() {
        let word = words[at].trim_matches([',', '-']).to_lowercase();
        let next = words.get(at + 1).and_then(|w| number(w));
        let mut used = 0;
        for (kinds, place) in [(&VOLUME[..], &mut volume), (&CHAPTER[..], &mut chapter)] {
            if used > 0 || place.is_some() {
                continue;
            }
            for kind in kinds {
                let Some(rest) = word.strip_prefix(kind) else {
                    continue;
                };
                if let Some(n) = number(rest) {
                    (*place, used) = (Some(n), 1);
                } else if kind.len() > 1 {
                    if let Some(n) = lettered(rest) {
                        (*place, used) = (Some(n), 1);
                    } else if rest.is_empty()
                        && let Some(n) = next.clone().or_else(|| lettered(words.get(at + 1)?))
                    {
                        (*place, used) = (Some(n), 2);
                    }
                }
                if used > 0 {
                    break;
                }
            }
        }
        if used == 0 && volume.is_none() {
            volume = japanese(&word);
            used = usize::from(volume.is_some());
        }
        if used > 0 {
            first = first.min(at);
            if let Some((n, more)) = piece(&words[at + used..]) {
                (split, used) = (Some(n), used + more);
            }
        }
        at += used.max(1);
    }
    let mut label = match (volume, chapter) {
        (Some(v), Some(c)) => Some(format!("Volume {v}, chapter {c}")),
        (Some(v), None) => Some(format!("Volume {v}")),
        (None, Some(c)) => Some(format!("Chapter {c}")),
        (None, None) => None,
    };
    if let (Some(label), Some(n)) = (&mut label, split) {
        label.push_str(&format!(", part {n}"));
    }
    if label.is_none()
        && let Some(n) = words.last().and_then(|w| number(w))
        // "Blade 2020" is more likely a title than the 2020th book.
        && n.len() < 4
    {
        label = Some(format!("No. {n}"));
        first = words.len() - 1;
    }
    let series = words[..first].join(" ");
    Name {
        series: series.trim_matches([' ', '-', ',']).to_owned(),
        label,
    }
}

/// The numbers in a label, each from the first to the last one in the book.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Part {
    pub volume: Option<(f64, f64)>,
    pub chapter: Option<(f64, f64)>,
    /// Of a book that says neither.
    pub number: Option<(f64, f64)>,
}

/// Reads a label made here, such as "Volume 2, chapter 10.5" or "Volume 1-3".
pub fn part(label: &str) -> Part {
    let numbers = |text: &str| {
        let text = text.trim_end_matches(LETTERS);
        let (from, to) = text.split_once('-').unwrap_or((text, text));
        let (from, to): (f64, f64) = (from.parse().ok()?, to.parse().ok()?);
        // "3-2" is the second part of 3.
        Some((from, if to < from { from } else { to }))
    };
    let label = label
        .split_once(", part ")
        .map_or(label, |(start, _)| start);
    let mut part = Part::default();
    if let Some(rest) = label.strip_prefix("Volume ") {
        let (volume, chapter) = rest.split_once(", chapter ").unwrap_or((rest, ""));
        part.volume = numbers(volume);
        part.chapter = numbers(chapter);
    } else if let Some(rest) = label.strip_prefix("Chapter ") {
        part.chapter = numbers(rest);
    } else if let Some(rest) = label.strip_prefix("No. ") {
        part.number = numbers(rest);
    }
    part
}

/// Words in brackets that say how a book was made, and not by whom.
const NOT_NAMES: [&str; 22] = [
    "digital", "scan", "raw", "raws", "color", "colored", "colour", "coloured", "complete", "end",
    "fixed", "hd", "hq", "manga", "manhwa", "manhua", "omnibus", "oneshot", "webrip", "webtoon",
    "english", "japanese",
];

/// Whoever translated or uploaded a book, as names say it: "[Group] Title" or "Title (Group)".
pub fn translator(name: &str) -> String {
    bracketed(name, '[', ']')
        .next()
        .or_else(|| bracketed(name, '(', ')').last())
        .unwrap_or_default()
        .to_owned()
}

/// The same for a book in the library, from its own name or that of its folder.
pub fn translator_of(id: &str) -> String {
    let mut parts = id.rsplit(['/', '\\']);
    let own = parts.next().map(translator).unwrap_or_default();
    if !own.is_empty() {
        return own;
    }
    let folder = parts.next().unwrap_or_default();
    let name = bracketed(folder, '[', ']').next();
    name.unwrap_or_default().to_owned()
}

fn bracketed(name: &str, open: char, close: char) -> impl Iterator<Item = &str> {
    let parts = name.split(open).skip(1);
    let parts = parts.filter_map(move |part| Some(part.split_once(close)?.0.trim()));
    parts.filter(|name| {
        let small = name.to_lowercase();
        // Years, sizes such as "1080p", and languages such as "en".
        let word = !small.starts_with(|c: char| c.is_ascii_digit())
            || !small
                .trim_end_matches('p')
                .bytes()
                .all(|b| b.is_ascii_digit());
        word && small.chars().count() > if small.is_ascii() { 2 } else { 0 }
            && !NOT_NAMES.contains(&&small[..])
    })
}

/// The number of a chapter by its name, as sites write it: "Vol.2 Ch.10.5: The end".
pub fn chapter_number(name: &str) -> Option<f64> {
    let name = name.replace([':', '|'], " ");
    let words: Vec<String> = name.split_whitespace().map(str::to_lowercase).collect();
    let parsed = parse(&name).label.map(|label| part(&label));
    let first = |range: Option<(f64, f64)>| range.map(|(from, _)| from);
    let chapter = parsed.and_then(|part| first(part.chapter));
    let episode = || {
        words.iter().enumerate().find_map(|(at, word)| {
            let rest = ["episode", "ep.", "ep"]
                .iter()
                .find_map(|kind| word.strip_prefix(kind))?;
            let text = if rest.is_empty() {
                words.get(at + 1)?
            } else {
                rest
            };
            number(text)?.parse().ok()
        })
    };
    chapter
        .or_else(episode)
        .or_else(|| parsed.and_then(|part| first(part.number)))
}

/// "003" is "3". Also takes "1.5" and "1-3".
fn number(text: &str) -> Option<String> {
    let text = text.trim_matches([',', '-', '.']);
    let mut parts = Vec::new();
    for part in text.split('-') {
        let (whole, rest) = part.split_once('.').unwrap_or((part, ""));
        let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
        if whole.is_empty() || !digits(whole) || !digits(rest) {
            return None;
        }
        let short = whole.trim_start_matches('0');
        let short = if short.is_empty() { "0" } else { short };
        parts.push(if rest.is_empty() {
            short.to_owned()
        } else {
            format!("{short}.{rest}")
        });
    }
    Some(parts.join("-"))
}

/// What splits a chapter, as in "3a" and "3b".
const LETTERS: [char; 4] = ['a', 'b', 'c', 'd'];

/// "003a" is "3a".
fn lettered(text: &str) -> Option<String> {
    let text = text.trim_matches([',', '-', '.']).to_lowercase();
    let letter = text.chars().last().filter(|c| LETTERS.contains(c))?;
    Some(format!("{}{letter}", number(&text[..text.len() - 1])?))
}

/// The number in "part 2" or "- pt. 2", and how many words it takes.
fn piece(words: &[&str]) -> Option<(String, usize)> {
    let dash = usize::from(words.first() == Some(&"-"));
    let word = words.get(dash)?.to_lowercase();
    if !["part", "pt", "pt."].contains(&&word[..]) {
        return None;
    }
    Some((number(words.get(dash + 1)?)?, dash + 2))
}

/// "第03巻" is volume 3.
fn japanese(word: &str) -> Option<String> {
    let start = word.strip_prefix('第').unwrap_or(word);
    number(start.strip_suffix('巻')?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_numbers_again() {
        let part_of = |name| part(&parse(name).label.unwrap());
        let some = |a, b| Some((a, b));
        assert_eq!(part_of("A v03").volume, some(3.0, 3.0));
        assert_eq!(part_of("A v01-03").volume, some(1.0, 3.0));
        let both = part_of("A v2 ch10.5");
        assert_eq!(
            (both.volume, both.chapter),
            (some(2.0, 2.0), some(10.5, 10.5))
        );
        assert_eq!(part_of("A 012").number, some(12.0, 12.0));
        for name in ["A ch3a", "A ch 3 part 2", "A ch3-2"] {
            assert_eq!(part_of(name).chapter, some(3.0, 3.0), "{name}");
        }
        assert_eq!(part("Volume of essays"), Part::default());
    }

    #[test]
    fn names_are_understood() {
        for (name, series, label) in [
            (
                "One Piece v001 (2003) (Digital) [Group]",
                "One Piece",
                "Volume 1",
            ),
            ("Berserk - Volume 03", "Berserk", "Volume 3"),
            ("Vol. 12", "", "Volume 12"),
            (
                "Monster Vol 2 Ch 010.5",
                "Monster",
                "Volume 2, chapter 10.5",
            ),
            ("[Group] Title_c012", "Title", "Chapter 12"),
            ("chapter3.1", "", "Chapter 3.1"),
            ("Title Chapter 003a", "Title", "Chapter 3a"),
            ("Title ch3B", "Title", "Chapter 3b"),
            (
                "Title Chapter 3 - Part 2 The End",
                "Title",
                "Chapter 3, part 2",
            ),
            ("Title v2 c3 pt. 1", "Title", "Volume 2, chapter 3, part 1"),
            ("JoJo Part 4 v02", "JoJo Part 4", "Volume 2"),
            ("Title Chapter 3 Part of It", "Title", "Chapter 3"),
            ("Akira 04", "Akira", "No. 4"),
            ("007", "", "No. 7"),
            ("Dr. Stone v1-3", "Dr. Stone", "Volume 1-3"),
            ("星見行き 第03巻", "星見行き", "Volume 3"),
        ] {
            let parsed = parse(name);
            assert_eq!(parsed.series, series, "{name}");
            assert_eq!(parsed.label.as_deref(), Some(label), "{name}");
        }
        for name in ["Blade 2020", "Vinland Saga", "V for Vendetta", "Chobits"] {
            let parsed = parse(name);
            assert_eq!((parsed.series.as_str(), parsed.label), (name, None));
        }
        assert_eq!(label("Berserk Deluxe", "Berserk"), "Deluxe");
        assert_eq!(label("Berserk", "Berserk"), "Berserk");
        assert_eq!(label("星見", "Hoshimi"), "星見");
    }

    fn found(files: &[&str]) -> Vec<(String, String)> {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("Manga");
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        let found = find(&root).unwrap();
        found
            .into_iter()
            .map(|f| (f.series_title, f.label))
            .collect()
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn translators_stand_in_brackets() {
        for (name, by) in [
            ("[Some Group] Title c012", "Some Group"),
            ("Chapter5 [Some Group]", "Some Group"),
            ("One Piece v001 (2003) (Digital) (Empire-HD)", "Empire-HD"),
            ("One Piece v001 (2003) (Digital) [Group]", "Group"),
            ("Title (Official) [1080p] [en] v2 (f)", "Official"),
            ("Title (2003)", ""),
            ("Title [", ""),
            ("Title v1", ""),
        ] {
            assert_eq!(translator(name), by, "{name}");
        }
    }

    #[test]
    fn chapters_are_numbered_by_their_names() {
        for (name, number) in [
            ("Vol.2 Ch.10.5: The end", Some(10.5)),
            ("Chapter 3 - Again", Some(3.0)),
            ("Season 2 Episode 7", Some(7.0)),
            ("Ep. 12 - Rain", Some(12.0)),
            ("012", Some(12.0)),
            ("#4", Some(4.0)),
            ("Prologue", None),
            ("Volume 3", None),
        ] {
            assert_eq!(chapter_number(name), number, "{name}");
        }
    }

    #[test]
    fn a_folder_is_a_series() {
        assert_eq!(
            found(&[
                "Akira/Akira v10.cbz",
                "Akira/Akira v2.cbz",
                "Akira/cover.jpg",
                "Urasawa/Monster/Volume 1/Chapter 1.cbz",
                "Urasawa/Monster/Volume 1/Chapter 2.cbz",
                "Urasawa/Pluto/Volume 1/ch 1/1.jpg",
                "Urasawa/Pluto/Volume 1/ch 2/1.jpg",
                "Yotsuba/Volume 1/1.jpg",
                "Yotsuba/Volume 2/1.jpg",
                "Notes/readme.txt",
            ]),
            pairs(&[
                ("Akira", "Volume 2"),
                ("Akira", "Volume 10"),
                ("Monster", "Chapter 1"),
                ("Monster", "Chapter 2"),
                ("Pluto", "Volume 1"),
                ("Yotsuba", "Volume 1"),
                ("Yotsuba", "Volume 2"),
            ])
        );
    }

    #[test]
    fn loose_books_are_grouped_by_name() {
        assert_eq!(
            found(&[
                "Dorohedoro v01.cbz",
                "dorohedoro v02.cbr",
                "One Shot.pdf",
                "Pictures/1.png",
            ]),
            pairs(&[
                ("Dorohedoro", "Volume 1"),
                ("dorohedoro", "Volume 2"),
                ("One Shot", "One Shot"),
                ("Pictures", "Pictures"),
            ])
        );
    }

    #[test]
    fn a_series_can_be_added_by_itself() {
        assert_eq!(
            found(&["Volume 1.cbz", "Volume 2.cbz"]),
            pairs(&[("Manga", "Volume 1"), ("Manga", "Volume 2")])
        );
        assert_eq!(found(&["1.jpg", "2.jpg"]), pairs(&[("Manga", "Manga")]));
        assert_eq!(
            found(&["Volume 1/1.jpg", "Volume 2/1.jpg"]),
            pairs(&[("Manga", "Volume 1"), ("Manga", "Volume 2")])
        );
    }
}
