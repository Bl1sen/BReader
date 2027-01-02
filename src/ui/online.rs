//! The pages for manga from the internet: sources, extension stores, what a source has, a series,
//! and the settings of a source.

use super::{
    chapters::{self, Loading},
    everywhere::{self, Everywhere},
    icons,
    library::{self, Card, EDGE, Grid, WORDS, heading, one_state, progress},
    pane::{self, Place},
    pictures::{Pictures, What},
    select::{self, Act, Marks},
    theme,
};
use crate::{
    covers::RATIO,
    library::{Library, share},
    online::{
        self, Chapter, Found, List, Online, Reason, Series, Setting, Source,
        filters::{Filter, Order},
        shop,
    },
    store::{Settings, Volume},
};
use anyhow::Result;
use eframe::egui::{
    self, Align, Align2, Color32, Context, Layout, Rect, RichText, Role, ScrollArea, Sense, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

mod missing;

const ROW: f32 = 60.0;
/// Languages offered first, by how much there is in them. The rest follows by its short name.
const LANGUAGES: [(&str, &str); 18] = [
    ("en", "English"),
    ("ar", "Arabic"),
    ("de", "German"),
    ("es", "Spanish"),
    ("es-419", "Spanish (Latin America)"),
    ("fr", "French"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("pl", "Polish"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("ru", "Russian"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("vi", "Vietnamese"),
    ("zh", "Chinese"),
];

pub fn language(code: &str) -> &str {
    let known = LANGUAGES.iter().find(|l| l.0 == code);
    match code {
        "" => "All languages",
        "all" => "Several languages",
        _ => known.map_or(code, |l| l.1),
    }
}

/// Chooses in which language extensions are offered.
pub fn language_button(ui: &mut Ui, settings: &mut Settings) {
    let chosen = theme::button(ui, None, language(&settings.language), false);
    egui::Popup::menu(&chosen).show(|ui| {
        let to = &mut settings.language;
        ui.radio_value(to, String::new(), language(""));
        for (code, name) in LANGUAGES {
            ui.radio_value(to, code.into(), name);
        }
    });
}

/// Something slow that another thread does.
pub struct Task<T>(Receiver<Result<T>>);

impl<T: Send + 'static> Task<T> {
    pub fn new(ctx: &Context, work: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        let (send, receive) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(crate::no_panic(work));
            ctx.request_repaint();
        });
        Self(receive)
    }
}

impl<T> Task<T> {
    /// The result, if it is there. It comes only once.
    pub fn ready(&self) -> Option<Result<T>> {
        self.0.try_recv().ok()
    }

    /// Waits for the result, for as long as it takes.
    pub fn wait(&self) -> Option<Result<T>> {
        self.0.recv().ok()
    }
}

/// Takes the result out once it is there.
pub fn take<T>(task: &mut Option<Task<T>>) -> Option<Result<T>> {
    match task.as_ref()?.0.try_recv() {
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            *task = None;
            None
        }
        Ok(result) => {
            *task = None;
            Some(result)
        }
    }
}

/// What a source has: popular, new, or found.
struct Browse {
    source: Source,
    list: List,
    search: String,
    found: Vec<online::Manga>,
    pages: usize,
    more: bool,
    problem: Option<String>,
    task: Option<Task<Found>>,
    /// Its site is open in the browser window.
    visit: Option<Task<()>>,
    /// The source's own filters are shown, to be chosen.
    filtering: bool,
    /// The source's filters, once it has said them, with what is chosen in them.
    filters: Option<Vec<Filter>>,
    asking: Option<Task<Vec<Filter>>>,
}

struct Opened {
    series: Series,
    problem: Option<String>,
    task: Option<Task<Series>>,
    /// Chapters that are selected, by id.
    marks: Marks,
    /// The user asked what is new, and is told.
    asked: bool,
    /// Which chapters are shown.
    only: crate::library::Only,
}

/// What can be done with several chapters.
#[derive(Clone, Copy)]
enum Bulk {
    Mark(bool),
    Load,
    Drop,
}

struct Tune {
    source: Source,
    settings: Vec<Setting>,
    problem: Option<String>,
    task: Option<Task<Vec<Setting>>>,
}

enum View {
    Sources,
    Stores,
    Everywhere(Box<Everywhere>),
    Browse(Box<Browse>),
    Series(Box<Opened>),
    Tune(Box<Tune>),
}

pub struct Page {
    online: Arc<Online>,
    /// The one on screen is the last. Nothing online is shown while it is empty.
    views: Vec<View>,
    link: String,
    search: String,
    /// For many sources at once.
    find: String,
    /// The stores have been asked for their lists since the app was started.
    asked: bool,
    refresh: Option<Task<()>>,
    adding: Option<Task<String>>,
    forgetting: Option<Task<()>>,
    /// Installing and removing, by package.
    busy: HashMap<String, Task<String>>,
    /// What went wrong with an extension last.
    problems: HashMap<String, String>,
    problem: Option<String>,
    /// Chapters that are being downloaded.
    pub loading: Loading,
}

/// What the page needs from the rest of the library page.
pub struct Around<'a> {
    pub pictures: &'a mut Pictures,
    pub library: &'a Library,
    pub settings: &'a mut Settings,
    pub width: f32,
    pub top: f32,
    pub wish: &'a mut library::Wish,
    pub first: &'a mut Option<egui::Id>,
}

/// What a view asks of the page.
enum Go {
    To(View),
    Say(String),
}

impl Browse {
    fn new(source: Source) -> Self {
        Self {
            source,
            list: List::Popular,
            search: String::new(),
            found: Vec::new(),
            pages: 0,
            more: true,
            problem: None,
            task: None,
            visit: None,
            filtering: false,
            filters: None,
            asking: None,
        }
    }

    fn show(&mut self, list: List) {
        *self = Self {
            list,
            search: std::mem::take(&mut self.search),
            filters: self.filters.take(),
            ..Self::new(self.source.clone())
        };
    }

    /// Asks for more once the end is near.
    fn load(&mut self, online: &Arc<Online>, ctx: &Context) {
        match take(&mut self.task) {
            Some(Ok(new)) => {
                self.pages += 1;
                // Popular lists move while they are read, so some come twice.
                let new_ones: Vec<_> = new
                    .manga
                    .into_iter()
                    .filter(|m| self.found.iter().all(|old| old.url() != m.url()))
                    .collect();
                self.more = new.more && !new_ones.is_empty();
                self.found.extend(new_ones);
            }
            Some(Err(error)) => {
                self.problem = Some(format!("{error:#}."));
                self.more = false;
            }
            None => {}
        }
        if self.more && self.task.is_none() {
            let (online, source) = (online.clone(), self.source.id.clone());
            let (list, page) = (self.list.clone(), self.pages + 1);
            self.task = Some(Task::new(ctx, move || online.list(&source, &list, page)));
        }
    }
}

impl Opened {
    fn new(series: Series, online: &Arc<Online>, ctx: &Context) -> Self {
        let mut opened = Self {
            series,
            problem: None,
            task: None,
            asked: false,
            only: crate::library::Only::All,
            marks: Marks::default(),
        };
        opened.load(Reason::Opened, online, ctx);
        opened
    }

    fn load(&mut self, reason: Reason, online: &Arc<Online>, ctx: &Context) {
        let (online, series) = (online.clone(), self.series.clone());
        self.problem = None;
        self.asked = reason == Reason::Wanted;
        self.task = Some(Task::new(ctx, move || online.update(&series, reason)));
    }
}

/// The source's own filters, to choose from before searching with them.
fn filter_page(ui: &mut Ui, browse: &mut Browse, online: &Arc<Online>, area: (f32, f32)) {
    let ctx = ui.ctx().clone();
    match take(&mut browse.asking) {
        Some(Ok(filters)) => browse.filters = Some(filters),
        Some(Err(error)) => browse.problem = Some(format!("{error:#}.")),
        None => {}
    }
    if browse.filters.is_none() && browse.asking.is_none() && browse.problem.is_none() {
        let (online, id) = (online.clone(), browse.source.id.clone());
        browse.asking = Some(Task::new(&ctx, move || online.filters(&id)));
    }
    page(ui, "filters", area, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        title(ui, "Filters");
        let (mut search, mut reset) = (None, false);
        match &mut browse.filters {
            None if browse.asking.is_some() => {
                ui.spinner();
            }
            None => {
                let problem = browse.problem.clone().unwrap_or_default();
                trouble(ui, &format!("The filters could not be read. {problem}"));
            }
            Some(filters) if filters.is_empty() => words(ui, "This source has no filters."),
            Some(filters) => {
                for (at, filter) in filters.iter_mut().enumerate() {
                    ui.push_id(at, |ui| filter_ui(ui, filter));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let label = "Search with these filters";
                    if theme::button(ui, Some(icons::FILTER), label, true).clicked() {
                        search = Some(filters.clone());
                    }
                    reset = theme::button(ui, None, "Reset", false).clicked();
                });
            }
        }
        if reset {
            browse.filters = None;
        }
        if theme::button(ui, None, "Back", false).clicked() {
            browse.filtering = false;
            browse.problem = None;
        }
        if let Some(filters) = search {
            let query = browse.search.trim().to_owned();
            browse.show(List::Filtered(query, filters));
        }
    });
}

/// One filter, to change what is chosen in it.
fn filter_ui(ui: &mut Ui, filter: &mut Filter) {
    match filter {
        Filter::Header { name } => faint(ui, name),
        Filter::Separator { .. } => {
            ui.separator();
        }
        Filter::Select {
            name,
            values,
            state,
        } => {
            ui.horizontal(|ui| {
                ui.label(name.as_str());
                let shown = values.get(*state).cloned().unwrap_or_default();
                egui::ComboBox::from_id_salt("select")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for (at, value) in values.iter().enumerate() {
                            ui.selectable_value(state, at, value.as_str());
                        }
                    });
            });
        }
        Filter::Text { name, state } => {
            ui.horizontal(|ui| {
                ui.label(name.as_str());
                let field = ui.add(egui::TextEdit::singleline(state).desired_width(240.0));
                let name = name.clone();
                field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, &name));
            });
        }
        Filter::Check { name, state } => {
            ui.checkbox(state, name.as_str());
        }
        Filter::Three { name, state } => {
            // Either, then only these, then not these.
            let label = match state {
                2 => format!("Not {name}"),
                _ => name.clone(),
            };
            let chip = theme::chip(ui, &label, *state != 0);
            let name = name.clone();
            chip.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
            if chip.clicked() {
                *state = (*state + 1) % 3;
            }
        }
        Filter::Group { name, filters } => {
            ui.add_space(4.0);
            words(ui, name);
            ui.horizontal_wrapped(|ui| {
                for (at, filter) in filters.iter_mut().enumerate() {
                    ui.push_id(at, |ui| filter_ui(ui, filter));
                }
            });
        }
        Filter::Sort {
            name,
            values,
            state,
        } => {
            ui.horizontal(|ui| {
                ui.label(name.as_str());
                let mut order = state.unwrap_or(Order {
                    index: 0,
                    ascending: true,
                });
                let shown = values.get(order.index).cloned().unwrap_or_default();
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for (at, value) in values.iter().enumerate() {
                            ui.selectable_value(&mut order.index, at, value.as_str());
                        }
                    });
                ui.checkbox(&mut order.ascending, "Ascending");
                if state.is_some() || order.index != 0 || !order.ascending {
                    *state = Some(order);
                }
            });
        }
        Filter::Unknown => {}
    }
}

/// What the user is told who asked for new chapters. `chosen` are the translators to show, or all
/// if it is empty. Nothing is said about a list that was not there before.
fn news(old: &[Chapter], now: &[Chapter], chosen: &BTreeSet<String>) -> Option<String> {
    let known: HashSet<&str> = old.iter().map(Chapter::url).collect();
    let new: Vec<&Chapter> = now.iter().filter(|c| !known.contains(c.url())).collect();
    let mut text = match new.len() {
        0 => return Some("No new chapters.".to_owned()),
        _ if old.is_empty() => return None,
        1 => "1 new chapter".to_owned(),
        count => format!("{count} new chapters"),
    };
    let fits = |chapter: &Chapter| chosen.contains(chapter.group());
    // If nothing is by those who were chosen, everything is shown.
    if now.iter().any(fits) && !new.into_iter().any(fits) {
        text += ", but not by the translators you chose";
    }
    Some(text + ".")
}

impl Tune {
    fn new(source: Source, online: &Arc<Online>, ctx: &Context) -> Self {
        let (online, id) = (online.clone(), source.id.clone());
        Self {
            source,
            settings: Vec::new(),
            problem: None,
            task: Some(Task::new(ctx, move || online.settings(&id))),
        }
    }
}

impl Page {
    pub fn new(online: Arc<Online>) -> Self {
        Self {
            online,
            views: Vec::new(),
            link: String::new(),
            search: String::new(),
            find: String::new(),
            asked: false,
            refresh: None,
            adding: None,
            forgetting: None,
            busy: HashMap::new(),
            problems: HashMap::new(),
            problem: None,
            loading: Loading::new(),
        }
    }

    /// Whether there is anything to sign out of.
    pub fn has_sessions(&self) -> bool {
        self.forgetting.is_some() || self.online.has_sessions()
    }

    /// The button in the settings that signs out of every site.
    pub fn forget_button(&mut self, ui: &mut Ui) {
        if self.forgetting.is_some() {
            ui.add(egui::Spinner::new().size(24.0));
        } else if theme::button(ui, None, "Forget site sessions", false).clicked() {
            let online = self.online.clone();
            let work = move || online.forget_sessions();
            self.forgetting = Some(Task::new(ui.ctx(), work));
        }
    }

    /// What came of it, once.
    pub fn forgotten(&mut self) -> Option<String> {
        take(&mut self.forgetting).map(|result| match result {
            Ok(()) => "The app is signed out of all sites.".to_owned(),
            Err(error) => format!("{error:#}."),
        })
    }

    pub fn is_open(&self) -> bool {
        !self.views.is_empty()
    }

    pub fn open(&mut self) {
        self.views = vec![View::Sources];
    }

    /// Searches many sources at once for these words, as "Search all sources" does.
    /// The sources offered, by id and name.
    pub fn offered(&self, settings: &Settings) -> Vec<(String, String)> {
        let state = self.online.state();
        let offered = everywhere::offered(&state, settings);
        offered
            .into_iter()
            .map(|(_, s)| (s.id.clone(), s.name.clone()))
            .collect()
    }

    pub fn search_everywhere(&mut self, words: &str, settings: &Settings) {
        let all = Everywhere::new(words, &self.online, settings);
        self.views = vec![View::Sources, View::Everywhere(Box::new(all))];
    }

    /// Opens the page with stores and extensions.
    pub fn open_stores(&mut self) {
        self.views = vec![View::Sources, View::Stores];
    }

    pub fn close(&mut self) {
        self.views.clear();
    }

    /// Whether chapters are selected, so that their bar is shown.
    pub fn selecting(&self) -> bool {
        matches!(self.views.last(), Some(View::Series(opened)) if opened.marks.is_on())
    }

    /// Goes back by one view, or only forgets what is selected. Returns whether there was either.
    pub fn back(&mut self) -> bool {
        if let Some(View::Series(opened)) = self.views.last_mut()
            && opened.marks.clear()
        {
            return true;
        }
        self.views.pop().is_some()
    }

    /// Opens a series of the library.
    pub fn open_series(&mut self, series: &Series, ctx: &Context) {
        let opened = Opened::new(series.clone(), &self.online, ctx);
        self.views = vec![View::Series(Box::new(opened))];
    }

    /// Title and buttons in the bar at the top.
    pub fn bar(&mut self, ui: &mut Ui, settings: &Settings) {
        // The bar along the bottom goes back to the library, except from a series of it.
        let earlier = match self.views.len().checked_sub(2).map(|at| &self.views[at]) {
            None if matches!(self.views.last(), Some(View::Series(_))) => Some("Back".to_owned()),
            None => None,
            Some(View::Sources) => Some("Sources".to_owned()),
            Some(View::Stores) => Some("Extensions".to_owned()),
            Some(View::Everywhere(_)) => Some("Search".to_owned()),
            Some(View::Browse(browse)) => Some(browse.source.name.clone()),
            Some(View::Series(_) | View::Tune(_)) => Some("Back".to_owned()),
        };
        if let Some(earlier) = earlier
            && theme::button(ui, Some(icons::BACK), &earlier, false).clicked()
        {
            self.views.pop();
        }
        let state = self.online.state();
        let sources = everywhere::offered(&state, settings);
        let everywhere = match everywhere::is_narrow(sources.iter().map(|s| s.1), settings) {
            true => "Search pinned sources",
            false => "Search all sources",
        };
        let (title, search, hint) = match self.views.last_mut() {
            None => return,
            Some(View::Sources) => {
                let find = (!sources.is_empty()).then_some(&mut self.find);
                ("Online sources".to_owned(), find, everywhere)
            }
            Some(View::Everywhere(all)) => ("Search".to_owned(), Some(&mut all.search), everywhere),
            Some(View::Stores) => (
                "Extensions".to_owned(),
                Some(&mut self.search),
                "Search extensions",
            ),
            Some(View::Browse(browse)) => (
                browse.source.name.clone(),
                Some(&mut browse.search),
                "Search this source",
            ),
            Some(View::Series(opened)) => (opened.series.manga.title().to_owned(), None, ""),
            Some(View::Tune(tune)) => (format!("{} settings", tune.source.name), None, ""),
        };
        let room = ui.available_width() - 110.0;
        let room = if search.is_some() { room * 0.45 } else { room };
        let title = theme::one_line(ui, &title, theme::bold(16.0), theme::TEXT, room);
        let size = vec2(title.size().x + 24.0, 42.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let at = pos2(rect.left() + 10.0, rect.center().y - title.size().y / 2.0);
        ui.painter().galley(at, title, theme::TEXT);
        let mut found = false;
        if let Some(text) = search {
            let width = ui.available_width() - 100.0;
            let field = field(ui, "online search", text, hint, width, false);
            found = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        }
        if !found {
            return;
        }
        match self.views.last_mut() {
            Some(View::Browse(browse)) => {
                let query = browse.search.trim().to_owned();
                browse.show(match query.is_empty() {
                    true => List::Popular,
                    false => List::Search(query),
                });
            }
            Some(View::Everywhere(all)) if !all.search.trim().is_empty() => {
                **all = Everywhere::new(all.search.trim(), &self.online, settings);
            }
            Some(View::Sources) if !self.find.trim().is_empty() => {
                let all = Everywhere::new(self.find.trim(), &self.online, settings);
                self.views.push(View::Everywhere(Box::new(all)));
            }
            _ => {}
        }
    }

    /// Draws the view, and returns a message to show for a moment.
    pub fn show(&mut self, ui: &mut Ui, around: Around<'_>) -> Option<String> {
        let ctx = ui.ctx().clone();
        let mut say = self.collect(&ctx, around.settings);
        let Some(mut view) = self.views.pop() else {
            return say;
        };
        let depth = self.views.len();
        let go = match &mut view {
            View::Sources => self.sources(ui, around),
            View::Stores => self.stores(ui, around),
            View::Everywhere(all) => self.everywhere(ui, all, around),
            View::Browse(browse) => self.browse(ui, browse, around),
            View::Series(opened) => self.opened(ui, opened, around),
            View::Tune(tune) => self.tune(ui, tune, around),
        };
        self.views.insert(depth, view);
        match go {
            Some(Go::To(view)) => self.views.push(view),
            Some(Go::Say(text)) => say = Some(text),
            None => {}
        }
        say
    }

    /// What the other threads have finished.
    fn collect(&mut self, ctx: &Context, settings: &Settings) -> Option<String> {
        let mut say = None;
        match take(&mut self.adding) {
            Some(Ok(name)) => {
                self.link.clear();
                self.problem = None;
                say = Some(format!("{name} was added."));
            }
            Some(Err(error)) => self.problem = Some(format!("{error:#}.")),
            None => {}
        }
        if let Some(Err(error)) = take(&mut self.refresh) {
            self.problem = Some(format!("{error:#}."));
        }
        for view in &mut self.views {
            // It goes on while one of its finds is looked at.
            if let View::Everywhere(all) = view {
                all.go_on(&self.online, settings, ctx);
            }
        }
        let (problems, mut done) = (&mut self.problems, Vec::new());
        self.busy.retain(|package, task| match task.0.try_recv() {
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
            Ok(result) => {
                match result {
                    Ok(text) => done.push(text),
                    Err(error) => {
                        problems.insert(package.clone(), format!("{error:#}."));
                    }
                }
                false
            }
        });
        if !self.asked && matches!(self.views.last(), Some(View::Stores | View::Sources)) {
            self.asked = true;
            if !self.online.state().stores.is_empty() {
                self.ask_stores(ctx);
            }
        }
        done.pop().or(say)
    }

    fn ask_stores(&mut self, ctx: &Context) {
        let online = self.online.clone();
        self.problem = None;
        self.refresh = Some(Task::new(ctx, move || online.refresh()));
    }

    fn everywhere(&self, ui: &mut Ui, all: &mut Everywhere, around: Around<'_>) -> Option<Go> {
        let Around {
            pictures,
            library,
            settings,
            width,
            top,
            wish,
            first,
        } = around;
        let around = Around {
            pictures,
            library,
            settings,
            width,
            top,
            wish: &mut *wish,
            first,
        };
        let view = match all.show(ui, &self.online, around) {
            everywhere::Wish::Nothing => return None,
            everywhere::Wish::Open(series) => {
                View::Series(Box::new(Opened::new(series, &self.online, ui.ctx())))
            }
            everywhere::Wish::Move(series) => {
                let old = all.moving.clone().unwrap_or_default();
                let target = super::moving::Target::Series(Box::new(series));
                *wish = library::Wish::ask(pane::Wish::Move(vec![old], target));
                return None;
            }
            everywhere::Wish::More(source, query, found) => View::Browse(Box::new(Browse {
                list: List::Search(query.clone()),
                search: query,
                found: found.manga,
                pages: 1,
                more: found.more,
                ..Browse::new(source)
            })),
        };
        Some(Go::To(view))
    }

    fn sources(&mut self, ui: &mut Ui, mut around: Around<'_>) -> Option<Go> {
        let state = self.online.state();
        let ctx = ui.ctx().clone();
        let mut go = None;
        page(ui, "sources", (around.width, around.top), |ui| {
            let sources = everywhere::offered(&state, around.settings);
            if sources.is_empty() {
                title(ui, "Read manga from the internet");
                words(
                    ui,
                    "This app comes without any sources. Add the link of an extension store, the \
                     same kind that Mihon uses, and install the sources you want from it.",
                );
                ui.add_space(12.0);
            }
            let updates = state
                .installed
                .iter()
                .filter(|i| state.update(i).is_some())
                .count();
            let label = match updates {
                0 => "Stores and extensions".to_owned(),
                1 => "Stores and extensions, 1 update".to_owned(),
                n => format!("Stores and extensions, {n} updates"),
            };
            let pinned =
                |settings: &Settings, source: &Source| settings.pinned.contains(&source.id);
            let pins = sources.iter().filter(|s| pinned(around.settings, s.1));
            let pins = pins.count();
            ui.horizontal(|ui| {
                if theme::button(ui, Some(icons::PLUS), &label, sources.is_empty()).clicked() {
                    go = Some(Go::To(View::Stores));
                }
                if pins > 0 {
                    ui.add_space(12.0);
                    faint(ui, "Search in");
                    everywhere::scope(ui, around.settings);
                }
            });
            ui.add_space(16.0);
            for (at, (icon, source)) in sources.iter().enumerate() {
                if pins > 0 && (at == 0 || at == pins) {
                    if at > 0 {
                        ui.add_space(14.0);
                    }
                    title(ui, if at == 0 { "Pinned" } else { "Other sources" });
                }
                let under = language(&source.lang);
                let icon = online::icon_id(icon);
                let row = row(ui, &source.name, under, &icon, around.pictures, true);
                let mut buttons = side(ui, row.rect);
                let tune = format!("Settings for {}", source.name);
                let tune = theme::icon_button(&mut buttons, icons::TUNE, &tune, None).clicked();
                let on = pinned(around.settings, source);
                let pin = format!("Pin {}", source.name);
                let pin = theme::icon_button(&mut buttons, icons::PIN, &pin, Some(on)).clicked();
                if tune {
                    let tune = Tune::new((*source).clone(), &self.online, &ctx);
                    go = Some(Go::To(View::Tune(Box::new(tune))));
                } else if pin {
                    let pins = &mut around.settings.pinned;
                    if !pins.remove(&source.id) {
                        pins.insert(source.id.clone());
                    }
                } else if row.clicked() {
                    let browse = Browse::new((*source).clone());
                    go = Some(Go::To(View::Browse(Box::new(browse))));
                }
                around.first.get_or_insert(row.id);
            }
            if let Some(found) = self.missing(ui, &state, &mut around) {
                go = Some(found);
            }
        });
        go
    }

    fn stores(&mut self, ui: &mut Ui, around: Around<'_>) -> Option<Go> {
        let state = self.online.state();
        let ctx = ui.ctx().clone();
        let search = self.search.trim().to_lowercase();
        let mut go = None;
        page(ui, "stores", (around.width, around.top), |ui| {
            title(ui, "Extension stores");
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 130.0).min(620.0);
                let hint = "Paste the link of a store, such as https://…/index.pb";
                let field = field(ui, "store link", &mut self.link, hint, width, true);
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if self.adding.is_some() {
                    ui.add(egui::Spinner::new().size(24.0));
                } else if (theme::button(ui, None, "Add store", true).clicked() || enter)
                    && !self.link.trim().is_empty()
                {
                    let (online, link) = (self.online.clone(), self.link.clone());
                    self.problem = None;
                    self.adding = Some(Task::new(&ctx, move || online.add_store(&link)));
                }
            });
            words(
                ui,
                "Extensions are programs made by other people. They run on your PC, so only add \
                 stores you trust.",
            );
            if let Some(problem) = &self.problem {
                trouble(ui, problem);
            }
            for store in &state.stores {
                ui.horizontal(|ui| {
                    let label = format!("Remove {}", store.name);
                    if theme::icon_button(ui, icons::CROSS, &label, None).clicked()
                        && let Err(error) = self.online.remove_store(&store.link)
                    {
                        go = Some(Go::Say(format!("{error:#}.")));
                    }
                    ui.label(RichText::new(&store.name).font(theme::bold(16.0)));
                    let width = ui.available_width();
                    let link =
                        theme::one_line(ui, &store.link, theme::text(14.0), theme::FAINT, width);
                    ui.label(link);
                });
            }

            // One line per extension, first those that are installed.
            let mut lines = Vec::new();
            for installed in &state.installed {
                if installed.name.to_lowercase().contains(&search) {
                    lines.push(Line::Installed(installed));
                }
            }
            for (store, offers) in state.stores.iter().zip(&state.offers) {
                for offer in offers.iter() {
                    let fits = offer.jar.is_some()
                        && (around.settings.adult || offer.warning != shop::ADULT)
                        && offer.speaks(&around.settings.language)
                        && matches(offer, &search)
                        && state.installed.iter().all(|i| i.package != offer.package);
                    if fits {
                        lines.push(Line::Offer(offer, &store.key));
                    }
                }
            }
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                title(ui, "Extensions");
                if !state.stores.is_empty() {
                    ui.add_space(12.0);
                    language_button(ui, around.settings);
                    if self.refresh.is_some() {
                        ui.add(egui::Spinner::new().size(24.0));
                    } else if theme::icon_button(ui, icons::AGAIN, "Load the lists again", None)
                        .clicked()
                    {
                        self.ask_stores(&ctx);
                    }
                    let size = vec2(230.0, 42.0);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    let mut switch = ui.new_child(UiBuilder::new().max_rect(rect));
                    let adult = &mut around.settings.adult;
                    theme::switch(&mut switch, "Show 18+ extensions", adult);
                }
            });
            ui.add_space(6.0);
            if lines.is_empty() {
                words(
                    ui,
                    if state.stores.is_empty() {
                        "Add a store to see its extensions here."
                    } else if self.refresh.is_some() {
                        "Loading the lists."
                    } else {
                        "Nothing fits."
                    },
                );
            }
            // A store can have thousands, so only those in view are made.
            let gap = ui.spacing().item_spacing.y;
            let from = ui.cursor().top();
            let height = lines.len() as f32 * (ROW + gap);
            let view = ui.clip_rect();
            let place = |y: f32| ((y - from) / (ROW + gap)).floor().max(0.0) as usize;
            let seen =
                place(view.top()).saturating_sub(1)..(place(view.bottom()) + 2).min(lines.len());
            let (all, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            for (at, line) in lines.iter().enumerate().take(seen.end).skip(seen.start) {
                let top = all.top() + at as f32 * (ROW + gap);
                let rect = Rect::from_min_size(pos2(all.left(), top), vec2(all.width(), ROW));
                let builder = UiBuilder::new().id_salt(at).max_rect(rect);
                ui.scope_builder(builder, |ui| {
                    self.extension(ui, line, &state, around.pictures);
                });
            }
        });
        go
    }

    fn extension(
        &mut self,
        ui: &mut Ui,
        line: &Line<'_>,
        state: &online::State,
        pictures: &mut Pictures,
    ) {
        let (name, package, version, icon, adult) = match line {
            Line::Installed(i) => (&i.name, &i.package, &i.version, &i.icon, i.adult),
            Line::Offer(e, _) => {
                let adult = e.warning == shop::ADULT;
                (&e.name, &e.package, &e.version, &e.icon, adult)
            }
        };
        let mut languages: Vec<&str> = match line {
            Line::Installed(i) => i.sources.iter().map(|s| s.lang.as_str()).collect(),
            Line::Offer(e, _) => e.sources.iter().map(|s| s.language.as_str()).collect(),
        };
        languages.sort_unstable();
        languages.dedup();
        let spoken = match languages[..] {
            [one] => language(one),
            _ => "Several languages",
        };
        // Known by the key the extension was signed with, which its store keeps.
        let from = match line {
            Line::Installed(i) => Some(
                state
                    .stores
                    .iter()
                    .find(|s| !s.key.is_empty() && s.key == i.key)
                    .map_or_else(|| "a store you removed".to_owned(), |s| s.name.clone()),
            ),
            Line::Offer(..) => None,
        };
        let mut under = match self.problems.get(package) {
            Some(problem) => problem.clone(),
            None if adult => format!("{spoken}, version {version}, 18+"),
            None => format!("{spoken}, version {version}"),
        };
        if let Some(from) = from.filter(|_| !self.problems.contains_key(package)) {
            under = format!("{under}, from {from}");
        }
        let row = row(ui, name, &under, &online::icon_id(icon), pictures, false);
        if self.problems.contains_key(package) {
            row.clone().on_hover_text(&under);
        }
        let mut buttons = side(ui, row.rect);
        let ui = &mut buttons;
        if self.busy.contains_key(package) {
            ui.add_space(12.0);
            ui.add(egui::Spinner::new().size(24.0));
            return;
        }
        let ctx = ui.ctx().clone();
        let online = self.online.clone();
        let mut start = None;
        match line {
            Line::Installed(installed) => {
                let label = format!("Remove {name}");
                if theme::icon_button(ui, icons::CROSS, &label, None).clicked() {
                    let (package, name) = (package.clone(), name.clone());
                    start = Some(Task::new(&ctx, move || {
                        online.uninstall(&package)?;
                        Ok(format!("{name} was removed."))
                    }));
                } else if let Some((new, key)) = state.update(installed)
                    && theme::button(ui, None, "Update", true).clicked()
                {
                    start = Some(install(&ctx, &self.online, new, key));
                }
            }
            Line::Offer(offer, key) => {
                if theme::button(ui, None, "Install", false)
                    .on_hover_text(format!("Install {name}"))
                    .clicked()
                {
                    start = Some(install(&ctx, &self.online, offer, key));
                }
            }
        }
        if let Some(task) = start {
            self.problems.remove(package);
            self.busy.insert(package.clone(), task);
        }
    }

    fn browse(&mut self, ui: &mut Ui, browse: &mut Browse, around: Around<'_>) -> Option<Go> {
        let ctx = ui.ctx().clone();
        let online = self.online.clone();
        if browse.filtering {
            filter_page(ui, browse, &online, (around.width, around.top));
            return None;
        }
        let mut go = None;
        let (top, width) = (around.top, around.width);
        let grid = Grid::new(width, around.settings.cover_size, browse.found.len());
        let before = top + 62.0;
        let mut near = false;
        match take(&mut browse.visit) {
            Some(Ok(())) => browse.show(browse.list.clone()),
            Some(Err(error)) => go = Some(Go::Say(format!("{error:#}."))),
            None => {}
        }
        let salt = (&browse.source.id, format!("{:?}", browse.list));
        ScrollArea::vertical()
            .id_salt(salt)
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                ui.set_height(before + grid.height() + 80.0 + super::dock::HEIGHT);
                let origin = ui.max_rect().min;
                let line = Rect::from_min_size(origin + vec2(0.0, top), vec2(width, 42.0));
                let mut line = ui.new_child(
                    UiBuilder::new()
                        .id_salt("lists")
                        .max_rect(line)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                match &browse.list {
                    List::Search(query) => {
                        let query = format!("Found for “{query}”");
                        heading(&line, line.max_rect().min + vec2(2.0, 8.0), &query);
                    }
                    List::Filtered(query, _) => {
                        let query = match query.is_empty() {
                            true => "Found with filters".to_owned(),
                            false => format!("Found for “{query}”, with filters"),
                        };
                        heading(&line, line.max_rect().min + vec2(2.0, 8.0), &query);
                    }
                    list => {
                        let mut chosen = list.clone();
                        let mut all = vec![(0, None, "Popular")];
                        if browse.source.latest {
                            all.push((1, None, "Latest"));
                        }
                        let mut at = usize::from(chosen == List::Latest);
                        if theme::choice(&mut line, "list", &mut at, &all, theme::Room::Words) {
                            chosen = [List::Popular, List::Latest][at].clone();
                            browse.show(chosen);
                        }
                    }
                }
                if theme::button(&mut line, Some(icons::FILTER), "Filters", false).clicked() {
                    browse.filtering = true;
                }
                if browse.visit.is_some() {
                    line.add(egui::Spinner::new().size(24.0));
                } else if theme::button(&mut line, None, "Open its site", false)
                    .on_hover_text(
                        "Opens a small browser window, to sign in or to complete a check. The \
                         source goes on with that once you close it",
                    )
                    .clicked()
                {
                    let (online, id) = (online.clone(), browse.source.id.clone());
                    browse.visit = Some(Task::new(&ctx, move || online.open_site(&id)));
                }
                for place in grid.visible(view, before) {
                    let Some(manga) = browse.found.get(place) else {
                        break;
                    };
                    let id = online::cover_id(&browse.source.id, manga.cover());
                    let series = online::series_id(&browse.source.id, manga.url());
                    let known = around.library.series.iter().any(|s| s.key == series);
                    let card = Card {
                        id: &id,
                        title: manga.title(),
                        under: if known { "In your library" } else { "" }.to_owned(),
                        share: 0.0,
                        accent: None,
                        problem: None,
                        finished: false,
                        stars: None,
                        spare: None,
                        badges: (0, 0),
                        bookmark: None,
                    };
                    let rect = grid
                        .rect(place)
                        .translate(origin.to_vec2() + vec2(0.0, before));
                    let response = ui
                        .push_id(place, |ui| {
                            library::card(ui, around.pictures, rect, &card, around.settings)
                        })
                        .inner;
                    around.first.get_or_insert(response.id);
                    if response.clicked() {
                        let opened = Opened::new(
                            Series {
                                source: browse.source.id.clone(),
                                site: browse.source.name.clone(),
                                manga: manga.clone(),
                                chapters: Vec::new(),
                            },
                            &online,
                            &ctx,
                        );
                        go = Some(Go::To(View::Series(Box::new(opened))));
                    }
                }
                let end = before + grid.height();
                near = view.bottom() + 600.0 > end;
                let foot = Rect::from_min_size(origin + vec2(0.0, end), vec2(width, 60.0));
                let mut foot = ui.new_child(UiBuilder::new().id_salt("foot").max_rect(foot));
                if browse.task.is_some() {
                    foot.add(egui::Spinner::new().size(30.0));
                } else if let Some(problem) = browse.problem.clone() {
                    trouble(&mut foot, &problem);
                    if theme::button(&mut foot, Some(icons::AGAIN), "Try again", false).clicked() {
                        browse.problem = None;
                        browse.more = true;
                    }
                } else if browse.found.is_empty() && !browse.more {
                    words(&mut foot, "The source has nothing here.");
                }
            });
        if near || browse.task.is_some() {
            browse.load(&online, &ctx);
        }
        go
    }

    fn opened(&mut self, ui: &mut Ui, opened: &mut Opened, around: Around<'_>) -> Option<Go> {
        let ctx = ui.ctx().clone();
        let id = opened.series.id();
        let in_library = around.library.series.iter().find(|s| s.key == id);
        let mut go = None;
        match take(&mut opened.task) {
            // That is more likely a broken site than an empty one.
            Some(Ok(new)) if new.chapters.is_empty() && !opened.series.chapters.is_empty() => {
                let problem = format!("{} sent no chapters. These are from before.", new.site);
                opened.problem = Some(problem);
            }
            Some(Ok(mut new)) => {
                // Downloaded chapters stay, even if the source has lost them.
                if let Some(old) = in_library.and_then(|s| s.online.as_ref()) {
                    new.keep(&old.chapters, |id| {
                        around.library.downloads.contains_key(id)
                    });
                }
                if in_library.is_some() && !new.chapters.is_empty() {
                    *around.wish = library::Wish::ask(pane::Wish::Follow(Box::new(new.clone())));
                }
                if opened.asked {
                    let all = BTreeSet::new();
                    let chosen = around.settings.translators.get(&id).unwrap_or(&all);
                    go = news(&opened.series.chapters, &new.chapters, chosen).map(Go::Say);
                }
                opened.series = new;
            }
            Some(Err(error)) => opened.problem = Some(format!("{error:#}.")),
            None => {}
        }
        let series = &opened.series;
        let volumes: Vec<Volume> = series
            .chapters
            .iter()
            .map(|chapter| {
                let id = series.chapter_id(chapter);
                let (progress, read_at) = match around.library.online.get(&id) {
                    Some((progress, read_at)) => (Some(progress.clone()), *read_at),
                    None => (None, 0),
                };
                Volume {
                    label: chapter.name(),
                    added_at: 0,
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
        let mut as_library =
            crate::library::Series::new(id.clone(), title, crate::library::ONLINE, volumes);
        let chosen = around.settings.translators.get(&id);
        as_library.chosen = chosen.cloned().unwrap_or_default();
        as_library.one_each = around.settings.one_each;
        let saved = as_library.volumes.iter().map(|v| &v.id);
        let saved = saved.filter(|id| around.library.downloads.contains_key(*id));
        as_library.saved = saved.cloned().collect();
        as_library.settle();
        let shown = around.library.only(&as_library, opened.only);
        let volumes = &as_library.volumes;
        // The newest one first, as on the site.
        let names: Vec<&str> = shown.iter().rev().map(|&at| &volumes[at].id[..]).collect();
        let marks = &mut opened.marks;
        marks.listen(ui, &names);
        let chosen = marks.chosen(volumes, |v| &v.id);
        let loading = &self.loading;
        let (fresh, there) = chapters::split(&chosen, around.library, loading);
        let mut acts = vec![
            Act::new(Bulk::Mark(true), "Mark as read", false),
            Act::new(Bulk::Mark(false), "Mark as unread", false),
        ];
        if !fresh.is_empty() {
            acts.push(Act::new(Bulk::Load, "Download", false));
        }
        if !there.is_empty() {
            acts.push(Act::new(Bulk::Drop, "Delete downloads", true));
        }
        let mut chose = None;
        let mut run = |ui: &mut Ui, what| match what {
            Bulk::Drop => {
                // A menu with one line, so that one click alone deletes nothing.
                let label = match there.len() {
                    1 => "Delete 1 download".to_owned(),
                    count => format!("Delete {count} downloads"),
                };
                if ui.button(label).clicked() {
                    chose = Some(what);
                    ui.close();
                }
            }
            _ => chose = Some(what),
        };
        let page = Rect::from_min_size(
            ui.max_rect().min,
            vec2(around.width, ui.max_rect().height()),
        );
        let mut wanted = None;
        let read = |id: &str, place| {
            library::Wish::ask(pane::Wish::Read(
                Box::new(series.clone()),
                PathBuf::from(id),
                place,
            ))
        };
        let (width, top) = (around.width, around.top);
        let big = if width < 760.0 { 140.0 } else { 210.0 };
        let (mut again, mut move_it) = (false, false);
        ScrollArea::vertical()
            .id_salt(&id)
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                let origin = ui.max_rect().min;
                let cover = Rect::from_min_size(origin + vec2(0.0, top), vec2(big, big / RATIO));
                let size = library::pixels(ui, cover);
                let known = around.library.series.iter().find(|s| s.key == id);
                let name = known.map_or_else(|| series.cover_id(), |known| known.cover());
                let texture = around.pictures.get(&name, What::Cover, size, &ctx);
                library::cover(ui, cover, texture, 6);
                let beside = Rect::from_min_size(
                    pos2(cover.right() + 30.0, cover.top()),
                    vec2(width - big - 30.0, cover.height()),
                );
                let mut head = ui.new_child(UiBuilder::new().id_salt("head").max_rect(beside));
                {
                    let ui = &mut head;
                    let size = if beside.width() < 420.0 { 24.0 } else { 34.0 };
                    ui.add(egui::Label::new(
                        RichText::new(series.manga.title())
                            .font(theme::bold(size))
                            .color(theme::TEXT),
                    ));
                    let makers = series.manga.makers();
                    let about = [&makers[..], series.manga.status(), &series.site];
                    let about: Vec<&str> = about.into_iter().filter(|t| !t.is_empty()).collect();
                    words(ui, &about.join(", "));
                    if !series.manga.genres().is_empty() {
                        faint(ui, series.manga.genres());
                    }
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        let place = as_library.current().unwrap_or(0);
                        if let Some(volume) = volumes.get(place) {
                            let label = if volumes.iter().any(|v| v.read_at > 0) {
                                format!("Continue {}", library::lower(&volume.label))
                            } else {
                                "Start reading".to_owned()
                            };
                            if theme::button(ui, Some(icons::PLAY), &label, true).clicked() {
                                *around.wish = read(&volume.id, library::place_for(ui));
                            }
                        }
                        if in_library.is_some() {
                            if theme::button(ui, Some(icons::CHECK), "In your library", false)
                                .on_hover_text("Click to take it out. Your place is kept")
                                .clicked()
                            {
                                *around.wish =
                                    library::Wish::ask(pane::Wish::Unfollow(vec![id.clone()]));
                            }
                            let label = "Move to another source";
                            move_it = theme::button(ui, None, label, false).clicked();
                        } else if !volumes.is_empty()
                            && theme::button(ui, Some(icons::PLUS), "Add to library", false)
                                .clicked()
                        {
                            let series = Box::new(series.clone());
                            *around.wish = library::Wish::ask(pane::Wish::Follow(series));
                        }
                        if opened.task.is_some() {
                            ui.add(egui::Spinner::new().size(24.0));
                        } else if opened.problem.is_none() {
                            let label = "Check for new chapters";
                            again = theme::button(ui, Some(icons::AGAIN), label, false).clicked();
                        }
                    });
                    if let Some(known) = known {
                        ui.add_space(4.0);
                        let own = format!("Use the cover from {}", series.site);
                        super::stars::rate(ui, known, around.wish);
                        super::details::cover_chip(ui, known, &own, around.wish);
                    }
                    if let Some(problem) = &opened.problem {
                        trouble(ui, problem);
                        again = theme::button(ui, Some(icons::AGAIN), "Try again", false).clicked();
                    }
                }
                let after = head.min_rect().bottom().max(cover.bottom()) + 20.0;
                let text = ui.painter().layout(
                    series.manga.description().to_owned(),
                    theme::text(15.0),
                    theme::SOFT,
                    width.min(860.0),
                );
                let below = after + text.size().y + if text.is_empty() { 0.0 } else { 24.0 };
                ui.painter()
                    .galley(pos2(origin.x, after), text, theme::SOFT);
                let name = match volumes.len() {
                    0 if opened.task.is_some() => "Loading chapters".to_owned(),
                    1 => "1 chapter".to_owned(),
                    count if count > shown.len() => {
                        format!("{} of {count} chapters", shown.len())
                    }
                    count => format!("{count} chapters"),
                };
                heading(ui, pos2(origin.x + 2.0, below + 8.0), &name);
                let line = Rect::from_min_size(pos2(origin.x, below), vec2(width, 42.0));
                let mut line = ui.new_child(
                    UiBuilder::new()
                        .id_salt("chapters")
                        .max_rect(line)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                if !volumes.is_empty() {
                    let (line, all) = (&mut line, &series.chapters);
                    wanted = chapters::several(line, &as_library, all, around.library, loading);
                    library::only_menu(line, &mut opened.only);
                    let mut once = None;
                    if let Some(chosen) = chapters::translators(line, &as_library, &mut once) {
                        let wish = pane::Wish::Translators(id.clone(), chosen);
                        *around.wish = library::Wish::ask(wish);
                    }
                    if let Some(on) = once {
                        *around.wish = library::Wish::ask(pane::Wish::OneEach(on));
                    }
                }
                let first = below + 54.0 - origin.y;
                let step = ROW + 4.0;
                let room = EDGE + marks.room() + super::dock::HEIGHT;
                ui.set_height(first + shown.len() as f32 * step + room);
                let place = |y: f32| ((y - first) / step).floor().max(0.0) as usize;
                let seen = place(view.top()).saturating_sub(1)
                    ..(place(view.bottom()) + 2).min(shown.len());
                for line in seen {
                    let at = shown[shown.len() - 1 - line];
                    let (volume, chapter) = (&volumes[at], &series.chapters[at]);
                    let rect = Rect::from_min_size(
                        origin + vec2(0.0, first + line as f32 * step),
                        vec2(width, ROW),
                    );
                    let note = around.library.bookmarks.get(&volume.id.to_lowercase());
                    let note = note.map(String::as_str);
                    let response = chapter_row(ui, rect, volume, chapter.group(), note, loading);
                    let on = marks.has(&volume.id);
                    if on {
                        select::outline(ui, rect, 14);
                    }
                    let middle = pos2(rect.left() + 25.0, rect.center().y);
                    let circle =
                        select::circle(ui, &response, rect, middle, &volume.label, on, true);
                    let mut end = side(ui, rect);
                    if let Some(new) = chapters::one(&mut end, volume, around.library, loading) {
                        wanted = Some(new);
                    }
                    around.first.get_or_insert(response.id);
                    if marks.opens(&response, circle, false, &names, line) {
                        *around.wish = read(&volume.id, library::place_for(ui));
                    } else if response.middle_clicked() {
                        *around.wish = read(&volume.id, Place::Behind);
                    }
                    if on && marks.count() > 1 {
                        response.context_menu(|ui| select::menu(ui, &acts, &mut run));
                        continue;
                    }
                    response.context_menu(|ui| {
                        if ui.button("Open in a new tab").clicked() {
                            *around.wish = read(&volume.id, Place::Behind);
                        }
                        if ui.button("Open in a new window").clicked() {
                            *around.wish = read(&volume.id, Place::Window);
                        }
                        ui.separator();
                        let mut mark = |some: &[Volume], read| {
                            let wish = pane::Wish::Mark(some.to_vec(), read);
                            *around.wish = library::Wish::ask(wish);
                        };
                        if ui.button("Mark as read").clicked() {
                            mark(&volumes[at..=at], true);
                        }
                        if ui.button("Mark as unread").clicked() {
                            mark(&volumes[at..=at], false);
                        }
                        if ui.button("Mark this and all before it as read").clicked() {
                            mark(&volumes[..=at], true);
                        }
                        ui.separator();
                        if !on && ui.button("Select").clicked() {
                            marks.add(&volume.id);
                        }
                        ui.separator();
                        library::bookmark_menu(ui, &volume.id, note, around.wish);
                    });
                }
            });
        select::bar(ui, page, marks, &names, &acts, &mut run);
        if let Some(what) = chose {
            match what {
                Bulk::Mark(read) => {
                    let some = chosen.into_iter().cloned().collect();
                    *around.wish = library::Wish::ask(pane::Wish::Mark(some, read));
                }
                Bulk::Load => wanted = Some(chapters::Do::Load(fresh)),
                Bulk::Drop => wanted = Some(chapters::Do::Drop(there)),
            }
            marks.clear();
        }
        let wish = match wanted {
            Some(chapters::Do::Load(some)) => {
                Some(pane::Wish::Download(Box::new(series.clone()), some))
            }
            Some(chapters::Do::Drop(some)) => Some(pane::Wish::DropDownloads(some)),
            Some(chapters::Do::Show(file)) => Some(pane::Wish::Reveal(file)),
            None => None,
        };
        if let Some(wish) = wish {
            *around.wish = library::Wish::ask(wish);
        }
        if again {
            opened.load(Reason::Wanted, &self.online, &ctx);
        }
        if move_it {
            let mut all =
                Everywhere::new(opened.series.manga.title(), &self.online, around.settings);
            all.moving = Some(id.clone());
            go = Some(Go::To(View::Everywhere(Box::new(all))));
        }
        go
    }

    fn tune(&mut self, ui: &mut Ui, tune: &mut Tune, around: Around<'_>) -> Option<Go> {
        let ctx = ui.ctx().clone();
        match take(&mut tune.task) {
            Some(Ok(settings)) => tune.settings = settings,
            Some(Err(error)) => tune.problem = Some(format!("{error:#}.")),
            None => {}
        }
        let mut change = None;
        page(ui, "tune", (around.width, around.top), |ui| {
            if let Some(problem) = &tune.problem {
                trouble(ui, problem);
            }
            if tune.task.is_some() {
                ui.add(egui::Spinner::new().size(30.0));
            } else if tune.settings.is_empty() && tune.problem.is_none() {
                words(ui, "This source has no settings.");
            }
            ui.set_max_width(around.width.min(640.0));
            for setting in &mut tune.settings {
                let title = setting.title.clone();
                let mut new = None;
                ui.add_enabled_ui(setting.enabled, |ui| match &setting.kind[..] {
                    "switch" => {
                        let mut on = setting.value == json!(true);
                        if theme::switch(ui, &title, &mut on).changed() {
                            new = Some(json!(on));
                        }
                    }
                    "list" => {
                        ui.label(RichText::new(&title).font(theme::bold(15.0)));
                        let now = setting
                            .values
                            .iter()
                            .position(|v| setting.value == json!(v));
                        let now = now.and_then(|at| setting.entries.get(at));
                        let label = now.map_or("Choose", String::as_str);
                        let button = theme::button(ui, None, label, false);
                        egui::Popup::menu(&button).show(|ui| {
                            for (name, value) in setting.entries.iter().zip(&setting.values) {
                                if ui.radio(setting.value == json!(value), name).clicked() {
                                    new = Some(json!(value));
                                }
                            }
                        });
                    }
                    "multi" => {
                        ui.label(RichText::new(&title).font(theme::bold(15.0)));
                        let mut on: Vec<Value> =
                            setting.value.as_array().cloned().unwrap_or_default();
                        for (name, value) in setting.entries.iter().zip(&setting.values) {
                            let mut has = on.contains(&json!(value));
                            if ui.checkbox(&mut has, name).changed() {
                                on.retain(|v| *v != json!(value));
                                if has {
                                    on.push(json!(value));
                                }
                                new = Some(json!(on));
                            }
                        }
                    }
                    "text" => {
                        ui.label(RichText::new(&title).font(theme::bold(15.0)));
                        let mut text = setting.value.as_str().unwrap_or_default().to_owned();
                        let width = ui.available_width();
                        let secret = setting.key.to_lowercase().contains("password");
                        let name = format!("setting {}", setting.key);
                        let field = if secret {
                            secret_field(ui, &name, &mut text, width)
                        } else {
                            field(ui, &name, &mut text, "", width, true)
                        };
                        if field.changed() {
                            setting.value = json!(text);
                        }
                        // Not with every letter.
                        if field.lost_focus() {
                            new = Some(json!(text));
                        }
                    }
                    _ => {
                        ui.label(RichText::new(&title).font(theme::bold(15.0)));
                    }
                });
                // Android puts the value where it says %s.
                if !setting.summary.is_empty() && !setting.summary.contains("%s") {
                    faint(ui, &setting.summary);
                }
                ui.add_space(12.0);
                if let Some(value) = new {
                    setting.value = value.clone();
                    change = Some((setting.key.clone(), value));
                }
            }
            if !tune.settings.is_empty() {
                faint(
                    ui,
                    "Some changes only count after the app is started again.",
                );
            }
        });
        if let Some((key, value)) = change {
            let (online, id) = (self.online.clone(), tune.source.id.clone());
            tune.problem = None;
            tune.task = Some(Task::new(&ctx, move || {
                online.set(&id, &key, &value)?;
                online.settings(&id)
            }));
        }
        None
    }
}

enum Line<'a> {
    Installed(&'a online::Installed),
    /// With the key of its store.
    Offer(&'a shop::Extension, &'a str),
}

fn matches(offer: &shop::Extension, search: &str) -> bool {
    let has = |name: &str| name.to_lowercase().contains(search);
    has(&offer.name) || offer.sources.iter().any(|s| has(&s.name))
}

fn install(
    ctx: &Context,
    online: &Arc<Online>,
    extension: &shop::Extension,
    key: &str,
) -> Task<String> {
    let (online, extension, key) = (online.clone(), extension.clone(), key.to_owned());
    Task::new(ctx, move || {
        online.install(&extension, &key)?;
        Ok(format!("{} is ready under Online sources.", extension.name))
    })
}

/// A page that is laid out from top to bottom.
pub fn page(ui: &mut Ui, name: &str, (width, top): (f32, f32), content: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .id_salt(name)
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.set_max_width(width);
            ui.add_space(top);
            content(ui);
            ui.add_space(EDGE + super::dock::HEIGHT);
        });
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::bold(20.0))
            .color(theme::TEXT),
    );
}

pub fn words(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::text(15.0))
            .color(theme::SOFT),
    );
}

pub fn faint(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::text(14.0))
            .color(theme::FAINT),
    );
}

pub fn trouble(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::text(15.0))
            .color(Color32::from_rgb(255, 170, 150)),
    );
}

pub fn field(
    ui: &mut Ui,
    name: &str,
    text: &mut String,
    hint: &str,
    width: f32,
    framed: bool,
) -> egui::Response {
    let edit = egui::TextEdit::singleline(text);
    draw_field(ui, name, edit, hint, width, framed)
}

fn secret_field(ui: &mut Ui, name: &str, text: &mut String, width: f32) -> egui::Response {
    let edit = egui::TextEdit::singleline(text).password(true);
    draw_field(ui, name, edit, "", width, true)
}

fn draw_field(
    ui: &mut Ui,
    name: &str,
    edit: egui::TextEdit<'_>,
    hint: &str,
    width: f32,
    framed: bool,
) -> egui::Response {
    let size = vec2(width.max(60.0), 42.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut inside = rect;
    if framed {
        ui.painter()
            .rect_filled(rect, 21, Color32::from_black_alpha(110));
        inside = rect.shrink2(vec2(16.0, 0.0));
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(name)
            .max_rect(inside)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().interact_size.y = 0.0;
    child.add(
        edit.id(theme::id(name))
            .hint_text(
                RichText::new(hint)
                    .font(theme::text(16.0))
                    .color(theme::FAINT),
            )
            .align(Align2::LEFT_CENTER)
            .min_size(vec2(0.0, 42.0))
            .font(theme::text(16.0))
            .text_color(theme::TEXT)
            .frame(egui::Frame::NONE)
            .desired_width(inside.width()),
    )
}

/// A line with an icon, a name, and something under it.
pub fn row(
    ui: &mut Ui,
    name: &str,
    under: &str,
    icon: &str,
    pictures: &mut Pictures,
    button: bool,
) -> egui::Response {
    let size = vec2(ui.available_width(), ROW);
    let sense = if button {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if button {
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        theme::focus(ui, &response, 14);
    } else {
        response.widget_info(|| WidgetInfo::labeled(Role::ListItem, true, name));
    }
    // What is written below the name, for those who cannot see it.
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(under));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let strength = if button && response.hovered() {
        0.12
    } else {
        0.05
    };
    ui.painter().rect_filled(rect, 14, theme::white(strength));
    let at = pos2(rect.left() + 12.0, rect.center().y - 19.0);
    let square = Rect::from_min_size(at, vec2(38.0, 38.0));
    let pixels = library::pixels(ui, square);
    let ctx = ui.ctx().clone();
    match pictures.get(icon, What::Cover, pixels, &ctx) {
        Some(texture) => {
            let shape = theme::picture(texture, square, Color32::WHITE);
            ui.painter().add(shape);
        }
        None => {
            ui.painter().rect_filled(square, 10, theme::white(0.1));
            let first = name.chars().next().map(String::from).unwrap_or_default();
            let middle = Align2::CENTER_CENTER;
            let font = theme::bold(18.0);
            ui.painter()
                .text(square.center(), middle, first, font, theme::SOFT);
        }
    }
    let room = rect.width() - 62.0 - 170.0;
    let left = square.right() + 12.0;
    let name = theme::one_line(ui, name, theme::bold(16.0), theme::TEXT, room);
    let at = pos2(left, rect.top() + 10.0);
    ui.painter().galley(at, name, theme::TEXT);
    let under = theme::one_line(ui, under, theme::text(14.0), theme::FAINT, room);
    let at = pos2(left, rect.top() + 32.0);
    ui.painter().galley(at, under, theme::FAINT);
    response
}

/// Room for buttons at the end of a line.
pub fn side(ui: &mut Ui, row: Rect) -> Ui {
    let area = row.shrink2(vec2(10.0, 0.0));
    ui.new_child(
        UiBuilder::new()
            .id_salt(("side", row.top() as i32))
            .max_rect(area)
            .layout(Layout::right_to_left(Align::Center)),
    )
}

fn chapter_row(
    ui: &mut Ui,
    rect: Rect,
    volume: &Volume,
    group: &str,
    bookmark: Option<&str>,
    loading: &Loading,
) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(&volume.id), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &volume.label));
    if let Some(told) = library::bookmark_words(bookmark) {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(told));
    }
    if response.gained_focus() {
        ui.scroll_to_rect(rect.expand2(vec2(0.0, WORDS + 30.0)), None);
    }
    let strength = if response.hovered() { 0.12 } else { 0.05 };
    ui.painter().rect_filled(rect, 14, theme::white(strength));
    theme::focus(ui, &response, 14);
    let done = crate::library::is_finished(volume);
    let tint = if done { theme::FAINT } else { theme::TEXT };
    let mut inside = rect.shrink2(vec2(16.0, 0.0));
    // Between the circle that selects it and the button for its download.
    inside.min.x += 30.0;
    inside.max.x -= 46.0;
    let state = match chapters::state(volume, loading) {
        Some(state) => state,
        None if done || volume.progress.is_some() => one_state(volume),
        None => String::new(),
    };
    let state = theme::one_line(ui, &state, theme::text(14.0), theme::FAINT, 180.0);
    let room = inside.width() - state.size().x - 20.0;
    let at = pos2(
        inside.right() - state.size().x,
        rect.center().y - state.size().y / 2.0,
    );
    ui.painter().galley(at, state, theme::FAINT);
    let name = theme::one_line(ui, &volume.label, theme::text(16.0), tint, room);
    let down = if group.is_empty() { 19.0 } else { 10.0 };
    ui.painter()
        .galley(inside.min + vec2(0.0, down), name, tint);
    let group = theme::one_line(ui, group, theme::text(14.0), theme::FAINT, room);
    ui.painter()
        .galley(inside.min + vec2(0.0, 33.0), group, theme::FAINT);
    let share = share(volume.progress.as_ref());
    if share > 0.0 && !done {
        let line = Rect::from_min_size(
            pos2(inside.left(), rect.bottom() - 4.0),
            vec2(inside.width(), 3.0),
        );
        progress(ui, line, share, theme::accent(ui.ctx()));
    }
    if bookmark.is_some() {
        library::ribbon(
            ui,
            pos2(rect.right() - 60.0, rect.top()),
            theme::accent(ui.ctx()),
        );
    }
    match bookmark {
        Some(note) if !note.is_empty() => response.on_hover_text(note),
        _ => response,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_new_is_told() {
        let chapter = |url: &str, by: &str| Chapter(json!({"url": url, "scanlator": by}));
        let old = [chapter("1", "A"), chapter("2", "B")];
        let now = [&old[..], &[chapter("3", "B")]].concat();
        let all = BTreeSet::new();
        assert_eq!(news(&old, &old, &all).unwrap(), "No new chapters.");
        assert_eq!(news(&old, &now, &all).unwrap(), "1 new chapter.");
        assert_eq!(news(&old[..1], &now, &all).unwrap(), "2 new chapters.");
        // The list itself is the answer then.
        assert_eq!(news(&[], &now, &all), None);
        let by = |name: &str| BTreeSet::from([name.to_owned()]);
        assert_eq!(news(&old, &now, &by("B")).unwrap(), "1 new chapter.");
        assert_eq!(
            news(&old, &now, &by("A")).unwrap(),
            "1 new chapter, but not by the translators you chose."
        );
        assert_eq!(news(&old, &now, &by("C")).unwrap(), "1 new chapter.");
    }
}
