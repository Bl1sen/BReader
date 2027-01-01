//! Selecting several series, volumes or chapters, and what can be done with all of them at once.

use super::{icons, theme};
use eframe::egui::{
    self, Align, Color32, Key, Layout, Modifiers, Popup, PopupCloseBehavior, Pos2, Rect, Response,
    Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, vec2,
};
use std::collections::HashSet;

pub const BAR: f32 = 56.0;
/// Room between the bar and the edge of the window.
const EDGE: f32 = 18.0;

/// What is selected, by key or id.
#[derive(Default)]
pub struct Marks {
    on: HashSet<String>,
    /// Where a range begins.
    last: Option<String>,
}

impl Marks {
    /// While something is selected, a click selects more instead of opening it.
    pub fn is_on(&self) -> bool {
        !self.on.is_empty()
    }

    pub fn count(&self) -> usize {
        self.on.len()
    }

    pub fn has(&self, name: &str) -> bool {
        self.on.contains(name)
    }

    /// Returns whether anything was selected.
    pub fn clear(&mut self) -> bool {
        self.last = None;
        let any = self.is_on();
        self.on.clear();
        any
    }

    pub fn add(&mut self, name: &str) {
        self.on.insert(name.to_owned());
        self.last = Some(name.to_owned());
    }

    /// Those in `all` that are selected. Whatever is not there any more is forgotten.
    pub fn chosen<'a, T>(
        &mut self,
        all: impl IntoIterator<Item = &'a T>,
        name: impl Fn(&T) -> &str,
    ) -> Vec<&'a T> {
        if !self.is_on() {
            return Vec::new();
        }
        let all = all.into_iter();
        let chosen: Vec<&T> = all.filter(|one| self.has(name(one))).collect();
        if chosen.len() != self.on.len() {
            self.on = chosen.iter().map(|one| name(one).to_owned()).collect();
        }
        chosen
    }

    /// Selects one or takes it out. With `range`, selects all from the last one to this.
    /// `shown` is what is on the page, in its order.
    fn toggle(&mut self, shown: &[&str], at: usize, range: bool) {
        let name = shown[at];
        let last = self.last.as_deref().filter(|_| range);
        let from = last.and_then(|last| shown.iter().position(|one| *one == last));
        if let Some(from) = from {
            let some = &shown[from.min(at)..=from.max(at)];
            self.on.extend(some.iter().map(|one| (*one).to_owned()));
        } else if !self.on.remove(name) {
            self.on.insert(name.to_owned());
        }
        self.last = Some(name.to_owned());
    }

    /// Takes a click on something, or on its `circle`. Returns whether it is to be opened.
    /// `ctrl` says whether a click with Ctrl selects.
    pub fn opens(
        &mut self,
        response: &Response,
        circle: bool,
        ctrl: bool,
        shown: &[&str],
        at: usize,
    ) -> bool {
        let clicked = response.clicked();
        if !clicked && !circle {
            return false;
        }
        let held = response.ctx.input(|i| i.modifiers);
        let select = circle || self.is_on() || held.shift || ctrl && held.command;
        if select {
            self.toggle(shown, at, held.shift);
        }
        !select
    }

    /// Selects everything on the page with Ctrl+A.
    pub fn listen(&mut self, ui: &Ui, shown: &[&str]) {
        // There it selects the text.
        if !ui.ctx().text_edit_focused()
            && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A))
        {
            self.on.extend(shown.iter().map(|one| (*one).to_owned()));
        }
    }

    /// Height to add to a page, so that the bar hides nothing at its end.
    pub fn room(&self) -> f32 {
        if self.is_on() { BAR + EDGE } else { 0.0 }
    }
}

/// The circle that selects something, which lies in `area`. It is only in sight where the mouse
/// is, unless it is to be seen `always`. Returns whether it was clicked.
pub fn circle(
    ui: &Ui,
    of: &Response,
    area: Rect,
    middle: Pos2,
    name: &str,
    on: bool,
    always: bool,
) -> bool {
    let place = Rect::from_center_size(middle, Vec2::splat(36.0));
    // Nothing for the keyboard to stop at, as there is one on each card.
    let response = ui.interact(place, of.id.with("select"), Sense::CLICK);
    let label = format!("Select {name}");
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, &label));
    if on || always || ui.rect_contains_pointer(area) {
        let painter = ui.painter();
        let (fill, edge) = match (on, response.hovered()) {
            (true, _) => (theme::accent(ui.ctx()), Color32::WHITE),
            (false, true) => (Color32::from_black_alpha(150), Color32::WHITE),
            (false, false) => (Color32::from_black_alpha(110), theme::white(0.6)),
        };
        painter.circle(middle, 11.0, fill, Stroke::new(1.5, edge));
        if on {
            let check = Rect::from_center_size(middle, Vec2::splat(13.0));
            icons::draw(painter, icons::CHECK, check, theme::ON_ACCENT);
        }
    }
    response.clicked()
}

/// Shows that what is in `area` is selected.
pub fn outline(ui: &Ui, area: Rect, radius: u8) {
    let accent = theme::accent(ui.ctx());
    let (fill, edge) = (accent.gamma_multiply(0.16), Stroke::new(3.0, accent));
    ui.painter()
        .rect(area, radius, fill, edge, StrokeKind::Inside);
}

/// Something that can be done with all that is selected.
pub struct Act<T> {
    pub what: T,
    pub label: &'static str,
    /// It opens a menu, which `run` fills.
    pub more: bool,
}

impl<T> Act<T> {
    pub fn new(what: T, label: &'static str, more: bool) -> Self {
        Self { what, label, more }
    }
}

/// The lines for `acts` in a menu. `run` does what was clicked, or fills the menu of it.
pub fn menu<T: Copy>(ui: &mut Ui, acts: &[Act<T>], run: &mut dyn FnMut(&mut Ui, T)) {
    for act in acts {
        if act.more {
            ui.menu_button(act.label, |ui| run(ui, act.what));
        } else if ui.button(act.label).clicked() {
            run(ui, act.what);
            ui.close();
        }
    }
}

fn open(button: &Response, content: impl FnOnce(&mut Ui)) {
    Popup::menu(button)
        // Several categories can be ticked one after another.
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ScrollArea::vertical().max_height(360.0).show(ui, content);
        });
}

/// The bar at the lower end of `page`, while something is selected. What does not fit into it is
/// in a menu at its end.
pub fn bar<T: Copy>(
    ui: &mut Ui,
    page: Rect,
    marks: &mut Marks,
    shown: &[&str],
    acts: &[Act<T>],
    run: &mut dyn FnMut(&mut Ui, T),
) {
    if !marks.is_on() {
        return;
    }
    let mut area = page;
    area.max.y -= EDGE;
    area.min.y = area.max.y - BAR;
    theme::solid(ui, area, "selected");
    theme::glass(ui.painter(), area, 28, true);
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt("selected")
            .max_rect(area.shrink2(vec2(8.0, 7.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let ui = &mut ui;
    let clear = theme::icon_button(ui, icons::CROSS, "Clear selection (Esc)", None).clicked();
    let seen = shown.iter().filter(|one| marks.has(one)).count();
    let mut words = format!("{} selected", marks.count());
    if marks.count() > seen {
        words += &format!(", {} not shown", marks.count() - seen);
    }
    ui.label(
        egui::RichText::new(words)
            .font(theme::bold(15.0))
            .color(theme::TEXT),
    );
    ui.add_space(6.0);
    if seen < shown.len() {
        let all = theme::button(ui, None, "Select all", false);
        if all
            .on_hover_text("Everything on this page (Ctrl+A)")
            .clicked()
        {
            marks.on.extend(shown.iter().map(|one| (*one).to_owned()));
        }
    }

    let gap = ui.spacing().item_spacing.x;
    let width = |label: &str| {
        let words = label.to_owned();
        let words = ui
            .painter()
            .layout_no_wrap(words, theme::text(15.0), theme::TEXT);
        words.size().x + 34.0 + gap
    };
    let widths: Vec<f32> = acts.iter().map(|act| width(act.label)).collect();
    let room = ui.available_width() - 6.0;
    let fit = if widths.iter().sum::<f32>() <= room {
        acts.len()
    } else {
        let mut left = room - width("More");
        let fits = |w: &&f32| {
            left -= **w;
            left >= 0.0
        };
        widths.iter().take_while(fits).count()
    };
    let (here, rest) = acts.split_at(fit);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if !rest.is_empty() {
            let button = theme::button(ui, None, "More", false);
            open(&button, |ui| menu(ui, rest, run));
        }
        for act in here.iter().rev() {
            let button = theme::button(ui, None, act.label, false);
            if act.more {
                open(&button, |ui| run(ui, act.what));
            } else if button.clicked() {
                run(ui, act.what);
            }
        }
    });
    if clear {
        marks.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(marks: &Marks) -> Vec<&str> {
        let mut all: Vec<&str> = marks.on.iter().map(String::as_str).collect();
        all.sort_unstable();
        all
    }

    #[test]
    fn one_or_a_range_is_selected() {
        let shown = ["a", "b", "c", "d", "e"];
        let mut marks = Marks::default();
        // There is nothing to begin a range with yet.
        marks.toggle(&shown, 3, true);
        assert_eq!(on(&marks), ["d"]);
        marks.toggle(&shown, 1, true);
        assert_eq!(on(&marks), ["b", "c", "d"]);
        marks.toggle(&shown, 2, false);
        assert_eq!(on(&marks), ["b", "d"]);
        // The last one is not on the page now.
        marks.toggle(&["d", "e"], 1, true);
        assert_eq!(on(&marks), ["b", "d", "e"]);
        assert!(marks.clear() && !marks.clear());
    }

    #[test]
    fn what_is_gone_is_not_selected() {
        let mut marks = Marks::default();
        for name in ["a", "b"] {
            marks.add(name);
        }
        let all = ["b".to_owned(), "c".to_owned()];
        assert_eq!(marks.chosen(&all, |one| one), ["b"]);
        assert_eq!(on(&marks), ["b"]);
    }
}
