//! The card with all settings. It lies over the library or a book, so nothing has to be closed.

mod find;
mod import;

use super::{
    Picking, Toast, icons, online,
    pad::Button,
    pane,
    profiles::Profiles,
    shortcuts::Shortcuts,
    theme::{self, Room},
};
use crate::{
    book::Direction,
    home::DATABASE,
    library::Library,
    picture::Scaling,
    schedule::Schedule,
    store::{Behind, Fit, Layout, Settings, Sort},
    update::{self, Now},
};
use eframe::egui::{
    self, Align, Color32, Id, Key, Modifiers, Order, Rect, Response, RichText, Role, ScrollArea,
    Sense, TextEdit, Ui, UiBuilder, WidgetInfo,
    text::{LayoutJob, TextFormat},
    vec2,
};
pub use find::mark;
use std::{ops::RangeInclusive, path::Path};

/// Narrower cards have the names of the sections above them instead of beside them.
const ROOMY: f32 = 820.0;
const SIDE: f32 = 176.0;
/// Room for the choices at the end of a line.
const CONTROL: f32 = 300.0;
/// The name of the search field.
const SEARCH: &str = "search settings";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Reading,
    Look,
    Library,
    Profiles,
    Online,
    Updates,
    Shortcuts,
}

const SECTIONS: [(Section, Option<&str>, &str); 7] = [
    (Section::Reading, None, "Reading"),
    (Section::Look, None, "Look"),
    (Section::Library, None, "Library"),
    (Section::Profiles, None, "Profiles"),
    (Section::Online, None, "Online"),
    (Section::Updates, None, "Updates"),
    (Section::Shortcuts, None, "Shortcuts"),
];

pub enum Wish {
    Nothing,
    /// The page with extension stores.
    Stores,
    /// The page with online sources.
    Sources,
    /// Something only the app can do.
    Ask(pane::Wish),
}

/// What the card needs to know.
pub struct Around<'a> {
    /// Of all profiles.
    pub library: &'a Library,
    pub settings: &'a mut Settings,
    pub online: &'a mut online::Page,
    /// Where everything is saved.
    pub saved_in: &'a Path,
    /// `None` if the app does not update itself.
    pub update: Option<&'a Now>,
    /// Buttons of the controller, while the card is open.
    pub pads: &'a [Button],
    pub toast: &'a mut Toast,
}

#[derive(Default)]
pub struct Card {
    open: bool,
    section: Section,
    shortcuts: Shortcuts,
    pub import: import::Import,
    profiles: Profiles,
    /// What is typed into the search. The settings that fit are then shown instead of a section.
    search: String,
    /// The name of the section shown, or the first setting found, where moving with keys or a controller begins.
    first: Option<Id>,
    /// The control the keyboard is on.
    focused: Option<Id>,
    sliding: Sliding,
}

/// Moves a slider without a mouse.
#[derive(Default)]
struct Sliding {
    /// The keyboard or controller is on a slider.
    on: bool,
    /// Steps still to be made, to the left if negative.
    steps: f32,
}

impl Card {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the next button pressed is the new one for a shortcut.
    pub fn is_waiting(&self) -> bool {
        self.open && self.shortcuts.is_waiting()
    }

    pub fn first(&self) -> Option<Id> {
        self.first
    }

    pub fn close(&mut self) {
        self.open = false;
        self.shortcuts.forget();
        self.import.forget();
        self.search.clear();
    }

    /// Ends the search, or closes the card if there is none.
    pub fn back(&mut self, ctx: &egui::Context) {
        if self.search.is_empty() {
            self.close();
        } else {
            self.search.clear();
            ctx.memory_mut(|m| m.surrender_focus(theme::id(SEARCH)));
        }
    }

    /// Goes to the search field.
    pub fn seek(&mut self, ctx: &egui::Context) {
        self.shortcuts.forget();
        ctx.memory_mut(|m| m.request_focus(theme::id(SEARCH)));
    }

    /// Shows what can be done with a backup.
    pub fn read_backup(&mut self, file: &Path, ctx: &egui::Context) {
        self.open = true;
        self.section = Section::Library;
        self.search.clear();
        self.shortcuts.forget();
        self.import.read(file, ctx);
    }

    /// Opens the section, or whichever was open last. Closes the card if that is shown already.
    pub fn toggle(&mut self, section: Option<Section>) {
        if self.open
            && section.is_none_or(|section| section == self.section && self.search.is_empty())
        {
            self.close();
            return;
        }
        self.open = true;
        self.search.clear();
        self.shortcuts.forget();
        if let Some(section) = section {
            self.section = section;
        }
    }

    /// Takes a step to a side for the slider in focus. Returns whether there is one.
    pub fn slide(&mut self, step: f32) -> bool {
        if self.sliding.on {
            self.sliding.steps += step;
        }
        self.sliding.on
    }

    pub fn show(&mut self, ui: &Ui, window: Rect, around: Around<'_>) -> Wish {
        if !self.open {
            return Wish::Nothing;
        }
        let ctx = ui.ctx().clone();
        let area = egui::Area::new(theme::id("settings"))
            .order(Order::Foreground)
            .fixed_pos(window.min)
            .default_size(window.size())
            .constrain(false)
            .fade_in(false);
        // Or Tab would go on to what lies under the card.
        ctx.memory_mut(|m| m.set_modal_layer(area.layer()));
        area.show(&ctx, |ui| {
            ui.set_clip_rect(window);
            self.card(ui, window, around)
        })
        .inner
    }

    fn card(&mut self, ui: &mut Ui, window: Rect, mut around: Around<'_>) -> Wish {
        let veil = ui.allocate_rect(window, theme::unfocused());
        ui.painter()
            .rect_filled(window, 0, Color32::from_black_alpha(130));
        if veil.clicked() {
            if self.is_waiting() {
                self.shortcuts.forget();
            } else {
                self.close();
            }
            return Wish::Nothing;
        }
        let size = vec2(940.0, 760.0).min(window.size() - vec2(24.0, 24.0));
        let area = Rect::from_center_size(window.center(), size);
        let area = Rect::from_min_size(area.min.round(), size);
        theme::solid(ui, area, "card");
        theme::glass(ui.painter(), area, 30, true);

        let roomy = size.x >= ROOMY;
        let mut inside = area.shrink2(vec2(26.0, 20.0));
        let mut head = ui.new_child(
            UiBuilder::new()
                .id_salt("head")
                .max_rect(Rect::from_min_size(inside.min, vec2(inside.width(), 42.0)))
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        if theme::icon_button(&mut head, icons::CROSS, "Close settings", None).clicked() {
            self.close();
            return Wish::Nothing;
        }
        head.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
            let title = ui.label(
                RichText::new("Settings")
                    .font(theme::bold(22.0))
                    .color(theme::TEXT),
            );
            // In line with the settings themselves, where the names of the sections are beside them.
            let before = if roomy {
                SIDE + 24.0 - title.rect.width()
            } else {
                18.0
            };
            ui.add_space(before - ui.spacing().item_spacing.x);
            self.field(ui);
        });
        inside.min.y += 60.0;
        let before = self.section;
        let searching = !self.search.trim().is_empty();
        if roomy {
            let side = Rect::from_min_size(inside.min, vec2(SIDE, inside.height()));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("sections").max_rect(side));
            ui.spacing_mut().item_spacing.y = 2.0;
            for (section, _, name) in SECTIONS {
                let on = section == self.section && !searching;
                let response = tab(&mut ui, name, on);
                if on {
                    self.first = Some(response.id);
                }
                if response.clicked() {
                    self.section = section;
                    self.search.clear();
                }
            }
            let version = format!("Version {}", update::version());
            ui.painter().text(
                side.left_bottom() + vec2(14.0, 0.0),
                egui::Align2::LEFT_BOTTOM,
                version,
                theme::text(13.0),
                theme::FAINT,
            );
            inside.min.x += SIDE + 24.0;
        } else {
            let row = Rect::from_min_size(inside.min, vec2(inside.width(), 38.0));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("sections").max_rect(row));
            let room = Room::All(row.width());
            let mut section = (!searching).then_some(self.section);
            let sections = SECTIONS.map(|(section, icon, name)| (Some(section), icon, name));
            theme::choice(&mut ui, "section", &mut section, &sections, room);
            if let Some(section) = section {
                if searching {
                    self.search.clear();
                }
                self.section = section;
            }
            self.first = None;
            inside.min.y += 50.0;
        }
        if before != self.section {
            self.shortcuts.forget();
        }

        let mut wish = Wish::Nothing;
        if !self.search.trim().is_empty() {
            self.shortcuts.forget();
            self.sliding = Sliding::default();
            let mut ui = ui.new_child(UiBuilder::new().id_salt("found").max_rect(inside));
            self.found(&mut ui, &around);
            return wish;
        }
        // Each section has its own, or one would be scrolled like the one before.
        let salt = ("section", self.section as u8);
        let mut ui = ui.new_child(UiBuilder::new().id_salt(salt).max_rect(inside));
        let ui = &mut ui;
        let steps = std::mem::take(&mut self.sliding.steps);
        self.sliding.on = false;
        if self.section == Section::Shortcuts {
            self.shortcuts
                .show(ui, around.settings, around.pads, around.toast);
            return wish;
        }
        let focused = ui.ctx().memory(|m| m.focused());
        let moved = focused.filter(|_| focused != self.focused);
        self.focused = focused;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // Beside the scroll bar.
            ui.set_width(ui.available_width() - 14.0);
            let sliding = &mut self.sliding;
            sliding.steps = steps;
            match self.section {
                Section::Reading => reading(ui, around.settings, sliding),
                Section::Look => look(ui, around.settings, sliding),
                Section::Library if self.import.is_open() => {
                    self.import.show(ui, &around, &mut wish);
                }
                Section::Library => library(ui, &mut around, &mut self.import, &mut wish),
                Section::Profiles => {
                    self.profiles.show(ui, around.library, around.settings);
                }
                Section::Online => sources(ui, &mut around, &mut wish),
                Section::Updates => updates(ui, &mut around, &mut wish),
                Section::Shortcuts => {}
            }
            sliding.steps = 0.0;
            // Keeps what the keyboard is on in view.
            let own = ui.layer_id();
            if let Some(response) = moved.and_then(|id| ui.ctx().read_response(id))
                && response.layer_id == own
                && inside.x_range().contains(response.rect.center().x)
            {
                ui.scroll_to_rect(response.rect.expand(20.0), None);
            }
        });
        wish
    }

    /// The search field, over the rest of the line.
    fn field(&mut self, ui: &mut Ui) {
        let id = theme::id(SEARCH);
        let width = ui.available_width() - 8.0;
        let (rect, _) = ui.allocate_exact_size(vec2(width.max(60.0), 42.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, 21, Color32::from_black_alpha(110));
        let edge = if ui.memory(|m| m.has_focus(id)) {
            theme::white(0.5)
        } else {
            theme::white(0.14)
        };
        ui.painter().rect_stroke(
            rect,
            21,
            egui::Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        let icon = egui::pos2(rect.left() + 24.0, rect.center().y);
        let icon = Rect::from_center_size(icon, vec2(18.0, 18.0));
        icons::draw(ui.painter(), icons::SEEK, icon, theme::FAINT);
        let mut inside = rect;
        inside.min.x += 42.0;
        inside.max.x -= if self.search.is_empty() { 16.0 } else { 44.0 };
        let mut child = ui.new_child(UiBuilder::new().id_salt("search field").max_rect(inside));
        child.spacing_mut().item_spacing.x = 0.0;
        let width = inside.width();
        let typed = online::field(
            &mut child,
            SEARCH,
            &mut self.search,
            "Search settings",
            width,
            false,
        );
        typed.on_hover_text("Ctrl+F");
        if !self.search.is_empty() {
            let area = Rect::from_center_size(
                egui::pos2(rect.right() - 24.0, rect.center().y),
                vec2(30.0, 30.0),
            );
            let clear = ui.interact(area, ui.scope_id().with("clear"), Sense::click());
            clear.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Clear search"));
            if clear.hovered() {
                ui.painter().rect_filled(area, 15, theme::white(0.16));
            }
            theme::focus(ui, &clear, 15);
            icons::draw(ui.painter(), icons::CROSS, area.shrink(8.0), theme::SOFT);
            if clear.clicked() {
                self.search.clear();
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
    }

    /// The settings that fit the search. A click leads to where one is set.
    fn found(&mut self, ui: &mut Ui, around: &Around<'_>) {
        let found = find::find(find::all(around), &self.search);
        self.first = None;
        if found.is_empty() {
            let text = format!("No setting fits “{}”.", self.search.trim());
            online::words(ui, &text);
            ui.add_space(2.0);
            words(ui, "Try another word, such as direction, folder or key.");
            return;
        }
        let field = theme::id(SEARCH);
        // The field lets go of the keyboard when Enter is pressed.
        let (enter, down) =
            ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::ArrowDown)));
        let enter = enter
            && ui
                .ctx()
                .read_response(field)
                .is_some_and(|r| r.lost_focus());
        let down = down && ui.memory(|m| m.has_focus(field));
        let mut chosen = enter.then_some(0);
        ScrollArea::vertical()
            .id_salt(&self.search)
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - 14.0);
                for (at, entry) in found.iter().enumerate() {
                    let response = ui
                        .push_id((entry.section as u8, entry.label), |ui| {
                            find::result(ui, entry)
                        })
                        .inner;
                    if at == 0 {
                        self.first = Some(response.id);
                        if down {
                            response.request_focus();
                        }
                    }
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
                        chosen = Some(at);
                    }
                }
            });
        if let Some(entry) = chosen.and_then(|at| found.get(at)) {
            self.section = entry.section;
            self.search.clear();
            find::show(ui.ctx(), entry.label);
        }
    }
}

fn reading(ui: &mut Ui, settings: &mut Settings, sliding: &mut Sliding) {
    heading(ui, "Chapters");
    let ways = [
        (Direction::RightToLeft, None, "Right to left"),
        (Direction::LeftToRight, None, "Left to right"),
    ];
    let note = "Chapters that say their own direction, or that you changed while reading, keep it.";
    choose(ui, "Direction", note, &mut settings.direction, &ways);
    let layouts = [
        (Layout::Single, None, "One page"),
        (Layout::Double, None, "Two pages"),
    ];
    let note = "Chapters that you changed while reading keep their own layout.";
    choose(ui, "Layout", note, &mut settings.layout, &layouts);
    let fits = [
        (Fit::Page, None, "Page"),
        (Fit::Width, None, "Width"),
        (Fit::Full, None, "Full size"),
    ];
    choose(ui, "Fit", "", &mut settings.fit, &fits);
    let gap = &mut settings.gap;
    range(ui, "Space between pages", gap, 0.0..=40.0, " px", sliding);
    toggle(
        ui,
        "Crop borders",
        "Cuts away empty margins, so that the art is larger.",
        &mut settings.crop,
    );
    toggle(
        ui,
        "Continue to the next chapter",
        "The next one follows by itself, like one more page.",
        &mut settings.carry_on,
    );
    toggle(
        ui,
        "Panel by panel",
        "Fills the window with one panel after another.",
        &mut settings.guided,
    );
    ui.add_space(18.0);
    heading(ui, "Webtoons");
    toggle(
        ui,
        "Spot webtoons by themselves",
        "Tall, narrow pages open as one long strip.",
        &mut settings.spot_webtoons,
    );
    let width = &mut settings.strip_width;
    range(ui, "Strip width", width, 20.0..=100.0, "%", sliding);
    let speed = &mut settings.scroll_speed;
    range(ui, "Auto-scroll speed", speed, 1.0..=10.0, "", sliding);
    ui.add_space(16.0);
    if button(ui, None, "Reset reading settings", false).clicked() {
        settings.reset_reading();
    }
}

fn look(ui: &mut Ui, settings: &mut Settings, sliding: &mut Sliding) {
    heading(ui, "Window");
    toggle(
        ui,
        "Colours from covers",
        "The background and highlights follow what you are reading.",
        &mut settings.follow,
    );
    let size = &mut settings.cover_size;
    range(ui, "Cover size", size, 120.0..=300.0, " px", sliding);
    ui.add_space(18.0);
    heading(ui, "Pages");
    let colours = [
        (Behind::Cover, None, "Cover"),
        (Behind::Black, None, "Black"),
        (Behind::Grey, None, "Grey"),
        (Behind::Paper, None, "Paper"),
    ];
    choose(ui, "Behind the page", "", &mut settings.behind, &colours);
    let brightness = &mut settings.brightness;
    range(ui, "Brightness", brightness, 30.0..=100.0, "%", sliding);
    let warmth = &mut settings.warmth;
    range(ui, "Warmth", warmth, 0.0..=80.0, "%", sliding);
    let ways = [
        (Scaling::Sharp, None, "Sharp"),
        (Scaling::Smooth, None, "Smooth"),
        (Scaling::Pixels, None, "Pixels"),
    ];
    let note = "How pages are made larger or smaller. Pixels keeps hard edges.";
    choose(ui, "Scaling", note, &mut settings.scaling, &ways);
    ui.add_space(16.0);
    if button(ui, None, "Reset look", false).clicked() {
        settings.reset_look();
    }
}

fn library(ui: &mut Ui, around: &mut Around<'_>, import: &mut import::Import, wish: &mut Wish) {
    heading(ui, "Manga folders");
    if around.library.folders.is_empty() {
        words(ui, "No folders yet. Add the one that holds your manga.");
    }
    for folder in &around.library.folders {
        let all = around.library.series.iter();
        let count = all.filter(|s| s.folder == folder.number).count();
        let note = match count {
            _ if !folder.there => "Not there now. Is its drive connected?".to_owned(),
            1 => "1 series".to_owned(),
            count => format!("{count} series"),
        };
        let path = folder.path.display().to_string();
        line(ui, &path, &note, 110.0, |ui| {
            let button = theme::button(ui, None, "Remove", false);
            button
                .widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Remove {path}")));
            if button.clicked() {
                *wish = Wish::Ask(pane::Wish::RemoveFolder(folder.number));
            }
        });
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if button(ui, Some(icons::PLUS), "Add a manga folder", true).clicked() {
            *wish = Wish::Ask(pane::Wish::Pick(Picking::Library));
        }
        if button(ui, Some(icons::AGAIN), "Look for new chapters", false).clicked() {
            *wish = Wish::Ask(pane::Wish::Scan);
        }
    });
    schedule(ui, &mut around.settings.chapter_schedule);
    ui.add_space(4.0);
    words(
        ui,
        "Removing a folder only takes it out of the library. Its files and your progress stay.",
    );

    ui.add_space(18.0);
    heading(ui, "Series");
    let sorts = [
        (Sort::LastRead, None, "Last read"),
        (Sort::Title, None, "Title"),
        (Sort::Added, None, "Newest"),
        (Sort::Stars, None, "Rating"),
        (Sort::Random, None, "Random"),
    ];
    choose(ui, "Sort by", "", &mut around.settings.sort, &sorts);
    toggle(
        ui,
        "Unread count on covers",
        "How many chapters of a series you have not read yet.",
        &mut around.settings.badge_unread,
    );
    toggle(
        ui,
        "Downloaded count on covers",
        "How many chapters of a series are saved on this PC.",
        &mut around.settings.badge_downloads,
    );
    toggle(
        ui,
        "Look up details",
        "Sends the titles of your series to AniList, one by one, and keeps the answers on this PC.",
        &mut around.settings.look_up,
    );
    let ignored = around.settings.ignored.len();
    if ignored > 0 {
        let label = format!("Ignored in \"Missing and duplicates\": {ignored}");
        line(ui, &label, "These are never listed.", 130.0, |ui| {
            if button(ui, None, "List again", false).clicked() {
                around.settings.ignored.clear();
            }
        });
    }

    ui.add_space(18.0);
    import.line(ui, around, wish);

    ui.add_space(18.0);
    heading(ui, "Save folder");
    let place = around.saved_in.display().to_string();
    let note = "Your settings, progress, covers, extensions and downloaded chapters are kept here.";
    line(ui, &place, note, 0.0, |_| {});
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let change = button(ui, None, "Change save folder", false);
        if change
            .on_hover_text("Asks where to move everything. Open chapters are closed.")
            .clicked()
        {
            *wish = Wish::Ask(pane::Wish::MoveHome);
        }
        if button(ui, Some(icons::FOLDER), "Show in Explorer", false).clicked() {
            *wish = Wish::Ask(pane::Wish::Reveal(around.saved_in.join(DATABASE)));
        }
    });
    ui.add_space(8.0);
}

fn sources(ui: &mut Ui, around: &mut Around<'_>, wish: &mut Wish) {
    heading(ui, "Extensions");
    let note = "Only extensions in this language are offered.";
    line(ui, "Language", note, CONTROL, |ui| {
        online::language_button(ui, around.settings);
    });
    toggle(ui, "Show 18+ extensions", "", &mut around.settings.adult);
    toggle(
        ui,
        "One chapter per number",
        "When several groups translated a chapter, shows the one you began, or else the first.",
        &mut around.settings.one_each,
    );
    toggle(
        ui,
        "Delete chapters once read",
        "Deletes a downloaded chapter when you have read it to its end, unless it is bookmarked.",
        &mut around.settings.delete_read,
    );
    toggle(
        ui,
        "Download only on unmetered networks",
        "Waits while Windows says the connection is metered, such as a phone's hotspot.",
        &mut around.settings.unmetered_only,
    );
    let speeds = [
        (0, None, "No limit"),
        (512, None, "512 KB/s"),
        (1024, None, "1 MB/s"),
        (5120, None, "5 MB/s"),
    ];
    let note = "On average, over each chapter. Reading online is never slowed.";
    choose(
        ui,
        "Download speed",
        note,
        &mut around.settings.speed_cap,
        &speeds,
    );
    ui.add_space(12.0);
    let label = "Stores and extensions";
    if button(ui, Some(icons::WORLD), label, false).clicked() {
        *wish = Wish::Stores;
    }
    ui.add_space(4.0);
    words(
        ui,
        "Add the links of extension stores there, and install sources from them.",
    );
    if around.online.has_sessions() {
        ui.add_space(18.0);
        heading(ui, "Sites");
        let note =
            "Signs out of every site, and clears the checks you passed in the browser window.";
        line(ui, "Site sessions", note, 190.0, |ui| {
            around.online.forget_button(ui);
        });
    }
}

fn updates(ui: &mut Ui, around: &mut Around<'_>, wish: &mut Wish) {
    heading(ui, "Updates");
    let own = format!("Version {}", update::version());
    let Some(now) = around.update else {
        let note = "This one was built for trying out, so it does not update itself.";
        let top = ui.cursor().top();
        line(ui, &own, note, 0.0, |_| {});
        let mut rect = ui.min_rect();
        rect.min.y = top;
        find::mark(ui, rect, "Version");
        return;
    };
    let note = match now {
        Now::Unknown => String::new(),
        Now::Looking => "Looking for a new version.".into(),
        Now::Newest => "This is the newest version.".into(),
        Now::Getting(version, percent) => format!("Downloading version {version}: {percent}%"),
        Now::Ready(version) => {
            format!("Version {version} is ready. It is used the next time you start the app.")
        }
        Now::Failed(why) => format!("{why}."),
    };
    let top = ui.cursor().top();
    line(ui, &own, &note, 150.0, |ui| match now {
        Now::Looking | Now::Getting(..) => {
            ui.spinner();
        }
        Now::Ready(_) => {
            if theme::button(ui, Some(icons::AGAIN), "Restart now", true).clicked() {
                *wish = Wish::Ask(pane::Wish::Restart);
            }
        }
        Now::Unknown | Now::Newest | Now::Failed(_) => {
            if theme::button(ui, None, "Check now", false).clicked() {
                *wish = Wish::Ask(pane::Wish::Update);
            }
        }
    });
    let mut rect = ui.min_rect();
    rect.min.y = top;
    find::mark(ui, rect, "Version");
    toggle(
        ui,
        "Update by itself",
        "Gets new versions from GitHub in the background. Your library and settings stay as they are.",
        &mut around.settings.auto_update,
    );
}

/// The name of a section, beside the card's content.
fn tab(ui: &mut Ui, name: &str, on: bool) -> Response {
    let size = vec2(ui.available_width(), 40.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, name));
    if on {
        theme::drop(ui.painter(), rect, 16);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 16, theme::white(0.09));
    }
    let font = if on {
        theme::bold(15.0)
    } else {
        theme::text(15.0)
    };
    ui.painter().text(
        rect.left_center() + vec2(14.0, 0.0),
        egui::Align2::LEFT_CENTER,
        name,
        font,
        theme::TEXT,
    );
    theme::focus(ui, &response, 16);
    response
}

pub fn heading(ui: &mut Ui, text: &str) {
    let response = ui.label(
        RichText::new(text)
            .font(theme::bold(18.0))
            .color(theme::TEXT),
    );
    find::mark(ui, response.rect, text);
}

/// A button that the search can lead to.
pub fn button(ui: &mut Ui, icon: Option<&str>, label: &str, main: bool) -> Response {
    let response = theme::button(ui, icon, label, main);
    find::mark(ui, response.rect.expand(4.0), label);
    response
}

pub fn words(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::text(14.0))
            .color(theme::FAINT),
    );
}

/// Makes a line with words at its start, and leaves `control` points free at its end.
fn row(ui: &mut Ui, label: &str, note: &str, control: f32, sense: Sense) -> (Rect, Response) {
    let width = ui.available_width();
    let mut job = LayoutJob::default();
    let format = |size, color| TextFormat::simple(theme::text(size), color);
    job.append(label, 0.0, format(15.0, theme::TEXT));
    if !note.is_empty() {
        job.append("\n", 0.0, format(15.0, theme::TEXT));
        job.append(note, 0.0, format(13.5, theme::FAINT));
    }
    job.wrap.max_width = width - control - 20.0;
    let words = ui.painter().layout_job(job);
    let size = vec2(width, (words.size().y + 18.0).max(54.0));
    let (rect, response) = ui.allocate_exact_size(size, sense);
    find::mark(ui, rect, label);
    let at = rect.left_center() - vec2(0.0, words.size().y / 2.0);
    ui.painter().galley(at, words, theme::TEXT);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() + ui.spacing().item_spacing.y / 2.0,
        egui::Stroke::new(1.0, theme::white(0.1)),
    );
    let end = Rect::from_min_max(
        egui::pos2(rect.right() - control, rect.top()),
        rect.right_bottom(),
    );
    (end, response)
}

pub fn line(ui: &mut Ui, label: &str, note: &str, control: f32, add: impl FnOnce(&mut Ui)) {
    let (end, _) = row(ui, label, note, control, Sense::hover());
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt(label)
            .max_rect(end)
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    add(&mut ui);
}

/// When new chapters are looked for by themselves.
fn schedule(ui: &mut Ui, schedule: &mut Schedule) {
    let daily = match *schedule {
        Schedule::Daily(minutes) => Schedule::Daily(minutes),
        _ => Schedule::Daily(12 * 60),
    };
    let options = [
        (Schedule::Off, None, "Off"),
        (Schedule::Every(6), None, "6 hours"),
        (Schedule::Every(12), None, "12 hours"),
        (Schedule::Every(24), None, "Every day"),
        (daily, None, "At a set time"),
    ];
    let note = "Online series only. A time missed while the app was shut counts when it starts.";
    ui.add_space(8.0);
    line(ui, "Look for new chapters by itself", note, 430.0, |ui| {
        theme::choice(ui, "schedule", schedule, &options, Room::All(430.0));
    });
    let Schedule::Daily(minutes) = *schedule else {
        return;
    };
    line(
        ui,
        "Time of day",
        "As hours and minutes, such as 18:30.",
        CONTROL,
        |ui| {
            let id = ui.scope_id().with("time of day");
            let shown = format!("{:02}:{:02}", minutes / 60, minutes % 60);
            let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or(shown);
            let field = ui.add(TextEdit::singleline(&mut text).desired_width(70.0));
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Time of day"));
            if field.changed() {
                if let Some(minutes) = time_of_day(&text) {
                    *schedule = Schedule::Daily(minutes);
                }
                ui.data_mut(|d| d.insert_temp(id, text));
            }
            if field.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id));
            }
        },
    );
}

/// Minutes after midnight, from hours and minutes such as "8:30", or hours alone.
fn time_of_day(text: &str) -> Option<u32> {
    let (hours, minutes) = text.trim().split_once(':').unwrap_or((text.trim(), "0"));
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

fn choose<T: PartialEq + Copy>(
    ui: &mut Ui,
    label: &str,
    note: &str,
    value: &mut T,
    options: &[(T, Option<&str>, &str)],
) {
    line(ui, label, note, CONTROL, |ui| {
        theme::choice(ui, label, value, options, Room::All(CONTROL));
    });
}

/// One of several lines, of which one is chosen.
fn option(ui: &mut Ui, label: &str, note: &str, on: bool) -> Response {
    let (end, response) = row(ui, label, note, 44.0, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, label));
    let painter = ui.painter();
    painter.circle_stroke(end.center(), 9.0, egui::Stroke::new(1.5, theme::SOFT));
    if on {
        painter.circle_filled(end.center(), 5.0, theme::accent(ui.ctx()));
    }
    theme::focus(ui, &response, 12);
    response
}

/// The whole line can be clicked.
fn toggle(ui: &mut Ui, label: &str, note: &str, on: &mut bool) {
    let (end, response) = row(ui, label, note, 44.0, Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, *on, label));
    theme::knob(ui, end, &response, *on);
    theme::focus(ui, &response, 12);
}

fn range(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    unit: &str,
    sliding: &mut Sliding,
) {
    line(ui, label, "", CONTROL, |ui| {
        let (number, _) = ui.allocate_exact_size(vec2(56.0, 26.0), Sense::hover());
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        let response = theme::slider(ui, label, area, value, range.clone(), false);
        if response.has_focus() {
            sliding.on = true;
            ui.memory_mut(|m| {
                let sideways = egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                };
                m.set_focus_lock_filter(response.id, sideways);
            });
            let keys = ui.input_mut(|i| {
                let right = i.count_and_consume_key(Modifiers::NONE, Key::ArrowRight);
                let left = i.count_and_consume_key(Modifiers::NONE, Key::ArrowLeft);
                right as f32 - left as f32
            });
            let steps = keys + sliding.steps;
            if steps != 0.0 {
                let (low, high) = (*range.start(), *range.end());
                let step = ((high - low) / 20.0).max(1.0);
                *value = (*value + steps * step).clamp(low, high);
            }
        }
        ui.painter().text(
            number.right_center(),
            egui::Align2::RIGHT_CENTER,
            format!("{}{unit}", value.round()),
            theme::text(14.0),
            theme::SOFT,
        );
    });
}

#[cfg(test)]
mod schedule_tests {
    use super::time_of_day;

    #[test]
    fn a_typed_time_of_day_is_read() {
        assert_eq!(time_of_day("08:30"), Some(8 * 60 + 30));
        assert_eq!(time_of_day(" 18 "), Some(18 * 60));
        assert_eq!(time_of_day("0:05"), Some(5));
        for wrong in ["24:00", "12:60", "", "noon", "8:"] {
            assert_eq!(time_of_day(wrong), None, "{wrong}");
        }
    }
}
