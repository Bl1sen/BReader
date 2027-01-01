//! The library: series made of volumes, and the thread that keeps them up to date with the disk.

use crate::{
    about::About,
    book::{self, natural},
    covers::{self, Covers},
    finder::{self, Findings},
    online,
    search::Words,
    shelf,
    store::{Details, Looked, Progress, Settings, Sort, Stars, Status, Store, Volume},
};
use anyhow::Result;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

/// The window hears about found covers at most this often.
const TELL_EVERY: Duration = Duration::from_millis(700);
/// Stands for the internet among the numbers of the folders, which begin at 1.
pub const ONLINE: i64 = 0;
/// Books under "Continue reading".
const GOING: usize = 3;
/// Books looked through for those.
const RECENT: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Unread,
    Reading,
    Finished,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub key: String,
    pub title: String,
    pub folder: i64,
    /// In reading order, never empty.
    pub volumes: Vec<Volume>,
    /// Where it comes from, if not from a folder. Its chapters are the volumes.
    pub online: Option<Arc<online::Series>>,
    /// From its files, and then from where it was looked up.
    pub about: About,
    pub looked: Option<Looked>,
    /// Your own rating, if there is one. It can be 0 stars.
    pub stars: Option<Stars>,
    /// What you mean to do with it, if you said so.
    pub status: Option<Status>,
    /// Your own note on it, or nothing.
    pub note: String,
    /// The title to look it up by.
    pub search: String,
    /// Whose translations are shown. All of them if it is empty.
    pub chosen: BTreeSet<String>,
    /// Each chapter number is shown once, though several translated it.
    pub one_each: bool,
    /// Ids of its chapters that are downloaded, which are shown before other copies.
    pub saved: HashSet<String>,
    /// The chapter numbers of the volumes, as bits, worked out once.
    numbers: Vec<Option<u64>>,
    /// The places that `seen` gives, once `settle` has worked them out.
    kept: Option<Vec<usize>>,
    /// Volumes or chapters are missing.
    pub gaps: bool,
    /// What a search looks through.
    pub words: Words,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub number: i64,
    pub path: PathBuf,
    /// Not on a drive that is unplugged, for example.
    pub there: bool,
}

/// A book to read on with.
#[derive(Clone, Debug, PartialEq)]
pub struct Going {
    pub id: String,
    /// The name of its cover.
    pub cover: String,
    pub title: String,
    /// The volume, or nothing for a book outside the library.
    pub label: String,
    pub page: usize,
    pub pages: usize,
    pub accent: Option<[u8; 3]>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Library {
    pub folders: Vec<Folder>,
    /// By title.
    pub series: Vec<Series>,
    pub going: Vec<Going>,
    /// Duplicates, and what is missing.
    pub findings: Findings,
    /// Online series without any chapters yet, which only happens to those from a backup.
    pub empty: Vec<Arc<online::Series>>,
    /// The progress in online chapters by id, also of series that are not in the library.
    pub online: Arc<HashMap<String, (Progress, i64)>>,
    /// The files of downloaded chapters, by the ids of these.
    pub downloads: Arc<HashMap<String, PathBuf>>,
    /// The notes of bookmarked books and chapters, by their ids in small letters.
    pub bookmarks: Arc<HashMap<String, String>>,
    /// The books read last, newest first.
    recent: Arc<Vec<(String, Progress)>>,
    /// What `updates` found, once it is asked.
    fresh: std::sync::OnceLock<Vec<(usize, usize)>>,
    /// Places of series and volume by id, in small letters.
    places: HashMap<String, (usize, usize)>,
    /// What the random order is made from.
    pub shuffle: u64,
    /// Seconds a page takes, once that is known.
    pub pace: Option<f64>,
}

/// The shuffle of this start, kept when the library is read again. 0 until one is made.
static SHUFFLE: AtomicU64 = AtomicU64::new(0);

/// A number nobody can guess, different with each start.
fn fresh() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let made = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    made.max(1)
}

fn this_shuffle() -> u64 {
    match SHUFFLE.load(Ordering::Relaxed) {
        0 => {
            let made = fresh();
            match SHUFFLE.compare_exchange(0, made, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => made,
                Err(other) => other,
            }
        }
        known => known,
    }
}

/// Pages not read yet, if it is known how many it has.
pub fn pages_left(volume: &Volume) -> usize {
    if is_finished(volume) {
        return 0;
    }
    let known = volume.progress.as_ref().map_or(0, |p| p.pages);
    let all = volume.pages.unwrap_or(known);
    let at = volume.progress.as_ref().map_or(0, |p| p.page + 1);
    if volume
        .progress
        .as_ref()
        .is_some_and(|p| p.page > 0 || p.within > 0.0)
    {
        all.saturating_sub(at)
    } else {
        all
    }
}

/// "about 3 h 20 min", at `pace` seconds a page.
pub fn time_left(pages: usize, pace: Option<f64>) -> Option<String> {
    let seconds = pages as f64 * pace?;
    if pages == 0 {
        return None;
    }
    let minutes = (seconds / 60.0).round() as u64;
    Some(match (minutes / 60, minutes % 60) {
        (0, 0) => "under a minute".to_owned(),
        (0, m) => format!("about {m} min"),
        (h, 0) => format!("about {h} h"),
        (h, m) => format!("about {h} h {m} min"),
    })
}

/// The chapter numbers of `volumes`, as bits.
fn numbers(volumes: &[Volume]) -> Vec<Option<u64>> {
    let number = |v: &Volume| crate::shelf::chapter_number(&v.label).map(f64::to_bits);
    volumes.iter().map(number).collect()
}

/// Which chapters of a series are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Only {
    #[default]
    All,
    Unread,
    Downloaded,
    Bookmarked,
}

impl Only {
    pub const ALL: [Self; 4] = [Self::All, Self::Unread, Self::Downloaded, Self::Bookmarked];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "All chapters",
            Self::Unread => "Unread",
            Self::Downloaded => "Downloaded",
            Self::Bookmarked => "Bookmarked",
        }
    }
}

pub fn is_finished(volume: &Volume) -> bool {
    volume.progress.as_ref().is_some_and(|p| p.finished)
}

/// How much of a book has been read, from 0 to 1.
pub fn share(progress: Option<&Progress>) -> f32 {
    match progress {
        Some(p) if p.finished => 1.0,
        // From a backup, which does not say how many pages there are.
        Some(p) if p.page > 0 && p.pages == 0 => 0.5,
        // The first page alone is hardly a start.
        Some(p) if p.page > 0 || p.within > 0.0 => {
            ((p.page + 1) as f32 / p.pages.max(1) as f32).min(1.0)
        }
        _ => 0.0,
    }
}

impl Series {
    pub fn new(key: String, title: String, folder: i64, volumes: Vec<Volume>) -> Self {
        Self {
            numbers: numbers(&volumes),
            key,
            title,
            folder,
            volumes,
            online: None,
            about: About::default(),
            looked: None,
            stars: None,
            status: None,
            note: String::new(),
            search: String::new(),
            chosen: BTreeSet::new(),
            one_each: false,
            saved: HashSet::new(),
            kept: None,
            gaps: false,
            words: Words::default(),
        }
    }

    pub fn describe(&mut self, about: About) {
        self.about = about;
        self.words = Words::of(self);
    }

    /// The cover from the internet, if it is the one to show.
    fn poster(&self) -> Option<&str> {
        let looked = self.looked.as_ref()?;
        let cover = &looked.about.as_ref()?.cover;
        let first = self.volumes.first()?;
        // The first page of a chapter is rarely a cover, and sites often cut theirs.
        let usual = || {
            self.online.is_some()
                || first.problem.is_some()
                || shelf::part(&first.label).chapter.is_some()
        };
        (!cover.is_empty() && looked.cover.unwrap_or_else(usual)).then_some(cover)
    }

    /// Whether the cover is the one from the internet, if there is one.
    pub fn has_poster(&self) -> Option<bool> {
        let about = self.looked.as_ref()?.about.as_ref()?;
        (!about.cover.is_empty()).then(|| self.poster().is_some())
    }

    /// Who translated or uploaded the volumes, and how many each. Those with the most come first.
    pub fn translators(&self) -> Vec<(String, usize)> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for volume in &self.volumes {
            *counts.entry(&volume.translator).or_default() += 1;
        }
        let mut all: Vec<(String, usize)> = counts
            .into_iter()
            .map(|(name, count)| (name.to_owned(), count))
            .collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| natural(&a.0, &b.0)));
        all
    }

    /// Volumes by chosen translators, with their places, each number once if so chosen: the one
    /// begun, or else the first.
    fn seen(&self) -> impl Iterator<Item = (usize, &Volume)> + Clone {
        let places: std::borrow::Cow<'_, [usize]> = match &self.kept {
            Some(kept) => kept.into(),
            None => self.places().into(),
        };
        (0..places.len()).map(move |i| (places[i], &self.volumes[places[i]]))
    }

    /// Works out once what `seen` gives, for when the chosen translators, `one_each` and `saved`
    /// are set, as they stay until the library is read again.
    pub fn settle(&mut self) {
        self.kept = None;
        self.kept = Some(self.places());
    }

    /// What `seen` gives, worked out.
    fn places(&self) -> Vec<usize> {
        let chosen = |v: &Volume| self.chosen.contains(&v.translator);
        // A translator who has nothing here any more must not hide everything.
        let all = self.chosen.is_empty() || !self.volumes.iter().any(chosen);
        let mut places: Vec<usize> = (0..self.volumes.len())
            .filter(|&at| all || chosen(&self.volumes[at]))
            .collect();
        if self.one_each {
            // Volumes may have changed since the numbers were worked out.
            let numbers = if self.numbers.len() == self.volumes.len() {
                std::borrow::Cow::Borrowed(&self.numbers)
            } else {
                std::borrow::Cow::Owned(numbers(&self.volumes))
            };
            let mut copies: HashMap<u64, Vec<usize>> = HashMap::new();
            for &at in &places {
                if let Some(n) = numbers[at] {
                    copies.entry(n).or_default().push(at);
                }
            }
            let worth = |at: usize| {
                let v = &self.volumes[at];
                (v.progress.is_some(), self.saved.contains(&v.id))
            };
            let mut hidden: HashSet<usize> = HashSet::new();
            for same in copies.values().filter(|same| same.len() > 1) {
                let by: HashSet<&str> = same
                    .iter()
                    .map(|&at| self.volumes[at].translator.as_str())
                    .collect();
                // Only copies by different groups are the same chapter.
                if by.len() < same.len() {
                    continue;
                }
                let mut best = same[0];
                for &at in &same[1..] {
                    if worth(at) > worth(best) {
                        best = at;
                    }
                }
                hidden.extend(same.iter().filter(|&&at| at != best));
            }
            places.retain(|at| !hidden.contains(at));
        }
        places
    }

    /// Places of the volumes by chosen translators.
    pub fn shown(&self) -> Vec<usize> {
        self.seen().map(|(at, _)| at).collect()
    }

    pub fn state(&self) -> State {
        if self.seen().all(|(_, v)| is_finished(v)) {
            State::Finished
        } else if self
            .seen()
            .map(|(_, v)| v)
            .any(|v| is_finished(v) || v.progress.is_some() && v.read_at > 0)
        {
            State::Reading
        } else {
            State::Unread
        }
    }

    /// Pages not read yet, of the translators chosen, where it is known.
    pub fn pages_left(&self) -> usize {
        self.seen().map(|(_, v)| pages_left(v)).sum()
    }

    /// Chapters or volumes not read to their end, of the translators chosen.
    pub fn unread(&self) -> usize {
        self.seen().filter(|(_, v)| !is_finished(v)).count()
    }

    pub fn read_at(&self) -> i64 {
        self.volumes.iter().map(|v| v.read_at).max().unwrap_or(0)
    }

    pub fn added_at(&self) -> i64 {
        self.volumes.iter().map(|v| v.added_at).max().unwrap_or(0)
    }

    /// The volume to read on with: the one read last, or if that is finished, the next unfinished.
    pub fn current(&self) -> Option<usize> {
        // Also one by somebody else, as the chapter after it is the next one here.
        let last = (0..self.volumes.len())
            .filter(|&i| self.volumes[i].read_at > 0)
            .max_by_key(|&i| self.volumes[i].read_at);
        let from = last.unwrap_or(0);
        let open = || self.seen().filter(|(_, v)| !is_finished(v)).map(|(i, _)| i);
        open().find(|&i| i >= from).or_else(|| open().next())
    }

    /// The name of its cover.
    pub fn cover(&self) -> String {
        match &self.online {
            Some(online) => match self.poster() {
                Some(link) => online::either(&online::icon_id(link), &online.cover_id()),
                None => online.cover_id(),
            },
            None => match self.poster() {
                Some(link) => online::icon_id(link),
                None => self.volumes[0].id.clone(),
            },
        }
    }

    fn from_online(
        series: online::Series,
        added: &[i64],
        progress: &HashMap<String, (Progress, i64)>,
    ) -> Self {
        let volumes = series
            .chapters
            .iter()
            .zip(added)
            .map(|(chapter, &added_at)| {
                let id = series.chapter_id(chapter);
                let (progress, read_at) = match progress.get(&id) {
                    Some((progress, read_at)) => (Some(progress.clone()), *read_at),
                    None => (None, 0),
                };
                Volume {
                    label: chapter.name(),
                    added_at,
                    pages: progress.as_ref().map(|p| p.pages).filter(|n| *n > 0),
                    accent: None,
                    size: None,
                    problem: None,
                    progress,
                    read_at,
                    translator: chapter.group().to_owned(),
                    id,
                }
            })
            .collect();
        let title = series.manga.title().to_owned();
        let mut one = Self::new(series.id(), title, ONLINE, volumes);
        one.describe(About::from_online(&series.manga));
        one.online = Some(Arc::new(series));
        one
    }

    pub fn accent(&self) -> Option<[u8; 3]> {
        self.volumes.iter().find_map(|v| v.accent)
    }

    /// Where the bar under its cover ends, from 0 to 1.
    pub fn share(&self) -> f32 {
        let shares = self.seen().map(|(_, v)| share(v.progress.as_ref()));
        let count = shares.clone().count().max(1);
        shares.sum::<f32>() / count as f32
    }
}

/// What is the same in every profile.
struct Same {
    online: Arc<HashMap<String, (Progress, i64)>>,
    downloads: Arc<HashMap<String, PathBuf>>,
    recent: Arc<Vec<(String, Progress)>>,
    bookmarks: Arc<HashMap<String, String>>,
}

/// How many updates are shown.
pub const UPDATES: usize = 300;

impl Library {
    /// Chapters that came after the first ones of their series, newest first, by the places of
    /// their series and of themselves, of the translators chosen.
    pub fn updates(&self) -> &[(usize, usize)] {
        self.fresh.get_or_init(|| self.find_updates())
    }

    fn find_updates(&self) -> Vec<(usize, usize)> {
        // Those added within a minute of the first came with them.
        const WITH_FIRST: i64 = 60;
        let mut all: Vec<(i64, usize, usize)> = Vec::new();
        for (at, series) in self.series.iter().enumerate() {
            let Some(first) = series.volumes.iter().map(|v| v.added_at).min() else {
                continue;
            };
            for (place, volume) in series.seen() {
                if volume.added_at > first + WITH_FIRST {
                    all.push((volume.added_at, at, place));
                }
            }
        }
        all.sort_by_key(|&(added_at, at, place)| (std::cmp::Reverse(added_at), at, place));
        all.truncate(UPDATES);
        all.into_iter().map(|(_, at, place)| (at, place)).collect()
    }

    pub fn load(store: &Store) -> Result<Self> {
        let folders = store
            .folders()?
            .into_iter()
            .map(|(number, path)| Folder {
                there: path.is_dir(),
                number,
                path,
            })
            .collect();
        type Books = Vec<(Volume, Option<About>)>;
        let mut books: HashMap<(i64, String), (String, Books)> = HashMap::new();
        let downloads = store.downloads()?;
        let followed = store.online()?;
        // A downloaded chapter stands in its online series, and not in a folder as well.
        let chapters = followed
            .iter()
            .flat_map(|(one, _)| one.chapters.iter().map(|c| one.chapter_id(c)));
        let inside: HashSet<String> = chapters
            .filter_map(|id| Some(downloads.get(&id)?.to_string_lossy().to_lowercase()))
            .collect();
        for row in store.volumes()? {
            if !inside.is_empty() && inside.contains(&row.volume.id.to_lowercase()) {
                continue;
            }
            books
                .entry((row.folder, row.series))
                .or_insert_with(|| (row.series_title, Vec::new()))
                .1
                .push((row.volume, row.about));
        }
        let mut looked = store.looked()?;
        let mut series: Vec<Series> = Vec::with_capacity(books.len());
        for ((folder, key), (title, mut books)) in books {
            books.sort_by(|(a, _), (b, _)| natural(&a.id, &b.id));
            let mut about = About::default();
            for theirs in books.iter().filter_map(|(_, about)| about.as_ref()) {
                about.join(theirs);
            }
            let volumes = books.into_iter().map(|(volume, _)| volume).collect();
            let mut one = Series::new(key, title, folder, volumes);
            one.looked = looked.remove(&one.key.to_lowercase());
            // Files know better than folders.
            one.search = about.names.first().unwrap_or(&one.title).clone();
            if let Some(more) = one.looked.as_ref().and_then(|l| l.about.as_ref()) {
                about.join(more);
            }
            one.describe(about);
            series.push(one);
        }
        let online = store.online_progress()?;
        let mut empty = Vec::new();
        for (one, added) in followed {
            if one.chapters.is_empty() {
                empty.push(Arc::new(one));
            } else {
                let mut one = Series::from_online(one, &added, &online);
                // Only for its cover. The source knows the rest.
                one.looked = looked.remove(&one.key.to_lowercase());
                series.push(one);
            }
        }
        let ratings = store.ratings()?;
        let mut marks = store.marks()?;
        for one in &mut series {
            one.stars = ratings.get(&one.key.to_lowercase()).copied();
            if let Some((status, note)) = marks.remove(&one.key.to_lowercase()) {
                (one.status, one.note) = (status, note);
            }
        }
        series.sort_by(|a, b| natural(&a.title, &b.title).then_with(|| a.key.cmp(&b.key)));
        let settings = store.settings().unwrap_or_default();
        let mut translators = settings.translators;
        for one in &mut series {
            one.chosen = translators.remove(&one.key).unwrap_or_default();
            one.one_each = settings.one_each && one.folder == ONLINE;
            let saved = one.volumes.iter().filter(|v| downloads.contains_key(&v.id));
            one.saved = saved.map(|v| v.id.clone()).collect();
            one.settle();
        }
        let same = Same {
            online: Arc::new(online),
            downloads: Arc::new(downloads),
            bookmarks: Arc::new(store.bookmarks()?),
            recent: Arc::new(store.recent(RECENT)?),
        };
        let mut library = Self::of(folders, series, empty, same);
        library.going = library.going(|_| true);
        library.pace = store.pace().unwrap_or(None);
        Ok(library)
    }

    /// `series` are in order already. What to go on with is still to be found, and the series that
    /// miss something are still to be marked.
    fn of(
        folders: Vec<Folder>,
        series: Vec<Series>,
        empty: Vec<Arc<online::Series>>,
        same: Same,
    ) -> Self {
        let Same {
            online,
            downloads,
            recent,
            bookmarks,
        } = same;
        let mut places = HashMap::new();
        for (s, one) in series.iter().enumerate() {
            for (v, volume) in one.volumes.iter().enumerate() {
                places.insert(volume.id.to_lowercase(), (s, v));
            }
        }
        let mut library = Self {
            places,
            shuffle: this_shuffle(),
            pace: None,
            folders,
            series,
            going: Vec::new(),
            findings: Findings::default(),
            empty,
            online,
            downloads,
            recent,
            bookmarks,
            fresh: std::sync::OnceLock::new(),
        };
        library.findings = finder::look(&library);
        library
    }

    /// What the open profile shows of it, or `None` if there is only one profile.
    pub fn in_profile(&self, settings: &Settings) -> Option<Self> {
        if !settings.has_profiles() {
            return None;
        }
        let here = |s: &&Series| settings.has_series(&s.key, s.folder);
        let series: Vec<Series> = self.series.iter().filter(here).cloned().collect();
        let used: HashSet<i64> = series.iter().map(|s| s.folder).collect();
        let shown = |f: &&Folder| used.contains(&f.number) || settings.has_folder(f.number);
        let folders = self.folders.iter().filter(shown).cloned().collect();
        let empty = self.empty.iter();
        let empty = empty.filter(|s| settings.has_series(&s.id(), ONLINE));
        let empty = empty.cloned().collect();
        let same = Same {
            online: self.online.clone(),
            downloads: self.downloads.clone(),
            bookmarks: self.bookmarks.clone(),
            recent: self.recent.clone(),
        };
        let mut library = Self::of(folders, series, empty, same);
        library.pace = self.pace;
        // Books outside the library are in no profile, so the first one has them.
        let first = settings.profile == settings.first_profile();
        library.going = library.going(|id| first && self.find(id).is_none());
        Some(library)
    }

    /// `outside` tells of a book that is not in here whether to go on with it.
    fn going(&self, outside: impl Fn(&str) -> bool) -> Vec<Going> {
        let mut going = Vec::new();
        let mut seen = HashSet::new();
        for (id, progress) in self.recent.iter() {
            if going.len() == GOING {
                break;
            }
            if let Some((series, _)) = self.find(id) {
                if !seen.insert((series.folder, &series.key)) {
                    continue;
                }
                let Some(volume) = series.current().map(|i| &series.volumes[i]) else {
                    continue;
                };
                let place = volume.progress.as_ref();
                going.push(Going {
                    cover: match &series.online {
                        Some(_) => series.cover(),
                        None => volume.id.clone(),
                    },
                    id: volume.id.clone(),
                    title: series.title.clone(),
                    label: volume.label.clone(),
                    page: place.map_or(0, |p| p.page),
                    pages: volume.pages.or(place.map(|p| p.pages)).unwrap_or(0),
                    accent: volume.accent.or(series.accent()),
                });
            } else if !progress.finished && outside(id) && Path::new(id).exists() {
                going.push(Going {
                    cover: id.clone(),
                    id: id.clone(),
                    title: progress.title.clone(),
                    label: String::new(),
                    page: progress.page,
                    pages: progress.pages,
                    accent: None,
                });
            }
        }
        going
    }

    /// A book by its id, with its series.
    pub fn find(&self, id: &str) -> Option<(&Series, usize)> {
        let &(series, volume) = self.places.get(&id.to_lowercase())?;
        Some((&self.series[series], volume))
    }

    /// Every series from the internet.
    pub fn from_online(&self) -> impl Iterator<Item = &Arc<online::Series>> {
        let shown = self.series.iter().filter_map(|s| s.online.as_ref());
        shown.chain(&self.empty)
    }

    /// Places in `series` of those that `fits`, in the chosen order.
    pub fn sorted(&self, sort: Sort, fits: impl Fn(&Series) -> bool) -> Vec<usize> {
        let mut places: Vec<usize> = (0..self.series.len())
            .filter(|&i| fits(&self.series[i]))
            .collect();
        // They are by title already, and this keeps the order of equal ones.
        match sort {
            Sort::Title => {}
            Sort::LastRead => {
                places.sort_by_key(|&i| std::cmp::Reverse(self.series[i].read_at()));
            }
            Sort::Added => {
                places.sort_by_key(|&i| std::cmp::Reverse(self.series[i].added_at()));
            }
            Sort::Stars => places.sort_by_key(|&i| std::cmp::Reverse(self.series[i].stars)),
            Sort::Random => places.sort_by_cached_key(|&i| {
                use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
                let mixed = BuildHasherDefault::<DefaultHasher>::default();
                mixed.hash_one((self.shuffle, &self.series[i].key))
            }),
        }
        places
    }

    /// How many chapters of a series are downloaded.
    /// Places of the volumes shown of `series`, with only those that `only` lets through.
    pub fn only(&self, series: &Series, only: Only) -> Vec<usize> {
        let keep = |v: &Volume| match only {
            Only::All => true,
            Only::Unread => !is_finished(v),
            Only::Downloaded => self.downloads.contains_key(&v.id),
            Only::Bookmarked => self.bookmarks.contains_key(&v.id.to_lowercase()),
        };
        series
            .seen()
            .filter(|(_, v)| keep(v))
            .map(|(at, _)| at)
            .collect()
    }

    /// Downloaded chapters finished, and read last after `since` and after they were downloaded,
    /// which are not bookmarked, in order. `since` is in milliseconds, and `added` has the seconds
    /// at which chapters were downloaded.
    pub fn spent(&self, since: i64, added: &HashMap<String, i64>) -> Vec<String> {
        let read = |id: &String| {
            let got = added.get(id).copied().unwrap_or(0) * 1000;
            let finished = self.online.get(id).filter(|(p, _)| p.finished);
            finished.is_some_and(|&(_, at)| at > since && at >= got)
        };
        let kept = |id: &String| self.bookmarks.contains_key(&id.to_lowercase());
        let mut spent: Vec<String> = self
            .downloads
            .keys()
            .filter(|id| read(id) && !kept(id))
            .cloned()
            .collect();
        spent.sort();
        spent
    }

    /// How many chapters of `series` are downloaded.
    pub fn downloaded(&self, series: &Series) -> usize {
        let there = |v: &&Volume| self.downloads.contains_key(&v.id);
        series.volumes.iter().filter(there).count()
    }

    /// Another random order, also after the library is read again.
    pub fn shuffle_again(&mut self) {
        let made = fresh();
        SHUFFLE.store(made, Ordering::Relaxed);
        self.shuffle = made;
    }
}

pub enum Ask {
    /// Read the library again, after progress or folders changed.
    Refresh,
    /// Look through the folders on disk.
    Scan,
}

pub struct News {
    pub library: Library,
    /// Covers made and to make, or `None` when all is done.
    pub busy: Option<(usize, usize)>,
}

/// Looks after the library on a thread of its own.
pub struct Librarian {
    asks: Sender<Ask>,
    news: Receiver<Result<News>>,
    stop: Arc<AtomicBool>,
}

impl Librarian {
    /// `wake` is called after each piece of news.
    pub fn new(store: PathBuf, covers: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        let (asks, asked) = channel();
        let (send, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let using = crate::home::using(&store);
        std::thread::spawn(move || {
            let _using = using;
            let tell = |news| {
                let _ = send.send(news);
                wake();
            };
            let work = Work::new(&store, &covers, asked, &stopped, &tell);
            if let Err(error) = work.and_then(|mut work| work.run()) {
                tell(Err(error));
            }
        });
        Self { asks, news, stop }
    }

    /// For asking from another thread.
    pub fn asks(&self) -> Sender<Ask> {
        self.asks.clone()
    }

    pub fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }

    /// The newest news. Older news is out of date.
    pub fn news(&self) -> Option<Result<News>> {
        self.news.try_iter().last()
    }
}

impl Drop for Librarian {
    fn drop(&mut self) {
        // Nothing has to be waited for: what is not stored yet is found again next time.
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Work<'a> {
    store: Store,
    covers: Covers,
    asked: Receiver<Ask>,
    stop: &'a AtomicBool,
    tell: &'a dyn Fn(Result<News>),
    /// Books to open, last one first.
    todo: Vec<String>,
    done: usize,
    changed: bool,
    told: Instant,
    /// Longer for libraries that take long to read.
    pause: Duration,
}

impl<'a> Work<'a> {
    fn new(
        store: &Path,
        covers: &Path,
        asked: Receiver<Ask>,
        stop: &'a AtomicBool,
        tell: &'a dyn Fn(Result<News>),
    ) -> Result<Self> {
        Ok(Self {
            store: Store::open(store)?,
            covers: Covers::open(covers)?,
            asked,
            stop,
            tell,
            todo: Vec::new(),
            done: 0,
            changed: true,
            told: Instant::now(),
            pause: TELL_EVERY,
        })
    }

    fn run(&mut self) -> Result<()> {
        self.report()?;
        loop {
            let first = if self.todo.is_empty() {
                match self.asked.recv() {
                    Ok(ask) => Some(ask),
                    Err(_) => return Ok(()),
                }
            } else {
                match self.asked.try_recv() {
                    Ok(ask) => Some(ask),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
            };
            if let Some(first) = first {
                // Several of the same are answered once.
                let scan = std::iter::once(first)
                    .chain(self.asked.try_iter())
                    .fold(false, |scan, ask| scan | matches!(ask, Ask::Scan));
                self.changed = true;
                if scan {
                    self.scan()?;
                }
                self.report()?;
            }
            if self.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            self.open_some()?;
            if self.changed && (self.todo.is_empty() || self.told.elapsed() > self.pause) {
                self.report()?;
            }
        }
    }

    fn report(&mut self) -> Result<()> {
        let start = Instant::now();
        let library = Library::load(&self.store)?;
        let busy = (!self.todo.is_empty()).then_some((self.done, self.done + self.todo.len()));
        (self.tell)(Ok(News { library, busy }));
        self.changed = false;
        self.told = Instant::now();
        self.pause = TELL_EVERY.max(start.elapsed() * 10);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        self.store.forget_lost_downloads()?;
        for (number, path) in self.store.folders()? {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            // An unplugged drive keeps its books in the library.
            if let Ok(found) = crate::no_panic(|| shelf::find(&path)) {
                self.store.save_found(number, &found)?;
            }
        }
        let library = Library::load(&self.store)?;
        let all = library.series.iter();
        let covers: Vec<String> = all.clone().map(Series::cover).collect();
        let all = all.flat_map(|s| &s.volumes).map(|v| v.id.as_str());
        let covers = covers.iter().flat_map(|id| online::choices(id));
        self.covers.keep(&all.chain(covers).collect())?;
        let there: HashSet<i64> = library
            .folders
            .iter()
            .filter(|f| f.there)
            .map(|f| f.number)
            .collect();
        // First the covers seen first: every series, then what is inside them.
        let mut todo = Vec::new();
        for series in library.series.iter().filter(|s| there.contains(&s.folder)) {
            for (place, volume) in series.volumes.iter().enumerate() {
                if volume.pages.is_none()
                    || volume.size.is_none()
                    || !self.covers.has(&volume.id)?
                {
                    todo.push((place.min(1), volume.id.clone()));
                }
            }
        }
        todo.sort_by_key(|(place, _)| std::cmp::Reverse(*place));
        // Taken from the end, and by title.
        let firsts = todo.partition_point(|(place, _)| *place > 0);
        todo[..firsts].reverse();
        todo[firsts..].reverse();
        self.todo = todo.into_iter().map(|(_, id)| id).collect();
        self.done = 0;
        Ok(())
    }

    /// Opens a few books at the same time, to learn their pages and make their covers.
    fn open_some(&mut self) -> Result<()> {
        if self.todo.is_empty() {
            return Ok(());
        }
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        // Half the cores at most, so that reading stays smooth meanwhile.
        let some = self
            .todo
            .split_off(self.todo.len().saturating_sub((cores / 2).clamp(1, 4)));
        type Opened = (String, Result<(Details, Vec<u8>)>);
        let opened: Vec<Opened> = std::thread::scope(|scope| {
            let threads: Vec<_> = some
                .into_iter()
                .map(|id| {
                    scope.spawn(move || {
                        let path = Path::new(&id);
                        let result = crate::no_panic(|| {
                            let (mut details, jpeg) = covers::cover(&book::open(path)?)?;
                            details.size = book::size_of(path);
                            details.about = book::about(path);
                            Ok((details, jpeg))
                        });
                        (id, result)
                    })
                })
                .collect();
            threads.into_iter().filter_map(|t| t.join().ok()).collect()
        });
        self.done += opened.len();
        let mut details = Vec::new();
        for (id, result) in opened {
            let result = match result {
                Ok((known, jpeg)) => {
                    self.covers.save(&id, 0, &jpeg)?;
                    Ok(known)
                }
                Err(error) => Err(format!("{error:#}")),
            };
            details.push((id, result));
        }
        self.store.save_details(&details)?;
        self.changed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(id: &str, read_at: i64, finished: Option<bool>) -> Volume {
        Volume {
            id: id.into(),
            label: id.into(),
            added_at: 0,
            pages: Some(10),
            accent: None,
            size: None,
            problem: None,
            progress: finished.map(|finished| Progress {
                finished,
                page: 4,
                pages: 10,
                ..Default::default()
            }),
            read_at,
            translator: String::new(),
        }
    }

    fn series(volumes: Vec<Volume>) -> Series {
        Series::new("key".into(), "Title".into(), 1, volumes)
    }

    #[test]
    fn updates_are_chapters_that_came_later() {
        let at = |id: &str, added_at: i64| Volume {
            added_at,
            ..volume(id, 0, None)
        };
        let mut one = series(vec![
            at("a1", 1000),
            at("a2", 1010),
            at("a3", 5000),
            at("a4", 9000),
        ]);
        one.key = "a".into();
        // All came at once.
        let mut two = series(vec![at("b1", 3000), at("b2", 3000)]);
        two.key = "b".into();
        let mut three = series(vec![at("c1", 100), at("c2", 7000)]);
        three.key = "c".into();
        let library = Library {
            series: vec![one, two, three],
            ..Default::default()
        };
        let found: Vec<(&str, &str)> = library
            .updates()
            .iter()
            .map(|&(s, v)| {
                let series = &library.series[s];
                (series.key.as_str(), series.volumes[v].id.as_str())
            })
            .collect();
        assert_eq!(found, [("a", "a4"), ("c", "c2"), ("a", "a3")]);
    }

    #[test]
    fn reading_goes_on_where_it_stopped() {
        let new = series(vec![volume("1", 0, None), volume("2", 0, None)]);
        assert_eq!((new.state(), new.current()), (State::Unread, Some(0)));
        let begun = series(vec![
            volume("1", 5, Some(true)),
            volume("2", 9, Some(false)),
        ]);
        assert_eq!((begun.state(), begun.current()), (State::Reading, Some(1)));
        assert_eq!(begun.share(), 0.75);
        // The next volume follows a finished one, but not one read long ago.
        let between = series(vec![
            volume("1", 0, None),
            volume("2", 9, Some(true)),
            volume("3", 0, None),
        ]);
        assert_eq!(between.current(), Some(2));
        let done = series(vec![volume("1", 5, Some(true)), volume("2", 0, Some(true))]);
        assert_eq!((done.state(), done.current()), (State::Finished, None));
    }

    #[test]
    fn the_best_rated_come_first_and_unrated_ones_last() {
        let store = Store::in_memory();
        let rated = |title: &str, halves: Option<u8>| {
            let mut one = Series::new(title.into(), title.into(), 1, vec![volume("1", 0, None)]);
            one.stars = halves.map(Stars::of_halves);
            one
        };
        let mut library = Library::load(&store).unwrap();
        library.series = vec![
            rated("a", None),
            rated("b", Some(0)),
            rated("c", Some(9)),
            rated("d", Some(10)),
        ];
        assert_eq!(library.sorted(Sort::Stars, |_| true), [3, 2, 1, 0]);
    }

    #[test]
    fn the_time_left_comes_from_the_pages_left() {
        // Pages 10 each. One read, one at page 5, one not begun.
        let one = Series::new(
            "s".into(),
            "s".into(),
            1,
            vec![
                volume("a", 1, Some(true)),
                volume("b", 1, Some(false)),
                volume("c", 0, None),
            ],
        );
        assert_eq!(one.pages_left(), 5 + 10);
        assert_eq!(pages_left(&one.volumes[1]), 5);
        assert_eq!(time_left(15, Some(12.0)).as_deref(), Some("about 3 min"));
        assert_eq!(
            time_left(600, Some(20.0)).as_deref(),
            Some("about 3 h 20 min")
        );
        assert_eq!(time_left(2, Some(10.0)).as_deref(), Some("under a minute"));
        assert_eq!(time_left(0, Some(10.0)), None);
        assert_eq!(time_left(50, None), None);
    }

    #[test]
    fn one_chapter_per_number_keeps_the_one_begun() {
        let chapter = |id: &str, label: &str, by: &str, begun: bool| Volume {
            label: label.into(),
            translator: by.into(),
            ..volume(id, 0, begun.then_some(false))
        };
        let mut one = Series::new(
            "s".into(),
            "s".into(),
            1,
            vec![
                chapter("a1", "Chapter 1", "A", false),
                chapter("b1", "Chapter 1", "B", true),
                chapter("a2", "Chapter 2", "A", false),
                chapter("b2", "Chapter 2", "B", false),
                chapter("x", "Extra", "B", false),
            ],
        );
        assert_eq!(one.shown(), [0, 1, 2, 3, 4]);
        one.one_each = true;
        assert_eq!(one.shown(), [1, 2, 4]);
        // Reading on from chapter 1 goes to chapter 2, not to another chapter 1.
        assert_eq!(one.shown().into_iter().find(|&at| at > 1), Some(2));
        assert_eq!(one.unread(), 3);
        // Chosen translators come first.
        one.chosen = ["B".to_owned()].into();
        assert_eq!(one.shown(), [1, 3, 4]);
        // Then the one begun, then one downloaded.
        one.chosen.clear();
        one.saved = ["b2".to_owned()].into();
        assert_eq!(one.shown(), [1, 3, 4]);
        one.saved = ["a1".to_owned()].into();
        assert_eq!(one.shown(), [1, 2, 4]);

        // A group with two chapters of a number numbers them again somewhere, as by season, so
        // they are different ones. So are two of nobody's.
        let mut seasons = Series::new(
            "t".into(),
            "t".into(),
            1,
            vec![
                chapter("s1", "Season 1 Chapter 1", "A", false),
                chapter("s2", "Season 2 Chapter 1", "A", false),
                chapter("o1", "Chapter 5", "", false),
                chapter("o2", "Chapter 5", "", false),
            ],
        );
        seasons.one_each = true;
        assert_eq!(seasons.shown(), [0, 1, 2, 3]);
    }

    #[test]
    fn chapters_are_filtered() {
        let store = Store::in_memory();
        let mut library = Library::load(&store).unwrap();
        let one = Series::new(
            "s".into(),
            "s".into(),
            1,
            vec![
                volume("a", 1, Some(true)),
                volume("b", 1, Some(false)),
                volume("c", 0, None),
            ],
        );
        library.downloads = Arc::new(HashMap::from([("c".to_owned(), PathBuf::from("c.cbz"))]));
        library.bookmarks = Arc::new(HashMap::from([("b".to_owned(), String::new())]));
        assert_eq!(library.only(&one, Only::All), [0, 1, 2]);
        assert_eq!(library.only(&one, Only::Unread), [1, 2]);
        assert_eq!(library.only(&one, Only::Downloaded), [2]);
        assert_eq!(library.only(&one, Only::Bookmarked), [1]);
    }

    #[test]
    fn only_downloads_finished_since_are_spent() {
        let store = Store::in_memory();
        let mut library = Library::load(&store).unwrap();
        // Read at 5 s, downloaded at 1 s, unless said otherwise. The setting is on since 2 s.
        let read = |id: &str, finished, at: i64| {
            let progress = Progress {
                finished,
                ..Default::default()
            };
            (format!("online:s|{id}"), (progress, at))
        };
        library.online = Arc::new(HashMap::from([
            read("finished", true, 5000),
            read("unfinished", false, 5000),
            read("bookmarked", true, 5000),
            read("before", true, 1500),
            read("marked", true, 0),
            read("again", true, 5000),
        ]));
        let ids = library.online.keys().cloned();
        let files = ids.map(|id| (id.clone(), PathBuf::from(format!("{id}.cbz"))));
        library.downloads = Arc::new(files.collect());
        let bookmark = ("online:s|bookmarked".to_owned(), String::new());
        library.bookmarks = Arc::new(HashMap::from([bookmark]));
        let mut added: HashMap<String, i64> =
            library.online.keys().map(|id| (id.clone(), 1)).collect();
        // Downloaded again after it was read.
        added.insert("online:s|again".into(), 6);
        assert_eq!(library.spent(2000, &added), ["online:s|finished"]);
    }

    #[test]
    fn covers_count_what_is_unread_and_downloaded() {
        let store = Store::in_memory();
        let mut library = Library::load(&store).unwrap();
        let one = Series::new(
            "s".into(),
            "s".into(),
            1,
            vec![
                volume("a", 1, Some(true)),
                volume("b", 1, Some(false)),
                volume("c", 0, None),
            ],
        );
        library.downloads = Arc::new(HashMap::from([
            ("b".to_owned(), PathBuf::from("b.cbz")),
            ("x".to_owned(), PathBuf::from("x.cbz")),
        ]));
        assert_eq!(one.unread(), 2);
        assert_eq!(library.downloaded(&one), 1);
    }

    #[test]
    fn a_shuffle_keeps_its_order_until_shuffled_again() {
        let store = Store::in_memory();
        let mut library = Library::load(&store).unwrap();
        library.series = (0..20)
            .map(|n| {
                let title = format!("s{n:02}");
                Series::new(title.clone(), title, 1, vec![volume("1", 0, None)])
            })
            .collect();
        library.shuffle = 1;
        let first = library.sorted(Sort::Random, |_| true);
        assert_eq!(library.sorted(Sort::Random, |_| true), first);
        assert_ne!(first, (0..20).collect::<Vec<_>>());
        // Leaving some out keeps the others where they were.
        let even: Vec<usize> = first.iter().copied().filter(|i| i % 2 == 0).collect();
        assert_eq!(
            library.sorted(Sort::Random, |s| s.key[1..].parse::<usize>().unwrap() % 2
                == 0),
            even
        );
        library.shuffle_again();
        let mut second = library.sorted(Sort::Random, |_| true);
        assert_ne!(second, first);
        second.sort_unstable();
        assert_eq!(second, (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn a_rating_is_found_again_after_a_scan() {
        let mut store = Store::in_memory();
        store.add_folder(Path::new("/manga")).unwrap();
        let found = [shelf::Found {
            id: "/manga/A/1.cbz".into(),
            series: "/manga/A".into(),
            series_title: "A".into(),
            label: "1".into(),
            stamp: 1,
        }];
        store.save_found(1, &found).unwrap();
        store
            .rate(&["/Manga/a"], Some(Stars::of_halves(7)))
            .unwrap();
        // Gone for a while, such as on another drive.
        store.save_found(1, &[]).unwrap();
        store.save_found(1, &found).unwrap();
        let library = Library::load(&store).unwrap();
        assert_eq!(library.series[0].stars, Some(Stars::of_halves(7)));
    }
}
