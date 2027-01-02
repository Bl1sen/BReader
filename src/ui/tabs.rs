//! The row over the library: its shelves as tabs, then categories and folders as dropdowns.

use super::{
    dock, icons,
    library::{Shelf, on_shelf},
    theme,
};
use crate::{
    library::{Library, ONLINE, State},
    store::{Settings, Status},
};
use eframe::egui::{
    Align, Context, Id, Layout, Popup, PopupCloseBehavior, Rect, RectAlign, Role, ScrollArea,
    Sense, Ui, UiBuilder, WidgetInfo, vec2,
};

/// The height of the row.
pub const HEIGHT: f32 = 46.0;
/// Lines a dropdown shows before it scrolls.
const LINES: f32 = 12.0;

/// What was chosen in the row.
pub enum Chosen {
    Shelf(Shelf),
    NewCategory,
    ChangeCategory(usize),
    AddFolder,
    Scan,
    RemoveFolder(i64),
}

/// Draws the row in `area`, with `now` the shelf that is open.
pub fn show(
    ui: &mut Ui,
    area: Rect,
    now: Shelf,
    library: &Library,
    settings: &Settings,
) -> Option<Chosen> {
    theme::solid(ui, area, "tabs");
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt("tabs")
            .max_rect(area)
            .layout(Layout::right_to_left(Align::Center)),
    );
    let ui = &mut row;
    let categories = &settings.categories;
    let count = |shelf: Shelf| {
        let fits = on_shelf(shelf, categories);
        library.series.iter().filter(|s| fits(s)).count()
    };
    let mut chosen = None;
    folders(ui, now, library, &count, &mut chosen);
    ui.add_space(8.0);
    self::categories(ui, now, settings, &count, &mut chosen);
    ui.add_space(12.0);
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ScrollArea::horizontal()
            .id_salt("tabs scroll")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let mut shelves = vec![
                    ("All series", Shelf::All),
                    ("Reading", Shelf::Only(State::Reading)),
                    ("Unread", Shelf::Only(State::Unread)),
                    ("Finished", Shelf::Only(State::Finished)),
                ];
                // Only those that some series have.
                for status in Status::ALL {
                    let shelf = Shelf::Marked(status);
                    if now == shelf || count(shelf) > 0 {
                        shelves.push((status.name(), shelf));
                    }
                }
                for (name, shelf) in shelves {
                    if tab(ui, name, count(shelf), now == shelf).clicked() {
                        chosen = Some(Chosen::Shelf(shelf));
                    }
                }
            });
    });
    chosen
}

/// A shelf, with how many series it has.
fn tab(ui: &mut Ui, name: &str, count: usize, on: bool) -> eframe::egui::Response {
    let words = ui
        .painter()
        .layout_no_wrap(name.to_owned(), theme::text(14.0), theme::TEXT);
    let number = ui.painter().layout_no_wrap(
        count.to_string(),
        theme::text(12.0),
        if on { theme::SOFT } else { theme::FAINT },
    );
    let size = vec2(words.size().x + number.size().x + 34.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let said = count.to_string();
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(said));
    if on {
        theme::drop(ui.painter(), rect, 16);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 16, theme::white(0.06));
    }
    let left = rect.left_center() + vec2(14.0, 0.0);
    let text = if on { theme::TEXT } else { theme::SOFT };
    ui.painter()
        .galley(left - vec2(0.0, words.size().y / 2.0), words.clone(), text);
    let after = left + vec2(words.size().x + 6.0, 0.0);
    ui.painter().galley(
        after - vec2(0.0, number.size().y / 2.0),
        number,
        theme::FAINT,
    );
    theme::focus(ui, &response, 16);
    response
}

/// The longest name a dropdown shows, so that the tabs keep their room.
const NAME: f32 = 150.0;

/// A button that opens a list under it, with the name of what is open in it.
fn dropdown(ui: &mut Ui, icon: &str, label: &str, on: bool) -> eframe::egui::Response {
    let words = theme::one_line(ui, label, theme::text(15.0), theme::TEXT, NAME);
    let size = vec2(words.size().x + 29.0 + 34.0, 42.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    theme::describe(&response, Role::Button, label, None);
    let edge = if on {
        theme::accent(ui.ctx())
    } else if response.hovered() {
        theme::white(0.26)
    } else {
        theme::white(0.16)
    };
    let fill = if response.hovered() {
        theme::CHOSEN
    } else {
        theme::PANEL
    };
    ui.painter().rect(
        rect,
        21,
        fill,
        eframe::egui::Stroke::new(1.0, edge),
        eframe::egui::StrokeKind::Inside,
    );
    let at = Rect::from_min_size(
        rect.left_center() + vec2(16.0, -10.0),
        eframe::egui::Vec2::splat(20.0),
    );
    icons::draw(ui.painter(), icon, at, theme::TEXT);
    let at = rect.left_center() + vec2(46.0, -words.size().y / 2.0);
    ui.painter().galley(at, words, theme::TEXT);
    theme::focus(ui, &response, 21);
    response
}

/// Which dropdown is open, if one is. It is kept here rather than as egui's one open popup,
/// which a right-click menu inside it would take over and so close it.
fn which() -> Id {
    theme::id("tabs dropdown")
}

/// Whether a dropdown of the row is open.
pub fn is_open(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<Option<Id>>(which()))
        .flatten()
        .is_some()
}

/// Closes the dropdown that is open: for Esc, or once the row is out of sight.
pub fn close(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp::<Option<Id>>(which(), None));
}

/// The list under a dropdown.
fn open<R>(response: &eframe::egui::Response, content: impl FnOnce(&mut Ui) -> R) {
    let ctx = &response.ctx;
    let now = ctx.data(|d| d.get_temp::<Option<Id>>(which())).flatten();
    let mut open = now == Some(response.id);
    if response.clicked() {
        open = !open;
    }
    Popup::menu(response)
        .open_bool(&mut open)
        .align(RectAlign::BOTTOM_END)
        .gap(6.0)
        .width(260.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ScrollArea::vertical()
                .max_height(LINES * 34.0)
                .show(ui, content);
        });
    if open {
        ctx.data_mut(|d| d.insert_temp(which(), Some(response.id)));
    } else if now == Some(response.id) {
        close(ctx);
    }
}

fn categories(
    ui: &mut Ui,
    now: Shelf,
    settings: &Settings,
    count: &dyn Fn(Shelf) -> usize,
    chosen: &mut Option<Chosen>,
) {
    let label = match now {
        Shelf::Category(at) if at < settings.categories.len() => {
            settings.categories[at].name.as_str()
        }
        _ => "Categories",
    };
    let on = matches!(now, Shelf::Category(_));
    let response = dropdown(ui, icons::TAG, label, on);
    open(&response, |ui| {
        if dock::line(ui, icons::PLUS, "New category", "").clicked() {
            *chosen = Some(Chosen::NewCategory);
        }
        if !settings.categories.is_empty() {
            ui.separator();
        }
        for (at, category) in settings.categories.iter().enumerate() {
            let shelf = Shelf::Category(at);
            let line = dock::line(ui, icons::TAG, &category.name, &count(shelf).to_string());
            if line.clicked() {
                *chosen = Some(Chosen::Shelf(shelf));
            }
            line.context_menu(|ui| {
                if ui.button("Change or delete").clicked() {
                    *chosen = Some(Chosen::ChangeCategory(at));
                }
            });
            line.on_hover_text("Right-click to change it");
        }
    });
    if chosen.is_some() {
        close(ui.ctx());
    }
}

fn folders(
    ui: &mut Ui,
    now: Shelf,
    library: &Library,
    count: &dyn Fn(Shelf) -> usize,
    chosen: &mut Option<Chosen>,
) {
    let label = match now {
        Shelf::Folder(ONLINE) => "Internet".to_owned(),
        Shelf::Folder(number) => library
            .folders
            .iter()
            .find(|f| f.number == number)
            .map_or_else(|| "Folders".to_owned(), |f| short(&f.path)),
        _ => "Folders".to_owned(),
    };
    let on = matches!(now, Shelf::Folder(_));
    let response = dropdown(ui, icons::FOLDER, &label, on);
    open(&response, |ui| {
        if dock::line(ui, icons::PLUS, "Add a folder", "").clicked() {
            *chosen = Some(Chosen::AddFolder);
        }
        if dock::line(ui, icons::AGAIN, "Look for new chapters", "").clicked() {
            *chosen = Some(Chosen::Scan);
        }
        let internet = library.series.iter().any(|s| s.folder == ONLINE);
        if internet || !library.folders.is_empty() {
            ui.separator();
        }
        if internet {
            let shelf = Shelf::Folder(ONLINE);
            let number = count(shelf).to_string();
            if dock::line(ui, icons::WORLD, "Internet", &number).clicked() {
                *chosen = Some(Chosen::Shelf(shelf));
            }
        }
        for folder in &library.folders {
            let shelf = Shelf::Folder(folder.number);
            let path = folder.path.display().to_string();
            let number = count(shelf).to_string();
            let line = dock::line(ui, icons::FOLDER, &short(&folder.path), &number);
            if line.clicked() {
                *chosen = Some(Chosen::Shelf(shelf));
            }
            line.context_menu(|ui| {
                if ui.button("Remove from the library").clicked() {
                    *chosen = Some(Chosen::RemoveFolder(folder.number));
                }
            });
            line.on_hover_text(if folder.there {
                format!("{path}\nRight-click to remove it from the library")
            } else {
                format!("{path}\nThis folder is not there now. Is its drive connected?")
            });
        }
    });
    if chosen.is_some() {
        close(ui.ctx());
    }
}

/// A folder's name: its path, or the end of a long one, which says more than its beginning.
fn short(path: &std::path::Path) -> String {
    let whole = path.display().to_string();
    if whole.chars().count() > 20 {
        crate::book::title(path)
    } else {
        whole
    }
}
