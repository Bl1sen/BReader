//! The library page: shelves on the left, covers on the right, and a page for each series.

use super::{
    Picking,
    categories::{self, Done, Edit, Filter},
    chapters,
    controls::{Action, Kind, input, shown},
    details::{self, Do, Matcher},
    dock, everywhere, finder, history, icons, online,
    pane::{self, Place},
    pictures::{Pictures, What},
    profiles, queue,
    select::{self, Act, Marks},
    stars,
    stats::{self, Span},
    theme,
    updates::{self},
};
use crate::{
    covers::RATIO,
    downloads,
    library::{Library, ONLINE, Only, Series, State, is_finished, pages_left, share, time_left},
    online::Online,
    search::{self, Query},
    store::{Category, Settings, Sort, Stars, Stats, Status, Volume},
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, Id, Key, Layout, Modifiers, Pos2, Rect,
    RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo,
    epaint::RectShape, pos2, vec2,
};
use std::{path::PathBuf, sync::Arc};

pub const EDGE: f32 = 18.0;
const BAR: f32 = 56.0;
/// The height of a line in the left menu.
const ROW: f32 = 35.0;
const GAP: f32 = 16.0;
/// Room under a cover for its title.
pub const WORDS: f32 = 62.0;
const GOING: f32 = 250.0;
const EMPTY: &str = "Nothing is in this profile yet. Folders and online series that you add now go into \
                     it. You can also open another profile, right-click a series there and choose \
                     Profiles.";

pub enum Wish {
    Nothing,
    /// Something this window can do.
    Do(Action),
    /// The settings of the profiles.
    Profiles,
    /// Something only the app can do.
    Ask(Box<pane::Wish>),
}

impl Wish {
    pub fn ask(wish: pane::Wish) -> Self {
        Self::Ask(Box::new(wish))
    }

    pub fn open(id: &str, place: Place) -> Self {
        Self::ask(pane::Wish::Open(PathBuf::from(id), place))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shelf {
    All,
    Only(State),
    /// Those you gave this status.
    Marked(Status),
    Folder(i64),
    /// Its place in the settings.
    Category(usize),
}

impl std::hash::Hash for State {
    fn hash<H: std::hash::Hasher>(&self, to: &mut H) {
        (*self as u8).hash(to);
    }
}

pub struct Page {
    /// Where everything is saved.
    pub saved_in: PathBuf,
    pub pictures: Pictures,
    shelf: Shelf,
    /// The profile shown last.
    profile: Option<u32>,
    search: String,
    /// Folder and key of the series that is open.
    series: Option<(i64, String)>,
    /// The shelves are open in a narrow window.
    /// The statistics are open.
    pub stats: Option<Stats>,
    /// The history is open.
    pub history: Option<history::History>,
    /// The updates, with how far ahead of UTC the clock here is, in milliseconds, and the time
    /// they were opened in seconds since 1970.
    pub updates: Option<(i64, i64)>,
    span: Span,
    /// The page with what is missing or there twice is open.
    finder: bool,
    /// Which chapters of the open series are shown.
    only: Only,
    /// The page with what is being downloaded is open.
    downloading: bool,
    /// What is still to be downloaded, and what failed.
    pub downloads: Vec<downloads::Item>,
    /// Downloading waits for a network that is not metered.
    pub held: bool,
    /// A category is being made or changed.
    edit: Option<Edit>,
    /// Details are being looked up for the series that is open.
    matcher: Option<Matcher>,
    details: details::Shown,
    /// For looking up details.
    web: Arc<Online>,
    /// The pages for online sources, over everything else here.
    pub online: online::Page,
    /// Something to show for a moment.
    pub say: Option<String>,
    /// The first card on screen, where moving with keys or a controller begins.
    first: Option<Id>,
    /// Series that are selected, by key.
    marks: Marks,
    /// Books that are selected on the page of a series, by id.
    books: Marks,
}

/// What can be done with several series.
#[derive(Clone, Copy)]
enum Bulk {
    Mark(bool),
    Categories,
    Rating,
    Status,
    Profiles,
    Remove,
    Move,
}

/// What came of it.
#[derive(Default)]
struct Bulked {
    wish: Option<Wish>,
    /// A new category is wanted for them.
    category: bool,
    /// Nothing has to stay selected.
    done: bool,
}

/// What can be done with these series.
fn acts(series: &[&Series], settings: &Settings) -> Vec<Act<Bulk>> {
    let mut acts = vec![
        Act::new(Bulk::Mark(true), "Mark as read", false),
        Act::new(Bulk::Mark(false), "Mark as unread", false),
        Act::new(Bulk::Categories, "Categories", true),
        Act::new(Bulk::Rating, "Rating", true),
        Act::new(Bulk::Status, "Status", true),
    ];
    if settings.has_profiles() {
        acts.push(Act::new(Bulk::Profiles, "Profiles", true));
    }
    if series.iter().any(|s| s.online.is_some()) {
        acts.push(Act::new(Bulk::Remove, "Remove", true));
        acts.push(Act::new(Bulk::Move, "Move to a source", true));
    }
    acts
}

/// Does one of these, or draws its menu.
fn bulk(
    ui: &mut Ui,
    what: Bulk,
    series: &[&Series],
    (settings, sources): (&mut Settings, &[(String, String)]),
    to: &mut Bulked,
) {
    match what {
        Bulk::Move => {
            let online = series.iter().filter(|s| s.online.is_some());
            let keys: Vec<String> = online.map(|s| s.key.clone()).collect();
            ui.label(format!("Move {} online series to", keys.len()))
                .on_hover_text("Each goes to what the source finds of the same title");
            if sources.is_empty() {
                ui.label("No sources are installed");
            }
            for (id, name) in sources {
                if ui.button(name).clicked() {
                    let target = super::moving::Target::Source(id.clone(), name.clone());
                    to.wish = Some(Wish::ask(pane::Wish::Move(keys.clone(), target)));
                    to.done = true;
                    ui.close();
                }
            }
        }
        Bulk::Mark(read) => {
            let volumes = series.iter().flat_map(|s| s.volumes.iter().cloned());
            to.wish = Some(Wish::ask(pane::Wish::Mark(volumes.collect(), read)));
            to.done = true;
        }
        Bulk::Categories => {
            if categories::boxes(ui, &mut settings.categories, series) {
                to.category = true;
                ui.close();
            }
        }
        Bulk::Rating => {
            let mut wish = Wish::Nothing;
            stars::choices(ui, series, &mut wish);
            if !matches!(wish, Wish::Nothing) {
                to.wish = Some(wish);
                to.done = true;
            }
        }
        Bulk::Status => {
            if let Some(status) = status_choices(ui, series) {
                let keys = series.iter().map(|s| s.key.clone()).collect();
                to.wish = Some(Wish::ask(pane::Wish::Status(keys, status)));
                to.done = true;
            }
        }
        Bulk::Profiles => profiles::of_series(ui, settings, series),
        Bulk::Remove => {
            let online = series.iter().filter(|s| s.online.is_some());
            let ids: Vec<String> = online.map(|s| s.key.clone()).collect();
            // A menu with one line, so that one click alone removes nothing.
            let label = format!("Remove {} online series from the library", ids.len());
            let hint = "Your place in them is kept. Series from your folders stay.";
            if ui.button(label).on_hover_text(hint).clicked() {
                to.wish = Some(Wish::ask(pane::Wish::Unfollow(ids)));
                to.done = true;
                ui.close();
            }
        }
    }
}

/// The statuses in a menu, with the one all of these have chosen. Returns what was clicked.
fn status_choices(ui: &mut Ui, series: &[&Series]) -> Option<Option<Status>> {
    let mut chosen = None;
    for status in Status::ALL.map(Some).into_iter().chain([None]) {
        let words = status.map_or("No status", Status::name);
        let on = series.iter().all(|s| s.status == status);
        if ui.radio(on, words).clicked() {
            chosen = Some(status);
            ui.close();
        }
    }
    chosen
}

/// A cover with words under it.
pub struct Card<'a> {
    /// The name of its cover.
    pub id: &'a str,
    pub title: &'a str,
    pub under: String,
    pub share: f32,
    pub accent: Option<[u8; 3]>,
    pub problem: Option<&'a str>,
    pub finished: bool,
    /// Your own rating.
    pub stars: Option<Stars>,
    /// The cover to show if the other one is not there.
    pub spare: Option<&'a str>,
    /// Chapters unread and downloaded, to show on the cover.
    pub badges: (usize, usize),
    /// The note of its bookmark, if it has one.
    pub bookmark: Option<&'a str>,
}

/// Asks whether to look for the words in the online sources: in all of them, or in the pinned ones
/// if there are any. Says which was chosen: whether only the pinned ones.
fn offer_sources(ui: &mut Ui, words: &str, pinned: bool) -> Option<bool> {
    let question = format!("Search your sources for “{words}”?");
    let buttons: &[(&str, bool)] = match pinned {
        true => &[("All sources", false), ("Pinned sources", true)],
        false => &[("Search all sources", false)],
    };
    let mut chosen = None;
    let ask = |ui: &mut Ui| {
        ui.label(
            RichText::new(&question)
                .font(theme::text(16.0))
                .color(theme::SOFT),
        );
    };
    let mut button = |ui: &mut Ui, (name, only): (&str, bool)| {
        if theme::button(ui, None, name, false).clicked() {
            chosen = Some(only);
        }
    };
    // Read from the left, whichever way the line is filled.
    if ui.layout().prefer_right_to_left() {
        buttons.iter().rev().for_each(|b| button(ui, *b));
        ask(ui);
    } else {
        ask(ui);
        buttons.iter().for_each(|b| button(ui, *b));
    }
    chosen
}

fn color(accent: Option<[u8; 3]>, settings: &Settings) -> Color32 {
    accent
        .filter(|_| settings.follow)
        .map_or(theme::ACCENT, |[r, g, b]| Color32::from_rgb(r, g, b))
}

impl Page {
    pub fn new(covers: PathBuf, online: Arc<Online>, ctx: &Context) -> Self {
        Self {
            saved_in: covers.parent().map(PathBuf::from).unwrap_or_default(),
            pictures: Pictures::new(covers, online.clone(), ctx),
            shelf: Shelf::All,
            profile: None,
            search: String::new(),
            series: None,
            stats: None,
            span: Span::default(),
            finder: false,
            only: Only::All,
            history: None,
            updates: None,
            downloading: false,
            downloads: Vec::new(),
            held: false,
            edit: None,
            matcher: None,
            details: details::Shown::default(),
            web: online.clone(),
            online: online::Page::new(online),
            say: None,
            first: None,
            marks: Marks::default(),
            books: Marks::default(),
        }
    }

    pub fn first(&self) -> Option<Id> {
        self.first
    }

    fn opened<'a>(&self, library: &'a Library) -> Option<&'a Series> {
        let (folder, key) = self.series.as_ref()?;
        let same = |s: &&Series| s.folder == *folder && s.key == *key;
        library.series.iter().find(same)
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        library: &Library,
        settings: &mut Settings,
        busy: Option<(usize, usize)>,
    ) -> Wish {
        let ctx = ui.ctx().clone();
        let window = ui.max_rect();
        let mut wish = Wish::Nothing;
        self.pictures.begin(&ctx);
        let before = self.profile.replace(settings.profile);
        if before.is_some_and(|before| before != settings.profile) {
            // Places among the categories mean others now.
            self.search.clear();
            self.choose(Shelf::All);
        }
        if self.series.is_some() && self.opened(library).is_none() {
            // Its folder was removed or renamed.
            (self.series, self.matcher) = (None, None);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            if self.online.is_open() {
                ctx.memory_mut(|m| m.request_focus(theme::id("online search")));
            } else {
                self.home();
                ctx.memory_mut(|m| m.request_focus(theme::id("search")));
            }
        }
        self.first = None;

        let series = self.opened(library);
        let (id, accent) = match (series, library.going.first(), library.series.first()) {
            (Some(series), _, _) => (Some(series.cover()), series.accent()),
            (_, Some(going), _) => (Some(going.cover.clone()), going.accent),
            (_, _, Some(series)) => (Some(series.cover()), series.accent()),
            _ => (None, None),
        };
        theme::set_accent(&ctx, color(accent, settings));
        if settings.follow
            && let Some(id) = id
            && let Some(texture) = self.pictures.get(&id, What::Backdrop, [48, 30], &ctx)
        {
            ui.painter()
                .add(theme::picture(texture, window, Color32::WHITE));
        }

        // What is out of sight does not stay selected.
        let over = self.online.is_open() || self.stats.is_some() || self.finder;
        let over = over || self.edit.is_some();
        if over || series.is_some() {
            self.marks.clear();
        }
        if over || series.is_none() || self.matcher.is_some() {
            self.books.clear();
        }

        let content = Rect::from_min_max(
            pos2(window.left() + EDGE, window.top()),
            pos2(window.right() - 6.0, window.bottom()),
        );
        let width = window.right() - EDGE - content.left();
        ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
            if self.online.is_open() {
                let around = online::Around {
                    pictures: &mut self.pictures,
                    library,
                    settings,
                    width,
                    top: EDGE + BAR + 18.0,
                    wish: &mut wish,
                    first: &mut self.first,
                };
                if let Some(text) = self.online.show(ui, around) {
                    self.say = Some(text);
                }
            } else if let Some(stats) = &self.stats {
                let top = EDGE + BAR + 18.0;
                stats::show(ui, stats, library, &mut self.span, width, top);
            } else if let Some(times) = self.updates {
                let size = (width, EDGE + BAR + 18.0);
                if let Some((id, place)) =
                    updates::show(ui, library, times, &mut self.pictures, size)
                {
                    wish = Wish::open(&id, place);
                }
            } else if let Some(history) = &self.history {
                let size = (width, EDGE + BAR + 18.0);
                match history::show(ui, history, &mut self.pictures, size) {
                    Some(history::Choice::Open(id, place)) => wish = Wish::open(&id, place),
                    Some(history::Choice::Forget(id)) => {
                        wish = Wish::ask(pane::Wish::Forget(id));
                    }
                    None => {}
                }
            } else if self.downloading {
                let size = (width, EDGE + BAR + 18.0);
                let (items, paused) = (&self.downloads, settings.downloads_paused);
                let state = (paused, self.held);
                match queue::show(ui, items, state, library, &mut self.pictures, size) {
                    Some(queue::Choice::Open(at)) => self.enter(&library.series[at]),
                    Some(queue::Choice::Cancel(all)) => {
                        wish = Wish::ask(pane::Wish::DropDownloads(all));
                    }
                    Some(queue::Choice::Retry(all)) => wish = Wish::ask(pane::Wish::Retry(all)),
                    Some(queue::Choice::Pause(pause)) => {
                        wish = Wish::ask(pane::Wish::PauseDownloads(pause));
                    }
                    Some(queue::Choice::Put(some, before)) => {
                        wish = Wish::ask(pane::Wish::PutDownloads(some, before));
                    }
                    None => {}
                }
            } else if self.finder {
                let size = (width, EDGE + BAR + 18.0);
                let pictures = &mut self.pictures;
                let open = finder::show(ui, library, settings, pictures, size, &mut wish);
                if let Some(at) = open {
                    self.enter(&library.series[at]);
                }
            } else if let Some(edit) = &mut self.edit {
                let size = (width, EDGE + BAR + 18.0);
                match edit.show(ui, library, settings, size) {
                    Done::Not => {}
                    Done::Cancelled => self.edit = None,
                    Done::Saved(at) => {
                        self.search.clear();
                        self.choose(Shelf::Category(at));
                    }
                    Done::Deleted => self.choose(Shelf::All),
                }
            } else if let (Some(matcher), Some(_)) = (&mut self.matcher, series) {
                let size = (width, EDGE + BAR + 18.0);
                let pictures = &mut self.pictures;
                if matcher.show(ui, &self.web, pictures, size, &mut wish) {
                    self.matcher = None;
                }
            } else if let Some(series) = series {
                self.volumes(ui, series, library, width, settings, &mut wish);
            } else {
                self.all(ui, library, width, settings, &mut wish);
            }
        });

        // The bar for what is selected takes its place.
        let selecting = self.marks.is_on() || self.books.is_on() || self.online.selecting();
        if !selecting {
            self.dock(ui, window, library, settings, &mut wish);
        }
        if let Some((done, all)) = busy {
            making(ui, window, done, all);
        }
        let bar = Rect::from_min_size(pos2(content.left(), window.top() + EDGE), vec2(width, BAR));
        self.bar(ui, bar, library, settings, &mut wish);
        self.pictures.end();
        wish
    }

    /// Closes what was opened last.
    pub fn back(&mut self, ctx: &Context) {
        if self.marks.clear() || self.books.clear() {
            // Only that.
        } else if !self.online.back()
            && !std::mem::take(&mut self.finder)
            && self.edit.take().is_none()
            && self.matcher.take().is_none()
            && self.stats.take().is_none()
            && self.series.take().is_none()
        {
            self.search.clear();
            ctx.memory_mut(|m| m.surrender_focus(theme::id("search")));
        }
    }

    /// Shows the page with extension stores.
    pub fn stores(&mut self) {
        self.home();
        self.online.open_stores();
    }

    /// Closes everything over the shelves.
    fn home(&mut self) {
        (self.series, self.stats, self.edit, self.matcher) = (None, None, None, None);
        self.finder = false;
        self.downloading = false;
        self.history = None;
        self.updates = None;
    }

    fn enter(&mut self, series: &Series) {
        self.home();
        self.books.clear();
        self.only = Only::All;
        self.details = details::Shown::default();
        self.series = Some((series.folder, series.key.clone()));
    }

    fn bar(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        library: &Library,
        settings: &mut Settings,
        wish: &mut Wish,
    ) {
        theme::solid(ui, area, "bar");
        theme::glass(ui.painter(), area, 28, true);
        let mut ui = ui.new_child(
            UiBuilder::new()
                .id_salt("bar")
                .max_rect(area.shrink2(vec2(8.0, 7.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let ui = &mut ui;
        if self.online.is_open() {
            self.online.bar(ui, settings);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                file_button(ui, wish);
            });
            return;
        }
        let opened = self.opened(library).map(|s| s.title.as_str());
        let title = if self.stats.is_some() {
            Some("Reading stats")
        } else if self.finder {
            Some("Missing and duplicates")
        } else if self.downloading {
            Some("Downloads")
        } else if self.history.is_some() {
            Some("History")
        } else if self.updates.is_some() {
            Some("Updates")
        } else if let Some(edit) = &self.edit {
            Some(if edit.at.is_some() {
                "Change category"
            } else {
                "New category"
            })
        } else {
            opened
        };
        if let Some(title) = title {
            if self.matcher.is_some() {
                if theme::button(ui, Some(icons::BACK), "Back", false).clicked() {
                    self.matcher = None;
                }
            } else if theme::button(ui, Some(icons::BACK), "Library", false).clicked() {
                self.home();
            }
            let room = ui.available_width() - 68.0;
            let title = theme::one_line(ui, title, theme::bold(16.0), theme::TEXT, room);
            let at = pos2(
                ui.cursor().left() + 10.0,
                area.center().y - title.size().y / 2.0,
            );
            ui.painter().galley(at, title, theme::TEXT);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                file_button(ui, wish);
            });
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            file_button(ui, wish);
            let (rect, _) = ui.allocate_exact_size(vec2(110.0, 32.0), Sense::hover());
            theme::slider(
                ui,
                "Cover size",
                rect,
                &mut settings.cover_size,
                120.0..=300.0,
                false,
            )
            .on_hover_text("Cover size");
            ui.add_space(6.0);
            sort_button(ui, settings, wish);
            let room = ui.available_width() - 14.0;
            let (rect, _) = ui.allocate_exact_size(vec2(room.max(60.0), 42.0), Sense::hover());
            let mut field = ui.new_child(
                UiBuilder::new()
                    .id_salt("search")
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            field.spacing_mut().interact_size.y = 0.0;
            field
                .add(
                    egui::TextEdit::singleline(&mut self.search)
                        .id(theme::id("search"))
                        .hint_text(
                            RichText::new(if rect.width() > 300.0 {
                                "Search titles, authors, genres"
                            } else {
                                "Search"
                            })
                            .font(theme::text(16.0))
                            .color(theme::FAINT),
                        )
                        .align(Align2::LEFT_CENTER)
                        .min_size(vec2(0.0, 42.0))
                        .font(theme::text(16.0))
                        .text_color(theme::TEXT)
                        .frame(egui::Frame::NONE)
                        .desired_width(rect.width()),
                )
                .on_hover_text(
                    "Titles, authors and genres.\nAlso genre:comedy, author:name, year:1990-2005, \
                 score:>80, stars:>3.5, is:unread, \
                 and -genre:horror to leave something out",
                );
        });
    }

    fn shelves(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        library: &Library,
        settings: &mut Settings,
        busy: Option<(usize, usize)>,
        wish: &mut Wish,
    ) {
        theme::solid(ui, area, "shelves");
        theme::glass(ui.painter(), area, 24, true);
        let mut inside = ui.new_child(
            UiBuilder::new()
                .id_salt("shelves")
                .max_rect(area.shrink2(vec2(10.0, 12.0))),
        );
        let ui = &mut inside;
        let found = finder::count(library, settings);
        if profiles::button(ui, settings) {
            *wish = Wish::Profiles;
        }
        ui.add_space(4.0);
        // The settings stay in sight, however long the list above them is.
        let foot = ROW + 14.0 + if busy.is_some() { 48.0 } else { 0.0 };
        let Settings {
            categories,
            fold_categories,
            fold_folders,
            ..
        } = &mut *settings;
        let count = |shelf: Shelf| {
            let fits = on_shelf(shelf, categories);
            library.series.iter().filter(|s| fits(s)).count()
        };
        let away = self.stats.is_some()
            || self.online.is_open()
            || self.finder
            || self.downloading
            || self.history.is_some()
            || self.updates.is_some();
        let now = (!away).then_some(self.shelf);
        ScrollArea::vertical()
            .max_height(ui.available_height() - foot)
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for (icon, name, shelf) in [
                    (icons::SHELF, "All series", Shelf::All),
                    (icons::OPEN, "Reading", Shelf::Only(State::Reading)),
                    (icons::SHUT, "Unread", Shelf::Only(State::Unread)),
                    (icons::CHECK, "Finished", Shelf::Only(State::Finished)),
                ] {
                    let row = Row::new(icon, name).count(count(shelf));
                    if row.on(now == Some(shelf)).show(ui).clicked() {
                        self.choose(shelf);
                    }
                }
                // Only those that some series have.
                for (icon, status) in [
                    (icons::TAG, Status::Planned),
                    (icons::PAUSE, Status::OnHold),
                    (icons::CROSS, Status::Dropped),
                ] {
                    let shelf = Shelf::Marked(status);
                    let (some, on) = (count(shelf), now == Some(shelf));
                    if some == 0 && !on {
                        continue;
                    }
                    let row = Row::new(icon, status.name()).count(some);
                    if row.on(on).show(ui).clicked() {
                        self.choose(shelf);
                    }
                }
                ui.add_space(12.0);
                let on = self.online.is_open();
                let row = Row::new(icons::WORLD, "Online sources").on(on);
                if row.show(ui).clicked() {
                    self.online.open();
                }
                let on = self.stats.is_some() && !on;
                let row = Row::new(icons::BARS, "Reading stats").on(on);
                if row.show(ui).clicked() {
                    self.online.close();
                    self.home();
                    *wish = Wish::ask(pane::Wish::Stats);
                }
                let on = self.updates.is_some() && !self.online.is_open();
                let mut row = Row::new(icons::INBOX, "Updates").on(on);
                let fresh = updates::unread(library);
                if fresh > 0 {
                    row = row.count(fresh);
                }
                if row.show(ui).clicked() {
                    self.online.close();
                    self.home();
                    *wish = Wish::ask(pane::Wish::Updates);
                }
                let on = self.history.is_some() && !self.online.is_open();
                if Row::new(icons::AGAIN, "History").on(on).show(ui).clicked() {
                    self.online.close();
                    self.home();
                    *wish = Wish::ask(pane::Wish::History);
                }
                let on = self.finder && !self.online.is_open();
                let mut row = Row::new(icons::MISSING, "Missing and duplicates").on(on);
                if found > 0 {
                    row = row.count(found);
                }
                if row.show(ui).clicked() {
                    self.online.close();
                    self.home();
                    self.finder = true;
                }
                {
                    let on = self.downloading && !self.online.is_open();
                    let mut row = Row::new(icons::DOWN, "Downloads").on(on);
                    let coming = queue::count(&self.downloads);
                    if coming > 0 {
                        row = row.count(coming);
                    }
                    if row.show(ui).clicked() {
                        self.online.close();
                        self.home();
                        self.downloading = true;
                    }
                }

                ui.add_space(8.0);
                let folds = (!categories.is_empty()).then_some(&mut *fold_categories);
                part(ui, "Categories", folds, |ui| {
                    if theme::icon_button(ui, icons::PLUS, "New category", None).clicked() {
                        self.change(Edit::new(""));
                    }
                });
                let mut change = None;
                for (at, category) in categories.iter().enumerate() {
                    let shelf = Shelf::Category(at);
                    let on = now == Some(shelf);
                    if *fold_categories && !on {
                        continue;
                    }
                    let row = Row::new(icons::TAG, &category.name).count(count(shelf));
                    let response = row.on(on).show(ui);
                    if response.clicked() {
                        self.choose(shelf);
                    }
                    response.context_menu(|ui| {
                        if ui.button("Change or delete").clicked() {
                            change = Some(Edit::of(at, category));
                        }
                    });
                    response.on_hover_text("Right-click to change it");
                }
                if let Some(edit) = change {
                    self.change(edit);
                }

                ui.add_space(8.0);
                let internet = library.series.iter().any(|s| s.folder == ONLINE);
                let some = internet || !library.folders.is_empty();
                let folds = some.then_some(&mut *fold_folders);
                part(ui, "Folders", folds, |ui| {
                    if theme::icon_button(ui, icons::PLUS, "Add a folder", None).clicked() {
                        *wish = Wish::ask(pane::Wish::Pick(Picking::Library));
                    }
                    let label = "Look for new chapters";
                    if theme::icon_button(ui, icons::AGAIN, label, None).clicked() {
                        *wish = Wish::ask(pane::Wish::Scan);
                    }
                });
                let shelf = Shelf::Folder(ONLINE);
                let on = now == Some(shelf);
                if internet && (on || !*fold_folders) {
                    let row = Row::new(icons::WORLD, "Internet").count(count(shelf));
                    if row.on(on).show(ui).clicked() {
                        self.choose(shelf);
                    }
                }
                for folder in &library.folders {
                    let shelf = Shelf::Folder(folder.number);
                    let on = now == Some(shelf);
                    if *fold_folders && !on {
                        continue;
                    }
                    let path = folder.path.display().to_string();
                    // The end of a long path says more than its beginning.
                    let name = if path.chars().count() > 20 {
                        crate::book::title(&folder.path)
                    } else {
                        path.clone()
                    };
                    let mut row = Row::new(icons::FOLDER, &name).count(count(shelf)).on(on);
                    row.there = folder.there;
                    let response = row.show(ui);
                    if response.clicked() {
                        self.choose(shelf);
                    }
                    response.context_menu(|ui| {
                        if ui.button("Remove from the library").clicked() {
                            *wish = Wish::ask(pane::Wish::RemoveFolder(folder.number));
                            if self.shelf == shelf {
                                self.shelf = Shelf::All;
                            }
                        }
                    });
                    response.on_hover_text(if folder.there {
                        format!("{path}\nRight-click to remove it from the library")
                    } else {
                        format!("{path}\nThis folder is not there now. Is its drive connected?")
                    });
                }
            });
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0), Sense::hover());
        let edge = Stroke::new(1.0, theme::white(0.1));
        ui.painter()
            .hline(line.x_range().shrink(6.0), line.center().y, edge);
        if let Some((done, all)) = busy {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
            let line = rect.shrink2(vec2(14.0, 0.0));
            ui.painter().text(
                line.left_top(),
                Align2::LEFT_TOP,
                format!("Making covers, {done} of {all}"),
                theme::text(14.0),
                theme::FAINT,
            );
            let at =
                Rect::from_min_size(line.left_top() + vec2(0.0, 25.0), vec2(line.width(), 3.0));
            let accent = theme::accent(ui.ctx());
            progress(ui, at, done as f32 / all.max(1) as f32, accent);
        }
        let mut row = Row::new(icons::GEAR, "Settings");
        row.end = shown(input(settings, Action::Options, Kind::Key));
        if row.show(ui).clicked() {
            *wish = Wish::Do(Action::Options);
        }
    }

    /// The bar along the bottom, and what its places open.
    fn dock(
        &mut self,
        ui: &mut Ui,
        window: Rect,
        library: &Library,
        settings: &mut Settings,
        wish: &mut Wish,
    ) {
        let more = self.stats.is_some() || self.finder || self.downloading;
        let now = if self.online.is_open() {
            Some(dock::Place::Browse)
        } else if self.updates.is_some() {
            Some(dock::Place::Updates)
        } else if self.history.is_some() {
            Some(dock::Place::History)
        } else if more {
            None
        } else {
            Some(dock::Place::Library)
        };
        let more = more && !self.online.is_open();
        let counts = dock::Counts {
            updates: updates::unread(library),
            downloads: queue::count(&self.downloads),
            found: finder::count(library, settings),
        };
        let keys = shown(input(settings, Action::Options, Kind::Key));
        let Some(chosen) = dock::show(ui, window, now, more, counts, settings, &keys) else {
            return;
        };
        if !matches!(chosen, dock::Chosen::Profiles | dock::Chosen::Settings) {
            self.online.close();
            self.home();
        }
        match chosen {
            dock::Chosen::Go(dock::Place::Library) => {}
            dock::Chosen::Go(dock::Place::Updates) => *wish = Wish::ask(pane::Wish::Updates),
            dock::Chosen::Go(dock::Place::History) => *wish = Wish::ask(pane::Wish::History),
            dock::Chosen::Go(dock::Place::Browse) => self.online.open(),
            dock::Chosen::Downloads => self.downloading = true,
            dock::Chosen::Stats => *wish = Wish::ask(pane::Wish::Stats),
            dock::Chosen::Finder => self.finder = true,
            dock::Chosen::Profiles => *wish = Wish::Profiles,
            dock::Chosen::Settings => *wish = Wish::Do(Action::Options),
        }
    }

    fn change(&mut self, edit: Edit) {
        self.home();
        self.online.close();
        self.edit = Some(edit);
    }

    fn choose(&mut self, shelf: Shelf) {
        self.shelf = shelf;
        self.marks.clear();
        self.home();
        self.online.close();
    }

    fn all(
        &mut self,
        ui: &mut Ui,
        library: &Library,
        width: f32,
        settings: &mut Settings,
        wish: &mut Wish,
    ) {
        if matches!(self.shelf, Shelf::Category(at) if at >= settings.categories.len()) {
            // Deleted in another window.
            self.shelf = Shelf::All;
        }
        if let Shelf::Folder(number) = self.shelf
            && number != ONLINE
            && library.folders.iter().all(|f| f.number != number)
        {
            // Removed in the settings.
            self.shelf = Shelf::All;
        }
        let search = Query::parse(&self.search);
        let fits = on_shelf(self.shelf, &settings.categories);
        let mut shown = library.sorted(settings.sort, |s| fits(s) && search.fits(s));
        let mut similar = false;
        if shown.is_empty() && !search.is_empty() {
            shown = library.sorted(settings.sort, |s| fits(s) && search.nearly_fits(s));
            similar = !shown.is_empty();
        }
        drop(fits);
        // What the online sources could look for instead, and whether some are pinned.
        let words = search::words(&self.search);
        let offer = {
            let state = self.web.state();
            let sources = everywhere::offered(&state, settings);
            let pinned = sources.iter().any(|(_, s)| settings.pinned.contains(&s.id));
            (!words.is_empty() && !sources.is_empty()).then_some(pinned)
        };
        let mut look = None;
        let names: Vec<&str> = shown
            .iter()
            .map(|&at| &library.series[at].key[..])
            .collect();
        self.marks.listen(ui, &names);
        let chosen = self.marks.chosen(&library.series, |s| &s.key);
        let mut bulked = Bulked::default();
        let page = Rect::from_min_size(ui.max_rect().min, vec2(width, ui.max_rect().height()));
        let going = self.shelf == Shelf::All && search.is_empty() && !library.going.is_empty();
        let top = EDGE + BAR + 18.0;
        let grid = Grid::new(width, settings.cover_size, shown.len());
        let before = top + if going { 36.0 + GOING + 24.0 } else { 0.0 } + 36.0;
        ScrollArea::vertical()
            .id_salt((self.shelf, &self.search))
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                ui.set_height(before + grid.height() + EDGE + self.marks.room() + dock::HEIGHT);
                let origin = ui.max_rect().min;
                if going {
                    heading(ui, origin + vec2(2.0, top), "Continue reading");
                    let area =
                        Rect::from_min_size(origin + vec2(0.0, top + 36.0), vec2(width, GOING));
                    if area.bottom() - origin.y > view.top() {
                        self.going(ui, area, library, settings, wish);
                    }
                }
                let name = match self.shelf {
                    _ if similar => "Nothing exactly like that. Similar ones".to_owned(),
                    _ if !search.is_empty() => format!("Found {}", shown.len()),
                    Shelf::All => "All series".to_owned(),
                    Shelf::Only(State::Reading) => "Reading".to_owned(),
                    Shelf::Only(State::Unread) => "Unread".to_owned(),
                    Shelf::Only(State::Finished) => "Finished".to_owned(),
                    Shelf::Marked(status) => status.name().to_owned(),
                    Shelf::Folder(ONLINE) => "Internet".to_owned(),
                    Shelf::Category(at) => settings.categories[at].name.clone(),
                    Shelf::Folder(number) => library
                        .folders
                        .iter()
                        .find(|f| f.number == number)
                        .map_or(String::new(), |f| f.path.display().to_string()),
                };
                heading(ui, origin + vec2(2.0, before - 36.0), &name);
                if let Some(pinned) = offer.filter(|_| similar) {
                    let size = vec2(width, 42.0);
                    let line = Rect::from_min_size(origin + vec2(0.0, before - 46.0), size);
                    let mut line = ui.new_child(
                        UiBuilder::new()
                            .id_salt("search sources")
                            .max_rect(line)
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    look = look.or(offer_sources(&mut line, &words, pinned));
                }
                if !search.is_empty() && !similar {
                    let size = vec2(width, 42.0);
                    let line = Rect::from_min_size(origin + vec2(0.0, before - 46.0), size);
                    let mut line = ui.new_child(
                        UiBuilder::new()
                            .id_salt("save search")
                            .max_rect(line)
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    if theme::chip(&mut line, "Save as category", false).clicked() {
                        let edit = Edit::new(&self.search);
                        self.change(edit);
                    }
                }
                if shown.is_empty() {
                    let why = if !search.is_empty() {
                        "Nothing fits your search."
                    } else if library.series.is_empty() && settings.has_profiles() {
                        EMPTY
                    } else if library.series.is_empty() {
                        "No chapters found here yet. Folders of pictures, CBZ, CBR, 7z, PDF and EPUB \
                         all count."
                    } else if matches!(self.shelf, Shelf::Category(_)) {
                        "Nothing fits this category yet. Right-click a series to put it in."
                    } else {
                        "Nothing on this shelf."
                    };
                    let font = theme::text(16.0);
                    let why = why.to_owned();
                    let why = ui
                        .painter()
                        .layout(why, font, theme::SOFT, width.min(760.0));
                    let below = why.size().y + 16.0;
                    ui.painter()
                        .galley(origin + vec2(2.0, before), why, theme::SOFT);
                    if let Some(pinned) = offer.filter(|_| !search.is_empty()) {
                        let line = Rect::from_min_size(
                            origin + vec2(2.0, before + below),
                            vec2(width, 42.0),
                        );
                        let mut line = ui.new_child(
                            UiBuilder::new()
                                .id_salt("search sources")
                                .max_rect(line)
                                .layout(Layout::left_to_right(Align::Center)),
                        );
                        look = look.or(offer_sources(&mut line, &words, pinned));
                    }
                }
                for place in grid.visible(view, before) {
                    let series = &library.series[shown[place]];
                    let count = series.volumes.len();
                    let id = series.cover();
                    let card = Card {
                        id: &id,
                        title: &series.title,
                        under: match (series.state(), series.current()) {
                            _ if count == 1 => one_state(&series.volumes[0]),
                            (State::Reading, Some(at)) => {
                                format!("{} of {count}", series.volumes[at].label)
                            }
                            (State::Finished, _) => format!("All {count} read"),
                            _ => format!("{count} chapters"),
                        },
                        share: series.share(),
                        accent: series.accent(),
                        problem: series.volumes[0].problem.as_deref(),
                        finished: series.state() == State::Finished,
                        stars: series.stars,
                        badges: (
                            if settings.badge_unread { series.unread() } else { 0 },
                            if settings.badge_downloads {
                                library.downloaded(series)
                            } else {
                                0
                            },
                        ),
                        bookmark: None,
                        spare: (series.online.is_none() && id != series.volumes[0].id)
                            .then_some(&series.volumes[0].id),
                    };
                    let rect = grid
                        .rect(place)
                        .translate(origin.to_vec2() + vec2(0.0, before));
                    let response = self.card(ui, rect, &card, settings);
                    let circle = self.circle(ui, rect, &response, &card, &series.key, true);
                    if self.marks.opens(&response, circle, true, &names, place) {
                        match &series.online {
                            Some(online) => self.online.open_series(online, &ui.ctx().clone()),
                            None => self.enter(series),
                        }
                    }
                    let current = &series.volumes[series.current().unwrap_or(0)];
                    if response.middle_clicked() {
                        *wish = Wish::open(&current.id, Place::Behind);
                    }
                    if self.marks.count() > 1 && self.marks.has(&series.key) {
                        let acts = acts(&chosen, settings);
                        let sources = self.online.offered(settings);
                        let mut run = |ui: &mut Ui, what| {
                            bulk(ui, what, &chosen, (settings, &sources), &mut bulked);
                        };
                        response.context_menu(|ui| select::menu(ui, &acts, &mut run));
                        continue;
                    }
                    let mut single = Bulked::default();
                    menu(&response, current, &series.volumes, wish, |ui| {
                        if !self.marks.has(&series.key) && ui.button("Select").clicked() {
                            self.marks.add(&series.key);
                        }
                        ui.separator();
                        let mut more = vec![
                            Act::new(Bulk::Rating, "Rating", true),
                            Act::new(Bulk::Status, "Status", true),
                            Act::new(Bulk::Categories, "Categories", true),
                        ];
                        if settings.has_profiles() {
                            more.push(Act::new(Bulk::Profiles, "Profiles", true));
                        }
                        select::menu(ui, &more, &mut |ui, what| {
                            bulk(ui, what, &[series], (settings, &[]), &mut single);
                        });
                    });
                    if single.category {
                        self.change(Edit::with(&[series]));
                    }
                    if let Some(rating) = single.wish {
                        *wish = rating;
                    }
                }
            });
        if self.marks.is_on() {
            let acts = acts(&chosen, settings);
            let sources = self.online.offered(settings);
            select::bar(ui, page, &mut self.marks, &names, &acts, &mut |ui, what| {
                bulk(ui, what, &chosen, (settings, &sources), &mut bulked);
            });
        }
        if bulked.category {
            self.change(Edit::with(&chosen));
        }
        if let Some(new) = bulked.wish {
            *wish = new;
        }
        if bulked.done {
            self.marks.clear();
        }
        if let Some(only_pinned) = look {
            settings.only_pinned = only_pinned;
            self.online.search_everywhere(&words, settings);
        }
    }

    fn going(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        library: &Library,
        settings: &Settings,
        wish: &mut Wish,
    ) {
        let fit = if area.width() < 620.0 { 2 } else { 3 };
        let books = &library.going[..library.going.len().min(fit)];
        let shares: &[f32] = match books.len() {
            1 => &[1.0],
            2 => &[1.7, 1.0],
            _ => &[2.1, 1.0, 1.0],
        };
        let all: f32 = shares.iter().sum();
        // One wide card alone would be mostly empty.
        let room = if books.len() == 1 {
            area.width().min(640.0)
        } else {
            area.width() - 14.0 * (books.len() - 1) as f32
        };
        let mut left = area.left();
        for (book, share) in books.iter().zip(shares) {
            let width = room * share / all;
            let rect = Rect::from_min_size(pos2(left, area.top()), vec2(width, area.height()));
            left += width + 14.0;
            let name = format!("Continue {}", book.title);
            let id = ui.scope_id().with(("going", &book.id));
            let response = ui.interact(rect, id, Sense::click());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
            let size = pixels(ui, rect);
            // The page itself, and the cover until it is there.
            let ctx = ui.ctx().clone();
            let texture = self
                .pictures
                .get(&book.id, What::Page(book.page), size, &ctx)
                .or_else(|| self.pictures.get(&book.cover, What::Wide, size, &ctx));
            cover(ui, rect, texture, 20);
            let edge = if response.hovered() { 0.6 } else { 0.24 };
            outline(ui, rect, 20, edge, &response);
            let words = Rect::from_min_max(
                pos2(rect.left() + 10.0, rect.bottom() - 88.0),
                pos2(
                    (rect.right() - 10.0).min(rect.left() + 340.0),
                    rect.bottom() - 10.0,
                ),
            );
            theme::glass(ui.painter(), words, 16, true);
            let inside = words.shrink2(vec2(15.0, 11.0));
            let title = theme::one_line(
                ui,
                &book.title,
                theme::bold(16.0),
                theme::TEXT,
                inside.width(),
            );
            ui.painter().galley(inside.min, title, theme::TEXT);
            let page = if book.page == 0 {
                "from the start".to_owned()
            } else {
                format!("page {}", book.page + 1)
            };
            let under = if book.label.is_empty() || book.label == book.title {
                let mut letters = page.chars();
                let first = letters.next().map(|c| c.to_ascii_uppercase());
                first.into_iter().chain(letters).collect()
            } else {
                format!("{}, {page}", book.label)
            };
            let under = theme::one_line(ui, &under, theme::text(15.0), theme::SOFT, inside.width());
            ui.painter()
                .galley(inside.min + vec2(0.0, 23.0), under, theme::SOFT);
            let line = Rect::from_min_size(
                pos2(inside.left(), inside.bottom() - 4.0),
                vec2(inside.width(), 4.0),
            );
            let done = (book.page + usize::from(book.page > 0)) as f32 / book.pages.max(1) as f32;
            // Not known yet.
            let done = if book.pages == 0 { done.min(0.5) } else { done };
            progress(ui, line, done, color(book.accent, settings));
            if response.clicked() {
                *wish = Wish::open(&book.id, place_for(ui));
            }
        }
    }

    fn volumes(
        &mut self,
        ui: &mut Ui,
        series: &Series,
        library: &Library,
        width: f32,
        settings: &Settings,
        wish: &mut Wish,
    ) {
        let top = EDGE + BAR + 18.0;
        let big = if width < 760.0 { 140.0 } else { 210.0 };
        let head = big / RATIO;
        let below = top + head + 20.0;
        let before = below + self.details.height + 20.0 + 36.0;
        let shown = library.only(series, self.only);
        let count = shown.len();
        let several = series.translators().len() > 1;
        let grid = Grid::new(width, settings.cover_size, count);
        let names: Vec<&str> = shown.iter().map(|&at| &series.volumes[at].id[..]).collect();
        self.books.listen(ui, &names);
        let chosen = self.books.chosen(&series.volumes, |v| &v.id);
        let acts = [
            Act::new(true, "Mark as read", false),
            Act::new(false, "Mark as unread", false),
        ];
        let mut marked = None;
        let page = Rect::from_min_size(ui.max_rect().min, vec2(width, ui.max_rect().height()));
        ScrollArea::vertical()
            .id_salt((series.folder, &series.key))
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                ui.set_height(before + grid.height() + EDGE + self.books.room() + dock::HEIGHT);
                let origin = ui.max_rect().min;
                let rect = Rect::from_min_size(origin + vec2(0.0, top), vec2(big, head));
                let size = pixels(ui, rect);
                let first = &series.volumes[0].id;
                let ctx = ui.ctx().clone();
                let pictures = &mut self.pictures;
                let texture = pictures
                    .get(&series.cover(), What::Cover, size, &ctx)
                    .or_else(|| pictures.get(first, What::Cover, size, &ctx));
                cover(ui, rect, texture, 6);

                let words = Rect::from_min_max(
                    pos2(rect.right() + 30.0, rect.top()),
                    pos2(origin.x + width, rect.bottom()),
                );
                let mut words = ui.new_child(
                    UiBuilder::new()
                        .id_salt("head")
                        .max_rect(words)
                        .layout(Layout::bottom_up(Align::Min)),
                );
                self.head(&mut words, series, library.pace, wish);

                let size = vec2(width.min(860.0), f32::INFINITY);
                let area = Rect::from_min_size(origin + vec2(0.0, below), size);
                let mut under = ui.new_child(UiBuilder::new().id_salt("details").max_rect(area));
                match details::show(&mut under, series, &mut self.details, wish) {
                    Do::Nothing => {}
                    Do::Search(text) => {
                        self.choose(Shelf::All);
                        self.search = text;
                    }
                    Do::Find => self.matcher = Some(Matcher::new(series, &self.web, &ctx)),
                }
                under.add_space(10.0);
                self.note(&mut under, series, wish);
                if settings.looks.contains_key(&series.key) {
                    under.add_space(8.0);
                    under.horizontal(|ui| {
                        ui.label("Display options are kept for this series");
                        if theme::button(ui, None, "Forget them", false).clicked() {
                            *wish = Wish::ask(pane::Wish::ForgetLook(series.key.clone()));
                        }
                    });
                }
                let height = under.min_rect().height();
                if (height - self.details.height).abs() > 0.5 {
                    // What is below was drawn in the wrong place.
                    self.details.height = height;
                    ctx.request_discard("details have another height");
                    ctx.request_repaint();
                }

                let name = match series.volumes.len() {
                    all if all > count => format!("{count} of {all} chapters"),
                    1 => "1 chapter".to_owned(),
                    _ => format!("{count} chapters"),
                };
                heading(ui, origin + vec2(2.0, before - 36.0), &name);
                let line =
                    Rect::from_min_size(origin + vec2(0.0, before - 50.0), vec2(width, 42.0));
                let mut line = ui.new_child(
                    UiBuilder::new()
                        .id_salt("translators")
                        .max_rect(line)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                let mut once = None;
                if let Some(chosen) = chapters::translators(&mut line, series, &mut once) {
                    *wish = Wish::ask(pane::Wish::Translators(series.key.clone(), chosen));
                }
                if let Some(on) = once {
                    *wish = Wish::ask(pane::Wish::OneEach(on));
                }
                only_menu(&mut line, &mut self.only);
                for place in grid.visible(view, before) {
                    let volume = &series.volumes[shown[place]];
                    let card = Card {
                        id: &volume.id,
                        title: &volume.label,
                        under: match one_state(volume) {
                            // Begun, so how long the rest takes is worth saying.
                            state if state.starts_with("Page ") => {
                                let left = time_left(pages_left(volume), library.pace);
                                let state = match left {
                                    Some(left) => format!("{state}, {left} left"),
                                    None => state,
                                };
                                if several && !volume.translator.is_empty() {
                                    format!("{}, {state}", volume.translator)
                                } else {
                                    state
                                }
                            }
                            state if !several || volume.translator.is_empty() => state,
                            state if state.is_empty() => volume.translator.clone(),
                            state => format!("{}, {state}", volume.translator),
                        },
                        share: share(volume.progress.as_ref()),
                        accent: volume.accent.or(series.accent()),
                        problem: volume.problem.as_deref(),
                        finished: is_finished(volume),
                        stars: None,
                        spare: None,
                        badges: (0, 0),
                        bookmark: library
                            .bookmarks
                            .get(&volume.id.to_lowercase())
                            .map(String::as_str),
                    };
                    let rect = grid
                        .rect(place)
                        .translate(origin.to_vec2() + vec2(0.0, before));
                    let response = self.card(ui, rect, &card, settings);
                    let circle = self.circle(ui, rect, &response, &card, &volume.id, false);
                    if self.books.opens(&response, circle, false, &names, place) {
                        *wish = Wish::open(&volume.id, place_for(ui));
                    } else if response.middle_clicked() {
                        *wish = Wish::open(&volume.id, Place::Behind);
                    }
                    if self.books.count() > 1 && self.books.has(&volume.id) {
                        response.context_menu(|ui| {
                            select::menu(ui, &acts, &mut |_, read| marked = Some(read));
                        });
                        continue;
                    }
                    let one = std::slice::from_ref(volume);
                    let note = library.bookmarks.get(&volume.id.to_lowercase());
                    let mut marked = Wish::Nothing;
                    menu(&response, volume, one, wish, |ui| {
                        if !self.books.has(&volume.id) && ui.button("Select").clicked() {
                            self.books.add(&volume.id);
                        }
                        ui.separator();
                        bookmark_menu(ui, &volume.id, note.map(String::as_str), &mut marked);
                    });
                    if !matches!(marked, Wish::Nothing) {
                        *wish = marked;
                    }
                }
            });
        select::bar(ui, page, &mut self.books, &names, &acts, &mut |_, read| {
            marked = Some(read);
        });
        if let Some(read) = marked {
            let some = chosen.into_iter().cloned().collect();
            *wish = Wish::ask(pane::Wish::Mark(some, read));
            self.books.clear();
        }
    }

    /// Your note on a series, saved as it is typed.
    fn note(&mut self, ui: &mut Ui, series: &Series, wish: &mut Wish) {
        let id = ui.scope_id().with(("note", &series.key));
        let mut text = ui
            .data(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| series.note.clone());
        let label = ui.label(
            RichText::new("Note")
                .font(theme::text(14.0))
                .color(theme::FAINT),
        );
        let width = ui.available_width().min(640.0);
        let field = ui
            .add(
                egui::TextEdit::multiline(&mut text)
                    .hint_text("Only for you, and found by the search")
                    .desired_rows(2)
                    .desired_width(width),
            )
            .labelled_by(label.id);
        if field.changed() {
            *wish = Wish::ask(pane::Wish::Note(series.key.clone(), text.clone()));
        }
        ui.data_mut(|d| d.insert_temp(id, text));
    }

    /// Title and buttons beside the cover, from the bottom up.
    fn head(&mut self, ui: &mut Ui, series: &Series, pace: Option<f64>, wish: &mut Wish) {
        let state = series.state();
        let size = vec2(ui.available_width(), 42.0);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            let main = match (state, series.current()) {
                (State::Reading, Some(at)) => {
                    let volume = &series.volumes[at];
                    let page = volume.progress.as_ref().map_or(0, |p| p.page);
                    let words = match (series.volumes.len(), page) {
                        (1, 0) => "Continue".to_owned(),
                        (1, page) => format!("Continue on page {}", page + 1),
                        (_, 0) => format!("Continue with {}", lower(&volume.label)),
                        (_, page) => {
                            format!("Continue {}, page {}", lower(&volume.label), page + 1)
                        }
                    };
                    (words, at)
                }
                (State::Finished, _) => ("Read again".to_owned(), 0),
                (_, at) => ("Start reading".to_owned(), at.unwrap_or(0)),
            };
            if theme::button(ui, Some(icons::PLAY), &main.0, true).clicked() {
                *wish = Wish::open(&series.volumes[main.1].id, place_for(ui));
            }
            let read = state != State::Finished;
            let label = if read {
                "Mark all as read"
            } else {
                "Mark all as unread"
            };
            if theme::button(ui, Some(icons::CHECK), label, false).clicked() {
                *wish = Wish::ask(pane::Wish::Mark(series.volumes.clone(), read));
            }
        });
        ui.add_space(8.0);
        let size = vec2(ui.available_width(), 32.0);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            stars::rate(ui, series, wish);
            ui.add_space(12.0);
            let now = series.status.map_or("No status", Status::name);
            let response = theme::button(ui, None, now, false).on_hover_text("Status");
            egui::Popup::menu(&response).show(|ui| {
                if let Some(status) = status_choices(ui, &[series]) {
                    let keys = vec![series.key.clone()];
                    *wish = Wish::ask(pane::Wish::Status(keys, status));
                }
            });
        });

        ui.add_space(4.0);
        let done = series.volumes.iter().filter(|v| is_finished(v)).count();
        let pages: usize = series.volumes.iter().filter_map(|v| v.pages).sum();
        let known = series.volumes.iter().all(|v| v.pages.is_some());
        let mut about = format!("{done} of {} read", series.volumes.len());
        if known {
            about += &format!(", {pages} pages in all");
        }
        if let Some(left) = time_left(series.pages_left(), pace) {
            about += &format!(", {left} left");
        }
        ui.label(
            RichText::new(about)
                .font(theme::text(16.0))
                .color(theme::SOFT),
        );
        let size = if ui.available_width() < 420.0 {
            26.0
        } else {
            42.0
        };
        ui.add(
            egui::Label::new(
                RichText::new(&series.title)
                    .font(theme::bold(size))
                    .color(theme::TEXT),
            )
            .wrap(),
        );
    }

    /// What selects a card, which is a series or a book. Returns whether it was clicked.
    fn circle(
        &self,
        ui: &Ui,
        rect: Rect,
        response: &egui::Response,
        card: &Card<'_>,
        name: &str,
        series: bool,
    ) -> bool {
        let marks = if series { &self.marks } else { &self.books };
        let mut picture = rect;
        picture.max.y -= WORDS;
        let on = marks.has(name);
        if on {
            select::outline(ui, picture, 6);
        }
        let middle = picture.left_top() + vec2(20.0, 20.0);
        let always = marks.is_on();
        select::circle(ui, response, picture, middle, card.title, on, always)
    }

    fn card(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        card: &Card<'_>,
        settings: &Settings,
    ) -> egui::Response {
        let response = self::card(ui, &mut self.pictures, rect, card, settings);
        if self.first.is_none() && rect.top() >= ui.clip_rect().top() {
            self.first = Some(response.id);
        }
        response
    }
}

pub fn card(
    ui: &mut Ui,
    pictures: &mut Pictures,
    rect: Rect,
    card: &Card<'_>,
    settings: &Settings,
) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(card.id), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, card.title));
    let (unread, downloaded) = card.badges;
    let mut told = Vec::new();
    if unread > 0 {
        told.push(format!("{unread} unread"));
    }
    if downloaded > 0 {
        told.push(format!("{downloaded} downloaded"));
    }
    told.extend(bookmark_words(card.bookmark));
    if !told.is_empty() {
        let told = told.join(", ");
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(told));
    }
    if response.gained_focus() {
        // Clear of the bar above and the edge below.
        ui.scroll_to_rect(rect.expand2(vec2(0.0, EDGE + BAR + 10.0)), None);
    }
    let mut picture = rect;
    picture.max.y -= WORDS;
    let size = pixels(ui, picture);
    let ctx = ui.ctx().clone();
    let texture = pictures
        .get(card.id, What::Cover, size, &ctx)
        .or_else(|| pictures.get(card.spare?, What::Cover, size, &ctx));
    cover(ui, picture, texture, 6);
    if texture.is_none() {
        let words = ui.painter().layout(
            card.problem.unwrap_or(card.title).to_owned(),
            theme::text(14.0),
            theme::SOFT,
            picture.width() - 24.0,
        );
        let painter = ui
            .painter()
            .with_clip_rect(picture.shrink(4.0).intersect(ui.clip_rect()));
        let at = Align2::CENTER_CENTER.anchor_size(picture.center(), words.size());
        painter.galley(at.min, words, theme::SOFT);
    }
    let edge = if response.hovered() { 0.6 } else { 0.16 };
    outline(ui, picture, 6, edge, &response);
    if unread > 0 {
        badge(
            ui,
            picture.left_top() + vec2(8.0, 8.0),
            None,
            unread,
            true,
            card,
            settings,
        );
    }
    if downloaded > 0 {
        let at = picture.right_top() + vec2(-8.0, 8.0);
        badge(ui, at, Some(icons::DOWN), downloaded, false, card, settings);
    }
    if card.bookmark.is_some() {
        ribbon(
            ui,
            picture.right_top() + vec2(-14.0, 0.0),
            color(card.accent, settings),
        );
    }
    // Where the unread ones are counted, as none are.
    if card.finished {
        let middle = picture.left_top() + vec2(18.0, 18.0);
        ui.painter()
            .circle_filled(middle, 12.0, Color32::from_black_alpha(190));
        let area = Rect::from_center_size(middle, vec2(15.0, 15.0));
        icons::draw(ui.painter(), icons::CHECK, area, theme::TEXT);
    }
    let mut at = pos2(rect.left() + 1.0, picture.bottom() + 9.0);
    let room = rect.width() - 2.0;
    let title = theme::one_line(ui, card.title, theme::bold(15.0), theme::TEXT, room);
    let height = title.size().y;
    ui.painter().galley(at, title, theme::TEXT);
    at.y += height + 1.0;
    let end = card.stars.map_or(rect.right(), |stars| {
        let right = pos2(rect.right() - 1.0, at.y);
        stars::small(ui, right, stars, color(card.accent, settings)) - 6.0
    });
    let (font, tint) = (theme::text(14.0), theme::FAINT);
    let under = theme::one_line(ui, &card.under, font, tint, end - at.x);
    ui.painter().galley(at, under, tint);
    if card.share > 0.0 && !card.finished {
        let line = Rect::from_min_size(
            pos2(rect.left(), rect.bottom() - 6.0),
            vec2(rect.width(), 3.0),
        );
        progress(ui, line, card.share, color(card.accent, settings));
    }
    match (card.problem, card.bookmark) {
        (Some(why), _) => response.on_hover_text(why),
        (None, Some(note)) if !note.is_empty() => response.on_hover_text(note),
        _ => response,
    }
}

/// What a bookmark with its note says to a screen reader.
pub fn bookmark_words(bookmark: Option<&str>) -> Option<String> {
    match bookmark? {
        "" => Some("Bookmarked".to_owned()),
        note => Some(format!("Bookmarked: {note}")),
    }
}

/// The button that chooses which chapters of a series are shown.
pub fn only_menu(ui: &mut Ui, only: &mut Only) {
    let button = theme::button(ui, Some(icons::FILTER), only.name(), false)
        .on_hover_text("Choose which chapters are shown");
    egui::Popup::menu(&button).show(|ui| {
        for one in Only::ALL {
            if ui.radio(*only == one, one.name()).clicked() {
                *only = one;
            }
        }
    });
}

/// The sign of a bookmark, hanging from `top`, the middle of its upper end.
pub fn ribbon(ui: &Ui, top: Pos2, fill: Color32) {
    let (w, h) = (14.0, 24.0);
    let points = vec![
        top + vec2(-w / 2.0, 0.0),
        top + vec2(w / 2.0, 0.0),
        top + vec2(w / 2.0, h),
        top + vec2(0.0, h - 6.0),
        top + vec2(-w / 2.0, h),
    ];
    let shape = egui::Shape::convex_polygon(points, fill, egui::Stroke::NONE);
    ui.painter().add(shape);
}

/// What a right-click on a book offers for its bookmark.
pub fn bookmark_menu(ui: &mut Ui, id: &str, note: Option<&str>, wish: &mut Wish) {
    let Some(note) = note else {
        if ui.button("Bookmark").clicked() {
            *wish = Wish::ask(pane::Wish::Bookmark(id.to_owned(), Some(String::new())));
            ui.close();
        }
        return;
    };
    let key = ui.scope_id().with(("bookmark", id));
    // Typing in it must not close it, as a click in a menu does.
    let stays = egui::containers::menu::MenuConfig::new()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    egui::containers::menu::SubMenuButton::new("Edit note")
        .config(stays)
        .ui(ui, |ui| {
            let mut text = ui
                .data(|d| d.get_temp::<String>(key))
                .unwrap_or_else(|| note.to_owned());
            let field = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .hint_text("Why, if you like")
                    .desired_width(220.0),
            );
            field.widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, "Bookmark note"));
            if field.changed() {
                *wish = Wish::ask(pane::Wish::Bookmark(id.to_owned(), Some(text.clone())));
            }
            ui.data_mut(|d| d.insert_temp(key, text));
        });
    if ui.button("Remove bookmark").clicked() {
        *wish = Wish::ask(pane::Wish::Bookmark(id.to_owned(), None));
        ui.data_mut(|d| d.remove::<String>(key));
        ui.close();
    }
}

/// A number on a cover, from its corner at `at`: the left one if `left`.
fn badge(
    ui: &Ui,
    at: Pos2,
    icon: Option<&str>,
    number: usize,
    left: bool,
    card: &Card<'_>,
    settings: &Settings,
) {
    let words = ui
        .painter()
        .layout_no_wrap(number.to_string(), theme::bold(13.0), theme::TEXT);
    let room = if icon.is_some() { 14.0 } else { 0.0 };
    let size = vec2(words.size().x + room + 14.0, 22.0).max(vec2(22.0, 22.0));
    let rect = if left {
        Rect::from_min_size(at, size)
    } else {
        Rect::from_min_size(at - vec2(size.x, 0.0), size)
    };
    let fill = if left {
        color(card.accent, settings)
    } else {
        Color32::from_black_alpha(190)
    };
    ui.painter().rect_filled(rect, 11, fill);
    let mut x = rect.left() + 7.0;
    if let Some(icon) = icon {
        let area = Rect::from_min_size(pos2(x - 1.0, rect.center().y - 6.0), vec2(12.0, 12.0));
        icons::draw(ui.painter(), icon, area, theme::TEXT);
        x += room;
    }
    let text = if left { Color32::BLACK } else { theme::TEXT };
    let y = rect.center().y - words.size().y / 2.0;
    ui.painter()
        .galley_with_override_text_color(pos2(x, y), words, text);
}

/// Tells whether a series stands on a shelf.
fn on_shelf<'a>(shelf: Shelf, categories: &'a [Category]) -> Box<dyn Fn(&Series) -> bool + 'a> {
    match shelf {
        Shelf::All => Box::new(|_| true),
        // A status of your own takes a series away from these.
        Shelf::Only(state) => Box::new(move |s| s.status.is_none() && s.state() == state),
        Shelf::Marked(status) => Box::new(move |s| s.status == Some(status)),
        Shelf::Folder(number) => Box::new(move |s| s.folder == number),
        Shelf::Category(at) => match categories.get(at).map(Filter::new) {
            Some(filter) => Box::new(move |s| filter.fits(s)),
            None => Box::new(|_| false),
        },
    }
}

pub fn one_state(volume: &Volume) -> String {
    let pages = volume.pages;
    match &volume.progress {
        _ if volume.problem.is_some() => "Cannot be opened".to_owned(),
        Some(p) if p.finished => "Read".to_owned(),
        Some(p) if p.page > 0 || p.within > 0.0 => match pages.unwrap_or(p.pages) {
            0 => format!("Page {}", p.page + 1),
            pages => format!("Page {} of {pages}", p.page + 1),
        },
        _ => pages.map_or(String::new(), |n| {
            format!("{n} {}", if n == 1 { "page" } else { "pages" })
        }),
    }
}

/// "Volume 3" inside a sentence. Other names stay as they are.
pub fn lower(label: &str) -> String {
    for word in ["Volume", "Chapter"] {
        if let Some(rest) = label.strip_prefix(word) {
            return word.to_lowercase() + rest;
        }
    }
    label.to_owned()
}

/// `volume` is the one to open, and `volumes` all that the card stands for.
fn menu(
    response: &egui::Response,
    volume: &Volume,
    volumes: &[Volume],
    wish: &mut Wish,
    more: impl FnOnce(&mut Ui),
) {
    response.context_menu(|ui| {
        if ui.button("Open in a new tab").clicked() {
            *wish = Wish::open(&volume.id, Place::Behind);
        }
        if ui.button("Open in a new window").clicked() {
            *wish = Wish::open(&volume.id, Place::Window);
        }
        ui.separator();
        if ui.button("Mark as read").clicked() {
            *wish = Wish::ask(pane::Wish::Mark(volumes.to_vec(), true));
        }
        if ui.button("Mark as unread").clicked() {
            *wish = Wish::ask(pane::Wish::Mark(volumes.to_vec(), false));
        }
        more(ui);
    });
}

/// With Ctrl held down, a book opens in a tab behind the library.
pub fn place_for(ui: &Ui) -> Place {
    if ui.ctx().input(|i| i.modifiers.command) {
        Place::Behind
    } else {
        Place::Here
    }
}

/// "Making covers", just over the bar along the bottom.
fn making(ui: &Ui, window: Rect, done: usize, all: usize) {
    let middle = pos2(window.center().x, window.bottom() - dock::HEIGHT - 4.0);
    let line = Rect::from_center_size(middle, vec2(220.0, 3.0));
    ui.painter().text(
        line.center_top() - vec2(0.0, 6.0),
        Align2::CENTER_BOTTOM,
        format!("Making covers, {done} of {all}"),
        theme::text(13.0),
        theme::FAINT,
    );
    let accent = theme::accent(ui.ctx());
    progress(ui, line, done as f32 / all.max(1) as f32, accent);
}

fn file_button(ui: &mut Ui, wish: &mut Wish) {
    if theme::icon_button(ui, icons::FILE, "Open a file", None).clicked() {
        *wish = Wish::ask(pane::Wish::Pick(Picking::File));
    }
}

fn sort_button(ui: &mut Ui, settings: &mut Settings, wish: &mut Wish) {
    let all = [
        (Sort::LastRead, "Last read"),
        (Sort::Title, "Title"),
        (Sort::Added, "Newest first"),
        (Sort::Stars, "Rating"),
        (Sort::Random, "Random"),
    ];
    let now = all
        .iter()
        .find(|s| s.0 == settings.sort)
        .map_or("", |s| s.1);
    let response = theme::button(ui, Some(icons::SORT), now, false).on_hover_text("Sort by");
    egui::Popup::menu(&response).show(|ui| {
        for (sort, name) in all {
            ui.radio_value(&mut settings.sort, sort, name);
        }
        if settings.sort == Sort::Random {
            ui.separator();
            if ui.button("Shuffle again").clicked() {
                *wish = Wish::ask(pane::Wish::Shuffle);
            }
        }
    });
}

pub fn heading(ui: &Ui, at: Pos2, words: &str) {
    let words = theme::one_line(
        ui,
        words,
        theme::bold(20.0),
        theme::TEXT,
        ui.max_rect().width(),
    );
    let rect = Rect::from_min_size(at, words.size());
    let response = ui.interact(
        rect,
        ui.scope_id().with(("heading", at.y as i32)),
        Sense::hover(),
    );
    let text = words.text().to_owned();
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &text));
    ui.painter().galley(at, words, theme::TEXT);
}

/// A line of the left menu.
struct Row<'a> {
    icon: &'a str,
    name: &'a str,
    /// A number or a shortcut, at its end.
    end: String,
    /// It is what the window shows.
    on: bool,
    /// Whether what it stands for can be reached now.
    there: bool,
}

impl<'a> Row<'a> {
    fn new(icon: &'a str, name: &'a str) -> Self {
        Self {
            icon,
            name,
            end: String::new(),
            on: false,
            there: true,
        }
    }

    fn count(mut self, count: usize) -> Self {
        self.end = count.to_string();
        self
    }

    fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    fn show(self, ui: &mut Ui) -> egui::Response {
        let size = vec2(ui.available_width(), ROW);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, self.on, self.name));
        if !self.end.is_empty() {
            let end = self.end.clone();
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_description(end));
        }
        if self.on {
            theme::drop(ui.painter(), rect, 16);
        } else if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 16, theme::white(0.09));
        }
        let (tint, mark) = match (self.there, self.on) {
            (false, _) => (theme::FAINT, theme::FAINT),
            (true, true) => (theme::TEXT, theme::accent(ui.ctx())),
            (true, false) => (theme::TEXT, theme::SOFT),
        };
        let icon = pos2(rect.left() + 22.0, rect.center().y);
        let icon = Rect::from_center_size(icon, egui::Vec2::splat(17.0));
        icons::draw(ui.painter(), self.icon, icon, mark);
        let end = ui.painter().text(
            rect.right_center() - vec2(14.0, 0.0),
            Align2::RIGHT_CENTER,
            self.end,
            theme::text(13.5),
            if self.on { theme::TEXT } else { theme::FAINT },
        );
        let font = if self.on {
            theme::bold(15.0)
        } else {
            theme::text(15.0)
        };
        let left = rect.left() + 40.0;
        let words = theme::one_line(ui, self.name, font, tint, end.left() - left - 8.0);
        let at = pos2(left, rect.center().y - words.size().y / 2.0);
        ui.painter().galley(at, words, tint);
        response
    }
}

/// The name of a part of the left menu, with buttons at the end of its line. A click on the name
/// folds the part up, unless there is nothing in it.
fn part(ui: &mut Ui, name: &str, folded: Option<&mut bool>, buttons: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), 42.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        buttons(ui);
        let size = vec2(ui.available_width(), 32.0);
        let sense = match folded {
            Some(_) => Sense::click(),
            None => Sense::hover(),
        };
        let (rect, response) = ui.allocate_exact_size(size, sense);
        let words = ui.painter().text(
            rect.left_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            name,
            theme::text(14.0),
            if response.hovered() && folded.is_some() {
                theme::TEXT
            } else {
                theme::FAINT
            },
        );
        let Some(folded) = folded else {
            return;
        };
        let icon = if *folded {
            icons::FOLDED
        } else {
            icons::UNFOLDED
        };
        let at = pos2(words.right() + 14.0, rect.center().y);
        let at = Rect::from_center_size(at, egui::Vec2::splat(13.0));
        icons::draw(ui.painter(), icon, at, theme::FAINT);
        let verb = if *folded { "Show" } else { "Hide" };
        let label = format!("{verb} {}", name.to_lowercase());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        theme::focus(ui, &response, 16);
        if response.clicked() {
            *folded = !*folded;
        }
    });
}

pub fn progress(ui: &Ui, line: Rect, share: f32, color: Color32) {
    let round = (line.height() / 2.0) as u8;
    ui.painter().rect_filled(line, round, theme::white(0.2));
    let mut full = line;
    full.set_width(line.width() * share.clamp(0.0, 1.0));
    ui.painter().rect_filled(full, round, color);
}

/// The size of a picture that fills `rect` exactly.
pub fn pixels(ui: &Ui, rect: Rect) -> [usize; 2] {
    let scale = ui.pixels_per_point();
    [rect.width(), rect.height()].map(|n| (n * scale).round() as usize)
}

pub fn cover(ui: &Ui, rect: Rect, texture: Option<egui::TextureId>, radius: u8) {
    let round = CornerRadius::same(radius);
    let shadow = RectShape::filled(
        rect.translate(vec2(0.0, 6.0)),
        round,
        Color32::from_black_alpha(110),
    )
    .with_blur_width(16.0);
    ui.painter().add(shadow);
    match texture {
        Some(texture) => {
            let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            // On whole pixels, or a picture of the exact size would be blurred.
            let scale = ui.pixels_per_point();
            let start = pos2(
                (rect.left() * scale).round() / scale,
                (rect.top() * scale).round() / scale,
            );
            let [w, h] = pixels(ui, rect).map(|n| n as f32 / scale);
            let rect = Rect::from_min_size(start, vec2(w, h));
            ui.painter()
                .add(RectShape::filled(rect, round, Color32::WHITE).with_texture(texture, whole));
        }
        None => {
            ui.painter().rect_filled(rect, round, theme::CHOSEN);
        }
    }
}

fn outline(ui: &Ui, rect: Rect, radius: u8, strength: f32, response: &egui::Response) {
    let stroke = if response.has_focus() {
        Stroke::new(2.0, theme::TEXT)
    } else {
        Stroke::new(1.0, theme::white(strength))
    };
    ui.painter()
        .rect_stroke(rect, radius, stroke, StrokeKind::Inside);
}

/// Where each card goes. Only those in view are ever drawn.
pub struct Grid {
    columns: usize,
    size: egui::Vec2,
    count: usize,
}

impl Grid {
    pub fn new(width: f32, cover: f32, count: usize) -> Self {
        let columns = (((width + GAP) / (cover + GAP)).round() as usize).max(2);
        let width = (width - GAP * (columns - 1) as f32) / columns as f32;
        Self {
            columns,
            size: vec2(width, (width / RATIO).round() + WORDS),
            count,
        }
    }

    /// How many cards are in a row.
    pub fn columns(&self) -> usize {
        self.columns
    }

    fn row(&self) -> f32 {
        self.size.y + GAP
    }

    pub fn height(&self) -> f32 {
        self.count.div_ceil(self.columns) as f32 * self.row()
    }

    pub fn rect(&self, place: usize) -> Rect {
        let column = (place % self.columns) as f32;
        let row = (place / self.columns) as f32;
        let at = pos2(column * (self.size.x + GAP), row * self.row());
        Rect::from_min_size(at, self.size)
    }

    /// The cards in `view`, and one row more on each side for the keyboard and for scrolling.
    pub fn visible(&self, view: Rect, before: f32) -> std::ops::Range<usize> {
        let row = |y: f32| ((y - before) / self.row()).floor() as isize;
        let from = (row(view.top()) - 1).max(0) as usize;
        let to = (row(view.bottom()) + 2).max(0) as usize;
        (from * self.columns).min(self.count)..(to * self.columns).min(self.count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cards_in_view_are_drawn() {
        let grid = Grid::new(980.0, 180.0, 10_000);
        assert_eq!(grid.columns, 5);
        let view = |top: f32| Rect::from_min_size(pos2(0.0, top), vec2(980.0, 800.0));
        assert_eq!(grid.visible(view(0.0), 400.0).start, 0);
        let far = grid.visible(view(100_000.0), 400.0);
        assert!(far.len() <= 30, "{far:?}");
        let first = grid.rect(far.start + grid.columns);
        assert!(first.top() + 400.0 <= 100_000.0);
        assert!(grid.rect(far.end - 1).bottom() + 400.0 >= 100_800.0);
        assert_eq!(grid.visible(view(1e9), 400.0).len(), 0);
    }

    #[test]
    fn labels_fit_into_sentences() {
        assert_eq!(lower("Volume 3"), "volume 3");
        assert_eq!(lower("Deluxe"), "Deluxe");
    }
}
