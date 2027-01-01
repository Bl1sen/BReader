//! Finds volumes that are missing, and books that are there twice. It only reports them.

use crate::{
    library::{Library, ONLINE, Series},
    search::fold,
    shelf::{Part, part},
    store::Settings,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Numbers from here on are years.
const YEARS: u32 = 1900;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Volume,
    Chapter,
    /// The names do not say which of the two.
    Book,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    /// Names it among those that are hidden, together with the missing numbers.
    pub key: String,
    /// Places in the library. Several if the same series lies in several folders.
    pub series: Vec<usize>,
    pub unit: Unit,
    /// Each from the first to the last missing one.
    pub missing: Vec<(u32, u32)>,
    pub have: usize,
    /// How many there should be.
    pub all: usize,
}

impl Gap {
    /// What was hidden of this. What goes missing later is not.
    fn hidden(&self, hidden: &BTreeSet<String>) -> BTreeSet<u32> {
        hidden
            .range(self.key.clone()..)
            .map_while(|key| key.strip_prefix(&self.key))
            .flat_map(numbers)
            .collect()
    }

    /// The missing ones, or else only those of them that are hidden.
    fn part(&self, hidden: &BTreeSet<String>, put_away: bool) -> Option<Self> {
        let known = self.hidden(hidden);
        let all = self.missing.iter().flat_map(|&(from, to)| from..=to);
        let missing = joined(all.filter(|n| known.contains(n) == put_away));
        (!missing.is_empty()).then(|| Self {
            missing,
            ..self.clone()
        })
    }

    pub fn hide(&self, hidden: &mut BTreeSet<String>) {
        hidden.insert(format!("{}{}", self.key, ranges(&self.missing)));
    }

    pub fn show_again(&self, hidden: &mut BTreeSet<String>) {
        hidden.retain(|key| !key.starts_with(&self.key));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Copies {
    pub key: String,
    /// Places of series and volume in the library.
    pub books: Vec<(usize, usize)>,
    /// They have the same size to the byte, and are not only named alike.
    pub same: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Findings {
    pub gaps: Vec<Gap>,
    pub copies: Vec<Copies>,
}

impl Copies {
    /// Also if some of the books that were ignored together are gone by now.
    fn is_ignored(&self, ignored: &BTreeSet<String>) -> bool {
        let books = |key: &str| key.split('|').map(str::to_owned).collect::<BTreeSet<_>>();
        ignored.contains(&self.key) || {
            let mine = books(&self.key);
            let mut known = ignored.iter().filter(|key| key.starts_with("copies|"));
            known.any(|key| mine.is_subset(&books(key)))
        }
    }
}

impl Findings {
    /// Those that are hidden, or else those that are not. Never what is ignored.
    pub fn only(&self, settings: &Settings, put_away: bool) -> Self {
        let (hidden, ignored) = (&settings.hidden, &settings.ignored);
        let gaps = self.gaps.iter().filter(|gap| !ignored.contains(&gap.key));
        let copies = self.copies.iter().filter(|c| !c.is_ignored(ignored));
        Self {
            gaps: gaps.filter_map(|gap| gap.part(hidden, put_away)).collect(),
            copies: copies
                .filter(|c| hidden.contains(&c.key) == put_away)
                .cloned()
                .collect(),
        }
    }

    pub fn count(&self) -> usize {
        self.gaps.len() + self.copies.len()
    }
}

/// Marks the series that miss something which is neither hidden nor ignored.
pub fn mark(library: &mut Library, settings: &Settings) {
    for series in &mut library.series {
        series.gaps = false;
    }
    for gap in library.findings.only(settings, false).gaps {
        for at in gap.series {
            library.series[at].gaps = true;
        }
    }
}

pub fn look(library: &Library) -> Findings {
    let groups = groups(&library.series);
    Findings {
        gaps: groups
            .iter()
            .flat_map(|group| gaps(library, group))
            .collect(),
        copies: copies(library, &groups),
    }
}

/// Series that are the same one, by what they were looked up as, or else by their titles.
fn groups(series: &[Series]) -> Vec<Vec<usize>> {
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (at, one) in series.iter().enumerate() {
        if one.folder == ONLINE {
            continue;
        }
        let name = match one.about.number {
            Some(number) => format!("#{number}"),
            None => fold(&one.title),
        };
        let group = *places.entry(name).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group].push(at);
    }
    groups
}

/// The whole numbers that the books have.
fn whole_numbers(books: impl Iterator<Item = Option<(f64, f64)>>) -> BTreeSet<u32> {
    let mut all = BTreeSet::new();
    // What follows the point, by the number before it.
    let mut pieces: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for (from, to) in books.flatten() {
        for end in [from, to] {
            let rest = (end.fract() * 1000.0).round() as u32;
            if rest > 0 {
                pieces.entry(end as u32).or_default().insert(rest);
            }
        }
        let (from, last) = (from.ceil() as u32, to.floor() as u32);
        all.extend(from..=last.min(from.saturating_add(YEARS)));
    }
    // 3.1 and 3.2 are 3 in two files. 10.5 alone is an extra, and neither 10 nor 11.
    let split = |rest: &BTreeSet<u32>| rest.len() > 1 || rest.contains(&100) || rest.contains(&10);
    all.extend(pieces.iter().filter(|(_, r)| split(r)).map(|(n, _)| *n));
    all.retain(|n| *n < YEARS);
    all
}

fn gaps(library: &Library, group: &[usize]) -> Vec<Gap> {
    let books = group.iter().flat_map(|&at| &library.series[at].volumes);
    let parts: Vec<Part> = books.map(|volume| part(&volume.label)).collect();
    let whole = parts
        .iter()
        .any(|p| p.volume.is_some() && p.chapter.is_none());
    let volumes = whole_numbers(parts.iter().map(|p| p.volume));
    let chapters = whole_numbers(parts.iter().map(|p| p.chapter));
    let numbers = whole_numbers(parts.iter().map(|p| p.number));
    let about = |of: fn(&Series) -> Option<u32>| {
        let known = group.iter().filter_map(|&at| of(&library.series[at]));
        known.max().filter(|n| *n < YEARS)
    };
    let all_volumes = about(|s| s.about.volumes).filter(|_| whole);
    let all_chapters = about(|s| s.about.chapters).filter(|_| volumes.is_empty());
    // Chapters often only go on from where the volumes end.
    let first = if whole {
        chapters.first().copied().unwrap_or(1)
    } else {
        1
    };
    let mut found = vec![
        gap(Unit::Volume, &volumes, 1, all_volumes),
        gap(Unit::Chapter, &chapters, first, all_chapters),
    ];
    if volumes.is_empty() && chapters.is_empty() {
        found.push(gap(Unit::Book, &numbers, 1, None));
    }
    let mut found: Vec<Gap> = found.into_iter().flatten().collect();
    for gap in &mut found {
        gap.series = group.to_vec();
        let key = &library.series[group[0]].key;
        gap.key = format!("gap|{key}|{:?}|", gap.unit);
    }
    found
}

fn gap(unit: Unit, have: &BTreeSet<u32>, first: u32, all: Option<u32>) -> Option<Gap> {
    let last = (*have.last()?).max(all.unwrap_or(0));
    let missing = joined((first..=last).filter(|n| !have.contains(n)));
    // Number 0 is an extra.
    let have = have.iter().filter(|n| **n >= first.max(1)).count();
    (!missing.is_empty()).then(|| Gap {
        key: String::new(),
        series: Vec::new(),
        unit,
        have,
        all: (last - first + 1) as usize,
        missing,
    })
}

fn joined(numbers: impl Iterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut all: Vec<(u32, u32)> = Vec::new();
    for n in numbers {
        match all.last_mut() {
            Some((_, to)) if *to + 1 == n => *to = n,
            _ => all.push((n, n)),
        }
    }
    all
}

/// The numbers in what `ranges` wrote.
fn numbers(text: &str) -> impl Iterator<Item = u32> {
    text.split(", ").flat_map(|range| {
        let (from, to) = range.split_once('–').unwrap_or((range, range));
        let (from, to) = (from.parse().unwrap_or(1), to.parse().unwrap_or(0));
        from..=to.min(YEARS)
    })
}

/// "4, 7–9"
pub fn ranges(numbers: &[(u32, u32)]) -> String {
    let all: Vec<String> = numbers
        .iter()
        .map(|&(from, to)| match to - from {
            0 => from.to_string(),
            1 => format!("{from}, {to}"),
            _ => format!("{from}–{to}"),
        })
        .collect();
    all.join(", ")
}

fn copies(library: &Library, groups: &[Vec<usize>]) -> Vec<Copies> {
    let mut all: Vec<Copies> = Vec::new();
    let mut taken: HashMap<(usize, usize), usize> = HashMap::new();
    // The same size to the byte and as many pages, whatever the names.
    let mut by_size: BTreeMap<(u64, usize), Vec<(usize, usize)>> = BTreeMap::new();
    for &at in groups.iter().flatten() {
        for (v, volume) in library.series[at].volumes.iter().enumerate() {
            if let (Some(size), Some(pages)) = (volume.size.filter(|s| *s > 0), volume.pages) {
                by_size.entry((size, pages)).or_default().push((at, v));
            }
        }
    }
    for books in by_size.into_values().filter(|books| books.len() > 1) {
        for &book in &books {
            taken.insert(book, all.len());
        }
        all.push(Copies {
            key: String::new(),
            books,
            same: true,
        });
    }
    // The same part of the same series.
    for group in groups {
        let mut parts: Vec<Vec<(usize, usize)>> = Vec::new();
        let mut places: HashMap<&str, usize> = HashMap::new();
        for &at in group {
            for (v, volume) in library.series[at].volumes.iter().enumerate() {
                let part = part(&volume.label);
                if part == Part::default() && group.len() == 1 {
                    continue;
                }
                let place = *places.entry(&volume.label).or_insert_with(|| {
                    parts.push(Vec::new());
                    parts.len() - 1
                });
                parts[place].push((at, v));
            }
        }
        for books in parts.into_iter().filter(|books| books.len() > 1) {
            let first = library.series[books[0].0].volumes[books[0].1].pages;
            // Two folders called "Extras" may hold something else.
            let alike = |&(s, v): &(usize, usize)| {
                let pages = library.series[s].volumes[v].pages;
                s == books[0].0
                    || first
                        .zip(pages)
                        .is_some_and(|(a, b)| a.abs_diff(b) * 10 <= a.max(b))
            };
            let books: Vec<_> = books.iter().copied().filter(alike).collect();
            if books.len() < 2 {
                continue;
            }
            if let Some(&known) = books.iter().find_map(|book| taken.get(book)) {
                for book in books {
                    if !all[known].books.contains(&book) {
                        all[known].books.push(book);
                        all[known].same = false;
                    }
                }
            } else {
                all.push(Copies {
                    key: String::new(),
                    books,
                    same: false,
                });
            }
        }
    }
    for copies in &mut all {
        copies.books.sort_unstable();
        let ids = copies
            .books
            .iter()
            .map(|&(s, v)| &library.series[s].volumes[v].id[..]);
        copies.key = format!("copies|{}", ids.collect::<Vec<_>>().join("|"));
    }
    all.sort_by(|a, b| a.books.cmp(&b.books));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{about::About, store::Volume};

    fn series(title: &str, folder: i64, books: &[(&str, u64)]) -> Series {
        let volumes = books
            .iter()
            .map(|&(label, size)| Volume {
                id: format!("{folder}/{title}/{label}/{size}"),
                label: label.into(),
                added_at: 0,
                pages: Some(100),
                accent: None,
                size: Some(size),
                problem: None,
                progress: None,
                read_at: 0,
                translator: String::new(),
            })
            .collect();
        Series::new(format!("{folder}/{title}"), title.into(), folder, volumes)
    }

    fn library(series: Vec<Series>) -> Library {
        let mut library = Library::default();
        library.series.extend(series);
        library
    }

    fn missing(series: Vec<Series>) -> Vec<(Unit, String, usize, usize)> {
        let gaps = look(&library(series)).gaps.into_iter();
        gaps.map(|g| (g.unit, ranges(&g.missing), g.have, g.all))
            .collect()
    }

    #[test]
    fn gaps_are_found() {
        let one = |labels: &[&str]| {
            let books: Vec<_> = (1..).zip(labels).map(|(n, l)| (*l, n)).collect();
            series("A", 1, &books)
        };
        assert!(missing(vec![one(&["Volume 1", "Volume 2"])]).is_empty());
        assert_eq!(
            missing(vec![one(&[
                "Volume 1-2",
                "Volume 4",
                "Volume 4.5",
                "Volume 9"
            ])]),
            [(Unit::Volume, "3, 5–8".into(), 4, 9)]
        );
        // Chapters that go on after the volumes.
        assert_eq!(
            missing(vec![one(&["Volume 1", "Chapter 8", "Chapter 10"])]),
            [(Unit::Chapter, "9".into(), 2, 3)]
        );
        assert_eq!(
            missing(vec![one(&["No. 2", "No. 3"])]),
            [(Unit::Book, "1".into(), 2, 3)]
        );
        // Split into parts, which are all there or not.
        let split = [
            "Chapter 1",
            "Chapter 2a",
            "Chapter 2b",
            "Chapter 3.1",
            "Chapter 3.2",
            "Chapter 4-1",
            "Chapter 4-2",
            "Chapter 5, part 1",
            "Chapter 6.5",
            "Chapter 7.2",
            "Chapter 7.3",
            "Chapter 8",
        ];
        assert_eq!(
            missing(vec![one(&split)]),
            [(Unit::Chapter, "6".into(), 7, 8)]
        );
        assert!(look(&library(vec![one(&split)])).copies.is_empty());
        // Years, and books without numbers.
        assert!(missing(vec![one(&["Volume 2019", "Deluxe"])]).is_empty());

        let mut known = one(&["Volume 1", "Volume 2"]);
        known.about = About {
            volumes: Some(5),
            chapters: Some(40),
            ..Default::default()
        };
        assert_eq!(missing(vec![known]), [(Unit::Volume, "3–5".into(), 2, 5)]);
        // Two folders complete each other.
        let first = series("Blue Sea", 1, &[("Volume 1", 1)]);
        let second = series("blue sea!", 2, &[("Volume 2", 2)]);
        assert!(missing(vec![first, second]).is_empty());
    }

    fn with(labels: &[&str]) -> Library {
        let books: Vec<_> = (1..).zip(labels).map(|(n, l)| (*l, n)).collect();
        let mut library = library(vec![series("A", 1, &books)]);
        library.findings = look(&library);
        library
    }

    fn shown(library: &Library, settings: &Settings, put_away: bool) -> Vec<String> {
        let found = library.findings.only(settings, put_away);
        found.gaps.iter().map(|g| ranges(&g.missing)).collect()
    }

    #[test]
    fn what_is_hidden_stays_away_until_more_is_missing() {
        let mut settings = Settings::default();
        let mut first = with(&["Volume 1", "Volume 3", "Volume 6"]);
        mark(&mut first, &settings);
        assert!(first.series[0].gaps);
        first.findings.only(&settings, false).gaps[0].hide(&mut settings.hidden);
        mark(&mut first, &settings);
        assert!(!first.series[0].gaps);
        assert!(shown(&first, &settings, false).is_empty());
        assert_eq!(shown(&first, &settings, true), ["2, 4, 5"]);

        // One was found, and another one went missing.
        let later = with(&["Volume 1", "Volume 2", "Volume 3", "Volume 6", "Volume 8"]);
        assert_eq!(shown(&later, &settings, false), ["7"]);
        later.findings.only(&settings, false).gaps[0].hide(&mut settings.hidden);
        assert!(shown(&later, &settings, false).is_empty());
        later.findings.gaps[0].show_again(&mut settings.hidden);
        assert!(settings.hidden.is_empty());
        assert_eq!(shown(&later, &settings, false), ["4, 5, 7"]);
    }

    #[test]
    fn what_is_ignored_is_gone_for_good() {
        let mut settings = Settings::default();
        let first = with(&["Volume 1", "Volume 3"]);
        settings.ignored.insert(first.findings.gaps[0].key.clone());
        let later = with(&["Volume 1", "Volume 3", "Volume 8"]);
        for library in [first, later] {
            for put_away in [false, true] {
                assert!(shown(&library, &settings, put_away).is_empty());
            }
        }

        let copies = |sizes: &[u64]| {
            let books: Vec<_> = sizes.iter().map(|size| ("Volume 1", *size)).collect();
            look(&library(vec![series("A", 1, &books)]))
        };
        settings
            .ignored
            .insert(copies(&[1, 2, 3]).copies[0].key.clone());
        assert_eq!(copies(&[1, 2, 3]).only(&settings, false).count(), 0);
        assert_eq!(copies(&[1, 3]).only(&settings, false).count(), 0);
        assert_eq!(copies(&[1, 4]).only(&settings, false).count(), 1);
    }

    #[test]
    fn copies_are_found() {
        let found = |series| -> Vec<(Vec<(usize, usize)>, bool)> {
            let copies = look(&library(series)).copies.into_iter();
            copies.map(|c| (c.books, c.same)).collect()
        };
        let a = series(
            "A",
            1,
            &[("Volume 1", 10), ("Volume 1", 11), ("Volume 2", 12)],
        );
        assert_eq!(found(vec![a.clone()]), [(vec![(0, 0), (0, 1)], false)]);
        // Under another name, and together with the two above.
        let b = series("B", 1, &[("Scan", 11), ("Other", 99)]);
        assert_eq!(found(vec![a, b]), [(vec![(0, 0), (0, 1), (1, 0)], false)]);
        // Of the same name, but much shorter.
        let extras = series("Extras", 1, &[("Volume 1", 1)]);
        let mut others = series("Extras", 2, &[("Volume 1", 2)]);
        assert_eq!(found(vec![extras.clone(), others.clone()]).len(), 1);
        others.volumes[0].pages = Some(20);
        assert!(found(vec![extras, others]).is_empty());
    }
}
