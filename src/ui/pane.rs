//! One window: the library, and the books open in tabs.

use super::{
    Picking, Toast,
    controls::{self, Action},
    library,
    pad::{self, Button},
    reader::{self, Reader},
    screens,
    settings::{self, Card, Section},
    start, theme,
};
use crate::{
    library::Library,
    mihon::{self, Backup},
    online::Series,
    store::{Keeper, Look, Looked, Settings, Stars, Status, Volume, import::Way},
    ui::icons,
    update::Now,
};
use eframe::egui::{
    self, Color32, Context, Event, FocusDirection, Key, Modifiers, PointerButton, Pos2, Rect, Role,
    Sense, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportCommand, ViewportId, WidgetInfo, pos2,
    vec2,
};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Instant};

const NAME: &str = "BReader";
const STRIP: f32 = 46.0;

/// Where a book opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In a new tab, shown at once.
    Here,
    /// Out of sight, to be read on into from the book before it.
    Ahead,
    /// In a new tab, for later.
    Behind,
    Window,
}

/// What a window cannot do by itself.
pub enum Wish {
    Open(PathBuf, Place),
    /// The tab was closed. What was read has to be stored.
    Closed(Box<Reader>),
    /// The library is shown again, so it has to be up to date.
    Home,
    Detach(Box<Reader>),
    NewWindow,
    Pick(Picking),
    RemoveFolder(i64),
    Scan,
    /// Another random order of the library.
    Shuffle,
    /// Tries these failed downloads again.
    Retry(Vec<String>),
    /// Gives these series, by key, a status or takes it away.
    Status(Vec<String>, Option<Status>),
    /// A new note on a series, by key.
    Note(String, String),
    /// Opens the history.
    History,
    /// Opens the chapters that came last.
    Updates,
    /// Moves these online series, by their keys, to another source.
    Move(Vec<String>, super::moving::Target),
    /// Pauses downloading, or goes on.
    PauseDownloads(bool),
    /// Moves these waiting chapters to before the one named, or to the end.
    PutDownloads(Vec<String>, Option<String>),
    /// Lets go of the display options kept for the series with this key.
    ForgetLook(String),
    /// Shows each chapter number of online series once, or every one.
    OneEach(bool),
    /// Bookmarks a book or chapter by id with a note, or takes the bookmark away.
    Bookmark(String, Option<String>),
    /// Takes a book out of the history.
    Forget(String),
    Mark(Vec<Volume>, bool),
    /// Puts an online series into the library, or stores what is new about it.
    Follow(Box<Series>),
    /// Takes some out, by their ids.
    Unfollow(Vec<String>),
    /// Downloads chapters of a series, which is put into the library for that.
    Download(Box<Series>, Vec<String>),
    /// Stops downloading these chapters, or deletes their files.
    DropDownloads(Vec<String>),
    /// Shows only translations by these, for the series of this key.
    Translators(String, BTreeSet<String>),
    /// Opens a chapter of a series that may not be in the library.
    Read(Box<Series>, PathBuf, Place),
    Stats,
    /// Stores details chosen for a series, by its key.
    Look(String, Box<Looked>),
    /// Rates series, by their keys, or takes their rating away.
    Rate(Vec<String>, Option<Stars>),
    /// Shows a file in its folder.
    Reveal(PathBuf),
    /// Brings a backup into the library.
    /// With a name, into a new profile that is called so.
    Import(Arc<Backup>, Way, Option<String>),
    /// Goes back to a copy of the library.
    Restore(PathBuf),
    /// Asks again where everything is saved.
    MoveHome,
    /// Looks for a new version of the app.
    Update,
    /// Closes the app and starts it again, to use the new version.
    Restart,
}

/// What every window shows.
pub struct Shown<'a> {
    /// What the open profile has of the library.
    pub library: &'a Library,
    /// All of it.
    pub whole: &'a Library,
    pub settings: &'a mut Settings,
    pub recent: &'a [start::Recent],
    /// Covers made and to make.
    pub busy: Option<(usize, usize)>,
    /// How the next version of the app is coming along, if it updates itself.
    pub update: Option<Now>,
    /// A book for this window is on its way.
    pub opening: bool,
}

/// From the controller, for the window in front.
#[derive(Default)]
pub struct Pads {
    pub presses: Vec<Button>,
    pub left: Vec2,
    pub right: Vec2,
}

/// On its way to another monitor.
struct Moving {
    frames: u8,
    to: Pos2,
    full: bool,
    maximized: bool,
}

pub struct Pane {
    pub id: ViewportId,
    pub builder: ViewportBuilder,
    pub tabs: Vec<Reader>,
    /// The tab on screen, or `None` for the library.
    pub active: Option<usize>,
    pub page: library::Page,
    pub toast: Toast,
    pub card: Card,
    title: String,
    moving: Option<Moving>,
    /// Where the stick points in the library, and when it moves on again.
    stick: Option<(Action, Instant)>,
}

impl Pane {
    pub fn new(id: ViewportId, builder: ViewportBuilder, page: library::Page) -> Self {
        Self {
            id,
            builder,
            tabs: Vec::new(),
            active: None,
            page,
            toast: Toast::default(),
            card: Card::default(),
            title: String::new(),
            moving: None,
            stick: None,
        }
    }

    pub fn reader(&self) -> Option<&Reader> {
        self.tabs.get(self.active?)
    }

    /// Shows a book that has just been opened.
    pub fn add(&mut self, mut reader: Reader, place: Place) {
        match place {
            Place::Behind => {
                self.toast
                    .say(format!("“{}” is open in a tab.", reader.book.title));
                reader.rest();
                self.tabs.push(reader);
            }
            _ => {
                self.tabs.push(reader);
                self.show_tab(Some(self.tabs.len() - 1));
            }
        }
    }

    pub fn show_tab(&mut self, tab: Option<usize>) {
        if self.active == tab {
            return;
        }
        if let Some(old) = self.active.and_then(|at| self.tabs.get_mut(at)) {
            old.rest();
        }
        self.active = tab;
    }

    /// Takes a tab out. Shows the library after a single book, and otherwise a neighbour.
    fn take(&mut self, at: usize, home: bool) -> Box<Reader> {
        let reader = self.tabs.remove(at);
        self.active = match self.active {
            Some(now) if now == at => {
                (!home && !self.tabs.is_empty()).then(|| at.min(self.tabs.len() - 1))
            }
            Some(now) if now > at => Some(now - 1),
            same => same,
        };
        Box::new(reader)
    }

    pub fn show(&mut self, ui: &mut Ui, mut shown: Shown<'_>, pads: &Pads) -> Vec<Wish> {
        let ctx = ui.ctx().clone();
        let window = ui.max_rect();
        let mut wishes = Vec::new();
        ui.painter().rect_filled(window, 0, theme::PAGE);
        self.keep_moving(&ctx);
        for path in ctx.input(|i| {
            let files = i.raw.dropped_files.iter();
            files.filter_map(start::dropped_path).collect::<Vec<_>>()
        }) {
            if mihon::is_backup(&path) {
                self.card.read_backup(&path, &ctx);
            } else {
                wishes.push(Wish::Open(path, Place::Here));
            }
        }

        let asleep = self.card.is_open();
        if (asleep || self.active.is_none())
            && !self.card.is_waiting()
            && let Some(action) = self.pointed(pads.left, Instant::now(), &ctx)
        {
            self.browse(action, &ctx);
        }
        if asleep && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.card.seek(&ctx);
        }
        if asleep && !ctx.text_edit_focused() {
            // Nothing is selected on the page under the settings.
            ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A));
        }
        let mut actions = Vec::new();
        for action in self.pressed(&ctx, shown.settings, pads) {
            if asleep {
                match action {
                    Action::Help => self.card.toggle(Some(Section::Shortcuts)),
                    Action::Back => self.card.back(&ctx),
                    Action::Options => self.card.close(),
                    _ => self.browse(action, &ctx),
                }
                break;
            }
            if self.general(action, &ctx, &mut wishes) {
                continue;
            }
            match self.active {
                Some(_) => actions.push(action),
                None => self.browse(action, &ctx),
            }
        }

        let mut content = window;
        let several = self.tabs.len() > 1 || self.active.is_none() && !self.tabs.is_empty();
        let hidden = self.reader().is_some_and(|r| !r.has_controls());
        if several && !hidden {
            content.min.y += STRIP;
            let strip = Rect::from_min_max(window.min, pos2(window.right(), content.top()));
            self.strip(ui, strip, &mut wishes);
        }
        let mut inside = ui.new_child(UiBuilder::new().id_salt("content").max_rect(content));
        inside.set_clip_rect(content.intersect(ui.clip_rect()));
        if let Some(at) = self.active {
            self.read(&mut inside, at, &mut shown, &actions, pads, &mut wishes);
        } else if shown.library.folders.is_empty()
            && shown.library.series.is_empty()
            // Or there would be no way to another profile.
            && !shown.settings.has_profiles()
            && !self.page.online.is_open()
        {
            match start::show(&mut inside, shown.recent, shown.settings) {
                start::Wish::Nothing => {}
                start::Wish::File => wishes.push(Wish::Pick(Picking::File)),
                start::Wish::Folder => wishes.push(Wish::Pick(Picking::Folder)),
                start::Wish::Online => self.page.online.open(),
                start::Wish::Settings => self.card.toggle(None),
                start::Wish::Library => wishes.push(Wish::Pick(Picking::Library)),
                start::Wish::Open(path) => wishes.push(Wish::Open(path, Place::Here)),
            }
        } else {
            let wish = self
                .page
                .show(&mut inside, shown.library, shown.settings, shown.busy);
            match wish {
                library::Wish::Nothing => {}
                library::Wish::Do(action) => {
                    self.general(action, &ctx, &mut wishes);
                }
                library::Wish::Profiles => self.card.toggle(Some(Section::Profiles)),
                library::Wish::Ask(wish) => wishes.push(*wish),
            }
            if let Some(text) = self.page.say.take() {
                self.toast.say(text);
            }
        }

        if shown.opening {
            let area = Rect::from_center_size(window.center(), vec2(72.0, 72.0));
            theme::glass(ui.painter(), area, 24, true);
            egui::Spinner::new().paint_at(ui, area.shrink(18.0));
        }
        let presses = if asleep { &pads.presses[..] } else { &[] };
        let before = (shown.settings.fit, shown.settings.guided);
        let before = (before, shown.settings.layout, shown.settings.direction);
        if let Some(text) = self.page.online.forgotten() {
            self.toast.say(text);
        }
        let around = settings::Around {
            library: shown.whole,
            settings: shown.settings,
            online: &mut self.page.online,
            saved_in: &self.page.saved_in,
            update: shown.update.as_ref(),
            pads: presses,
            toast: &mut self.toast,
        };
        match self.card.show(ui, window, around) {
            settings::Wish::Nothing => {}
            page @ (settings::Wish::Stores | settings::Wish::Sources) => {
                self.card.close();
                self.page.stores();
                if matches!(page, settings::Wish::Sources) {
                    self.page.online.open();
                }
                if self.active.is_some() {
                    self.show_tab(None);
                    wishes.push(Wish::Home);
                }
            }
            settings::Wish::Ask(wish) => wishes.push(wish),
        }
        let after = (shown.settings.fit, shown.settings.guided);
        let after = (after, shown.settings.layout, shown.settings.direction);
        if before != after
            && let Some(reader) = self.active.and_then(|at| self.tabs.get_mut(at))
        {
            // The pages lie differently now.
            reader.go(reader.page());
        }
        self.toast.show(ui);

        let title = self
            .reader()
            .map_or(NAME.to_owned(), |r| format!("{} - {NAME}", r.book.title));
        if self.title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        wishes
    }

    /// Everything that was pressed in this frame, whether by key, mouse or controller.
    fn pressed(&self, ctx: &Context, settings: &Settings, pads: &Pads) -> Vec<Action> {
        if self.card.is_waiting() {
            return Vec::new();
        }
        let reading = self.active.is_some();
        let asleep = self.card.is_open();
        let wanted = |action: Action| {
            if asleep {
                matches!(action, Action::Help | Action::Options | Action::Back)
            } else {
                reading || action.is_general()
            }
        };
        let typing = ctx.text_edit_focused();
        let mut actions = ctx.input_mut(|i| controls::pressed(i, settings, typing, wanted));
        let from_pad = pads.presses.iter();
        actions.extend(
            from_pad
                .filter_map(|&button| controls::of_pad(settings, button))
                .filter(|&a| !asleep || wanted(a) || is_move(a)),
        );
        if !asleep && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F11)) {
            actions.push(Action::Full);
        }
        // Over a page, the reader looks after the mouse.
        if !reading && !asleep && ctx.input(|i| i.pointer.button_clicked(PointerButton::Extra1)) {
            actions.push(Action::Back);
        }
        actions
    }

    /// In the library, the left stick works like the four direction buttons.
    fn pointed(&mut self, stick: Vec2, now: Instant, ctx: &Context) -> Option<Action> {
        if stick.length() < 0.5 {
            self.stick = None;
            return None;
        }
        ctx.request_repaint();
        let action = match (stick.x.abs() > stick.y.abs(), stick.x > 0.0, stick.y > 0.0) {
            (true, false, _) => Action::Left,
            (true, true, _) => Action::Right,
            (false, _, false) => Action::Up,
            (false, _, true) => Action::Down,
        };
        let wait = match self.stick {
            Some((same, next)) if same == action => {
                if now < next {
                    return None;
                }
                pad::REPEAT_EVERY
            }
            _ => pad::REPEAT_AFTER,
        };
        self.stick = Some((action, now + wait));
        Some(action)
    }

    /// Does what concerns the whole window. Returns whether it was such an action.
    fn general(&mut self, action: Action, ctx: &Context, wishes: &mut Vec<Wish>) -> bool {
        match action {
            Action::Help => self.card.toggle(Some(Section::Shortcuts)),
            Action::Options => self.card.toggle(None),
            Action::Full => {
                let full = ctx.input(|i| i.viewport().fullscreen == Some(true));
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!full));
            }
            Action::NewTab => {
                self.show_tab(None);
                wishes.push(Wish::Home);
            }
            Action::NextTab => {
                let next = match self.active {
                    Some(at) => (at + 1) % self.tabs.len(),
                    None if self.tabs.is_empty() => return true,
                    None => 0,
                };
                self.show_tab(Some(next));
            }
            Action::CloseTab => {
                if let Some(at) = self.active {
                    wishes.push(Wish::Closed(self.take(at, false)));
                } else if self.id != ViewportId::ROOT {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Action::NewWindow => wishes.push(Wish::NewWindow),
            Action::OtherScreen => self.other_screen(ctx),
            _ => return false,
        }
        true
    }

    /// Moving through the library or the settings without a mouse.
    fn browse(&mut self, action: Action, ctx: &Context) {
        let direction = match action {
            // Only the menu, and not the page under it as well.
            Action::Back if egui::Popup::is_any_open(ctx) || super::tabs::is_open(ctx) => {
                egui::Popup::close_all(ctx);
                super::tabs::close(ctx);
                return;
            }
            Action::Back => {
                self.page.back(ctx);
                return;
            }
            Action::Next => {
                // What egui itself takes for a click on the control in focus.
                ctx.input_mut(|i| {
                    i.events.push(Event::Key {
                        key: Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    });
                });
                return;
            }
            Action::Left if self.card.is_open() && self.card.slide(-1.0) => return,
            Action::Right if self.card.is_open() && self.card.slide(1.0) => return,
            Action::Left => FocusDirection::Left,
            Action::Right => FocusDirection::Right,
            Action::Up => FocusDirection::Up,
            Action::Down => FocusDirection::Down,
            _ => return,
        };
        let first = if self.card.is_open() {
            self.card.first()
        } else {
            self.page.first()
        };
        ctx.memory_mut(|m| match (m.focused(), first) {
            (None, Some(first)) => m.request_focus(first),
            (None, None) => m.move_focus(FocusDirection::Next),
            _ => m.move_focus(direction),
        });
        ctx.request_repaint();
    }

    fn read(
        &mut self,
        ui: &mut Ui,
        at: usize,
        shown: &mut Shown<'_>,
        actions: &[Action],
        pads: &Pads,
        wishes: &mut Vec<Wish>,
    ) {
        let ctx = ui.ctx().clone();
        let reader = &mut self.tabs[at];
        let accent = reader.accent().filter(|_| shown.settings.follow);
        let accent = accent.map_or(theme::ACCENT, |[r, g, b]| Color32::from_rgb(r, g, b));
        theme::set_accent(&ctx, accent);
        let input = reader::Input {
            actions,
            left: pads.left,
            right: pads.right,
            asleep: self.card.is_open(),
        };
        // Display options kept for its series or a category go over the usual ones meanwhile.
        let series = shown.library.find(&reader.book.id).map(|(s, _)| s);
        let settings = &mut *shown.settings;
        let fits = |s: &crate::library::Series, c: &crate::store::Category| {
            super::categories::Filter::new(c).fits(s)
        };
        let keeper = series.and_then(|s| settings.keeper(&s.key, |c| fits(s, c)));
        reader.keep.by = keeper.as_ref().map(|keeper| match keeper {
            Keeper::Series(_) => "this series".to_owned(),
            Keeper::Category(at) => format!("the category {}", settings.categories[*at].name),
        });
        reader.keep.series = series.is_some();
        reader.keep.categories = series.map_or_else(Vec::new, |s| {
            let all = settings.categories.iter().enumerate();
            all.filter(|(_, c)| fits(s, c))
                .map(|(at, c)| (at, c.name.clone()))
                .collect()
        });
        let kept = keeper.as_ref().and_then(|k| settings.look(k));
        let usual = Look::of(settings);
        if let Some(look) = kept {
            look.apply(settings);
        }
        let done = reader.show(ui, settings, &mut self.toast, &input);
        let now = Look::of(settings);
        if let (Some(keeper), Some(look)) = (&keeper, kept) {
            // Changes go to what keeps them, and the usual settings stay as they were.
            usual.apply(settings);
            if now != look {
                settings.keep(keeper, Some(now));
            }
        }
        match reader.keep.asked.take() {
            Some(reader::KeepAsk::Series) => {
                if let Some(s) = series {
                    settings.keep(&Keeper::Series(s.key.clone()), Some(now));
                }
            }
            Some(reader::KeepAsk::Category(at)) => settings.keep(&Keeper::Category(at), Some(now)),
            Some(reader::KeepAsk::Stop) => {
                if let Some(keeper) = &keeper {
                    settings.keep(keeper, None);
                }
            }
            None => {}
        }
        match done {
            reader::Wish::Stay => {}
            reader::Wish::Close => {
                wishes.push(Wish::Closed(self.take(at, true)));
                if ctx.input(|i| i.viewport().fullscreen == Some(true)) {
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
                }
            }
            reader::Wish::Ahead(path) => wishes.push(Wish::Open(path, Place::Ahead)),
            reader::Wish::Do(action) => {
                self.general(action, &ctx, wishes);
            }
        }
    }

    fn strip(&mut self, ui: &mut Ui, area: Rect, wishes: &mut Vec<Wish>) {
        let mut chosen = None;
        let mut closed = None;
        let mut moved = None;
        let row = area.shrink2(vec2(18.0, 0.0)).translate(vec2(0.0, 6.0));
        let home = Rect::from_min_size(row.min + vec2(0.0, 2.0), vec2(108.0, 36.0));
        if tab(ui, home, "Library", self.active.is_none(), 14.0).clicked() {
            chosen = Some(None);
        }
        let room = row.width() - home.width() - 8.0;
        let width = (room / self.tabs.len() as f32 - 6.0).clamp(40.0, 260.0);
        for (at, reader) in self.tabs.iter().enumerate() {
            let left = home.right() + 8.0 + at as f32 * (width + 6.0);
            let rect = Rect::from_min_size(pos2(left, home.top()), vec2(width, 36.0));
            if rect.right() > row.right() + 1.0 {
                // Too many to fit. Ctrl+Tab still reaches them.
                break;
            }
            let on = self.active == Some(at);
            // Too narrow for both a name and a way to close it.
            let cross = width > 80.0;
            let right = if cross { 38.0 } else { 10.0 };
            let response = tab(ui, rect, &reader.book.title, on, right);
            if response.clicked() {
                chosen = Some(Some(at));
            }
            if response.middle_clicked() {
                closed = Some(at);
            }
            response.context_menu(|ui| {
                if ui.button("Move to a new window").clicked() {
                    moved = Some(at);
                }
                if ui.button("Close tab").clicked() {
                    closed = Some(at);
                }
            });
            if cross {
                let area = Rect::from_center_size(
                    pos2(rect.right() - 19.0, rect.center().y),
                    vec2(26.0, 26.0),
                );
                let id = ui.scope_id().with(("close", at));
                let close = ui.interact(area, id, Sense::click());
                let name = format!("Close {}", reader.book.title);
                close.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
                if close.hovered() {
                    ui.painter().rect_filled(area, 13, theme::white(0.16));
                }
                theme::focus(ui, &close, 13);
                icons::draw(ui.painter(), icons::CROSS, area.shrink(6.0), theme::SOFT);
                if close.clicked() {
                    closed = Some(at);
                }
            }
        }
        if let Some(at) = moved {
            wishes.push(Wish::Detach(self.take(at, false)));
        } else if let Some(at) = closed {
            wishes.push(Wish::Closed(self.take(at, false)));
        } else if let Some(tab) = chosen {
            self.show_tab(tab);
            if tab.is_none() {
                wishes.push(Wish::Home);
            }
        }
        if self.active.is_none() && (moved.is_some() || closed.is_some()) {
            wishes.push(Wish::Home);
        }
    }

    fn other_screen(&mut self, ctx: &Context) {
        let scale = ctx.pixels_per_point();
        let (outer, full, maximized) = ctx.input(|i| {
            let view = i.viewport();
            let on = |state: Option<bool>| state == Some(true);
            (view.outer_rect, on(view.fullscreen), on(view.maximized))
        });
        let screens = screens::all();
        let Some((there, outer)) = outer.and_then(|outer| {
            let outer = Rect::from_min_max(
                (outer.min.to_vec2() * scale).to_pos2(),
                (outer.max.to_vec2() * scale).to_pos2(),
            );
            Some((screens::other(&screens, outer)?, outer))
        }) else {
            self.toast.say("There is no other screen.");
            return;
        };
        let to = screens::placed(there, outer.size());
        self.moving = Some(Moving {
            frames: 0,
            to: (to.to_vec2() / scale).to_pos2(),
            full,
            maximized,
        });
        // Neither can be moved as it is.
        if full {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        }
        if maximized {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        }
        ctx.request_repaint();
    }

    /// Windows needs a moment between the steps.
    fn keep_moving(&mut self, ctx: &Context) {
        let Some(moving) = &mut self.moving else {
            return;
        };
        moving.frames += 1;
        if moving.frames == 3 {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(moving.to));
        }
        if moving.frames >= 6 {
            if moving.full {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
            } else if moving.maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            }
            self.moving = None;
        }
        ctx.request_repaint();
    }
}

/// What a controller does in the settings, apart from closing them.
fn is_move(action: Action) -> bool {
    matches!(
        action,
        Action::Left | Action::Right | Action::Up | Action::Down | Action::Next
    )
}

fn tab(ui: &mut Ui, rect: Rect, name: &str, on: bool, right: f32) -> egui::Response {
    let id = ui.scope_id().with(("tab", rect.left() as i32));
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, name));
    if on {
        theme::drop(ui.painter(), rect, 18);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 18, theme::white(0.1));
    } else {
        ui.painter().rect_filled(rect, 18, theme::white(0.05));
    }
    theme::focus(ui, &response, 18);
    let tint = if on { theme::TEXT } else { theme::SOFT };
    let room = rect.width() - 14.0 - right;
    let words = theme::one_line(ui, name, theme::text(14.0), tint, room);
    let at = pos2(rect.left() + 14.0, rect.center().y - words.size().y / 2.0);
    ui.painter().galley(at, words, tint);
    if room < 60.0 && right < 14.0 {
        return response.on_hover_text(name);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_held_stick_moves_step_by_step() {
        let ctx = Context::default();
        let folder = tempfile::tempdir().unwrap();
        let online = std::sync::Arc::new(crate::online::Online::new(folder.path().into()));
        let page = library::Page::new(folder.path().join("covers.db"), online, &ctx);
        let mut pane = Pane::new(ViewportId::ROOT, ViewportBuilder::default(), page);
        let start = Instant::now();
        let mut at = |x, y, ms| pane.pointed(vec2(x, y), start + Duration::from_millis(ms), &ctx);
        assert_eq!(at(0.2, 0.1, 0), None);
        assert_eq!(at(0.9, 0.3, 10), Some(Action::Right));
        assert_eq!(at(0.9, 0.3, 200), None);
        assert_eq!(at(0.9, 0.3, 400), Some(Action::Right));
        assert_eq!(at(0.9, 0.3, 520), Some(Action::Right));
        assert_eq!(at(0.1, -0.9, 530), Some(Action::Up));
        assert_eq!(at(0.0, 0.0, 540), None);
        assert_eq!(at(0.1, -0.9, 550), Some(Action::Up));
    }
}
