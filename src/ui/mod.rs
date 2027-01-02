//! The windows, and what they share: the library, the settings and the controller.

mod categories;
mod chapters;
mod controls;
mod details;
mod dock;
mod everywhere;
mod finder;
mod graphics;
mod history;
mod home;
mod icons;
mod import;
mod library;
mod moving;
mod online;
mod pad;
mod pane;
mod pictures;
mod profiles;
mod queue;
mod reader;
mod screens;
mod select;
mod settings;
mod shortcuts;
mod stars;
mod start;
mod stats;
mod tabs;
mod theme;
mod updates;

use crate::{
    book::{self, Book},
    covers::Covers,
    downloads::{self, Downloader},
    home::{COVERS, ONLINE},
    library::{Ask, Librarian, Library},
    online::{Online, Reason, Series, browser::Challenge, chapter_title, series_of},
    scout::{self, Job, Scout},
    store::{Settings, Store},
    update::{self, Updater},
};
use anyhow::{Context as _, Result};
use eframe::{
    CreationContext, Frame,
    egui::{self, Align2, Context, Rect, Ui, ViewportId, pos2, vec2},
};
pub use graphics::options;
pub use home::Program;
use library::lower;
pub use pad::Button;
use pad::Pad;
use pane::{Pads, Pane, Place, Shown, Wish};
use reader::{Next, Reader};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

/// Reading progress is saved this long after the last page turn.
const SAVE_AFTER: Duration = Duration::from_millis(600);

/// A short message at the bottom of the window that goes away by itself.
#[derive(Default)]
struct Toast {
    now: Option<(String, Instant)>,
    /// Shown for as long as it is here, when there is nothing else.
    lasting: Option<String>,
}

impl Toast {
    fn say(&mut self, text: impl Into<String>) {
        self.now = Some((text.into(), Instant::now() + Duration::from_secs(4)));
    }

    fn show(&mut self, ui: &Ui) {
        let left = |until: Instant| until.saturating_duration_since(Instant::now());
        self.now.take_if(|(_, until)| left(*until).is_zero());
        let text = match (&self.now, &self.lasting) {
            (Some((text, until)), _) => {
                ui.ctx().request_repaint_after(left(*until));
                text
            }
            (None, Some(text)) => text,
            (None, None) => return,
        };
        let window = ui.max_rect();
        let painter = ui
            .ctx()
            .layer_painter(egui::LayerId::new(egui::Order::Tooltip, theme::id("toast")));
        let words = painter.layout(
            text.clone(),
            theme::text(15.0),
            theme::TEXT,
            (window.width() - 80.0).min(620.0),
        );
        let center = pos2(window.center().x, window.bottom() - 116.0);
        let area = Rect::from_center_size(center, words.size() + vec2(44.0, 24.0));
        theme::glass(&painter, area, 22, true);
        let at = Align2::CENTER_CENTER.anchor_size(center, words.size()).min;
        painter.galley(at, words, theme::TEXT);
    }
}

/// A book with what was remembered about it, read on another thread.
struct Opened {
    book: Book,
    next: Option<Next>,
}

struct Opening {
    window: ViewportId,
    place: Place,
    /// The book before it, for `Place::Ahead`.
    after: Option<String>,
    result: Receiver<Result<Opened>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Picking {
    File,
    Folder,
    /// A folder for the library.
    Library,
    /// A backup of Mihon.
    Backup,
}

/// What looking for new chapters found.
struct Updates {
    found: Vec<Series>,
    failed: usize,
    /// Some failed because their site wants to check its visitor.
    check: bool,
}

type Picked = (ViewportId, Picking, Receiver<Option<PathBuf>>);

pub struct App {
    /// Another folder is to be chosen, for which everything here has to be closed.
    leaving: bool,
    store: Store,
    settings: Settings,
    saved_settings: Settings,
    recent: Vec<start::Recent>,
    /// The first one is the main window. Closing it ends the app.
    panes: Vec<Pane>,
    /// Counts the windows, because a closed one's name must not be used again.
    windows: usize,
    opening: Vec<Opening>,
    picking: Option<Picked>,
    librarian: Librarian,
    scout: Scout,
    /// What the scout was asked last.
    jobs: Vec<Job>,
    library: Library,
    database: PathBuf,
    /// What the open profile has of it, unless there is only one profile.
    shown: Option<Library>,
    covers: PathBuf,
    online: Arc<Online>,
    /// Online series that a chapter was opened from, by id.
    reading: HashMap<String, Arc<Series>>,
    /// Looks for new chapters.
    updates: Option<Receiver<Updates>>,
    /// Moves series to other sources.
    moving: Option<Receiver<Vec<moving::Moved>>>,
    /// Brings a backup in, or an older copy of the library back.
    importing: Option<import::Importing>,
    /// How many checks of sites there had been when covers were last tried again.
    checks: usize,
    /// When it was last seen whether new chapters are due to be looked for.
    scheduled: Option<std::time::Instant>,
    /// Covers made and to make.
    busy: Option<(usize, usize)>,
    pad: Pad,
    updater: Updater,
    downloader: Downloader,
}

impl App {
    /// `database` is where progress is kept, and `first` a book to open at once.
    fn new(ctx: &Context, database: &Path, first: Option<PathBuf>) -> Self {
        let online = Online::new(database.with_file_name(ONLINE));
        Self::begin(ctx, database, first, online)
    }

    /// For tests, which have an internet of their own.
    pub fn with(
        cc: &CreationContext<'_>,
        database: &Path,
        first: Option<PathBuf>,
        online: Online,
    ) -> Self {
        Self::begin(&cc.egui_ctx, database, first, online)
    }

    fn begin(ctx: &Context, database: &Path, first: Option<PathBuf>, online: Online) -> Self {
        let wake = ctx.clone();
        let online = Arc::new(online.waking(move || wake.request_repaint()));
        theme::install(ctx);
        std::thread::spawn(book::clear_leftovers);
        let mut toast = Toast::default();
        let store = Store::open(database).unwrap_or_else(|error| {
            toast.say(format!(
                "Your reading progress will not be saved this time. {error:#}"
            ));
            Store::in_memory()
        });
        let settings = store.settings().unwrap_or_else(|error| {
            toast.say(format!("{error:#}, so the usual ones are used."));
            Settings::default()
        });
        let covers = database.with_file_name(COVERS);
        // Here first, so that the threads below find it ready.
        if let Err(error) = Covers::open(&covers) {
            toast.say(format!("Covers cannot be kept: {error:#}"));
        }
        let wake = ctx.clone();
        let librarian = Librarian::new(database.to_owned(), covers.clone(), move || {
            wake.request_repaint();
        });
        librarian.ask(Ask::Scan);
        let asks = librarian.asks();
        let scout = Scout::new(database.to_owned(), online.clone(), move || {
            let _ = asks.send(Ask::Refresh);
        });
        let (asks, wake) = (librarian.asks(), ctx.clone());
        let downloader = Downloader::new(
            database.to_owned(),
            online.clone(),
            move || {
                let _ = asks.send(Ask::Refresh);
            },
            move || wake.request_repaint(),
        );
        let mut main = Pane::new(
            ViewportId::ROOT,
            graphics::window(),
            library::Page::new(covers.clone(), online.clone(), ctx),
        );
        main.toast = toast;
        // Known at once, or the start page would flash up before the library.
        let library = Library::load(&store).unwrap_or_default();
        let shown = library.in_profile(&settings);
        let mut app = Self {
            leaving: false,
            library,
            shown,
            librarian,
            scout,
            jobs: Vec::new(),
            busy: None,
            recent: start::recent(&store),
            store,
            saved_settings: settings.clone(),
            settings,
            panes: vec![main],
            windows: 1,
            opening: Vec::new(),
            picking: None,
            database: database.to_owned(),
            covers,
            online,
            reading: HashMap::new(),
            updates: None,
            importing: None,
            checks: 0,
            scheduled: None,
            moving: None,
            pad: Pad::new(ctx),
            updater: Updater::of_this_build(),
            downloader,
        };
        // Those read last time, when they were open.
        if app.settings.delete_read && app.drop_spent() {
            app.reload();
        }
        if let Some(path) = first {
            app.open(path, Place::Here, ViewportId::ROOT, ctx);
        }
        app
    }

    /// For tests, which have releases of their own.
    pub fn updating(mut self, updater: Updater) -> Self {
        self.updater = updater;
        self
    }

    /// For tests: the page being read, counted from 0, and whether it is on screen.
    pub fn reading(&self) -> Option<(usize, bool)> {
        self.panes[0].reader().map(|r| (r.page(), r.is_shown()))
    }

    /// For tests: the book being read.
    pub fn title(&self) -> Option<&str> {
        self.panes[0].reader().map(|r| r.book.title.as_str())
    }

    /// For tests: the panel being read, counted from 0, and how many there are on these pages.
    pub fn panel(&self) -> Option<(usize, usize)> {
        self.panes[0].reader().map(Reader::panel)
    }

    /// For tests: covers still to be made.
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// For tests: how many books are open in each window.
    pub fn open_books(&self) -> Vec<usize> {
        self.panes.iter().map(|p| p.tabs.len()).collect()
    }

    /// For tests, which have no controller.
    pub fn press(&self, button: Button) {
        self.pad.press(button);
    }

    /// For tests, which cannot use the folder window.
    pub fn add_folder(&mut self, path: &Path) {
        let path = book::whole_path(path);
        let before: Vec<i64> = self.library.folders.iter().map(|f| f.number).collect();
        match self.store.add_folder(&path) {
            Ok(()) => {
                self.sort_folders(&before);
                self.librarian.ask(Ask::Scan);
                self.reload();
            }
            Err(error) => self.say(ViewportId::ROOT, format!("{error:#}.")),
        }
    }

    /// For tests, which cannot use the file window.
    pub fn import_backup(&mut self, file: &Path, ctx: &Context) {
        self.read_backup(file, ViewportId::ROOT, ctx);
    }

    /// Shows a message in this window, or in the main one if it is closed by now.
    fn say(&mut self, window: ViewportId, text: impl Into<String>) {
        let at = self.panes.iter().position(|p| p.id == window);
        self.panes[at.unwrap_or(0)].toast.say(text);
    }

    /// The library as the open profile has it.
    fn shown(&self) -> &Library {
        self.shown.as_ref().unwrap_or(&self.library)
    }

    fn show_profile(&mut self) {
        self.shown = self.library.in_profile(&self.settings);
        for library in std::iter::once(&mut self.library).chain(&mut self.shown) {
            crate::finder::mark(library, &self.settings);
        }
    }

    /// Puts a new folder into the open profile. `before` are the folders there were.
    fn sort_folders(&mut self, before: &[i64]) {
        let Ok(now) = self.store.folders() else {
            return;
        };
        let now: Vec<i64> = now.into_iter().map(|(number, _)| number).collect();
        // The new one may lie around old ones. Their series stay in their profiles.
        for gone in before.iter().filter(|n| !now.contains(n)) {
            if self.settings.has_profiles() {
                let homes = self.settings.homes_of_folder(*gone);
                for one in self.library.series.iter().filter(|s| s.folder == *gone) {
                    let known = self.settings.homes.series.entry(one.key.clone());
                    known.or_insert_with(|| homes.clone());
                }
            }
            self.settings.homes.folders.remove(gone);
        }
        if self.settings.has_profiles() {
            for new in now.into_iter().filter(|n| !before.contains(n)) {
                let homes = [self.settings.profile].into();
                self.settings.homes.folders.insert(new, homes);
            }
        }
    }

    /// Shows a change at once, without waiting for the librarian.
    fn reload(&mut self) {
        match Library::load(&self.store) {
            Ok(library) => {
                self.library = library;
                if self.settings.delete_read && self.drop_spent() {
                    return self.reload();
                }
                self.show_profile();
            }
            Err(error) => self.say(
                ViewportId::ROOT,
                format!("Your library could not be read: {error:#}"),
            ),
        }
        // Its next answer may have been on its way already.
        self.librarian.ask(Ask::Refresh);
    }

    /// Deletes downloaded chapters that were read to their end, except those open. Returns whether
    /// it deleted any.
    fn drop_spent(&mut self) -> bool {
        let mut open = std::collections::HashSet::new();
        for pane in &mut self.panes {
            for reader in &mut pane.tabs {
                // Also those joined to it, which can be scrolled back to.
                reader.each(&mut |one| _ = open.insert(one.book.id.to_lowercase()));
            }
        }
        let Ok(added) = self.store.download_times() else {
            return false;
        };
        let mut dropped = false;
        for chapter in self.library.spent(self.settings.delete_read_since, &added) {
            let Some(file) = self.library.downloads.get(&chapter) else {
                continue;
            };
            let name = file.to_string_lossy().to_lowercase();
            if open.contains(&chapter.to_lowercase()) || open.contains(&name) {
                continue;
            }
            if downloads::delete(file).is_ok() && self.store.forget_download(&chapter).is_ok() {
                dropped = true;
            }
        }
        dropped
    }

    fn open(&mut self, path: PathBuf, place: Place, window: ViewportId, ctx: &Context) {
        let after = (place == Place::Ahead)
            .then(|| self.panes.iter().find(|p| p.id == window)?.reader())
            .flatten()
            .map(|reader| reader.book.id.clone());
        let (send, result) = channel();
        let ctx = ctx.clone();
        let id = path.to_string_lossy().into_owned();
        let series = series_of(&id).map(|series| {
            // The library knows about new chapters.
            let found = self.library.find(&id).and_then(|(s, _)| s.online.clone());
            found.or_else(|| self.reading.get(series).cloned())
        });
        let online = self.online.clone();
        let file = self.library.downloads.get(&id).cloned();
        let chosen = series.as_ref().and_then(|series| {
            let key = series.as_ref()?.id();
            self.settings.translators.get(&key).cloned()
        });
        let chosen = chosen.unwrap_or_default();
        std::thread::spawn(move || {
            let opened = match series {
                Some(series) => crate::no_panic(|| {
                    open_online(&online, series.as_deref(), &id, file.as_deref(), &chosen)
                }),
                None => book::open(&path).map(|book| Opened {
                    next: book
                        .path
                        .as_deref()
                        .and_then(|p| book::neighbour(p, true))
                        .map(Next::file),
                    book,
                }),
            };
            let _ = send.send(opened);
            ctx.request_repaint();
        });
        if !matches!(place, Place::Behind | Place::Ahead) {
            // Only the last one chosen, after several clicks.
            self.opening
                .retain(|o| o.window != window || matches!(o.place, Place::Behind | Place::Ahead));
        }
        self.opening.push(Opening {
            window,
            place,
            after,
            result,
        });
    }

    fn pick(&mut self, what: Picking, window: ViewportId, ctx: &Context) {
        if self.picking.is_some() {
            return;
        }
        let (send, receive) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let window = rfd::FileDialog::new();
            let chosen = match what {
                Picking::Folder | Picking::Library => window.pick_folder(),
                Picking::File => window
                    .add_filter(
                        "Chapters and pictures",
                        &[
                            "cbz", "zip", "cbr", "rar", "cb7", "7z", "pdf", "epub", "jpg", "jpeg",
                            "png", "webp", "gif", "bmp",
                        ],
                    )
                    .add_filter("All files", &["*"])
                    .pick_file(),
                Picking::Backup => window
                    .add_filter("Backups from Mihon", &["tachibk", "gz"])
                    .add_filter("All files", &["*"])
                    .pick_file(),
            };
            let _ = send.send(chosen);
            ctx.request_repaint();
        });
        self.picking = Some((window, what, receive));
    }

    fn collect(&mut self, ctx: &Context) {
        match self
            .picking
            .as_ref()
            .map(|(window, what, p)| (*window, *what, p.try_recv()))
        {
            Some((window, what, Ok(chosen))) => {
                self.picking = None;
                match chosen {
                    Some(path) if what == Picking::Library => self.add_folder(&path),
                    Some(path) if what == Picking::Backup => self.read_backup(&path, window, ctx),
                    Some(path) => self.open(path, Place::Here, window, ctx),
                    None => {}
                }
            }
            Some((_, _, Err(TryRecvError::Disconnected))) => self.picking = None,
            _ => {}
        }
        match self.updates.as_ref().map(Receiver::try_recv) {
            Some(Ok(updates)) => {
                self.updates = None;
                self.save_updates(&updates);
            }
            Some(Err(TryRecvError::Disconnected)) => self.updates = None,
            _ => {}
        }
        match self.moving.as_ref().map(Receiver::try_recv) {
            Some(Ok(moved)) => {
                self.moving = None;
                self.save_moved(moved);
            }
            Some(Err(TryRecvError::Disconnected)) => self.moving = None,
            _ => {}
        }
        self.collect_import(Some(ctx));
        let checks = self.online.checks();
        let again = checks != std::mem::replace(&mut self.checks, checks);
        let waiting = self.online.checking().map(|site| {
            format!("{site} is open in a small browser window. The app goes on once it closes.")
        });
        for pane in &mut self.panes {
            pane.toast.lasting.clone_from(&waiting);
            if again {
                // Their covers may load now.
                pane.page.pictures.look_again();
            }
        }
        match self.librarian.news() {
            Some(Ok(news)) => {
                self.library = news.library;
                self.show_profile();
                self.busy = news.busy;
                self.send_scout();
                for pane in &mut self.panes {
                    pane.page.pictures.look_again();
                }
            }
            Some(Err(error)) => {
                self.busy = None;
                self.say(
                    ViewportId::ROOT,
                    format!("Your library cannot be kept up to date: {error:#}"),
                );
            }
            None => {}
        }
        let mut at = 0;
        while at < self.opening.len() {
            match self.opening[at].result.try_recv() {
                Err(TryRecvError::Empty) => {
                    at += 1;
                    continue;
                }
                Ok(Ok(opened)) => {
                    let Opening {
                        window,
                        place,
                        after,
                        ..
                    } = self.opening.remove(at);
                    self.start(opened, place, after.as_deref(), window, ctx);
                }
                Ok(Err(error)) => {
                    let Opening { window, after, .. } = self.opening.remove(at);
                    let before = after.as_deref().and_then(|id| self.waiting(id));
                    // Nobody has to know before the end is reached.
                    if after.is_none() || before.is_some_and(Reader::stay) {
                        self.say(window, format!("{error:#}"));
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.opening.remove(at);
                }
            }
        }
    }

    /// Keeps the scout busy with what is not known yet.
    fn send_scout(&mut self) {
        let jobs: Vec<Job> = if self.settings.look_up && self.busy.is_none() {
            // Files are read first, as they may know the right title.
            self.library.series.iter().filter_map(scout::job).collect()
        } else {
            Vec::new()
        };
        if jobs != self.jobs {
            self.scout.look(jobs.clone());
            self.jobs = jobs;
        }
    }

    fn save_updates(&mut self, updates: &Updates) {
        let mut new = 0;
        for series in &updates.found {
            // It may have been taken out of the library meanwhile.
            if !self.library.from_online().any(|s| s.id() == series.id()) {
                continue;
            }
            let wanted = categories::to_download(&self.settings.categories, &self.library, series);
            match self.store.save_online(series) {
                Ok(count) => {
                    new += count;
                    if !wanted.is_empty() {
                        self.downloader.add(&series.id(), &wanted);
                    }
                }
                Err(error) => {
                    self.say(
                        ViewportId::ROOT,
                        format!("New chapters could not be saved: {error:#}"),
                    );
                    return;
                }
            }
        }
        let mut text = match new {
            0 => "No new chapters online.".to_owned(),
            1 => "1 new chapter online.".to_owned(),
            new => format!("{new} new chapters online."),
        };
        if updates.failed > 0 {
            text += &format!(" {} series could not be looked at.", updates.failed);
        }
        if updates.check {
            text += " A site wants to check your browser. Open a series from it to do that.";
        }
        self.say(ViewportId::ROOT, text);
        self.reload();
    }

    /// Puts moved series in the library in place of the old ones.
    fn save_moved(&mut self, all: Vec<moving::Moved>) {
        let (mut done, mut failed) = (0, Vec::new());
        // As they are now, with what was read since the library was last loaded.
        let progress = self.store.online_progress().unwrap_or_default();
        let bookmarks = self.store.bookmarks().unwrap_or_default();
        let queued = self.downloader.states();
        for moved in all {
            match moved {
                moving::Moved::Done(old, new) => {
                    let carried = crate::online::migrate::carry(&old, &new, &progress, &bookmarks);
                    match self.store.migrate(&old.id(), &new, &carried) {
                        Ok(()) => {
                            self.settings.move_series(&old.id(), &new.id());
                            // Its files stay, but nothing more comes from where it was.
                            let waiting: Vec<String> = queued
                                .iter()
                                .filter(|(_, (series, _))| *series == old.id())
                                .map(|(chapter, _)| chapter.clone())
                                .collect();
                            self.downloader.cancel(&waiting);
                            done += 1;
                        }
                        Err(error) => failed.push(format!("{} ({error:#})", old.manga.title())),
                    }
                }
                moving::Moved::Failed(title, why) => failed.push(format!("{title} ({why})")),
            }
        }
        let mut text = match done {
            0 => "Nothing was moved.".to_owned(),
            1 => "Moved 1 series.".to_owned(),
            n => format!("Moved {n} series."),
        };
        if !failed.is_empty() {
            text += &format!(" Not moved: {}.", failed.join("; "));
        }
        self.say(ViewportId::ROOT, text);
        self.reload();
    }

    /// Looks for new chapters when the schedule says so, seeing to that every half minute.
    fn on_schedule(&mut self, ctx: &Context) {
        use crate::schedule::{Schedule, due};
        let schedule = self.settings.chapter_schedule;
        if schedule == Schedule::Off {
            return;
        }
        let half = std::time::Duration::from_secs(30);
        ctx.request_repaint_after(half);
        if self.scheduled.is_some_and(|seen| seen.elapsed() < half) {
            return;
        }
        self.scheduled = Some(std::time::Instant::now());
        let offset = self.store.local_offset().unwrap_or(0);
        let now = crate::store::now_ms();
        if self.updates.is_none() && due(schedule, self.settings.last_looked, now, offset) {
            self.settings.last_looked = now;
            self.saved_settings.last_looked = now;
            let _ = self.store.save_settings(&self.settings);
            self.update_online(|_| true, ctx);
        }
    }

    /// Asks the sources of these online series for new chapters, one after another. Those whose
    /// source is not installed have nobody to ask.
    fn update_online(&mut self, which: impl Fn(&Series) -> bool, ctx: &Context) {
        let sources = self.online.state();
        let all: Vec<_> = self
            .library
            .from_online()
            .filter(|s| which(s) && sources.source(&s.source).is_some())
            .cloned()
            .collect();
        if all.is_empty() || self.updates.is_some() {
            return;
        }
        let (send, updates) = channel();
        let (online, ctx) = (self.online.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut check = false;
            let found: Vec<Series> = all
                .iter()
                .filter_map(|series| {
                    crate::no_panic(|| online.update(series, Reason::Background))
                        .inspect_err(|error| check |= error.is::<Challenge>())
                        .ok()
                })
                // A site that shows no chapters at all is more likely broken than empty.
                .filter(|series| !series.chapters.is_empty())
                .collect();
            let failed = all.len() - found.len();
            let _ = send.send(Updates {
                found,
                failed,
                check,
            });
            ctx.request_repaint();
        });
        self.updates = Some(updates);
    }

    /// The open book of this name that waits for the one after it.
    fn waiting(&mut self, id: &str) -> Option<&mut Reader> {
        let mut tabs = self.panes.iter_mut().flat_map(|p| &mut p.tabs);
        tabs.find_map(|reader| reader.waiting(id))
    }

    fn start(
        &mut self,
        mut opened: Opened,
        place: Place,
        after: Option<&str>,
        window: ViewportId,
        ctx: &Context,
    ) {
        if let Some((series, at)) = self.library.find(&opened.book.id) {
            let label = &series.volumes[at].label;
            if *label != series.title {
                opened.book.title = format!("{}, {}", series.title, lower(label));
            }
            // The library knows the order across folders too.
            if series.online.is_none() {
                let next = series.shown().into_iter().find(|&place| place > at);
                let next = next.map(|place| &series.volumes[place]);
                opened.next = next.map(|v| Next::file(PathBuf::from(&v.id)));
            }
        }
        // It may be open already, further on than what was stored.
        self.save_all(true);
        let id = opened.book.id.clone();
        let mut at = self.panes.iter().position(|p| p.id == window).unwrap_or(0);
        if place == Place::Window {
            at = self.add_window(ctx);
        } else if place != Place::Ahead
            && let Some(tab) = self.panes[at].tabs.iter().position(|r| r.book.id == id)
        {
            let start = opened.book.start;
            if place == Place::Here {
                self.panes[at].show_tab(Some(tab));
            }
            if let Some(page) = start {
                self.panes[at].tabs[tab].go(page);
            }
            return;
        }
        let progress = self.store.progress(&id).unwrap_or_else(|error| {
            self.say(window, format!("{error:#}"));
            None
        });
        let reader = Reader::new(opened.book, opened.next, progress.unwrap_or_default(), ctx);
        if let Some(after) = after {
            let settings = self.settings.clone();
            // Unless it was closed in the meantime.
            if let Some(before) = self.waiting(after) {
                before.get_ready(reader, &settings);
            }
        } else {
            self.panes[at].add(reader, place);
        }
    }

    /// Opens an empty window, on another screen if there is one. Returns its place in the list.
    fn add_window(&mut self, ctx: &Context) -> usize {
        let id = ViewportId::from_hash_of(("window", self.windows));
        self.windows += 1;
        let mut builder = graphics::window();
        let scale = ctx.pixels_per_point();
        let here = ctx.input(|i| i.viewport().outer_rect);
        if let Some(here) = here {
            let here = Rect::from_min_max(
                (here.min.to_vec2() * scale).to_pos2(),
                (here.max.to_vec2() * scale).to_pos2(),
            );
            if let Some(there) = screens::other(&screens::all(), here) {
                let at = screens::placed(there, graphics::SIZE * scale);
                builder = builder.with_position((at.to_vec2() / scale).to_pos2());
            }
        }
        let page = library::Page::new(self.covers.clone(), self.online.clone(), ctx);
        self.panes.push(Pane::new(id, builder, page));
        self.panes.len() - 1
    }

    fn save(&mut self, reader: &mut Reader, now: bool, window: ViewportId) {
        reader.each(&mut |reader| self.save_one(reader, now, window));
    }

    fn save_one(&mut self, reader: &mut Reader, now: bool, window: ViewportId) {
        let after = if now { Duration::ZERO } else { SAVE_AFTER };
        if let Some(progress) = reader.unsaved(after)
            && let Err(error) = self.store.save_progress(&reader.book.id, &progress)
        {
            self.say(window, format!("Your place could not be saved: {error:#}"));
        }
        if let Some(sitting) = reader.unsaved_sitting(now)
            && let Err(error) = self.store.save_sitting(&reader.book.id, &sitting)
        {
            self.say(
                window,
                format!("Your reading time could not be saved: {error:#}"),
            );
        }
    }

    fn save_all(&mut self, now: bool) {
        for at in 0..self.panes.len() {
            let window = self.panes[at].id;
            let mut tabs = std::mem::take(&mut self.panes[at].tabs);
            for reader in &mut tabs {
                self.save(reader, now, window);
            }
            self.panes[at].tabs = tabs;
        }
    }

    fn save_settings(&mut self) {
        if self.settings == self.saved_settings {
            return;
        }
        if self.settings.chapter_schedule != self.saved_settings.chapter_schedule {
            // The first time comes round from now, not at once.
            self.settings.last_looked = crate::store::now_ms();
        }
        if self.settings.delete_read && !self.saved_settings.delete_read {
            // What was read before stays.
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            self.settings.delete_read_since = now.map_or(0, |d| d.as_millis() as i64);
        }
        if let Err(error) = self.store.save_settings(&self.settings) {
            self.say(
                ViewportId::ROOT,
                format!("Your settings could not be saved: {error:#}"),
            );
        }
        let (new, old) = (&self.settings, &self.saved_settings);
        if new.unmetered_only != old.unmetered_only || new.speed_cap != old.speed_cap {
            self.downloader.limit(new.unmetered_only, new.speed_cap);
        }
        let changed = self.settings.look_up != self.saved_settings.look_up;
        let reread = self.settings.one_each != self.saved_settings.one_each
            || self.settings.delete_read && !self.saved_settings.delete_read;
        let (new, old) = (&self.settings, &self.saved_settings);
        let moved = new.profile != old.profile
            || new.homes != old.homes
            || new.profiles.len() != old.profiles.len();
        if moved || new.hidden != old.hidden || new.ignored != old.ignored {
            self.show_profile();
        }
        self.saved_settings = self.settings.clone();
        if changed {
            self.send_scout();
        }
        if reread {
            self.reload();
        }
    }

    fn grant(&mut self, wish: Wish, window: ViewportId, ctx: &Context) {
        match wish {
            Wish::Open(path, place) => self.open(path, place, window, ctx),
            Wish::Closed(mut reader) => {
                self.save(&mut reader, true, window);
                self.recent = start::recent(&self.store);
                self.reload();
            }
            Wish::Home => {
                self.save_all(true);
                self.recent = start::recent(&self.store);
                self.reload();
            }
            Wish::Detach(mut reader) => {
                reader.rest();
                let at = self.add_window(ctx);
                self.panes[at].add(*reader, Place::Here);
            }
            Wish::NewWindow => {
                self.add_window(ctx);
            }
            Wish::Pick(what) => self.pick(what, window, ctx),
            Wish::RemoveFolder(number) => {
                match self.store.remove_folder(number) {
                    Ok(()) => {
                        self.settings.homes.folders.remove(&number);
                        self.say(
                            window,
                            "Removed from the library. Your files and progress are kept.",
                        );
                    }
                    Err(error) => {
                        self.say(window, format!("It could not be removed: {error:#}"));
                    }
                }
                self.reload();
            }
            Wish::Import(backup, way, new) => self.import(backup, way, new, window, ctx),
            Wish::Restore(copy) => self.restore(copy, window, ctx),
            Wish::MoveHome => self.leaving = true,
            Wish::Update => {
                let wake = ctx.clone();
                self.updater.look(move || wake.request_repaint());
            }
            Wish::Restart => {
                update::restart_after();
                ctx.send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::Close);
            }
            Wish::Shuffle => {
                self.library.shuffle_again();
                let shuffle = self.library.shuffle;
                if let Some(shown) = &mut self.shown {
                    shown.shuffle = shuffle;
                }
            }
            Wish::Scan => {
                self.say(window, "Looking for new chapters.");
                self.librarian.ask(Ask::Scan);
                self.update_online(|_| true, ctx);
            }
            Wish::Follow(series) => {
                match self.keep_series(&series) {
                    Ok(true) => {}
                    Ok(false) => self.say(window, "Added to your library."),
                    Err(error) => {
                        self.say(window, format!("It could not be added: {error:#}"));
                    }
                }
                self.reload();
            }
            Wish::Unfollow(ids) => {
                let text = self.unfollow(&ids);
                self.say(window, text);
                self.reload();
            }
            Wish::Download(series, chapters) => self.download(&series, &chapters, window),
            Wish::Retry(chapters) => self.downloader.retry(&chapters),
            Wish::PauseDownloads(pause) => {
                self.settings.downloads_paused = pause;
                self.downloader.pause(pause);
            }
            Wish::PutDownloads(chapters, before) => {
                self.downloader.put(&chapters, before.as_deref());
            }
            Wish::DropDownloads(chapters) => {
                self.downloader.cancel(&chapters);
                for chapter in &chapters {
                    let file = self.library.downloads.get(chapter);
                    let gone = file.map_or(Ok(()), |file| downloads::delete(file));
                    if let Err(error) = gone.and_then(|()| self.store.forget_download(chapter)) {
                        self.say(window, format!("{error:#}."));
                    }
                }
                self.reload();
            }
            Wish::OneEach(on) => {
                self.settings.one_each = on;
                // Which reads the library again.
                self.save_settings();
            }
            Wish::Translators(series, chosen) => {
                if chosen.is_empty() {
                    self.settings.translators.remove(&series);
                } else {
                    self.settings.translators.insert(series, chosen);
                }
                // The library reads them from there.
                self.save_settings();
                self.reload();
            }
            Wish::Read(series, path, place) => {
                self.reading.insert(series.id(), Arc::new(*series));
                self.open(path, place, window, ctx);
            }
            Wish::Look(series, looked) => {
                let looked = crate::store::Looked {
                    // Or a change of the cover alone would not be stored.
                    chosen: true,
                    ..*looked
                };
                if let Err(error) = self.store.save_looked(&series, &looked) {
                    self.say(window, format!("That could not be saved: {error:#}"));
                }
                self.reload();
            }
            Wish::Rate(series, stars) => {
                match self.store.rate(&series, stars) {
                    Ok(()) => {
                        // Shown at once. A large library takes a moment to be read again.
                        for one in &mut self.library.series {
                            if series.contains(&one.key) {
                                one.stars = stars;
                            }
                        }
                    }
                    Err(error) => {
                        self.say(window, format!("That could not be saved: {error:#}"));
                    }
                }
                self.reload();
            }
            Wish::Status(series, status) => {
                match self.store.set_status(&series, status) {
                    Ok(()) => {
                        for one in &mut self.library.series {
                            if series.contains(&one.key) {
                                one.status = status;
                            }
                        }
                    }
                    Err(error) => {
                        self.say(window, format!("That could not be saved: {error:#}"));
                    }
                }
                self.reload();
            }
            Wish::Note(series, note) => {
                if let Err(error) = self.store.set_note(&series, &note) {
                    self.say(window, format!("The note could not be saved: {error:#}"));
                }
                for one in &mut self.library.series {
                    if one.key == series {
                        one.note.clone_from(&note);
                    }
                }
                if let Some(shown) = &mut self.shown {
                    for one in &mut shown.series {
                        if one.key == series {
                            one.note.clone_from(&note);
                        }
                    }
                }
            }
            Wish::Reveal(path) => {
                if let Err(error) = finder::reveal(&path) {
                    self.say(window, format!("The folder could not be opened: {error}"));
                }
            }
            Wish::Mark(volumes, read) => {
                if let Err(error) = self.store.mark(&volumes, read) {
                    self.say(window, format!("That could not be saved: {error:#}"));
                }
                self.reload();
            }
            Wish::Forget(id) => {
                if let Err(error) = self.store.forget_history(&id) {
                    self.say(window, format!("That could not be saved: {error:#}"));
                }
                self.show_history(window);
            }
            Wish::Bookmark(id, note) => {
                if let Err(error) = self.store.bookmark(&id, note.as_deref()) {
                    self.say(
                        window,
                        format!("The bookmark could not be saved: {error:#}"),
                    );
                }
                let key = id.to_lowercase();
                for library in std::iter::once(&mut self.library).chain(&mut self.shown) {
                    let all = std::sync::Arc::make_mut(&mut library.bookmarks);
                    match &note {
                        Some(note) => _ = all.insert(key.clone(), note.clone()),
                        None => _ = all.remove(&key),
                    }
                }
            }
            Wish::ForgetLook(series) => {
                self.settings.looks.remove(&series);
            }
            Wish::History => {
                self.save_all(true);
                self.show_history(window);
            }
            Wish::Move(keys, target) => {
                let old: Vec<Arc<Series>> = self
                    .library
                    .from_online()
                    .filter(|s| keys.contains(&s.id()))
                    .cloned()
                    .collect();
                if self.moving.is_some() {
                    self.say(
                        window,
                        "Series are being moved already. Try again after that.",
                    );
                } else if !old.is_empty() {
                    let count = old.len();
                    let wake = ctx.clone();
                    let (online, wake) = (self.online.clone(), move || wake.request_repaint());
                    self.moving = Some(moving::start(old, target, online, wake));
                    let text = match count {
                        1 => "Moving the series.".to_owned(),
                        n => format!("Moving {n} series."),
                    };
                    self.say(window, text);
                }
            }
            Wish::Updates => {
                let offset = self.store.local_offset().unwrap_or(0);
                let now = crate::store::now_ms() / 1000;
                if let Some(pane) = self.panes.iter_mut().find(|p| p.id == window) {
                    pane.page.updates = Some((offset, now));
                }
            }
            Wish::Stats => {
                self.save_all(true);
                match self.store.stats() {
                    Ok(stats) => {
                        if let Some(pane) = self.panes.iter_mut().find(|p| p.id == window) {
                            pane.page.stats = Some(stats);
                        }
                    }
                    Err(error) => {
                        self.say(window, format!("Your stats could not be read: {error:#}"));
                    }
                }
            }
        }
        ctx.request_repaint();
    }

    /// Reads the history again, for the library of this window.
    fn show_history(&mut self, window: egui::ViewportId) {
        let read = self
            .store
            .history(history::MOST)
            .and_then(|seen| Ok((seen, self.store.today()?)));
        match read {
            Ok((seen, today)) => {
                if let Some(pane) = self.panes.iter_mut().find(|p| p.id == window) {
                    pane.page.history = Some(history::History { seen, today });
                }
            }
            Err(error) => self.say(window, format!("The history could not be read: {error:#}")),
        }
    }

    /// Stores an online series in the library, and in the open profile. Returns whether it was there.
    fn keep_series(&mut self, series: &Series) -> Result<bool> {
        let id = series.id();
        let is_in = |library: &Library| library.series.iter().any(|s| s.key == id);
        let (here, known) = (is_in(self.shown()), is_in(&self.library));
        self.store.save_online(series)?;
        if !here && known {
            self.settings.share_series(&id, crate::library::ONLINE);
        } else if !here {
            self.settings.put_series(&id);
        }
        Ok(here)
    }

    /// Takes online series out of the open profile, and out of the library if no other one has
    /// them. Returns what came of it.
    fn unfollow(&mut self, ids: &[String]) -> String {
        let mut kept = 0;
        for id in ids {
            if self.settings.take_series(id, crate::library::ONLINE) {
                kept += 1;
            } else if let Err(error) = self.store.remove_online(id) {
                return format!("It could not be removed: {error:#}");
            }
        }
        match (ids.len(), kept) {
            (1, 0) => "Removed from the library. Your place is kept.".to_owned(),
            (1, _) => "Removed from this profile. Another one still has it.".to_owned(),
            (all, 0) => format!("{all} series were removed from the library. Your place is kept."),
            (all, kept) if all == kept => {
                format!("{all} series were removed from this profile. Others still have them.")
            }
            (all, kept) => {
                format!("{all} series were removed. Other profiles still have {kept} of them.")
            }
        }
    }

    fn download(&mut self, series: &Series, chapters: &[String], window: ViewportId) {
        let id = series.id();
        let kept = self.keep_series(series);
        let wanted = kept.and_then(|known| self.store.want(&id, chapters).map(|()| known));
        let known = match wanted {
            Ok(known) => known,
            Err(error) => {
                self.say(window, format!("It could not be downloaded: {error:#}"));
                return;
            }
        };
        self.downloader.add(&id, chapters);
        if !known {
            self.say(window, "Added to your library, and downloading.");
        }
        self.reload();
    }

    fn show_pane(&mut self, at: usize, ui: &mut Ui, pads: &Pads) -> Vec<Wish> {
        let window = self.panes[at].id;
        self.panes[at].page.online.loading = self.downloader.states();
        self.panes[at].page.downloads = self.downloader.items();
        self.panes[at].page.held = self.downloader.is_held();
        let shown =
            Shown {
                library: self.shown.as_ref().unwrap_or(&self.library),
                whole: &self.library,
                settings: &mut self.settings,
                recent: &self.recent,
                busy: self.busy,
                update: self.updater.now(),
                opening: self.opening.iter().any(|o| {
                    o.window == window && !matches!(o.place, Place::Behind | Place::Ahead)
                }) || self.panes[at].reader().is_some_and(Reader::is_leaving),
            };
        self.panes[at].show(ui, shown, pads)
    }
}

/// `series` is the one of the chapter, if it is known. `file` is the chapter if it was downloaded,
/// and `chosen` are the translators to read on with, or all if it is empty.
fn open_online(
    online: &Arc<Online>,
    series: Option<&Series>,
    id: &str,
    file: Option<&Path>,
    chosen: &BTreeSet<String>,
) -> Result<Opened> {
    let series = series.context("Open this chapter from the page of its series")?;
    let all = &series.chapters;
    let place = all.iter().position(|c| series.chapter_id(c) == id);
    let place = place.context("This chapter is not there any more")?;
    let any = chosen.is_empty() || !all.iter().any(|c| chosen.contains(c.group()));
    let next = series.next(place, |c| any || chosen.contains(c.group()));
    let next = next.map(|at| Next {
        path: PathBuf::from(series.chapter_id(&all[at])),
        name: all[at].name(),
    });
    // A file that is gone or damaged does not keep anyone from reading.
    let book = match file.and_then(|file| book::open(file).ok()) {
        Some(mut book) => {
            // The same one as online, so that the place in it is too.
            id.clone_into(&mut book.id);
            book.title = chapter_title(series, &all[place]);
            book.path = None;
            book
        }
        None => online.open(series, place)?,
    };
    Ok(Opened { book, next })
}

impl Drop for App {
    fn drop(&mut self) {
        self.online.close();
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut Frame) {
        let ctx = ui.ctx().clone();
        self.collect(&ctx);
        if self.settings.auto_update {
            let wake = ctx.clone();
            self.updater.keep_looking(move || wake.request_repaint());
        }
        self.on_schedule(&ctx);
        if let Some(news) = self.updater.news() {
            self.say(ViewportId::ROOT, news);
        }

        let focused: Vec<Option<bool>> = ctx.input(|i| {
            let views = &i.raw.viewports;
            let one = |p: &Pane| views.get(&p.id).and_then(|v| v.focused);
            self.panes.iter().map(one).collect()
        });
        // Tests do not say which window is in front.
        let front = focused.iter().position(|f| *f == Some(true));
        let front = front.or(focused.iter().all(Option::is_none).then_some(0));
        self.pad.wake(front.is_some());
        let (left, right) = self.pad.sticks();
        let pads = Pads {
            presses: self.pad.presses(),
            left,
            right,
        };
        let none = Pads::default();
        let pads_of = |at: usize| if front == Some(at) { &pads } else { &none };

        let mut wishes: Vec<(ViewportId, Wish)> = Vec::new();
        let new = self.show_pane(0, ui, pads_of(0));
        wishes.extend(new.into_iter().map(|w| (ViewportId::ROOT, w)));
        let mut closed = Vec::new();
        for at in 1..self.panes.len() {
            let (id, builder) = (self.panes[at].id, self.panes[at].builder.clone());
            ctx.show_viewport_immediate(id, builder, |ui, _| {
                let new = self.show_pane(at, ui, pads_of(at));
                wishes.extend(new.into_iter().map(|w| (id, w)));
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    closed.push(id);
                }
            });
        }
        for (window, wish) in wishes {
            self.grant(wish, window, &ctx);
        }
        if !closed.is_empty() {
            self.save_all(true);
            self.panes.retain(|p| !closed.contains(&p.id));
            self.reload();
        }
        if !ctx.input(|i| i.pointer.any_down()) {
            // Not at every step of a slider.
            self.save_settings();
        }
        self.save_all(false);
    }

    fn on_exit(&mut self) {
        // Half an import would be a library without its categories.
        self.collect_import(None);
        self.save_all(true);
        self.save_settings();
        for pane in &mut self.panes {
            for reader in pane.tabs.drain(..) {
                reader.finish();
            }
        }
    }
}
