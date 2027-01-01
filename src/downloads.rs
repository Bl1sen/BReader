//! Chapters of online series as files: `<save folder>/<source>/<series>/Chapter1.cbz`.

use crate::{
    book::Files,
    home::{COVERS, DATABASE, ONLINE},
    online::{Online, Series},
    picture,
    store::Store,
};
use anyhow::{Context, Result, bail};
use quick_xml::escape::escape;
use std::{
    collections::{HashMap, VecDeque},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// Windows does not allow more than 255 letters, and other programs want short paths.
const LONGEST: usize = 80;
const ENDING: &str = ".cbz";

/// Without what Windows does not allow in names.
fn clean(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name
        .trim_matches(['.', ' '])
        .chars()
        .take(LONGEST)
        .collect();
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "Untitled".to_owned();
    }
    let start = name.split('.').next().unwrap_or(name).trim_end();
    let start = start.to_ascii_uppercase();
    let numbered = |kind: &str| {
        let number = start.strip_prefix(kind);
        number.is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    // Windows takes these for devices.
    if ["CON", "PRN", "AUX", "NUL"].contains(&&start[..]) || numbered("COM") || numbered("LPT") {
        return format!("{name}_");
    }
    name.to_owned()
}

/// The folder of a source. Those of the app itself are beside it.
fn source_folder(site: &str) -> String {
    let name = clean(site);
    if [ONLINE, DATABASE, COVERS].contains(&&name.to_lowercase()[..]) {
        return format!("{name} (source)");
    }
    name
}

/// Where the files of a series go, from the save folder on. `taken` has the series and path of
/// every file so far.
fn series_folder(series: &Series, taken: &[(String, String)]) -> String {
    let id = series.id();
    let folder = |path: &str| path.rsplit_once('/').map(|(folder, _)| folder.to_owned());
    if let Some(own) = taken.iter().find(|t| t.0 == id).and_then(|t| folder(&t.1)) {
        return own;
    }
    let others: Vec<String> = taken
        .iter()
        .filter_map(|t| Some(folder(&t.1)?.to_lowercase()))
        .collect();
    let name = format!(
        "{}/{}",
        source_folder(&series.site),
        clean(series.manga.title())
    );
    unique(&name, "", |name| others.contains(&name.to_lowercase()))
}

/// Adds "(2)" and so on until nothing else is called that.
fn unique(name: &str, ending: &str, taken: impl Fn(&str) -> bool) -> String {
    let more = (2..).map(|n| format!("{name} ({n}){ending}"));
    let mut all = std::iter::once(format!("{name}{ending}")).chain(more);
    all.find(|name| !taken(name)).unwrap_or_default()
}

/// What to call the file of a chapter. Says who translated it if there are several of its number.
fn file_name(series: &Series, place: usize, taken: impl Fn(&str) -> bool) -> String {
    let chapter = &series.chapters[place];
    let number = chapter.number();
    let by = match chapter.group() {
        "" => String::new(),
        group => format!(" [{}]", clean(group)),
    };
    let long = clean(&chapter.name()) + &by;
    let Some(number) = number else {
        let short = clean(&chapter.name());
        let alone = (series.chapters.iter())
            .filter(|c| c.name() == chapter.name())
            .count()
            == 1;
        let name = format!("{short}{ENDING}");
        return if alone && !taken(&name) {
            name
        } else {
            unique(&long, ENDING, taken)
        };
    };
    let same = series
        .chapters
        .iter()
        .filter(|c| c.number() == Some(number));
    let short = format!("Chapter{number}");
    let plain = (same.count() == 1 || by.is_empty()).then(|| format!("{short}{ENDING}"));
    let named = format!("{short}{by}{ENDING}");
    let mut names = plain.into_iter().chain([named]);
    names
        .find(|name| !taken(name))
        .unwrap_or_else(|| unique(&long, ENDING, taken))
}

/// The file behind a path that begins at the save folder.
pub fn whole(folder: &Path, path: &str) -> PathBuf {
    let mut file = folder.to_owned();
    file.extend(path.split('/'));
    file
}

/// Deletes the file of a chapter, and the folders of its series and source if they are empty then.
pub fn delete(file: &Path) -> Result<()> {
    if let Err(error) = std::fs::remove_file(file)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error).with_context(|| format!("{} could not be deleted", file.display()));
    }
    for folder in file.ancestors().skip(1).take(2) {
        if std::fs::remove_dir(folder).is_err() {
            break;
        }
    }
    Ok(())
}

/// A ComicInfo.xml, which this app and others read.
fn info(series: &Series, place: usize, pages: usize) -> String {
    let (manga, chapter) = (&series.manga, &series.chapters[place]);
    let number = chapter.number().map_or(String::new(), |n| n.to_string());
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo>\n");
    for (tag, text) in [
        ("Title", &chapter.name()[..]),
        ("Series", manga.title()),
        ("Number", &number),
        ("Summary", manga.description()),
        ("Writer", &manga.makers()),
        ("Genre", manga.genres()),
        ("Translator", chapter.group()),
        ("PageCount", &pages.to_string()),
    ] {
        if !text.is_empty() {
            // XML has no way to write most of these.
            let text = text.replace(|c: char| c.is_control() && c != '\n', " ");
            xml += &format!("  <{tag}>{}</{tag}>\n", escape(&text[..]));
        }
    }
    xml + "</ComicInfo>\n"
}

/// Makes a comic of pages. It gets its name once it is whole, and never replaces another file.
fn pack(
    file: &Path,
    info: &str,
    pages: usize,
    read: &dyn Fn(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let folder = file.parent().context("A file needs a folder")?;
    std::fs::create_dir_all(folder)
        .with_context(|| format!("{} could not be created", folder.display()))?;
    let new = tempfile::NamedTempFile::new_in(folder)?;
    let mut zip = ZipWriter::new(BufWriter::new(new));
    // Pictures do not get any smaller.
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for page in 0..pages {
        let bytes = read(page)?;
        let ending = picture::ending(&bytes).with_context(|| format!("Page {}", page + 1))?;
        zip.start_file(format!("{:03}.{ending}", page + 1), stored)?;
        zip.write_all(&bytes)?;
    }
    zip.start_file("ComicInfo.xml", stored)?;
    zip.write_all(info.as_bytes())?;
    let new = zip.finish()?.into_inner().map_err(|e| e.into_error())?;
    new.as_file().sync_all()?;
    new.persist_noclobber(file)
        .with_context(|| format!("{} could not be saved", file.display()))?;
    Ok(())
}

/// Pages loaded at the same time.
const AT_ONCE: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Waiting,
    /// How much of it is there, from 0 to 1.
    Loading(f32),
    /// Why it did not work.
    Failed(String),
}

/// A chapter still to be downloaded, or that failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub series: String,
    pub chapter: String,
    pub state: State,
}

struct Job {
    series: String,
    chapter: String,
    /// The user has just asked for it, so a site may open the browser window for its check.
    asked: bool,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// The series and state of every chapter that is not there yet.
    states: HashMap<String, (String, State)>,
    /// The chapter being loaded, and what stops it.
    now: Option<(String, Arc<AtomicBool>)>,
    /// Nothing more is loaded until it goes on.
    paused: bool,
    /// Nothing is loaded while the network is metered.
    unmetered_only: bool,
    /// Waiting for a network that is not metered.
    held: bool,
    closed: bool,
}

impl Queue {
    fn add(&mut self, job: Job) {
        let known = self.states.get(&job.chapter);
        if known.is_none_or(|(_, state)| matches!(state, State::Failed(_))) {
            let state = (job.series.clone(), State::Waiting);
            self.states.insert(job.chapter.clone(), state);
            self.jobs.push_back(job);
        }
    }

    /// The one being loaded, those waiting in the order they go, and then those that failed.
    fn items(&self) -> Vec<Item> {
        let item = |chapter: &str| {
            let (series, state) = self.states.get(chapter)?;
            Some(Item {
                series: series.clone(),
                chapter: chapter.to_owned(),
                state: state.clone(),
            })
        };
        let now = self.now.as_ref().and_then(|(chapter, _)| item(chapter));
        let waiting = self.jobs.iter().filter_map(|job| item(&job.chapter));
        let mut failed: Vec<Item> = self
            .states
            .keys()
            .filter_map(|chapter| item(chapter))
            .filter(|i| matches!(i.state, State::Failed(_)))
            .collect();
        failed.sort_by(|a, b| (&a.series, &a.chapter).cmp(&(&b.series, &b.chapter)));
        now.into_iter().chain(waiting).chain(failed).collect()
    }

    /// Tries those of these chapters again that failed.
    fn retry(&mut self, chapters: &[String]) {
        for chapter in chapters {
            if let Some((series, State::Failed(_))) = self.states.get(chapter) {
                let job = Job {
                    series: series.clone(),
                    chapter: chapter.clone(),
                    asked: true,
                };
                self.add(job);
            }
        }
    }

    /// The next one to load, unless paused or held by a metered network.
    fn next(&mut self, metered: impl Fn() -> bool) -> Option<Job> {
        self.held = false;
        if self.paused || self.jobs.is_empty() {
            return None;
        }
        if self.unmetered_only && metered() {
            self.held = true;
            return None;
        }
        self.jobs.pop_front()
    }

    /// Pauses, which gives up the one being loaded and puts it first again, or goes on.
    fn pause(&mut self, pause: bool) {
        self.paused = pause;
        if !pause {
            return;
        }
        let Some((chapter, stop)) = &self.now else {
            return;
        };
        if stop.swap(true, Ordering::Relaxed) {
            // Given up already.
            return;
        }
        if let Some((series, state)) = self.states.get_mut(chapter) {
            *state = State::Waiting;
            let job = Job {
                series: series.clone(),
                chapter: chapter.clone(),
                asked: false,
            };
            self.jobs.push_front(job);
        }
    }

    /// Moves these waiting chapters, in the order they go, to before `before`, or to the end.
    fn put(&mut self, chapters: &[String], before: Option<&str>) {
        if before.is_some_and(|before| chapters.iter().any(|c| c == before)) {
            return;
        }
        let (moved, mut rest): (VecDeque<Job>, VecDeque<Job>) = self
            .jobs
            .drain(..)
            .partition(|job| chapters.contains(&job.chapter));
        let at = before
            .and_then(|before| rest.iter().position(|job| job.chapter == before))
            .unwrap_or(rest.len());
        let after = rest.split_off(at);
        rest.extend(moved);
        rest.extend(after);
        self.jobs = rest;
    }

    fn stop(&self) {
        if let Some((_, stop)) = &self.now {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

struct Shared {
    queue: Mutex<Queue>,
    news: Condvar,
    /// Whether the network is metered.
    metered: Box<dyn Fn() -> bool + Send + Sync>,
    /// The most kilobytes a second to load, or 0 for no limit.
    cap: AtomicU32,
    /// Called when something has changed.
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell(&self, chapter: &str, share: f32, stop: &AtomicBool) {
        let mut queue = self.queue();
        if !stop.load(Ordering::Relaxed)
            && let Some((_, state)) = queue.states.get_mut(chapter)
        {
            *state = State::Loading(share);
        }
        drop(queue);
        (self.wake)();
    }
}

/// Downloads chapters one after another, on a thread of its own. What is still to be done is kept
/// in the store, and goes on with the next start.
pub struct Downloader {
    shared: Arc<Shared>,
}

impl Downloader {
    /// `saved` is called when a file is there, and `wake` when something else has changed.
    pub fn new(
        database: PathBuf,
        online: Arc<Online>,
        saved: impl Fn() + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            news: Condvar::new(),
            metered: Box::new(crate::network::metered),
            cap: AtomicU32::new(0),
            wake: Box::new(wake),
        });
        let theirs = shared.clone();
        let using = crate::home::using(&database);
        std::thread::spawn(move || {
            let _using = using;
            // Without a store there is nothing to do. The window has said so already.
            let Ok(store) = Store::open(&database) else {
                return;
            };
            let Some(folder) = database.parent().map(crate::book::whole_path) else {
                return;
            };
            let work = Work {
                store,
                folder,
                online,
                shared: theirs,
            };
            work.run(&saved);
        });
        Self { shared }
    }

    /// Downloads these chapters of a series in the library, after those asked for earlier.
    pub fn add(&self, series: &str, chapters: &[String]) {
        let mut queue = self.shared.queue();
        for chapter in chapters {
            queue.add(Job {
                series: series.to_owned(),
                chapter: chapter.clone(),
                asked: true,
            });
        }
        self.shared.news.notify_all();
    }

    /// Gives these chapters up, unless they are there already.
    pub fn cancel(&self, chapters: &[String]) {
        let mut queue = self.shared.queue();
        queue.jobs.retain(|job| !chapters.contains(&job.chapter));
        queue
            .states
            .retain(|chapter, _| !chapters.contains(chapter));
        if queue
            .now
            .as_ref()
            .is_some_and(|(now, _)| chapters.contains(now))
        {
            queue.stop();
        }
    }

    /// What is still to be downloaded, in the order it goes, and then what failed.
    pub fn items(&self) -> Vec<Item> {
        self.shared.queue().items()
    }

    /// Tries these chapters again, if they failed.
    pub fn retry(&self, chapters: &[String]) {
        self.shared.queue().retry(chapters);
        self.shared.news.notify_all();
        (self.shared.wake)();
    }

    /// Stops loading until asked to go on, or goes on.
    pub fn pause(&self, pause: bool) {
        self.shared.queue().pause(pause);
        self.shared.news.notify_all();
        (self.shared.wake)();
    }

    pub fn is_paused(&self) -> bool {
        self.shared.queue().paused
    }

    /// Waits for a network that is not metered, if asked, and loads at most `cap` kilobytes a
    /// second, or as fast as it can with 0.
    pub fn limit(&self, unmetered_only: bool, cap: u32) {
        self.shared.cap.store(cap, Ordering::Relaxed);
        self.shared.queue().unmetered_only = unmetered_only;
        self.shared.news.notify_all();
        (self.shared.wake)();
    }

    /// Whether it is waiting for a network that is not metered.
    pub fn is_held(&self) -> bool {
        self.shared.queue().held
    }

    /// Moves these waiting chapters to before `before`, or to the end.
    pub fn put(&self, chapters: &[String], before: Option<&str>) {
        self.shared.queue().put(chapters, before);
        (self.shared.wake)();
    }

    /// The series and state of every chapter that is waiting, being loaded, or has failed.
    pub fn states(&self) -> HashMap<String, (String, State)> {
        self.shared.queue().states.clone()
    }
}

impl Drop for Downloader {
    fn drop(&mut self) {
        let mut queue = self.shared.queue();
        queue.closed = true;
        queue.stop();
        self.shared.news.notify_all();
    }
}

struct Work {
    store: Store,
    /// Where everything is saved.
    folder: PathBuf,
    online: Arc<Online>,
    shared: Arc<Shared>,
}

impl Work {
    fn run(&self, saved: &dyn Fn()) {
        // Paused last time, it stays so.
        if let Ok(settings) = self.store.settings() {
            let mut queue = self.shared.queue();
            queue.paused = settings.downloads_paused;
            queue.unmetered_only = settings.unmetered_only;
            self.shared.cap.store(settings.speed_cap, Ordering::Relaxed);
        }
        for (series, chapter) in self.store.wanted().unwrap_or_default() {
            self.shared.queue().add(Job {
                series,
                chapter,
                asked: false,
            });
        }
        loop {
            let stop = Arc::new(AtomicBool::new(false));
            let job = {
                let mut queue = self.shared.queue();
                loop {
                    if queue.closed {
                        return;
                    }
                    let was = queue.held;
                    if let Some(job) = queue.next(&self.shared.metered) {
                        queue.now = Some((job.chapter.clone(), stop.clone()));
                        if was {
                            (self.shared.wake)();
                        }
                        break job;
                    }
                    if queue.held != was {
                        (self.shared.wake)();
                    }
                    let news = &self.shared.news;
                    queue = if queue.held {
                        // The network is looked at again now and then.
                        let wait = std::time::Duration::from_secs(20);
                        news.wait_timeout(queue, wait)
                            .map_or_else(|e| e.into_inner().0, |(q, _)| q)
                    } else {
                        news.wait(queue).unwrap_or_else(|e| e.into_inner())
                    };
                }
            };
            let result = crate::no_panic(|| self.one(&job, &stop));
            let mut queue = self.shared.queue();
            queue.now = None;
            // One that was given up may have been asked for again by now.
            if !stop.load(Ordering::Relaxed) {
                match &result {
                    Ok(()) => queue.states.remove(&job.chapter),
                    Err(error) => {
                        let state = State::Failed(format!("{error:#}"));
                        queue.states.insert(job.chapter, (job.series, state))
                    }
                };
            }
            drop(queue);
            if result.is_ok() {
                saved();
            }
            (self.shared.wake)();
        }
    }

    fn one(&self, job: &Job, stop: &Arc<AtomicBool>) -> Result<()> {
        self.shared.tell(&job.chapter, 0.0, stop);
        let series = self.store.online_series(&job.series)?;
        let series = series.context("This series is not in your library any more")?;
        let mut chapters = series.chapters.iter();
        let place = chapters.position(|c| series.chapter_id(c) == job.chapter);
        let place = place.context("This chapter is not there any more")?;
        let files = self.online.files(&series, place, job.asked, stop.clone())?;
        let shared = &self.shared;
        let tell = |share| shared.tell(&job.chapter, share, stop);
        load(&files, &shared.cap, stop, tell)?;

        let taken = self.store.download_paths()?;
        let folder = series_folder(&series, &taken);
        let name = file_name(&series, place, |name| {
            let path = format!("{folder}/{name}");
            let same = |other: &str| other.to_lowercase() == path.to_lowercase();
            whole(&self.folder, &path).exists() || taken.iter().any(|t| same(&t.1))
        });
        let path = format!("{folder}/{name}");
        let file = whole(&self.folder, &path);
        let info = info(&series, place, files.count());
        pack(&file, &info, files.count(), &|page| files.read(page))?;
        // Nobody can give it up between these two.
        let _queue = self.shared.queue();
        if stop.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&file);
            bail!("Cancelled");
        }
        let saved = self.store.save_download(&job.series, &job.chapter, &path);
        saved.inspect_err(|_| drop(std::fs::remove_file(&file)))
    }
}

/// Loads all pages, a few at the same time.
/// How much longer to wait, with `bytes` loaded in `taken`, to load at most `cap` kilobytes a
/// second. No wait with a cap of 0.
fn wait(cap: u32, bytes: u64, taken: Duration) -> Duration {
    if cap == 0 {
        return Duration::ZERO;
    }
    let needed = Duration::from_secs_f64(bytes as f64 / (f64::from(cap) * 1024.0));
    needed.saturating_sub(taken)
}

/// Loads all pages, a few at the same time, at most `cap` kilobytes a second on the whole.
fn load(
    files: &impl Files,
    cap: &AtomicU32,
    stop: &AtomicBool,
    tell: impl Fn(f32) + Sync,
) -> Result<()> {
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let count = files.count();
    let problem = Mutex::new(None);
    let (start, bytes) = (Instant::now(), std::sync::atomic::AtomicU64::new(0));
    let pace = |size: usize| {
        let all = bytes.fetch_add(size as u64, Ordering::Relaxed) + size as u64;
        // Looked at again in short steps, so a new cap or giving up counts at once.
        while !stop.load(Ordering::Relaxed) {
            let left = wait(cap.load(Ordering::Relaxed), all, start.elapsed());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(count) {
            scope.spawn(|| {
                loop {
                    let page = next.fetch_add(1, Ordering::Relaxed);
                    if page >= count {
                        return;
                    }
                    match crate::no_panic(|| files.read(page)) {
                        Ok(read) => pace(read.len()),
                        Err(error) => {
                            // The others need not go on.
                            next.store(count, Ordering::Relaxed);
                            let mut problem = problem.lock().unwrap_or_else(|e| e.into_inner());
                            problem.get_or_insert(error);
                            return;
                        }
                    }
                    let done = done.fetch_add(1, Ordering::Relaxed) + 1;
                    tell(done as f32 / count as f32);
                }
            });
        }
    });
    let problem = problem.into_inner().unwrap_or_else(|e| e.into_inner());
    problem.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::{Chapter, Manga, Series};
    use serde_json::json;
    use std::path::Path;

    fn job(series: &str, chapter: &str) -> Job {
        Job {
            series: series.into(),
            chapter: chapter.into(),
            asked: true,
        }
    }

    #[test]
    fn the_queue_is_shown_in_the_order_it_goes() {
        let mut queue = Queue::default();
        for (series, chapter) in [("s", "s1"), ("t", "t1"), ("s", "s2"), ("s", "s3")] {
            queue.add(job(series, chapter));
        }
        // The first is being loaded, and one failed before.
        let first = queue.jobs.pop_front().unwrap();
        queue.now = Some((first.chapter.clone(), Arc::default()));
        queue
            .states
            .insert("s1".into(), ("s".into(), State::Loading(0.5)));
        queue.jobs.retain(|job| job.chapter != "s2");
        let failed = State::Failed("timed out".into());
        queue
            .states
            .insert("s2".into(), ("s".into(), failed.clone()));
        let line = |series: &str, chapter: &str, state: State| Item {
            series: series.into(),
            chapter: chapter.into(),
            state,
        };
        assert_eq!(
            queue.items(),
            [
                line("s", "s1", State::Loading(0.5)),
                line("t", "t1", State::Waiting),
                line("s", "s3", State::Waiting),
                line("s", "s2", failed),
            ]
        );

        // Trying again puts it at the end, and leaves the others alone.
        queue.retry(&["s2".into(), "s3".into(), "x9".into()]);
        let order: Vec<_> = queue
            .items()
            .into_iter()
            .map(|i| (i.chapter, i.state))
            .collect();
        assert_eq!(
            order,
            [
                ("s1".into(), State::Loading(0.5)),
                ("t1".into(), State::Waiting),
                ("s3".into(), State::Waiting),
                ("s2".into(), State::Waiting),
            ]
        );
        assert_eq!(queue.jobs.len(), 3);
    }

    #[test]
    fn a_paused_queue_puts_back_the_one_being_loaded() {
        let mut queue = Queue::default();
        for chapter in ["s1", "s2"] {
            queue.add(job("s", chapter));
        }
        let first = queue.jobs.pop_front().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        queue.now = Some((first.chapter.clone(), stop.clone()));
        queue
            .states
            .insert("s1".into(), ("s".into(), State::Loading(0.5)));
        queue.pause(true);
        assert!(queue.paused && stop.load(Ordering::Relaxed));
        let order: Vec<_> = queue.jobs.iter().map(|j| j.chapter.as_str()).collect();
        assert_eq!(order, ["s1", "s2"]);
        assert_eq!(queue.states["s1"].1, State::Waiting);
        // Paused again, it does not go in twice.
        queue.pause(true);
        assert_eq!(queue.jobs.len(), 2);
        queue.pause(false);
        assert!(!queue.paused);
    }

    #[test]
    fn a_metered_network_holds_the_queue_when_asked() {
        let mut queue = Queue::default();
        assert!(queue.next(|| true).is_none());
        queue.add(job("s", "s1"));
        // Not asked to wait, it goes on.
        queue.unmetered_only = false;
        assert!(queue.next(|| true).is_some() && !queue.held);
        queue.add(job("s", "s2"));
        queue.unmetered_only = true;
        assert!(queue.next(|| true).is_none() && queue.held);
        assert_eq!(queue.jobs.len(), 1);
        let job = queue.next(|| false).unwrap();
        assert_eq!(job.chapter, "s2");
        assert!(!queue.held);
        // Paused, it is not held by the network.
        queue.add(job_again());
        queue.paused = true;
        assert!(queue.next(|| true).is_none() && !queue.held);
    }

    fn job_again() -> Job {
        job("t", "t1")
    }

    #[test]
    fn downloads_are_paced_to_the_cap() {
        let second = std::time::Duration::from_secs(1);
        // 1000 KB/s: 2 MB loaded in a second waits about another second.
        assert_eq!(wait(1000, 2_048_000, second), second);
        assert_eq!(wait(1000, 512_000, second), std::time::Duration::ZERO);
        // No cap, no wait.
        assert_eq!(
            wait(0, 9_000_000, std::time::Duration::ZERO),
            std::time::Duration::ZERO
        );
    }

    #[test]
    fn chapters_are_moved_in_the_queue() {
        let mut queue = Queue::default();
        for (series, chapter) in [
            ("s", "s1"),
            ("s", "s2"),
            ("t", "t1"),
            ("t", "t2"),
            ("u", "u1"),
        ] {
            queue.add(job(series, chapter));
        }
        let order = |queue: &Queue| -> Vec<String> {
            queue.jobs.iter().map(|j| j.chapter.clone()).collect()
        };
        // A whole series, before another.
        queue.put(&["t1".into(), "t2".into()], Some("s1"));
        assert_eq!(order(&queue), ["t1", "t2", "s1", "s2", "u1"]);
        // To the end.
        queue.put(&["t1".into()], None);
        assert_eq!(order(&queue), ["t2", "s1", "s2", "u1", "t1"]);
        // Before itself, or chapters not waiting, change nothing.
        queue.put(&["s2".into(), "x9".into()], Some("s2"));
        assert_eq!(order(&queue), ["t2", "s1", "s2", "u1", "t1"]);
        queue.put(&["s2".into()], Some("t2"));
        assert_eq!(order(&queue), ["s2", "t2", "s1", "u1", "t1"]);
    }

    fn series(site: &str, title: &str, chapters: &[(f64, &str, &str)]) -> Series {
        let chapter = |(at, (number, name, group)): (usize, &(f64, &str, &str))| {
            Chapter(
                json!({"url": format!("/{at}"), "name": name, "chapterNumber": number,
                           "scanlator": group}),
            )
        };
        Series {
            source: "7".into(),
            site: site.into(),
            manga: Manga(json!({"url": "/m", "title": title})),
            chapters: chapters.iter().enumerate().map(chapter).collect(),
        }
    }

    #[test]
    fn names_are_fit_for_windows() {
        for (name, clean_one) in [
            ("Re:Zero / \"A\"?", "Re Zero A"),
            ("  ..hidden.. ", "hidden"),
            ("con", "con_"),
            ("COM1.x", "COM1.x_"),
            ("???", "Untitled"),
            ("星見行き", "星見行き"),
            ("a\tb\n", "a b"),
        ] {
            assert_eq!(clean(name), clean_one, "{name}");
        }
        let long = clean(&"星".repeat(300));
        assert!(long.chars().count() <= 80);
    }

    #[test]
    fn files_are_named_by_their_numbers() {
        let one = series(
            "Site",
            "M",
            &[
                (1.0, "Chapter 1", "A"),
                (2.0, "Chapter 2", "A"),
                (2.0, "Chapter 2", "B/C"),
                (-1.0, "Ch. 10.5: Extra", ""),
                (-1.0, "Prologue", "A"),
            ],
        );
        let name = |at| file_name(&one, at, |_| false);
        assert_eq!(name(0), "Chapter1.cbz");
        assert_eq!(name(1), "Chapter2 [A].cbz");
        assert_eq!(name(2), "Chapter2 [B C].cbz");
        assert_eq!(name(3), "Chapter10.5.cbz");
        assert_eq!(name(4), "Prologue.cbz");
    }

    #[test]
    fn no_file_is_written_over() {
        let one = series("Site", "M", &[(1.0, "Season 2 Ep 1", "A")]);
        let mut taken = Vec::new();
        for wanted in [
            "Chapter1.cbz",
            "Chapter1 [A].cbz",
            "Season 2 Ep 1 [A].cbz",
            "Season 2 Ep 1 [A] (2).cbz",
            "Season 2 Ep 1 [A] (3).cbz",
        ] {
            let name = file_name(&one, 0, |name| taken.contains(&name.to_owned()));
            assert_eq!(name, wanted);
            taken.push(name);
        }
    }

    #[test]
    fn only_empty_folders_go_with_a_file() {
        let root = tempfile::tempdir().unwrap();
        let place = root.path().join("Site/M");
        std::fs::create_dir_all(&place).unwrap();
        for name in ["1.cbz", "2.cbz"] {
            std::fs::write(place.join(name), b"x").unwrap();
        }
        delete(&place.join("1.cbz")).unwrap();
        assert!(place.join("2.cbz").is_file());
        delete(&place.join("2.cbz")).unwrap();
        assert!(!root.path().join("Site").exists() && root.path().exists());
        delete(&place.join("2.cbz")).unwrap();
    }

    #[test]
    fn a_source_never_takes_the_folder_of_the_app() {
        for name in ["online", "Online", "manga-reader.db", "covers.db"] {
            let folder = source_folder(name);
            assert!(folder.to_lowercase() != name.to_lowercase(), "{folder}");
        }
        assert_eq!(source_folder("MangaSite"), "MangaSite");
    }

    #[test]
    fn two_series_of_one_name_have_their_own_folders() {
        let one = series("Site", "M", &[]);
        let taken = [("other".to_owned(), "Site/m/Chapter1.cbz".to_owned())];
        assert_eq!(series_folder(&one, &[]), "Site/M");
        assert_eq!(series_folder(&one, &taken), "Site/M (2)");
        // It stays where it is, even under another title.
        let own = [(one.id(), "Site/Old title/Chapter1.cbz".to_owned())];
        assert_eq!(series_folder(&one, &own), "Site/Old title");
    }

    #[test]
    fn a_chapter_is_a_comic_that_says_what_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let one = series("Site", "M & Co", &[(1.5, "Chapter 1.5", "<Group>")]);
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(20, 30)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let file = folder.path().join("Site/M Co/Chapter1.5.cbz");
        let pages = [png.get_ref().clone(), png.get_ref().clone()];
        let read = |page: usize| Ok(pages[page].clone());
        pack(&file, &info(&one, 0, 2), 2, &read).unwrap();
        let book = crate::book::open(&file).unwrap();
        assert_eq!((book.len(), book.size(1).unwrap()), (2, (20, 30)));
        let about = crate::book::about(&file).unwrap();
        assert_eq!(about.names, ["M & Co"]);
        assert_eq!(about.translator, "<Group>");

        // One that is there already is not replaced, and a failed one leaves nothing behind.
        assert!(pack(&file, "", 2, &read).is_err());
        let bad = folder.path().join("Site/M Co/Chapter2.cbz");
        assert!(pack(&bad, "", 1, &|_| Ok(b"<html>".to_vec())).is_err());
        assert!(pack(&bad, "", 1, &|_| anyhow::bail!("gone")).is_err());
        let left = std::fs::read_dir(bad.parent().unwrap()).unwrap().count();
        assert_eq!(left, 1);
        assert!(Path::new(&file).is_file());
    }
}
