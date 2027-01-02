//! The bar along the bottom of the library, in place of a menu down the side.

use super::{icons, profiles, theme};
use crate::store::Settings;
use eframe::egui::{
    self, Align2, Rect, RectAlign, Response, Role, Sense, Ui, UiBuilder, Vec2, WidgetInfo, pos2,
    vec2,
};

/// Room the pages leave at the bottom, so that the bar hides nothing.
pub const HEIGHT: f32 = 78.0;
const BAR: f32 = 58.0;
/// Under this width the bar shows its icons alone.
const NARROW: f32 = 760.0;

/// The pages the bar goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Library,
    Updates,
    History,
    Browse,
}

/// What was picked in the bar or its More menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    Go(Place),
    Downloads,
    Stats,
    Finder,
    Profiles,
    Settings,
}

/// The numbers the bar shows.
#[derive(Clone, Copy, Default)]
pub struct Counts {
    pub updates: usize,
    pub downloads: usize,
    pub found: usize,
}

/// Draws the bar at the bottom of `window`. `now` is the page shown, and `more` whether it is one
/// of those in the More menu. `keys` is the shortcut for the settings.
pub fn show(
    ui: &mut Ui,
    window: Rect,
    now: Option<Place>,
    more: bool,
    counts: Counts,
    settings: &mut Settings,
    keys: &str,
) -> Option<Chosen> {
    let words = window.width() >= NARROW;
    let item = if words {
        vec2(78.0, 46.0)
    } else {
        vec2(52.0, 46.0)
    };
    let width = item.x * 5.0 + 4.0 * 4.0 + 12.0;
    let area = Rect::from_center_size(
        pos2(window.center().x, window.bottom() - 14.0 - BAR / 2.0),
        vec2(width, BAR),
    );
    theme::solid(ui, area, "dock");
    theme::glass(ui.painter(), area, 20, true);
    let mut inside = ui.new_child(
        UiBuilder::new()
            .id_salt("dock")
            .max_rect(area.shrink(6.0))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut inside;
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut chosen = None;
    let places = [
        (icons::SHELF, "Library", Place::Library, 0),
        (icons::INBOX, "Updates", Place::Updates, counts.updates),
        (icons::AGAIN, "History", Place::History, 0),
        (icons::WORLD, "Browse", Place::Browse, 0),
    ];
    for (icon, name, place, count) in places {
        if button(ui, item, icon, name, words, now == Some(place), count).clicked() {
            chosen = Some(Chosen::Go(place));
        }
    }
    let response = button(ui, item, icons::MENU, "More", words, more, 0);
    egui::Popup::menu(&response)
        .align(RectAlign::TOP_END)
        .gap(10.0)
        .width(250.0)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let lines = [
                (
                    icons::DOWN,
                    "Downloads",
                    counts.downloads,
                    Chosen::Downloads,
                ),
                (icons::BARS, "Reading stats", 0, Chosen::Stats),
                (
                    icons::MISSING,
                    "Missing and duplicates",
                    counts.found,
                    Chosen::Finder,
                ),
            ];
            for (icon, name, count, pick) in lines {
                let end = if count > 0 {
                    count.to_string()
                } else {
                    String::new()
                };
                if line(ui, icon, name, &end).clicked() {
                    chosen = Some(pick);
                }
            }
            ui.separator();
            if profiles::menu_line(ui, settings) {
                chosen = Some(Chosen::Profiles);
            }
            if line(ui, icons::GEAR, "Settings", keys).clicked() {
                chosen = Some(Chosen::Settings);
            }
        });
    if chosen.is_some() {
        egui::Popup::close_all(ui.ctx());
    }
    chosen
}

/// One place in the bar: its icon, with its name under it where there is room.
fn button(
    ui: &mut Ui,
    size: Vec2,
    icon: &str,
    name: &str,
    words: bool,
    on: bool,
    count: usize,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    if count > 0 {
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_description(count.to_string());
        });
    }
    if on {
        theme::drop(ui.painter(), rect, 14);
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 14, theme::white(0.07));
    }
    let tint = if on || response.hovered() {
        theme::TEXT
    } else {
        theme::FAINT
    };
    let middle = if words {
        pos2(rect.center().x, rect.top() + 16.0)
    } else {
        rect.center()
    };
    let at = Rect::from_center_size(middle, Vec2::splat(19.0));
    icons::draw(ui.painter(), icon, at, tint);
    if words {
        ui.painter().text(
            pos2(rect.center().x, rect.bottom() - 7.0),
            Align2::CENTER_BOTTOM,
            name,
            theme::text(11.5),
            tint,
        );
    }
    if count > 0 {
        let number = count.min(99).to_string();
        let font = theme::bold(10.5);
        let galley = ui.painter().layout_no_wrap(number, font, theme::ON_ACCENT);
        let wide = galley.size().x.max(8.0) + 8.0;
        let badge = Rect::from_center_size(at.right_top() + vec2(3.0, 1.0), vec2(wide, 15.0));
        ui.painter().rect_filled(badge, 8, theme::accent(ui.ctx()));
        ui.painter().galley(
            badge.center() - galley.size() / 2.0,
            galley,
            theme::ON_ACCENT,
        );
    }
    theme::focus(ui, &response, 14);
    response.on_hover_text(name)
}

/// A line of a menu: an icon, a name and, at its end, a number or a shortcut.
pub fn line(ui: &mut Ui, icon: &str, name: &str, end: &str) -> Response {
    let size = vec2(ui.available_width().max(200.0), 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if !end.is_empty() {
        let end = end.to_owned();
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(end));
    }
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 8, theme::CHOSEN);
    }
    let at = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(16.0));
    icons::draw(ui.painter(), icon, at, theme::SOFT);
    ui.painter().text(
        pos2(rect.left() + 36.0, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        theme::text(14.0),
        theme::TEXT,
    );
    ui.painter().text(
        rect.right_center() - vec2(10.0, 0.0),
        Align2::RIGHT_CENTER,
        end,
        theme::text(13.0),
        theme::FAINT,
    );
    theme::focus(ui, &response, 8);
    response
}
