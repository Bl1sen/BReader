//! Backups of Mihon, and of the apps that share its format: gzipped Protocol Buffers.

use crate::{
    online::{Chapter, Manga, Series},
    proto::{self, Fields, bytes_of, every, fields, number, numbers, text},
};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
    path::Path,
};

/// Unpacked. Ten thousand series stay far below this.
const LARGEST: u64 = 1 << 30;
/// What Mihon calls the files on the phone itself.
const LOCAL: &str = "0";

/// How far a chapter was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub finished: bool,
    /// Counted from 0.
    pub page: usize,
    /// In milliseconds since 1970, or 0.
    pub read_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// With its chapters in reading order.
    pub series: Series,
    /// Otherwise it was only read, and is not in the library.
    pub kept: bool,
    /// In seconds since 1970, or 0. First the series, then each of its chapters.
    pub added_at: i64,
    pub chapters_added_at: Vec<i64>,
    /// For each chapter that was begun, by its address.
    pub places: HashMap<String, Place>,
    /// Places in `Backup::categories`.
    pub categories: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Backup {
    pub entries: Vec<Entry>,
    /// Names, in the order they are shown.
    pub categories: Vec<String>,
    /// Series made of files on the phone, which are not in the backup.
    pub local: usize,
}

/// A source, and how many series need it.
#[derive(Clone, Debug, PartialEq)]
pub struct Needed {
    pub id: String,
    pub name: String,
    pub series: usize,
}

impl Backup {
    /// How many series would come into the library.
    pub fn kept(&self) -> usize {
        self.entries.iter().filter(|e| e.kept).count()
    }

    pub fn needed(&self) -> Vec<Needed> {
        let kept = self.entries.iter().filter(|e| e.kept);
        needed(kept.map(|e| &e.series))
    }
}

/// The sources of these series, those of the most series first.
pub fn needed<'a>(series: impl Iterator<Item = &'a Series>) -> Vec<Needed> {
    let mut all: BTreeMap<&str, Needed> = BTreeMap::new();
    for one in series {
        let source = all.entry(&one.source).or_insert_with(|| Needed {
            id: one.source.clone(),
            name: one.site.clone(),
            series: 0,
        });
        source.series += 1;
    }
    let mut all: Vec<Needed> = all.into_values().collect();
    all.sort_by_cached_key(|s| (std::cmp::Reverse(s.series), s.name.to_lowercase()));
    all
}

/// Whether the name of a file is that of a backup.
pub fn is_backup(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.to_lowercase();
    name.ends_with(".tachibk") || name.ends_with(".proto.gz")
}

pub fn open(path: &Path) -> Result<Backup> {
    let bytes =
        std::fs::read(path).with_context(|| format!("{} cannot be read", path.display()))?;
    read(&bytes)
}

pub fn read(bytes: &[u8]) -> Result<Backup> {
    const WRONG: &str = "This is not a backup from Mihon";
    let mut unpacked = Vec::new();
    let bytes = if bytes.starts_with(b"\x1f\x8b") {
        let all = flate2::read::GzDecoder::new(bytes);
        all.take(LARGEST + 1)
            .read_to_end(&mut unpacked)
            .context("This backup is damaged")?;
        if unpacked.len() as u64 > LARGEST {
            bail!("This backup is too large");
        }
        &unpacked[..]
    } else {
        bytes
    };
    if bytes.starts_with(b"{") {
        bail!("This is a backup of the old kind. Restore it in Mihon, and make a new one there");
    }
    let all = fields(bytes).context(WRONG)?;

    // Series name their categories by the order of these.
    let mut categories: Vec<(u64, String)> = every(&all, 2)
        .map(|one| fields(one).context(WRONG))
        .map(|one| one.map(|one| (number(&one, 2), text(&one, 1))))
        .collect::<Result<_>>()?;
    categories.retain(|(_, name)| !name.is_empty());
    categories.sort_by_key(|(order, _)| *order);
    let places: HashMap<u64, usize> = categories
        .iter()
        .enumerate()
        .map(|(at, (order, _))| (*order, at))
        .collect();
    let sites: HashMap<String, String> = every(&all, 101)
        .filter_map(fields)
        .map(|one| (source(number(&one, 2)), text(&one, 1)))
        .collect();

    let mut backup = Backup {
        categories: categories.into_iter().map(|(_, name)| name).collect(),
        ..Default::default()
    };
    let mut seen = HashSet::new();
    for one in every(&all, 1) {
        let mut entry = entry(&fields(one).context(WRONG)?, &places).context(WRONG)?;
        let series = &mut entry.series;
        if series.source == LOCAL {
            backup.local += usize::from(entry.kept);
            continue;
        }
        if series.manga.url().is_empty() || !seen.insert(series.id()) {
            continue;
        }
        series.site = match sites.get(&series.source) {
            Some(name) if !name.is_empty() => name.clone(),
            _ => format!("Source {}", series.source),
        };
        backup.entries.push(entry);
    }
    if backup.entries.is_empty() && backup.categories.is_empty() && backup.local == 0 {
        bail!("There is no manga in this backup");
    }
    Ok(backup)
}

/// Extensions write their numbers with a sign.
fn source(number: u64) -> String {
    (number as i64).to_string()
}

/// Chapter 10.1 stays that, and does not become 10.100000381.
fn short(number: f32) -> f64 {
    number.to_string().parse().unwrap_or(0.0)
}

/// Addresses are kept exactly as the source gave them.
fn raw(fields: &Fields<'_>, wanted: u64) -> String {
    String::from_utf8_lossy(bytes_of(fields, wanted).unwrap_or_default()).into_owned()
}

fn entry(one: &Fields<'_>, categories: &HashMap<u64, usize>) -> Option<Entry> {
    let genres: Vec<_> = every(one, 7).map(String::from_utf8_lossy).collect();
    let manga = json!({
        "url": raw(one, 2),
        "title": text(one, 3),
        "artist": text(one, 4),
        "author": text(one, 5),
        "description": text(one, 6),
        "genre": genres.join(", "),
        "status": number(one, 8),
        "thumbnailUrl": text(one, 9),
    });
    let mut read_at: HashMap<String, i64> = HashMap::new();
    // Old versions counted the same fields from 0.
    for (list, first) in [(104, 1), (102, 0)] {
        for one in every(one, list) {
            let one = fields(one)?;
            let at = read_at.entry(raw(&one, first)).or_default();
            *at = (*at).max(number(&one, first + 1) as i64);
        }
    }

    struct Found {
        /// Places on the site, which shows the newest one first.
        order: i32,
        chapter: Chapter,
        added_at: i64,
    }
    let mut found = Vec::new();
    let mut places = HashMap::new();
    let mut seen = HashSet::new();
    for one in every(one, 16) {
        let one = fields(one)?;
        let url = raw(&one, 1);
        if url.is_empty() || !seen.insert(url.clone()) {
            continue;
        }
        let place = Place {
            finished: number(&one, 4) != 0,
            page: usize::try_from(number(&one, 6) as i64).unwrap_or(0),
            read_at: read_at.get(&url).copied().unwrap_or(0).max(0),
        };
        if place != Place::default() {
            places.insert(url.clone(), place);
        }
        found.push(Found {
            order: number(&one, 10) as i32,
            added_at: number(&one, 7) as i64 / 1000,
            chapter: Chapter(json!({
                "url": url,
                "name": text(&one, 2),
                "scanlator": Some(text(&one, 3)).filter(|name| !name.is_empty()),
                "dateUpload": number(&one, 8) as i64,
                "chapterNumber": short(proto::float(&one, 9).unwrap_or(0.0)),
            })),
        });
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.order));
    Some(Entry {
        // It is only written when it is not so.
        kept: one.iter().all(|f| f.0 != 100) || number(one, 100) != 0,
        added_at: number(one, 13) as i64 / 1000,
        chapters_added_at: found.iter().map(|f| f.added_at).collect(),
        places,
        categories: numbers(one, 17)
            .iter()
            .filter_map(|order| categories.get(order).copied())
            .collect(),
        series: Series {
            source: source(number(one, 1)),
            site: String::new(),
            manga: Manga(manga),
            chapters: found.into_iter().map(|f| f.chapter).collect(),
        },
    })
}
