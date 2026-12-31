//! The window: a start page, and the reader once a book is open.

mod graphics;
mod icons;
mod keys;
mod library;
mod pictures;
mod reader;
mod start;
mod theme;

use crate::{
    book::{self, Book},
    covers::Covers,
    library::{Ask, Librarian, Library},
    store::{Settings, Store},
};
use anyhow::Result;
use eframe::{
    CreationContext, Frame,
    egui::{self, Align2, Context, Rect, Ui, ViewportCommand, pos2, vec2},
};
pub use graphics::options;
use library::lower;
use reader::{Reader, Wish};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, channel},
    time::{Duration, Instant},
};

const NAME: &str = "Manga Reader";
/// Reading progress is saved this long after the last page turn.
const SAVE_AFTER: Duration = Duration::from_millis(600);

/// A short message at the bottom of the window that goes away by itself.
#[derive(Default)]
struct Toast(Option<(String, Instant)>);

impl Toast {
    fn say(&mut self, text: impl Into<String>) {
        self.0 = Some((text.into(), Instant::now() + Duration::from_secs(4)));
    }

    fn show(&mut self, ui: &Ui) {
        let Some((text, until)) = &self.0 else { return };
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.0 = None;
            return;
        }
        ui.ctx().request_repaint_after(left);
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
    next: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq)]
enum Picking {
    File,
    Folder,
    /// A folder for the library.
    Library,
}

pub struct App {
    store: Store,
    settings: Settings,
    saved_settings: Settings,
    recent: Vec<start::Recent>,
    reader: Option<Reader>,
    opening: Option<Receiver<Result<Opened>>>,
    picking: Option<(Picking, Receiver<Option<PathBuf>>)>,
    librarian: Librarian,
    library: Library,
    /// Covers made and to make.
    busy: Option<(usize, usize)>,
    page: library::Page,
    toast: Toast,
}

impl App {
    /// `database` is where progress is kept, and `first` a book to open at once.
    pub fn new(cc: &CreationContext<'_>, database: &Path, first: Option<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx);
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
        let covers = database.with_file_name("covers.db");
        // Here first, so that the threads below find it ready.
        if let Err(error) = Covers::open(&covers) {
            toast.say(format!("Covers cannot be kept: {error:#}"));
        }
        let ctx = cc.egui_ctx.clone();
        let librarian = Librarian::new(database.to_owned(), covers.clone(), move || {
            ctx.request_repaint();
        });
        librarian.ask(Ask::Scan);
        let mut app = Self {
            // Known at once, or the start page would flash up before the library.
            library: Library::load(&store).unwrap_or_default(),
            librarian,
            busy: None,
            page: library::Page::new(covers, &cc.egui_ctx),
            recent: start::recent(&store),
            store,
            saved_settings: settings.clone(),
            settings,
            reader: None,
            opening: None,
            picking: None,
            toast,
        };
        if let Some(path) = first {
            app.open(path, &cc.egui_ctx);
        }
        app
    }

    /// For tests: the page being read, counted from 0, and whether it is on screen.
    pub fn reading(&self) -> Option<(usize, bool)> {
        self.reader.as_ref().map(|r| (r.page(), r.is_shown()))
    }

    /// For tests: covers still to be made.
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// For tests, which cannot use the folder window.
    pub fn add_folder(&mut self, path: &Path) {
        let path = book::whole_path(path);
        match self.store.add_folder(&path) {
            Ok(()) => {
                self.librarian.ask(Ask::Scan);
                self.reload();
            }
            Err(error) => self.toast.say(format!("{error:#}.")),
        }
    }

    /// Shows a change at once, without waiting for the librarian.
    fn reload(&mut self) {
        match Library::load(&self.store) {
            Ok(library) => self.library = library,
            Err(error) => self
                .toast
                .say(format!("Your library could not be read: {error:#}")),
        }
        // Its next answer may have been on its way already.
        self.librarian.ask(Ask::Refresh);
    }

    fn open(&mut self, path: PathBuf, ctx: &Context) {
        let (send, receive) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let opened = book::open(&path).map(|book| Opened {
                next: book.path.as_deref().and_then(|p| book::neighbour(p, true)),
                book,
            });
            let _ = send.send(opened);
            ctx.request_repaint();
        });
        self.opening = Some(receive);
    }

    fn pick(&mut self, what: Picking, ctx: &Context) {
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
                        "Books and pictures",
                        &[
                            "cbz", "zip", "cbr", "rar", "cb7", "7z", "pdf", "epub", "jpg", "jpeg",
                            "png", "webp", "gif", "bmp",
                        ],
                    )
                    .add_filter("All files", &["*"])
                    .pick_file(),
            };
            let _ = send.send(chosen);
            ctx.request_repaint();
        });
        self.picking = Some((what, receive));
    }

    fn collect(&mut self, ctx: &Context) {
        match self.picking.as_ref().map(|(what, p)| (*what, p.try_recv())) {
            Some((what, Ok(chosen))) => {
                self.picking = None;
                match chosen {
                    Some(path) if what == Picking::Library => self.add_folder(&path),
                    Some(path) => self.open(path, ctx),
                    None => {}
                }
            }
            Some((_, Err(TryRecvError::Disconnected))) => self.picking = None,
            _ => {}
        }
        match self.librarian.news() {
            Some(Ok(news)) => {
                self.library = news.library;
                self.busy = news.busy;
                self.page.pictures.look_again();
            }
            Some(Err(error)) => {
                self.busy = None;
                self.toast
                    .say(format!("Your library cannot be kept up to date: {error:#}"));
            }
            None => {}
        }
        match self.opening.as_ref().map(Receiver::try_recv) {
            Some(Ok(Ok(opened))) => {
                self.opening = None;
                self.start(opened, ctx);
            }
            Some(Ok(Err(error))) => {
                self.opening = None;
                self.toast.say(format!("{error:#}"));
            }
            Some(Err(TryRecvError::Disconnected)) => self.opening = None,
            _ => {}
        }
    }

    fn start(&mut self, mut opened: Opened, ctx: &Context) {
        if let Some((series, at)) = self.library.find(&opened.book.id) {
            let label = &series.volumes[at].label;
            if *label != series.title {
                opened.book.title = format!("{}, {}", series.title, lower(label));
            }
            // The library knows the order across folders too.
            opened.next = series.volumes.get(at + 1).map(|v| PathBuf::from(&v.id));
        }
        self.save_progress(true);
        let progress = self
            .store
            .progress(&opened.book.id)
            .unwrap_or_else(|error| {
                self.toast.say(format!("{error:#}"));
                None
            })
            .unwrap_or_default();
        ctx.send_viewport_cmd(ViewportCommand::Title(format!(
            "{} - {NAME}",
            opened.book.title
        )));
        self.reader = Some(Reader::new(opened.book, opened.next, progress, ctx));
    }

    fn close_book(&mut self, ctx: &Context) {
        self.save_progress(true);
        self.reader = None;
        self.recent = start::recent(&self.store);
        self.reload();
        ctx.send_viewport_cmd(ViewportCommand::Title(NAME.into()));
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
    }

    fn save_progress(&mut self, now: bool) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        if let Some(progress) = reader.unsaved(if now { Duration::ZERO } else { SAVE_AFTER })
            && let Err(error) = self.store.save_progress(&reader.book.id, &progress)
        {
            self.toast
                .say(format!("Your place could not be saved: {error:#}"));
        }
        if let Some(sitting) = reader.unsaved_sitting(now)
            && let Err(error) = self.store.save_sitting(&reader.book.id, &sitting)
        {
            self.toast
                .say(format!("Your reading time could not be saved: {error:#}"));
        }
    }

    fn save_settings(&mut self) {
        if self.settings == self.saved_settings {
            return;
        }
        if let Err(error) = self.store.save_settings(&self.settings) {
            self.toast
                .say(format!("Your settings could not be saved: {error:#}"));
        }
        self.saved_settings = self.settings.clone();
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut Frame) {
        let ctx = ui.ctx().clone();
        self.collect(&ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(start::dropped_path));
        if let Some(path) = dropped {
            self.open(path, &ctx);
        }
        ui.painter().rect_filled(ui.max_rect(), 0, theme::PAGE);
        if let Some(reader) = &mut self.reader {
            let accent = reader.accent().filter(|_| self.settings.follow);
            let accent = accent.map_or(theme::ACCENT, |[r, g, b]| egui::Color32::from_rgb(r, g, b));
            theme::set_accent(&ctx, accent);
            match reader.show(ui, &mut self.settings, &mut self.toast) {
                Wish::Stay => {}
                Wish::Close => self.close_book(&ctx),
                Wish::Open(path) => self.open(path, &ctx),
            }
        } else if !self.library.folders.is_empty() {
            match self
                .page
                .show(ui, &self.library, &mut self.settings, self.busy)
            {
                library::Wish::Nothing => {}
                library::Wish::Open(path) => self.open(path, &ctx),
                library::Wish::File => self.pick(Picking::File, &ctx),
                library::Wish::AddFolder => self.pick(Picking::Library, &ctx),
                library::Wish::RemoveFolder(number) => {
                    match self.store.remove_folder(number) {
                        Ok(()) => self
                            .toast
                            .say("Removed from the library. Your files and progress are kept."),
                        Err(error) => self
                            .toast
                            .say(format!("It could not be removed: {error:#}")),
                    }
                    self.reload();
                }
                library::Wish::Scan => {
                    self.toast.say("Looking for new books.");
                    self.librarian.ask(Ask::Scan);
                }
                library::Wish::Mark(volumes, read) => {
                    if let Err(error) = self.store.mark(&volumes, read) {
                        self.toast
                            .say(format!("That could not be saved: {error:#}"));
                    }
                    self.reload();
                }
            }
        } else {
            match start::show(ui, &self.recent) {
                start::Wish::Nothing => {}
                start::Wish::File => self.pick(Picking::File, &ctx),
                start::Wish::Folder => self.pick(Picking::Folder, &ctx),
                start::Wish::Library => self.pick(Picking::Library, &ctx),
                start::Wish::Open(path) => self.open(path, &ctx),
            }
        }
        if self.opening.is_some() {
            let area = Rect::from_center_size(ui.max_rect().center(), vec2(72.0, 72.0));
            theme::glass(ui.painter(), area, 24, true);
            egui::Spinner::new().paint_at(ui, area.shrink(18.0));
        }
        self.toast.show(ui);
        if !ctx.input(|i| i.pointer.any_down()) {
            // Not at every step of a slider.
            self.save_settings();
        }
        self.save_progress(false);
    }

    fn on_exit(&mut self) {
        self.save_progress(true);
        self.save_settings();
        if let Some(reader) = self.reader.take() {
            reader.finish();
        }
    }
}
