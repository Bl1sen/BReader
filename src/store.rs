//! Settings and reading progress, in one SQLite file.

use crate::{
    about::About,
    book::Direction,
    downloads,
    online::{self, Chapter},
    pairing::Fixes,
    picture::Scaling,
    profiles::{Homes, Profile},
    shelf::{self, Found},
};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    time::Duration,
};

pub mod import;

/// Changes of version 5 are made by functions that can run again and again, and that run at every
/// start. So it does not matter in which order versions with only some of them were used.
const VERSION: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Single,
    Double,
    Strip,
}

/// How a page comes into view when it is turned to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turn {
    None,
    #[default]
    Slide,
    Fade,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    LastRead,
    Title,
    Added,
    /// The best first, and those without a rating last.
    Stars,
    /// Shuffled once, and then the same until shuffled again or the next start.
    Random,
}

/// A book in the history.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub id: String,
    pub progress: Progress,
    /// "2027-01-05", here.
    pub day: String,
    /// "14:05", here.
    pub time: String,
}

/// What you mean to do with a series, when it is not what its progress says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Planned,
    OnHold,
    Dropped,
}

impl Status {
    pub const ALL: [Self; 3] = [Self::Planned, Self::OnHold, Self::Dropped];

    pub fn name(self) -> &'static str {
        match self {
            Self::Planned => "Plan to read",
            Self::OnHold => "On hold",
            Self::Dropped => "Dropped",
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::OnHold => "hold",
            Self::Dropped => "dropped",
        }
    }

    fn of_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.code() == code)
    }
}

/// Your own rating of a series, from 0 to 5 stars in halves. Not rated is something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stars(u8);

impl Stars {
    pub const NONE: Self = Self(0);
    pub const MOST: Self = Self(10);

    pub fn of_halves(halves: u8) -> Self {
        Self(halves).min(Self::MOST)
    }

    pub const fn halves(self) -> u8 {
        self.0
    }

    /// "4" or "4.5"
    pub fn number(self) -> String {
        (f32::from(self.0) / 2.0).to_string()
    }
}

impl std::fmt::Display for Stars {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let word = if self.0 == 2 { "star" } else { "stars" };
        write!(f, "{} {word}", self.number())
    }
}

/// A shelf that fills itself with everything that fits its rule.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Category {
    pub name: String,
    /// In the language of `search`. An empty one fits nothing.
    pub rule: String,
    /// Keys of series put here by hand.
    pub picked: BTreeSet<String>,
    /// How its series are read, if that is kept for it.
    pub look: Option<Look>,
    /// New chapters of its online series are downloaded once they are found.
    pub auto_download: bool,
}

/// How pages are shown, as the reader's display options choose it, when it is kept for a series
/// or a category.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub direction: Direction,
    pub layout: Layout,
    pub fit: Fit,
    pub crop: bool,
    pub guided: bool,
    pub gap: f32,
    pub behind: Behind,
    pub brightness: f32,
    pub warmth: f32,
    pub scaling: Scaling,
    pub strip_width: f32,
    #[serde(default)]
    pub turn: Turn,
}

impl Look {
    pub fn of(settings: &Settings) -> Self {
        Self {
            direction: settings.direction,
            layout: settings.layout,
            fit: settings.fit,
            crop: settings.crop,
            guided: settings.guided,
            gap: settings.gap,
            behind: settings.behind,
            brightness: settings.brightness,
            warmth: settings.warmth,
            scaling: settings.scaling,
            strip_width: settings.strip_width,
            turn: settings.turn,
        }
    }

    pub fn apply(&self, settings: &mut Settings) {
        settings.direction = self.direction;
        settings.layout = self.layout;
        settings.fit = self.fit;
        settings.crop = self.crop;
        settings.guided = self.guided;
        settings.gap = self.gap;
        settings.behind = self.behind;
        settings.brightness = self.brightness;
        settings.warmth = self.warmth;
        settings.scaling = self.scaling;
        settings.strip_width = self.strip_width;
        settings.turn = self.turn;
    }
}

/// What the reader settings of a series are kept by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keeper {
    Series(String),
    /// By its place in the categories.
    Category(usize),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub direction: Direction,
    pub layout: Layout,
    pub spot_webtoons: bool,
    pub fit: Fit,
    pub crop: bool,
    /// One panel after another fills the window.
    pub guided: bool,
    /// At the end of a book the next one opens by itself.
    pub carry_on: bool,
    pub scaling: Scaling,
    pub behind: Behind,
    pub turn: Turn,
    /// Points between two pages.
    pub gap: f32,
    /// Percent.
    pub brightness: f32,
    pub warmth: f32,
    pub strip_width: f32,
    /// From 1 to 10.
    pub scroll_speed: f32,
    /// The window takes its colours from the cover.
    /// Named anew with the black look, so that it starts off once for everyone.
    #[serde(rename = "cover_colours")]
    pub follow: bool,
    /// How many chapters are unread, on covers.
    pub badge_unread: bool,
    /// How many chapters are downloaded, on covers.
    pub badge_downloads: bool,
    /// An online series shows each chapter number once, though several translated it.
    pub one_each: bool,
    /// A downloaded chapter is deleted once it is read to its end, unless it is bookmarked.
    pub delete_read: bool,
    /// When that was turned on, in milliseconds since 1970. What was read before stays.
    pub delete_read_since: i64,
    /// Nothing more is downloaded until it is turned off.
    pub downloads_paused: bool,
    /// Nothing is downloaded on a metered network.
    pub unmetered_only: bool,
    /// The most kilobytes a second to download, or 0 for no limit.
    pub speed_cap: u32,
    /// When new chapters are looked for without being asked.
    pub chapter_schedule: crate::schedule::Schedule,
    /// When that was last done, or the schedule changed, in milliseconds since 1970.
    pub last_looked: i64,
    /// Points from the left to the right of a cover in the library.
    pub cover_size: f32,
    pub sort: Sort,
    /// Online sources in this language are offered, or all of them if it is empty.
    pub language: String,
    /// Ids of online sources that are shown first and can be searched on their own.
    pub pinned: BTreeSet<String>,
    /// A search in many sources asks only the pinned ones.
    pub only_pinned: bool,
    /// Offers extensions for adults too.
    pub adult: bool,
    /// Looks up details of series by their titles.
    pub look_up: bool,
    /// Gets new versions of the app by itself.
    pub auto_update: bool,
    /// Those of the open profile. The others keep theirs themselves.
    pub categories: Vec<Category>,
    /// Never empty.
    pub profiles: Vec<Profile>,
    /// The open one, by its id.
    pub profile: u32,
    pub homes: Homes,
    /// Whose translations are shown, by the key of the series. All of them if it is not here.
    pub translators: BTreeMap<String, BTreeSet<String>>,
    /// Reader settings kept for series, by their keys.
    pub looks: BTreeMap<String, Look>,
    /// Gaps and duplicates that are put away, but can still be looked at.
    pub hidden: BTreeSet<String>,
    /// Gaps and duplicates that are never listed again.
    pub ignored: BTreeSet<String>,
    /// The left menu shows only the names of these parts.
    pub fold_categories: bool,
    pub fold_folders: bool,
    /// Shortcuts that differ from the usual ones, as action and key names.
    pub keys: BTreeMap<String, String>,
    pub mouse: BTreeMap<String, String>,
    pub pad: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            direction: Direction::RightToLeft,
            layout: Layout::Double,
            spot_webtoons: true,
            fit: Fit::Page,
            crop: false,
            guided: false,
            carry_on: true,
            scaling: Scaling::Sharp,
            behind: Behind::Cover,
            turn: Turn::Slide,
            gap: 0.0,
            brightness: 100.0,
            warmth: 0.0,
            strip_width: 62.0,
            scroll_speed: 3.0,
            follow: false,
            badge_unread: true,
            badge_downloads: true,
            one_each: true,
            delete_read: false,
            delete_read_since: 0,
            downloads_paused: false,
            unmetered_only: false,
            speed_cap: 0,
            chapter_schedule: crate::schedule::Schedule::Off,
            last_looked: 0,
            cover_size: 180.0,
            sort: Sort::LastRead,
            language: "en".into(),
            pinned: BTreeSet::new(),
            only_pinned: false,
            adult: false,
            look_up: true,
            auto_update: true,
            categories: Vec::new(),
            profiles: vec![Profile::main()],
            profile: 1,
            homes: Homes::default(),
            translators: BTreeMap::new(),
            looks: BTreeMap::new(),
            hidden: BTreeSet::new(),
            ignored: BTreeSet::new(),
            fold_categories: false,
            fold_folders: false,
            keys: BTreeMap::new(),
            mouse: BTreeMap::new(),
            pad: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Everything that the settings show under "Reading".
    /// What keeps the reader settings of the series with `key`: the series itself, or else the
    /// first category that it `fits` in and that keeps them.
    pub fn keeper(&self, key: &str, fits: impl Fn(&Category) -> bool) -> Option<Keeper> {
        if self.looks.contains_key(key) {
            return Some(Keeper::Series(key.to_owned()));
        }
        let at = self
            .categories
            .iter()
            .position(|c| c.look.is_some() && fits(c))?;
        Some(Keeper::Category(at))
    }

    pub fn look(&self, keeper: &Keeper) -> Option<Look> {
        match keeper {
            Keeper::Series(key) => self.looks.get(key).copied(),
            Keeper::Category(at) => self.categories.get(*at)?.look,
        }
    }

    /// Keeps `look` by `keeper`, or lets go of it with `None`.
    pub fn keep(&mut self, keeper: &Keeper, look: Option<Look>) {
        match keeper {
            Keeper::Series(key) => match look {
                Some(look) => _ = self.looks.insert(key.clone(), look),
                None => _ = self.looks.remove(key),
            },
            Keeper::Category(at) => {
                if let Some(category) = self.categories.get_mut(*at) {
                    category.look = look;
                }
            }
        }
    }

    pub fn reset_reading(&mut self) {
        let usual = Self::default();
        self.direction = usual.direction;
        self.layout = usual.layout;
        self.fit = usual.fit;
        self.gap = usual.gap;
        self.crop = usual.crop;
        self.guided = usual.guided;
        self.carry_on = usual.carry_on;
        self.spot_webtoons = usual.spot_webtoons;
        self.strip_width = usual.strip_width;
        self.scroll_speed = usual.scroll_speed;
    }

    /// Everything that the settings show under "Look".
    pub fn reset_look(&mut self) {
        let usual = Self::default();
        self.follow = usual.follow;
        self.cover_size = usual.cover_size;
        self.behind = usual.behind;
        self.brightness = usual.brightness;
        self.warmth = usual.warmth;
        self.scaling = usual.scaling;
        self.turn = usual.turn;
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

/// What opening a book tells about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub pages: usize,
    pub accent: Option<[u8; 3]>,
    /// In bytes, with everything in it.
    pub size: u64,
    pub about: Option<About>,
}

/// The result of looking up a series.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Looked {
    /// The title it was looked up by.
    pub title: String,
    /// Nothing if no title was close enough, or if nothing is wanted.
    pub about: Option<About>,
    /// Chosen by hand, so it is not replaced by something else.
    pub chosen: bool,
    /// Whether to show the cover from there. Decided by itself if not set.
    pub cover: Option<bool>,
    /// In seconds since 1970.
    #[serde(skip)]
    pub at: i64,
}

/// A book in the library.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub id: String,
    pub label: String,
    pub added_at: i64,
    pub pages: Option<usize>,
    pub accent: Option<[u8; 3]>,
    pub size: Option<u64>,
    /// Why it cannot be opened.
    pub problem: Option<String>,
    pub progress: Option<Progress>,
    /// In milliseconds since 1970, or 0.
    pub read_at: i64,
    /// Who translated or uploaded it, if that is known.
    pub translator: String,
}

pub struct Row {
    pub folder: i64,
    pub series: String,
    pub series_title: String,
    pub about: Option<About>,
    pub volume: Volume,
}

/// The reading of one day, month or year.
#[derive(Clone, Debug, PartialEq)]
pub struct Bucket {
    pub label: String,
    pub seconds: u64,
    pub pages: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stats {
    /// The last 30 days and 12 months, oldest first.
    pub days: Vec<Bucket>,
    pub months: Vec<Bucket>,
    /// From the first sitting to now, by month or, after some years, by year.
    pub all: Vec<Bucket>,
    pub seconds: u64,
    pub pages: u64,
    /// Days in a row with some reading, up to today or yesterday.
    pub streak: usize,
    /// Id, title and seconds of every book.
    pub books: Vec<(String, String, u64)>,
}

/// Months in the chart of all time, before it goes by years.
const MOST_MONTHS: i64 = 60;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// One stretch of reading, for the statistics.
#[derive(Clone, Debug, PartialEq)]
pub struct Sitting {
    /// In milliseconds since 1970.
    pub started_at: i64,
    pub time: Duration,
    pub pages: usize,
}

pub struct Store {
    db: Connection,
    /// Downloads are in there. `None` in memory.
    folder: Option<PathBuf>,
}

/// For chapters that were downloaded, or are to be. Their paths begin at the save folder.
fn downloads_table(change: &Connection) -> Result<()> {
    change.execute_batch(
        "CREATE TABLE IF NOT EXISTS downloads(
             chapter TEXT PRIMARY KEY,
             series TEXT NOT NULL,
             -- Nothing until it is there.
             path TEXT,
             added_at INTEGER NOT NULL
         );",
    )?;
    Ok(())
}

/// Who translated a book, by what is in its file.
fn translator_column(change: &Connection) -> Result<()> {
    let known: bool = change.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('volumes') WHERE name = 'translator')",
        [],
        |r| r.get(0),
    )?;
    if !known {
        // Books that describe themselves are opened once more, as they may say it.
        change.execute_batch(
            "ALTER TABLE volumes ADD COLUMN translator TEXT;
             UPDATE volumes SET size = NULL WHERE about IS NOT NULL;",
        )?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("{} could not be created", folder.display()))?;
        }
        let store = Self::prepare(Connection::open(path)?)
            .with_context(|| format!("{} could not be opened", path.display()))?;
        Ok(Self {
            folder: path.parent().map(crate::book::whole_path),
            ..store
        })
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
        db.pragma_update(None, "foreign_keys", "ON")?;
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
        if version < 2 {
            change.execute_batch(
                "CREATE TABLE folders(
                     number INTEGER PRIMARY KEY AUTOINCREMENT,
                     path TEXT NOT NULL UNIQUE COLLATE NOCASE
                 );
                 CREATE TABLE volumes(
                     id TEXT PRIMARY KEY COLLATE NOCASE,
                     folder INTEGER NOT NULL REFERENCES folders(number) ON DELETE CASCADE,
                     series TEXT NOT NULL,
                     series_title TEXT NOT NULL,
                     label TEXT NOT NULL,
                     stamp INTEGER NOT NULL,
                     added_at INTEGER NOT NULL,
                     -- Known once the book has been opened.
                     pages INTEGER,
                     accent INTEGER,
                     problem TEXT
                 ) WITHOUT ROWID;
                 CREATE INDEX volumes_by_folder ON volumes(folder);
                 CREATE TABLE sittings(
                     started_at INTEGER NOT NULL,
                     id TEXT NOT NULL COLLATE NOCASE,
                     seconds INTEGER NOT NULL,
                     pages INTEGER NOT NULL,
                     PRIMARY KEY(started_at, id)
                 ) WITHOUT ROWID;",
            )?;
        }
        if version < 3 {
            change.execute_batch(
                "CREATE TABLE online(
                     id TEXT PRIMARY KEY,
                     value TEXT NOT NULL,
                     added_at INTEGER NOT NULL
                 ) WITHOUT ROWID;
                 CREATE TABLE chapters(
                     id TEXT PRIMARY KEY,
                     series TEXT NOT NULL REFERENCES online(id) ON DELETE CASCADE,
                     place INTEGER NOT NULL,
                     value TEXT NOT NULL,
                     added_at INTEGER NOT NULL
                 ) WITHOUT ROWID;
                 CREATE INDEX chapters_in_order ON chapters(series, place);",
            )?;
        }
        if version < 4 {
            change.execute_batch(
                "ALTER TABLE volumes ADD COLUMN size INTEGER;
                 ALTER TABLE volumes ADD COLUMN about TEXT;
                 CREATE TABLE looked(
                     series TEXT PRIMARY KEY COLLATE NOCASE,
                     value TEXT NOT NULL,
                     at INTEGER NOT NULL
                 ) WITHOUT ROWID;",
            )?;
        }
        ratings_table(&change)?;
        marks_table(&change)?;
        change.execute_batch(
            "CREATE TABLE IF NOT EXISTS bookmarks(
                 id TEXT PRIMARY KEY COLLATE NOCASE,
                 note TEXT NOT NULL
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS forgotten(
                 id TEXT PRIMARY KEY COLLATE NOCASE,
                 read_at INTEGER NOT NULL
             ) WITHOUT ROWID;",
        )?;
        downloads_table(&change)?;
        translator_column(&change)?;
        change.pragma_update(None, "user_version", VERSION)?;
        change.commit()?;
        Ok(Self { db, folder: None })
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

    pub fn folders(&self) -> Result<Vec<(i64, PathBuf)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT number, path FROM folders ORDER BY path")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?.into())))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a library folder. One that lies inside it is replaced; its books are found again.
    pub fn add_folder(&mut self, path: &Path) -> Result<()> {
        let inside = |inner: &Path, outer: &Path| {
            let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
            lower(inner).starts_with(lower(outer))
        };
        let folders = self.folders()?;
        if let Some((_, outer)) = folders.iter().find(|(_, old)| inside(path, old)) {
            bail!("{} is already in your library", outer.display());
        }
        let change = self.db.transaction()?;
        change.execute(
            "INSERT INTO folders(path) VALUES(?1)",
            [path.to_string_lossy()],
        )?;
        let number = change.last_insert_rowid();
        for (old, _) in folders.iter().filter(|(_, old)| inside(old, path)) {
            // Keeps when they were added.
            change.execute(
                "UPDATE volumes SET folder = ?1 WHERE folder = ?2",
                [number, *old],
            )?;
            change.execute("DELETE FROM folders WHERE number = ?1", [old])?;
        }
        change.commit()?;
        Ok(())
    }

    /// Takes a folder out of the library. Reading progress stays, and so do the files.
    pub fn remove_folder(&self, number: i64) -> Result<()> {
        self.db
            .execute("DELETE FROM folders WHERE number = ?1", [number])?;
        Ok(())
    }

    /// Stores what a folder holds now, and forgets what is gone from it.
    pub fn save_found(&mut self, folder: i64, found: &[Found]) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let there: bool = change.query_row(
            "SELECT EXISTS(SELECT 1 FROM folders WHERE number = ?1)",
            [folder],
            |r| r.get(0),
        )?;
        if !there {
            // Removed while it was being looked through.
            return Ok(());
        }
        change.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS seen(id TEXT PRIMARY KEY COLLATE NOCASE) WITHOUT ROWID;
             DELETE FROM seen;",
        )?;
        {
            let mut see = change.prepare_cached("INSERT OR IGNORE INTO seen VALUES(?1)")?;
            // Problems are cleared, so that such books are tried again.
            let mut save = change.prepare_cached(
                "INSERT INTO volumes(id, folder, series, series_title, label, stamp, added_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, unixepoch())
                 ON CONFLICT(id) DO UPDATE SET
                     folder = excluded.folder,
                     series = excluded.series,
                     series_title = excluded.series_title,
                     label = excluded.label,
                     pages = CASE WHEN stamp = excluded.stamp THEN pages END,
                     problem = NULL,
                     stamp = excluded.stamp",
            )?;
            for book in found {
                see.execute([&book.id])?;
                save.execute(params![
                    book.id,
                    folder,
                    book.series,
                    book.series_title,
                    book.label,
                    book.stamp
                ])?;
            }
        }
        change.execute(
            "DELETE FROM volumes WHERE folder = ?1 AND id NOT IN (SELECT id FROM seen)",
            [folder],
        )?;
        change.commit()?;
        Ok(())
    }

    /// Stores what was learned by opening these books: pages and colour, or why they do not open.
    pub fn save_details(&mut self, all: &[(String, Result<Details, String>)]) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for (id, details) in all {
            match details {
                Ok(Details {
                    pages,
                    accent,
                    size,
                    about,
                }) => {
                    let translator = about.as_ref().map(|a| &a.translator);
                    let translator = translator.filter(|name| !name.is_empty());
                    let about = about.as_ref().map(serde_json::to_string).transpose()?;
                    let accent = accent.map(|[r, g, b]| u32::from_be_bytes([0, r, g, b]));
                    change.execute(
                        "UPDATE volumes SET pages = ?2, accent = ?3, size = ?4, about = ?5,
                             translator = ?6, problem = NULL WHERE id = ?1",
                        params![id, *pages as i64, accent, *size as i64, about, translator],
                    )?
                }
                Err(why) => change.execute(
                    "UPDATE volumes SET problem = ?2 WHERE id = ?1",
                    params![id, why],
                )?,
            };
        }
        change.commit()?;
        Ok(())
    }

    /// Every book in the library with its progress, in no particular order.
    pub fn volumes(&self) -> Result<Vec<Row>> {
        let mut query = self.db.prepare_cached(
            "SELECT v.id, v.folder, v.series, v.series_title, v.label, v.added_at, v.pages,
                    v.accent, v.problem, b.progress, coalesce(b.read_at, 0), v.size, v.about,
                    v.translator
             FROM volumes v LEFT JOIN books b ON b.id = v.id",
        )?;
        let rows = query.query_map([], |r| {
            let accent: Option<u32> = r.get(7)?;
            let progress: Option<String> = r.get(9)?;
            let about: Option<String> = r.get(12)?;
            let translator: Option<String> = r.get(13)?;
            let id: String = r.get(0)?;
            Ok(Row {
                folder: r.get(1)?,
                series: r.get(2)?,
                series_title: r.get(3)?,
                about: about.and_then(|a| serde_json::from_str(&a).ok()),
                volume: Volume {
                    translator: translator.unwrap_or_else(|| shelf::translator_of(&id)),
                    id,
                    label: r.get(4)?,
                    added_at: r.get(5)?,
                    pages: r.get::<_, Option<i64>>(6)?.map(|n| n as usize),
                    accent: accent.map(|c| {
                        let [_, r, g, b] = c.to_be_bytes();
                        [r, g, b]
                    }),
                    size: r.get::<_, Option<i64>>(11)?.map(|n| n as u64),
                    problem: r.get(8)?,
                    progress: progress.and_then(|p| serde_json::from_str(&p).ok()),
                    read_at: r.get(10)?,
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What was looked up, by the keys of the series in small letters.
    pub fn looked(&self) -> Result<HashMap<String, Looked>> {
        let mut query = self
            .db
            .prepare_cached("SELECT series, value, at FROM looked")?;
        let mut rows = query.query([])?;
        let mut all = HashMap::new();
        while let Some(row) = rows.next()? {
            // A damaged one is looked up again.
            if let Ok(looked) = serde_json::from_str::<Looked>(&row.get::<_, String>(1)?) {
                let key = row.get::<_, String>(0)?.to_lowercase();
                let at = row.get(2)?;
                all.insert(key, Looked { at, ..looked });
            }
        }
        Ok(all)
    }

    /// Stores what was looked up for a series. What was chosen by hand is only replaced by hand.
    pub fn save_looked(&mut self, series: &str, looked: &Looked) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let old: Option<String> = change
            .query_row(
                "SELECT value FROM looked WHERE series = ?1",
                [series],
                |r| r.get(0),
            )
            .optional()?;
        let old: Looked = old
            .and_then(|o| serde_json::from_str(&o).ok())
            .unwrap_or_default();
        // Chosen while it was being looked up.
        if old.chosen && !looked.chosen {
            return Ok(());
        }
        change.execute(
            "INSERT OR REPLACE INTO looked VALUES(?1, ?2, unixepoch())",
            params![series, serde_json::to_string(looked)?],
        )?;
        change.commit()?;
        Ok(())
    }

    /// The series with a rating, by their keys in small letters.
    pub fn ratings(&self) -> Result<HashMap<String, Stars>> {
        let mut query = self
            .db
            .prepare_cached("SELECT series, half_stars FROM ratings")?;
        let rows = query.query_map([], |r| {
            let key = r.get::<_, String>(0)?.to_lowercase();
            Ok((key, Stars::of_halves(r.get(1)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The status and note of every series that has one, by their keys in small letters.
    pub fn marks(&self) -> Result<HashMap<String, (Option<Status>, String)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT series, status, note FROM marks")?;
        let rows = query.query_map([], |r| {
            let key = r.get::<_, String>(0)?.to_lowercase();
            let status = r.get::<_, Option<String>>(1)?;
            Ok((
                key,
                (status.as_deref().and_then(Status::of_code), r.get(2)?),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Gives these series a status by their keys, or takes it away. Notes stay.
    pub fn set_status<S: AsRef<str>>(
        &mut self,
        series: &[S],
        status: Option<Status>,
    ) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for one in series.iter().map(AsRef::as_ref) {
            change.execute(
                "INSERT INTO marks(series, status) VALUES(?1, ?2)
                 ON CONFLICT(series) DO UPDATE SET status = excluded.status",
                params![one, status.map(Status::code)],
            )?;
        }
        change.commit()?;
        Ok(())
    }

    /// Writes down a note on a series by its key. An empty one is none.
    pub fn set_note(&self, series: &str, note: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO marks(series, note) VALUES(?1, ?2)
             ON CONFLICT(series) DO UPDATE SET note = excluded.note",
            params![series, note],
        )?;
        Ok(())
    }

    /// Rates a series by its key, or takes its rating away. It stays when the series is gone.
    pub fn rate<S: AsRef<str>>(&mut self, series: &[S], stars: Option<Stars>) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for one in series.iter().map(AsRef::as_ref) {
            match stars {
                Some(stars) => change.execute(
                    "INSERT OR REPLACE INTO ratings VALUES(?1, ?2)",
                    params![one, stars.halves()],
                )?,
                None => change.execute("DELETE FROM ratings WHERE series = ?1", [one])?,
            };
        }
        change.commit()?;
        Ok(())
    }

    /// Puts an online series into the library, or stores what is new about it. Returns how many
    /// chapters are new.
    pub fn save_online(&mut self, series: &online::Series) -> Result<usize> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id = series.id();
        let mut series = series.clone();
        let old: Vec<String> = change
            .prepare("SELECT value FROM chapters WHERE series = ?1 ORDER BY place")?
            .query_map([&id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let old: Vec<Chapter> = old
            .iter()
            .filter_map(|c| serde_json::from_str(c).ok())
            .collect();
        let downloaded: BTreeSet<String> = change
            .prepare("SELECT chapter FROM downloads WHERE series = ?1 AND path IS NOT NULL")?
            .query_map([&id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        series.keep(&old, |chapter| downloaded.contains(chapter));
        let series = &series;
        change.execute(
            "INSERT INTO online VALUES(?1, ?2, unixepoch())
             ON CONFLICT(id) DO UPDATE SET value = excluded.value",
            params![id, serde_json::to_string(series)?],
        )?;
        let known: HashMap<String, i64> = change
            .prepare("SELECT id, added_at FROM chapters WHERE series = ?1")?
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        change.execute("DELETE FROM chapters WHERE series = ?1", [&id])?;
        let mut new = 0;
        {
            let mut save = change.prepare(
                "INSERT INTO chapters VALUES(?1, ?2, ?3, ?4, coalesce(?5, unixepoch()))",
            )?;
            for (place, chapter) in series.chapters.iter().enumerate() {
                let one = series.chapter_id(chapter);
                let added_at = known.get(&one);
                new += usize::from(added_at.is_none());
                let value = serde_json::to_string(chapter)?;
                save.execute(params![one, id, place as i64, value, added_at])?;
            }
        }
        change.commit()?;
        Ok(new)
    }

    /// Puts `new` in the library in place of the online series `old`, with what was read and
    /// bookmarked in it as `carried` says, and the status, note and rating of `old`. Downloaded
    /// files of `old` stay.
    pub fn migrate(
        &mut self,
        old: &str,
        new: &online::Series,
        carried: &online::migrate::Carried,
    ) -> Result<()> {
        self.save_online(new)?;
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let key = new.id();
        for (id, progress, read_at) in &carried.progress {
            // What was read there already stays, if it was finished or read later.
            change.execute(
                "INSERT INTO books VALUES(?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET progress = excluded.progress,
                     read_at = excluded.read_at
                 WHERE NOT coalesce(json_extract(books.progress, '$.finished'), 0)
                     AND books.read_at < excluded.read_at",
                params![id, serde_json::to_string(progress)?, read_at],
            )?;
        }
        for (id, note) in &carried.bookmarks {
            change.execute(
                "INSERT OR REPLACE INTO bookmarks VALUES(?1, ?2)",
                params![id, note],
            )?;
        }
        change.execute(
            "INSERT OR REPLACE INTO marks(series, status, note)
             SELECT ?2, status, note FROM marks WHERE series = ?1",
            params![old, key],
        )?;
        change.execute(
            "INSERT OR REPLACE INTO ratings SELECT ?2, half_stars FROM ratings WHERE series = ?1",
            params![old, key],
        )?;
        change.commit()?;
        self.remove_online(old)
    }

    /// Takes an online series out of the library. Reading progress and downloaded files stay.
    pub fn remove_online(&self, id: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM downloads WHERE series = ?1 AND path IS NULL",
            [id],
        )?;
        self.db.execute("DELETE FROM online WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The online series in the library, and when each of their chapters was added.
    pub fn online(&self) -> Result<Vec<(online::Series, Vec<i64>)>> {
        let mut chapters: HashMap<String, (Vec<Chapter>, Vec<i64>)> = HashMap::new();
        let mut query = self.db.prepare_cached(
            "SELECT series, value, added_at FROM chapters ORDER BY series, place",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let (all, times) = chapters.entry(row.get(0)?).or_default();
            all.push(serde_json::from_str(&row.get::<_, String>(1)?)?);
            times.push(row.get(2)?);
        }
        let mut query = self.db.prepare_cached("SELECT id, value FROM online")?;
        let mut rows = query.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let mut series: online::Series = serde_json::from_str(&row.get::<_, String>(1)?)?;
            let (all, times) = chapters
                .remove(&row.get::<_, String>(0)?)
                .unwrap_or_default();
            series.chapters = all;
            found.push((series, times));
        }
        Ok(found)
    }

    /// One online series of the library, if it is there.
    pub fn online_series(&self, id: &str) -> Result<Option<online::Series>> {
        let text: Option<String> = self
            .db
            .prepare_cached("SELECT value FROM online WHERE id = ?1")?
            .query_row([id], |r| r.get(0))
            .optional()?;
        let Some(text) = text else { return Ok(None) };
        let mut series: online::Series = serde_json::from_str(&text)?;
        let mut query = self
            .db
            .prepare_cached("SELECT value FROM chapters WHERE series = ?1 ORDER BY place")?;
        let mut rows = query.query([id])?;
        while let Some(row) = rows.next()? {
            let chapter = serde_json::from_str(&row.get::<_, String>(0)?)?;
            series.chapters.push(chapter);
        }
        Ok(Some(series))
    }

    /// Remembers chapters that are to be downloaded, in this order.
    pub fn want(&mut self, series: &str, chapters: &[String]) -> Result<()> {
        let change = self.db.transaction()?;
        for chapter in chapters {
            change.execute(
                "INSERT INTO downloads VALUES(?1, ?2, NULL, unixepoch())
                 ON CONFLICT(chapter) DO NOTHING",
                [chapter, series],
            )?;
        }
        change.commit()?;
        Ok(())
    }

    /// The series and ids of chapters that are still to be downloaded.
    pub fn wanted(&self) -> Result<Vec<(String, String)>> {
        let mut query = self.db.prepare_cached(
            "SELECT series, chapter FROM downloads WHERE path IS NULL ORDER BY rowid",
        )?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `path` begins at the save folder, and has `/` between its parts.
    pub fn save_download(&self, series: &str, chapter: &str, path: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO downloads VALUES(?1, ?2, ?3, unixepoch())
             ON CONFLICT(chapter) DO UPDATE SET path = excluded.path, added_at = excluded.added_at",
            [chapter, series, path],
        )?;
        Ok(())
    }

    pub fn forget_download(&self, chapter: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM downloads WHERE chapter = ?1", [chapter])?;
        Ok(())
    }

    /// When chapters were downloaded, in seconds since 1970, by their ids.
    pub fn download_times(&self) -> Result<HashMap<String, i64>> {
        let mut query = self
            .db
            .prepare_cached("SELECT chapter, added_at FROM downloads")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The series and paths of all files, as `save_download` got them.
    pub fn download_paths(&self) -> Result<Vec<(String, String)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT series, path FROM downloads WHERE path IS NOT NULL")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The files of downloaded chapters, by the ids of these.
    pub fn downloads(&self) -> Result<HashMap<String, PathBuf>> {
        let Some(folder) = &self.folder else {
            return Ok(HashMap::new());
        };
        let mut query = self
            .db
            .prepare_cached("SELECT chapter, path FROM downloads WHERE path IS NOT NULL")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        let mut all = HashMap::new();
        for row in rows {
            let (chapter, path) = row?;
            all.insert(chapter, downloads::whole(folder, &path));
        }
        Ok(all)
    }

    /// Forgets files that the user has deleted or moved.
    pub fn forget_lost_downloads(&self) -> Result<()> {
        for (chapter, file) in self.downloads()? {
            if !file.is_file() {
                self.forget_download(&chapter)?;
            }
        }
        Ok(())
    }

    /// The progress in every online chapter, with when it was read.
    pub fn online_progress(&self) -> Result<HashMap<String, (Progress, i64)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, progress, read_at FROM books WHERE id LIKE 'online:%'")?;
        let rows = query.query_map([], |r| {
            Ok((r.get(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?;
        let mut all = HashMap::new();
        for row in rows {
            let (id, text, read_at) = row?;
            if let Ok(progress) = serde_json::from_str(&text) {
                all.insert(id, (progress, read_at));
            }
        }
        Ok(all)
    }

    /// Marks books as read or unread. What was chosen for them, such as the layout, stays.
    pub fn mark(&mut self, volumes: &[Volume], read: bool) -> Result<()> {
        let change = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for volume in volumes {
            let old: Option<String> = change
                .query_row(
                    "SELECT progress FROM books WHERE id = ?1",
                    [&volume.id],
                    |r| r.get(0),
                )
                .optional()?;
            let known = old.is_some();
            let mut progress: Progress = old
                .and_then(|p| serde_json::from_str(&p).ok())
                .unwrap_or_default();
            if progress.finished == read && known == read {
                continue;
            }
            progress.finished = read;
            progress.page = 0;
            progress.within = 0.0;
            if progress.title.is_empty() {
                progress.title.clone_from(&volume.label);
            }
            progress.pages = progress.pages.max(volume.pages.unwrap_or(1));
            // Marking is not reading, so the time read last does not change.
            change.execute(
                "INSERT INTO books VALUES(?1, ?2, 0)
                 ON CONFLICT(id) DO UPDATE SET progress = excluded.progress,
                     read_at = CASE WHEN ?3 THEN read_at ELSE 0 END",
                params![volume.id, serde_json::to_string(&progress)?, read],
            )?;
        }
        change.commit()?;
        Ok(())
    }

    /// Seconds a page takes you, once you have read enough pages to say.
    pub fn pace(&self) -> Result<Option<f64>> {
        let (seconds, pages): (i64, i64) = self.db.query_row(
            "SELECT coalesce(sum(seconds), 0), coalesce(sum(pages), 0) FROM sittings",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((pages >= 100).then_some(seconds as f64 / pages as f64))
    }

    /// Stores one sitting with a book. Saving the same one again replaces it.
    pub fn save_sitting(&self, id: &str, sitting: &Sitting) -> Result<()> {
        self.db
            .prepare_cached("INSERT OR REPLACE INTO sittings VALUES(?1, ?2, ?3, ?4)")?
            .execute(params![
                sitting.started_at,
                id,
                sitting.time.as_secs() as i64,
                sitting.pages as i64
            ])?;
        Ok(())
    }

    /// Counts days by the clock of this PC.
    pub fn stats(&self) -> Result<Stats> {
        // `ago` counts back from now, so that days without reading are there too.
        let buckets = |most: i64,
                       unit: &str,
                       start: &str,
                       form: &str,
                       with_year: bool|
         -> Result<Vec<Bucket>> {
            let mut query = self.db.prepare(&format!(
                "WITH RECURSIVE n(ago) AS (SELECT {most} UNION ALL SELECT ago - 1 FROM n WHERE ago > 0),
                 times AS (
                     SELECT strftime('{form}', started_at / 1000, 'unixepoch', 'localtime') AS time,
                            sum(seconds) AS seconds, sum(pages) AS pages
                     FROM sittings GROUP BY time
                 ),
                 all_times AS (
                     SELECT strftime('{form}', 'now', 'localtime', '{start}', '-' || ago || ' {unit}')
                         AS time FROM n
                 )
                 SELECT time, coalesce(seconds, 0), coalesce(pages, 0)
                 FROM all_times LEFT JOIN times USING(time) ORDER BY time"
            ))?;
            let rows = query.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            rows.map(|row| {
                let (time, seconds, pages) = row?;
                Ok(Bucket {
                    label: label(&time, with_year),
                    seconds: seconds as u64,
                    pages: pages as u64,
                })
            })
            .collect()
        };
        let days = buckets(29, "days", "start of day", "%Y-%m-%d", false)?;
        let months = buckets(11, "months", "start of month", "%Y-%m", false)?;
        // Months and years that began since the first sitting.
        let (past_months, past_years): (i64, i64) = self.db.query_row(
            "WITH ends AS (
                 SELECT date('now', 'localtime') AS now,
                        coalesce(date(min(started_at) / 1000, 'unixepoch', 'localtime'),
                                 date('now', 'localtime')) AS first
                 FROM sittings
             ),
             years AS (
                 SELECT strftime('%Y', now) - strftime('%Y', first) AS years,
                        strftime('%m', now) - strftime('%m', first) AS months FROM ends
             )
             SELECT years * 12 + months, years FROM years",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let all = if past_months < MOST_MONTHS {
            buckets(
                past_months.max(11),
                "months",
                "start of month",
                "%Y-%m",
                true,
            )?
        } else {
            buckets(past_years, "years", "start of year", "%Y", false)?
        };
        let (seconds, pages): (i64, i64) = self.db.query_row(
            "SELECT coalesce(sum(seconds), 0), coalesce(sum(pages), 0) FROM sittings",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let ago: Vec<i64> = self
            .db
            .prepare(
                "SELECT DISTINCT CAST(julianday('now', 'localtime', 'start of day')
                     - julianday(started_at / 1000, 'unixepoch', 'localtime', 'start of day')
                     AS INTEGER) AS ago
                 FROM sittings ORDER BY ago",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Today is not over yet, so yesterday is enough.
        let first = ago.first().copied().filter(|&n| n <= 1);
        let streak = first.map_or(0, |first| {
            ago.iter()
                .zip(first..)
                .take_while(|(there, wanted)| *there == wanted)
                .count()
        });
        let books = self
            .db
            .prepare(
                "SELECT s.id, coalesce(json_extract(b.progress, '$.title'), s.id), sum(s.seconds)
                 FROM sittings s LEFT JOIN books b ON b.id = s.id GROUP BY s.id",
            )?
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Stats {
            days,
            months,
            all,
            seconds: seconds as u64,
            pages: pages as u64,
            streak,
            books,
        })
    }

    /// The books opened last, newest first, without those taken out of the history since.
    pub fn history(&self, most: usize) -> Result<Vec<Seen>> {
        let mut query = self.db.prepare_cached(
            "SELECT b.id, b.progress,
                    strftime('%Y-%m-%d', b.read_at / 1000, 'unixepoch', 'localtime'),
                    strftime('%H:%M', b.read_at / 1000, 'unixepoch', 'localtime')
             FROM books b
             WHERE b.read_at > 0 AND NOT EXISTS (
                 SELECT 1 FROM forgotten f WHERE f.id = b.id AND f.read_at >= b.read_at
             )
             ORDER BY b.read_at DESC LIMIT ?1",
        )?;
        let rows = query.query_map([most as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get(2)?,
                r.get(3)?,
            ))
        })?;
        let mut found = Vec::new();
        for row in rows {
            let (id, text, day, time) = row?;
            if let Ok(progress) = serde_json::from_str(&text) {
                found.push(Seen {
                    id,
                    progress,
                    day,
                    time,
                });
            }
        }
        Ok(found)
    }

    /// Takes a book out of the history until it is read again. Its place in it stays.
    pub fn forget_history(&self, id: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO forgotten
             SELECT id, read_at FROM books WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    /// How many milliseconds the clock here is ahead of UTC, now.
    pub fn local_offset(&self) -> Result<i64> {
        let seconds: i64 = self.db.query_row(
            "SELECT CAST(round((julianday('now', 'localtime') - julianday('now')) * 86400)
                 AS INTEGER)",
            [],
            |row| row.get(0),
        )?;
        Ok(seconds * 1000)
    }

    /// The notes of bookmarked books and chapters, by their ids in small letters. A note can be
    /// empty.
    pub fn bookmarks(&self) -> Result<HashMap<String, String>> {
        let mut query = self.db.prepare_cached("SELECT id, note FROM bookmarks")?;
        let rows = query.query_map([], |r| {
            Ok((r.get::<_, String>(0)?.to_lowercase(), r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Bookmarks a book or chapter with a note, or takes the bookmark away with `None`.
    pub fn bookmark(&self, id: &str, note: Option<&str>) -> Result<()> {
        match note {
            Some(note) => self.db.execute(
                "INSERT OR REPLACE INTO bookmarks VALUES(?1, ?2)",
                params![id, note],
            )?,
            None => self
                .db
                .execute("DELETE FROM bookmarks WHERE id = ?1", [id])?,
        };
        Ok(())
    }

    /// Today and yesterday, as `Seen::day` writes them.
    pub fn today(&self) -> Result<(String, String)> {
        Ok(self.db.query_row(
            "SELECT date('now', 'localtime'), date('now', 'localtime', '-1 day')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// The books read last, newest first.
    pub fn recent(&self, most: usize) -> Result<Vec<(String, Progress)>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, progress FROM books WHERE read_at > 0 ORDER BY read_at DESC LIMIT ?1",
        )?;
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

/// Can be repeated, and is at every start.
fn marks_table(change: &Connection) -> Result<()> {
    change.execute_batch(
        "CREATE TABLE IF NOT EXISTS marks(
             series TEXT PRIMARY KEY COLLATE NOCASE,
             status TEXT,
             note TEXT NOT NULL DEFAULT ''
         ) WITHOUT ROWID;",
    )?;
    Ok(())
}

/// Can be repeated, and is at every start: builds with different changes may share one file.
fn ratings_table(change: &Connection) -> Result<()> {
    change.execute_batch(
        "CREATE TABLE IF NOT EXISTS ratings(
             series TEXT PRIMARY KEY COLLATE NOCASE,
             half_stars INTEGER NOT NULL CHECK(half_stars BETWEEN 0 AND 10)
         ) WITHOUT ROWID;",
    )?;
    Ok(())
}

/// "Jan 5", "Jan" or "2027", from "2027-01-05", "2027-01" or "2027". A month can have its year,
/// for when the same one comes more than once.
fn label(time: &str, with_year: bool) -> String {
    let mut parts = time.split('-');
    let year = parts.next().unwrap_or_default();
    let mut parts = parts.filter_map(|p| p.parse::<usize>().ok());
    match (parts.next().map(|m| MONTHS[(m - 1).min(11)]), parts.next()) {
        (Some(month), Some(day)) => format!("{month} {day}"),
        (Some(month), None) if with_year => format!("{month} {year}"),
        (Some(month), None) => month.to_owned(),
        (None, _) => year.to_owned(),
    }
}

/// Milliseconds since 1970, now.
pub fn now_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |d| d.as_millis() as i64)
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

    fn found(id: &str, stamp: i64) -> Found {
        Found {
            id: id.into(),
            series: "s".into(),
            series_title: "S".into(),
            label: id.into(),
            stamp,
        }
    }

    fn known(store: &Store) -> Vec<(String, Option<usize>)> {
        let mut all: Vec<_> = store
            .volumes()
            .unwrap()
            .into_iter()
            .map(|r| (r.volume.id, r.volume.pages))
            .collect();
        all.sort();
        all
    }

    #[test]
    fn a_library_folder_is_kept_up_to_date() {
        let mut store = Store::in_memory();
        store.add_folder(Path::new("/manga/a")).unwrap();
        let folder = store.folders().unwrap()[0].0;
        store
            .save_found(folder, &[found("1", 1), found("2", 1)])
            .unwrap();
        let details = Details {
            pages: 9,
            accent: Some([255, 1, 2]),
            size: 5_000_000_000,
            about: None,
        };
        store
            .save_details(&[
                ("1".into(), Ok(details.clone())),
                ("2".into(), Ok(details.clone())),
                // Not in the library any more.
                ("3".into(), Ok(details)),
            ])
            .unwrap();
        let volumes = store.volumes().unwrap();
        assert_eq!(volumes.len(), 2);
        assert_eq!(volumes[0].volume.accent, Some([255, 1, 2]));
        // One changed, one is gone, one is new.
        store
            .save_found(folder, &[found("1", 2), found("4", 1)])
            .unwrap();
        assert_eq!(known(&store), [("1".into(), None), ("4".into(), None)]);

        // A folder inside is refused, and one around it takes its place.
        assert!(store.add_folder(Path::new("/Manga/A/b")).is_err());
        store.add_folder(Path::new("/manga/ab")).unwrap();
        store.add_folder(Path::new("/manga")).unwrap();
        assert_eq!(store.folders().unwrap().len(), 1);
        assert_eq!(known(&store).len(), 2);

        // Removed while it was being looked through.
        let folder = store.folders().unwrap()[0].0;
        store.remove_folder(folder).unwrap();
        store.save_found(folder, &[found("1", 2)]).unwrap();
        assert!(known(&store).is_empty());
    }

    #[test]
    fn marking_keeps_what_was_chosen_for_a_book() {
        let mut store = Store::in_memory();
        store.add_folder(Path::new("/manga")).unwrap();
        store
            .save_found(1, &[found("1", 1), found("2", 1)])
            .unwrap();
        let begun = Progress {
            page: 5,
            pages: 9,
            layout: Some(Layout::Single),
            ..Default::default()
        };
        store.save_progress("1", &begun).unwrap();
        let volumes = |store: &Store| -> Vec<Volume> {
            let mut all: Vec<_> = store
                .volumes()
                .unwrap()
                .into_iter()
                .map(|r| r.volume)
                .collect();
            all.sort_by(|a, b| a.id.cmp(&b.id));
            all
        };
        let all = volumes(&store);
        store.mark(&all, true).unwrap();
        let read = volumes(&store);
        assert!(read.iter().all(|v| v.progress.as_ref().unwrap().finished));
        assert_eq!(read[0].read_at, all[0].read_at);
        store.mark(&read, false).unwrap();
        let unread = volumes(&store);
        let first = unread[0].progress.as_ref().unwrap();
        assert_eq!((first.finished, first.page), (false, 0));
        assert_eq!(first.layout, Some(Layout::Single));
        assert!(unread.iter().all(|v| v.read_at == 0));
        assert!(store.recent(9).unwrap().is_empty());
    }

    #[test]
    fn stats_count_days_and_streaks() {
        let store = Store::in_memory();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let day = 24 * 3600 * 1000;
        // Yesterday and the two days before, then a gap.
        for (ago, seconds) in [(1, 60), (1, 30), (2, 100), (3, 100), (6, 1000), (400, 5)] {
            let sitting = Sitting {
                started_at: now - ago * day + seconds,
                time: Duration::from_secs(seconds as u64),
                pages: 2,
            };
            store.save_sitting("a", &sitting).unwrap();
        }
        let stats = store.stats().unwrap();
        assert_eq!((stats.days.len(), stats.months.len()), (30, 12));
        let last: Vec<u64> = stats.days.iter().rev().take(7).map(|d| d.seconds).collect();
        assert_eq!(last, [0, 90, 100, 100, 0, 0, 1000]);
        assert_eq!((stats.seconds, stats.pages, stats.streak), (1295, 12, 3));
        assert_eq!(stats.months.iter().map(|m| m.seconds).sum::<u64>(), 1290);
        assert_eq!(stats.books, [("a".into(), "a".into(), 1295)]);
        assert_eq!(Store::in_memory().stats().unwrap().streak, 0);
    }

    #[test]
    fn no_stars_are_not_the_same_as_no_rating() {
        let mut store = Store::in_memory();
        assert!(store.ratings().unwrap().is_empty());
        store.rate(&[r"D:\Manga\A"], Some(Stars::NONE)).unwrap();
        store
            .rate(&["online:b"], Some(Stars::of_halves(9)))
            .unwrap();
        let all = store.ratings().unwrap();
        assert_eq!(all[r"d:\manga\a"], Stars::NONE);
        assert_eq!(all["online:b"].to_string(), "4.5 stars");
        // The same series again, and then not rated any more.
        store
            .rate(&[r"d:\manga\a"], Some(Stars::of_halves(2)))
            .unwrap();
        assert_eq!(store.ratings().unwrap()[r"d:\manga\a"].halves(), 2);
        store.rate(&[r"D:\manga\a"], None).unwrap();
        assert_eq!(store.ratings().unwrap().len(), 1);
    }

    #[test]
    fn history_is_newest_first_and_forgets_only_what_was_read_then() {
        let store = Store::in_memory();
        let read = |id: &str, title: &str, at: i64| {
            let progress = Progress {
                title: title.into(),
                page: 2,
                pages: 9,
                ..Default::default()
            };
            store.save_progress(id, &progress).unwrap();
            store
                .db
                .execute(
                    "UPDATE books SET read_at = ?2 WHERE id = ?1",
                    params![id, at],
                )
                .unwrap();
        };
        // Midday in the middle of 2026, so that no time zone moves it to another day.
        let day = 1_782_000_000_000;
        read("a", "A, Chapter 1", day);
        read("b", "B, Chapter 7", day + 60_000);
        read("c", "C", day - 86_400_000);
        let ids = |store: &Store| -> Vec<String> {
            store
                .history(10)
                .unwrap()
                .into_iter()
                .map(|h| h.id)
                .collect()
        };
        assert_eq!(ids(&store), ["b", "a", "c"]);
        let all = store.history(10).unwrap();
        assert_eq!(all[0].progress.title, "B, Chapter 7");
        assert_eq!(all[0].day, all[1].day);
        assert_ne!(all[1].day, all[2].day);
        assert_eq!(store.history(1).unwrap().len(), 1);

        store.forget_history("a").unwrap();
        assert_eq!(ids(&store), ["b", "c"]);
        // Read again, it is back.
        read("a", "A, Chapter 1", day + 120_000);
        assert_eq!(ids(&store), ["a", "b", "c"]);
    }

    #[test]
    fn a_pace_is_known_after_enough_pages() {
        let store = Store::in_memory();
        let sit = |at: i64, seconds: u64, pages: usize| {
            let sitting = Sitting {
                started_at: at,
                time: Duration::from_secs(seconds),
                pages,
            };
            store.save_sitting("a", &sitting).unwrap();
        };
        sit(1, 600, 60);
        assert_eq!(store.pace().unwrap(), None, "60 pages say too little");
        sit(2, 900, 90);
        assert_eq!(store.pace().unwrap(), Some(10.0));
    }

    #[test]
    fn bookmarks_have_notes_that_can_be_left_out() {
        let store = Store::in_memory();
        assert!(store.bookmarks().unwrap().is_empty());
        store.bookmark(r"D:\Manga\A\1.cbz", Some("")).unwrap();
        store.bookmark("online:b|c", Some("The big fight")).unwrap();
        let all = store.bookmarks().unwrap();
        assert_eq!(all[r"d:\manga\a\1.cbz"], "");
        assert_eq!(all["online:b|c"], "The big fight");
        store.bookmark("online:B|c", Some("Better")).unwrap();
        store.bookmark(r"d:\manga\a\1.CBZ", None).unwrap();
        let all = store.bookmarks().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all["online:b|c"], "Better");
    }

    #[test]
    fn reader_settings_are_kept_by_series_then_category() {
        let paper = Look {
            behind: Behind::Paper,
            ..Look::of(&Settings::default())
        };
        let black = Look {
            behind: Behind::Black,
            ..paper
        };
        let category = |name: &str, look: Option<Look>| Category {
            name: name.into(),
            look,
            ..Default::default()
        };
        let mut settings = Settings {
            categories: vec![
                category("Plain", None),
                category("Night", Some(black)),
                category("Day", Some(paper)),
            ],
            ..Default::default()
        };
        let all = |_: &Category| true;
        assert_eq!(settings.keeper("akira", all), Some(Keeper::Category(1)));
        let not_night = |c: &Category| c.name != "Night";
        assert_eq!(
            settings.keeper("akira", not_night),
            Some(Keeper::Category(2))
        );
        assert_eq!(settings.keeper("akira", |_| false), None);
        settings.looks.insert("akira".into(), paper);
        let keeper = settings.keeper("akira", all).unwrap();
        assert_eq!(keeper, Keeper::Series("akira".into()));
        assert_eq!(settings.look(&keeper), Some(paper));

        // Kept, a look goes over the settings, and back.
        let mut view = Settings::default();
        paper.apply(&mut view);
        assert_eq!(view.behind, Behind::Paper);
        assert_eq!(Look::of(&view), paper);
    }

    #[test]
    fn a_status_and_a_note_are_kept_apart() {
        let mut store = Store::in_memory();
        assert!(store.marks().unwrap().is_empty());
        store
            .set_status(&[r"D:\Manga\A", "online:b"], Some(Status::Dropped))
            .unwrap();
        store
            .set_note(r"d:\manga\a", "Stopped at the time skip")
            .unwrap();
        let all = store.marks().unwrap();
        assert_eq!(
            all[r"d:\manga\a"],
            (Some(Status::Dropped), "Stopped at the time skip".into())
        );
        assert_eq!(all["online:b"], (Some(Status::Dropped), String::new()));
        // Taking the status away keeps the note.
        store.set_status(&[r"d:\manga\A"], None).unwrap();
        store
            .set_status(&["online:b"], Some(Status::Planned))
            .unwrap();
        let all = store.marks().unwrap();
        assert_eq!(
            all[r"d:\manga\a"],
            (None, "Stopped at the time skip".into())
        );
        assert_eq!(all["online:b"].0, Some(Status::Planned));
        assert_eq!(Status::OnHold.name(), "On hold");
    }

    #[test]
    fn stars_are_written_like_people_do() {
        let words: Vec<String> = [0, 1, 2, 3, 10, 99]
            .map(|n| Stars::of_halves(n).to_string())
            .into();
        let expected = [
            "0 stars",
            "0.5 stars",
            "1 star",
            "1.5 stars",
            "5 stars",
            "5 stars",
        ];
        assert_eq!(words, expected);
    }

    fn months_ago(store: &Store, months: u32) -> i64 {
        let start = "strftime('%s', 'now', 'localtime', 'start of month', ?1, '+10 days', 'utc')";
        store
            .db
            .query_row(
                &format!("SELECT CAST({start} AS INTEGER) * 1000"),
                [format!("-{months} months")],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn sit(store: &Store, started_at: i64, seconds: u64) {
        let sitting = Sitting {
            started_at,
            time: Duration::from_secs(seconds),
            pages: 1,
        };
        store.save_sitting("a", &sitting).unwrap();
    }

    #[test]
    fn all_time_goes_back_to_the_first_sitting() {
        let store = Store::in_memory();
        // A year at least, so that the first days are not one lonely bar.
        assert_eq!(store.stats().unwrap().all.len(), 12);
        sit(&store, months_ago(&store, 0), 7);
        sit(&store, months_ago(&store, 20), 50);
        let all = store.stats().unwrap().all;
        assert_eq!(all.len(), 21);
        assert_eq!((all[0].seconds, all[20].seconds), (50, 7));
        // With the year, since a month comes more than once.
        let (month, year) = all[0].label.split_once(' ').unwrap();
        assert!(MONTHS.contains(&month) && year.parse::<u32>().unwrap() > 2000);

        // Many years are counted by year, and nothing is left out.
        sit(&store, months_ago(&store, 120), 300);
        let all = store.stats().unwrap().all;
        assert_eq!(all.len(), 11);
        assert_eq!(all[0].seconds, 300);
        assert!(all.iter().all(|y| y.label.parse::<u32>().is_ok()));
        assert_eq!(all.iter().map(|y| y.seconds).sum::<u64>(), 357);
    }

    #[test]
    fn a_file_from_the_first_version_is_upgraded() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("reader.db");
        Connection::open(&file)
            .unwrap()
            .execute_batch(
                r#"CREATE TABLE settings(one INTEGER PRIMARY KEY CHECK(one = 1), value TEXT NOT NULL);
                CREATE TABLE books(id TEXT PRIMARY KEY COLLATE NOCASE, progress TEXT NOT NULL,
                    read_at INTEGER NOT NULL) WITHOUT ROWID;
                CREATE INDEX books_by_time ON books(read_at DESC);
                INSERT INTO books VALUES('a', '{"title":"A","page":3}', 5);
                PRAGMA user_version = 1;"#,
            )
            .unwrap();
        let mut store = Store::open(&file).unwrap();
        assert_eq!(store.recent(5).unwrap()[0].1.page, 3);
        assert!(store.folders().unwrap().is_empty());
        store.rate(&["a"], Some(Stars::NONE)).unwrap();
        assert_eq!(store.ratings().unwrap().len(), 1);
    }

    #[test]
    fn a_series_moves_to_another_source() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open(&folder.path().join("reader.db")).unwrap();
        let old = online_series(&["a"]);
        store.save_online(&old).unwrap();
        store.set_note(&old.id(), "mine").unwrap();
        store.rate(&[old.id()], Some(Stars::of_halves(8))).unwrap();
        let mut new = online_series(&["x"]);
        new.source = "8".into();
        let read = Progress {
            finished: true,
            ..Default::default()
        };
        let carried = online::migrate::Carried {
            progress: vec![(new.chapter_id(&new.chapters[0]), read.clone(), 1234)],
            bookmarks: vec![(new.chapter_id(&new.chapters[0]), "note".into())],
        };
        // Read further there already: that stays.
        let there = (
            new.chapter_id(&new.chapters[0]),
            Progress {
                page: 3,
                ..read.clone()
            },
        );
        store.save_progress(&there.0, &there.1).unwrap();
        let later = store.online_progress().unwrap()[&there.0].1;
        let carried_later = online::migrate::Carried {
            progress: vec![(there.0.clone(), Progress::default(), later - 1)],
            bookmarks: Vec::new(),
        };
        store.migrate(&old.id(), &new, &carried_later).unwrap();
        assert_eq!(store.online_progress().unwrap()[&there.0].0.page, 3);
        store.save_online(&old).unwrap();
        store.db.execute("DELETE FROM books", []).unwrap();
        store.migrate(&old.id(), &new, &carried).unwrap();
        assert!(store.online_series(&old.id()).unwrap().is_none());
        assert!(store.online_series(&new.id()).unwrap().is_some());
        let progress = store.online_progress().unwrap();
        assert_eq!(progress[&new.chapter_id(&new.chapters[0])], (read, 1234));
        assert_eq!(store.marks().unwrap()[&new.id().to_lowercase()].1, "mine");
        assert!(
            store
                .ratings()
                .unwrap()
                .contains_key(&new.id().to_lowercase())
        );
        let id = new.chapter_id(&new.chapters[0]).to_lowercase();
        assert_eq!(store.bookmarks().unwrap()[&id], "note");
    }

    fn online_series(chapters: &[&str]) -> online::Series {
        let chapter = |url: &&str| Chapter(serde_json::json!({"url": url, "name": url}));
        online::Series {
            source: "7".into(),
            site: "Site".into(),
            manga: online::Manga(serde_json::json!({"url": "/m", "title": "M"})),
            chapters: chapters.iter().map(chapter).collect(),
        }
    }

    #[test]
    fn downloads_are_kept_beside_the_library() {
        let folder = tempfile::tempdir().unwrap();
        let root = crate::book::whole_path(folder.path());
        let mut store = Store::open(&folder.path().join("reader.db")).unwrap();
        let series = online_series(&["a", "b"]);
        store.save_online(&series).unwrap();
        let ids: Vec<String> = series
            .chapters
            .iter()
            .map(|c| series.chapter_id(c))
            .collect();
        store.want(&series.id(), &ids).unwrap();
        store.want(&series.id(), &ids).unwrap();
        assert_eq!(
            store.wanted().unwrap(),
            [(series.id(), ids[0].clone()), (series.id(), ids[1].clone())]
        );
        store
            .save_download(&series.id(), &ids[0], "Site/M/a.cbz")
            .unwrap();
        assert_eq!(store.wanted().unwrap().len(), 1);
        let there = root.join("Site").join("M").join("a.cbz");
        assert_eq!(store.downloads().unwrap()[&ids[0]], there);
        // Asking for it again changes nothing.
        store.want(&series.id(), &ids[..1]).unwrap();
        assert_eq!(store.downloads().unwrap().len(), 1);

        // Files that are gone are forgotten, and those that are there are not.
        std::fs::create_dir_all(there.parent().unwrap()).unwrap();
        std::fs::write(&there, b"x").unwrap();
        store.forget_lost_downloads().unwrap();
        assert_eq!(store.downloads().unwrap().len(), 1);
        std::fs::remove_file(&there).unwrap();
        store.forget_lost_downloads().unwrap();
        assert!(store.downloads().unwrap().is_empty());
        assert_eq!(
            store.wanted().unwrap().len(),
            1,
            "what is still to come stays"
        );
        store.forget_download(&ids[1]).unwrap();
        assert!(store.wanted().unwrap().is_empty());
    }

    #[test]
    fn a_downloaded_chapter_stays_when_its_site_drops_it() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open(&folder.path().join("reader.db")).unwrap();
        let old = online_series(&["a", "b", "c", "d"]);
        store.save_online(&old).unwrap();
        for at in [0, 2] {
            let id = old.chapter_id(&old.chapters[at]);
            store.save_download(&old.id(), &id, "x.cbz").unwrap();
        }
        store.save_online(&online_series(&["b", "d", "e"])).unwrap();
        let (now, _) = store.online().unwrap().pop().unwrap();
        let urls: Vec<&str> = now.chapters.iter().map(Chapter::url).collect();
        assert_eq!(urls, ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn translators_of_known_books_are_read_once_more() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("reader.db");
        let details = |by: &str| Details {
            pages: 3,
            accent: None,
            size: 5,
            about: Some(About {
                year: Some(2000),
                translator: by.into(),
                ..Default::default()
            }),
        };
        let size = |store: &Store| store.volumes().unwrap()[0].volume.size;
        {
            let mut store = Store::open(&file).unwrap();
            store.add_folder(Path::new("/manga")).unwrap();
            store.save_found(1, &[found("[Name] 1.cbz", 1)]).unwrap();
            assert_eq!(store.volumes().unwrap()[0].volume.translator, "Name");
            store
                .save_details(&[("[Name] 1.cbz".into(), Ok(details("")))])
                .unwrap();
            // As an older version has left it.
            store.db.execute_batch("ALTER TABLE volumes DROP COLUMN translator; DROP TABLE downloads; PRAGMA user_version = 4;").unwrap();
        }
        let mut store = Store::open(&file).unwrap();
        assert_eq!(size(&store), None, "it is opened again");
        store
            .save_details(&[("[Name] 1.cbz".into(), Ok(details("File")))])
            .unwrap();
        drop(store);
        let store = Store::open(&file).unwrap();
        assert_eq!(size(&store), Some(5), "only once");
        assert_eq!(
            store.volumes().unwrap()[0].volume.translator,
            "File",
            "the file knows better"
        );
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

    #[test]
    fn cover_colours_start_off() {
        assert!(!Settings::default().follow);
        // Turned on by the old default, it goes off once with the new look.
        let settings: Settings = serde_json::from_str(r#"{"follow":true}"#).unwrap();
        assert!(!settings.follow);
        let kept: Settings = serde_json::from_str(r#"{"cover_colours":true}"#).unwrap();
        assert!(kept.follow);
    }
}
