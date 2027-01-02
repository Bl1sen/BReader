//! Colours by what they are for, fonts, and the few controls the app draws itself.

use super::icons;
use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    FontTweak, Id, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, epaint::RectShape, pos2, vec2,
};
use std::sync::Arc;

pub const PAGE: Color32 = Color32::BLACK;
pub const TEXT: Color32 = Color32::from_rgb(237, 237, 237);
pub const SOFT: Color32 = Color32::from_rgb(200, 200, 200);
pub const FAINT: Color32 = Color32::from_rgb(160, 160, 160);
/// Highlights, where no cover gives the colour.
pub const ACCENT: Color32 = Color32::from_rgb(122, 162, 255);
pub const ON_ACCENT: Color32 = Color32::BLACK;
/// Panels, menus and bars.
pub const PANEL: Color32 = Color32::from_rgb(12, 12, 12);
/// The thin edge around panels.
pub const LINE: Color32 = Color32::from_rgba_premultiplied(31, 31, 31, 31);
/// Under a chosen item.
pub const CHOSEN: Color32 = Color32::from_rgb(26, 26, 26);
/// Dark enough for white text over a white page: see the test below.
const GLASS: Color32 = Color32::from_rgba_premultiplied(11, 11, 11, 235);
const DENSE: Color32 = Color32::from_rgba_premultiplied(12, 12, 12, 245);

const BOLD: &str = "bold";

pub fn white(share: f32) -> Color32 {
    Color32::from_white_alpha((share * 255.0) as u8)
}

/// Every window has its own, because each shows another book.
fn accent_id(ctx: &Context, part: &str) -> Id {
    Id::unique(("accent", ctx.viewport_id(), part))
}

/// The colour of highlights now.
pub fn accent(ctx: &Context) -> Color32 {
    let id = accent_id(ctx, "");
    ctx.data(|d| d.get_temp(id)).unwrap_or(ACCENT)
}

/// Lets the highlights glide over to another colour.
pub fn set_accent(ctx: &Context, to: Color32) {
    let part = |name, value: u8| {
        ctx.animate_value_with_time(accent_id(ctx, name), f32::from(value), 0.35)
            .round() as u8
    };
    let now = Color32::from_rgb(
        part("red", to.r()),
        part("green", to.g()),
        part("blue", to.b()),
    );
    let id = accent_id(ctx, "");
    ctx.data_mut(|d| d.insert_temp(id, now));
}

pub fn text(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

/// Uses Windows' own font. Other scripts, such as Japanese, come from the system by themselves.
pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let usual = fonts.families[&FontFamily::Proportional].clone();
    let folder = std::env::var("WINDIR").unwrap_or_default() + "\\Fonts\\";
    let mut add = |name: &str, file: &str, family: FontFamily| {
        let mut order = usual.clone();
        if let Ok(bytes) = std::fs::read(folder.clone() + file) {
            // Segoe UI has more room above its letters than below, so it sits low.
            let data = FontData::from_owned(bytes).tweak(FontTweak {
                y_offset_factor: -0.064,
                ..Default::default()
            });
            fonts.font_data.insert(name.into(), Arc::new(data));
            order.insert(0, name.into());
        }
        fonts.families.insert(family, order);
    };
    add("segoe", "segoeui.ttf", FontFamily::Proportional);
    add("segoe bold", "seguisb.ttf", FontFamily::Name(BOLD.into()));
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(6.0, 6.0);
        style.interaction.selectable_labels = false;
        let visuals = &mut style.visuals;
        visuals.panel_fill = PAGE;
        visuals.window_fill = PANEL;
        visuals.extreme_bg_color = PANEL;
        visuals.window_corner_radius = CornerRadius::same(10);
        visuals.popup_shadow = egui::Shadow::NONE;
        visuals.window_stroke = Stroke::new(1.0, LINE);
        visuals.widgets.noninteractive.fg_stroke.color = TEXT;
        visuals.widgets.noninteractive.bg_stroke.color = LINE;
        visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        visuals.widgets.hovered.weak_bg_fill = CHOSEN;
        visuals.widgets.active.weak_bg_fill = CHOSEN;
        visuals.selection.bg_fill = Color32::from_rgb(38, 52, 84);
        visuals.selection.stroke.color = ACCENT;
    });
}

/// A flat near-black panel with a thin edge.
pub fn glass(painter: &Painter, rect: Rect, radius: u8, dense: bool) {
    let round = CornerRadius::same(radius);
    let shadow = RectShape::filled(
        rect.translate(vec2(0.0, 6.0)).expand(2.0),
        round,
        Color32::from_black_alpha(140),
    )
    .with_blur_width(24.0);
    painter.add(shadow);
    painter.rect_filled(rect, round, if dense { DENSE } else { GLASS });
    painter.rect_stroke(rect, round, Stroke::new(1.0, LINE), StrokeKind::Inside);
}

/// Keeps clicks on a panel from reaching the page under it.
pub fn solid(ui: &Ui, area: Rect, name: &str) {
    let id: Id = ui.scope_id().with(("solid", name));
    ui.interact(area, id, unfocused());
}

/// Takes clicks, but is nothing for the keyboard to stop at.
pub fn unfocused() -> Sense {
    Sense::click_and_drag() - Sense::FOCUSABLE
}

/// The dark grey under a chosen item.
pub fn drop(painter: &Painter, rect: Rect, radius: u8) {
    painter.rect(
        rect,
        CornerRadius::same(radius),
        CHOSEN,
        Stroke::new(1.0, white(0.14)),
        StrokeKind::Inside,
    );
}

pub fn describe(response: &Response, kind: Role, label: &str, on: Option<bool>) {
    let enabled = response.enabled();
    response.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(kind, enabled, on, label),
        None => WidgetInfo::labeled(kind, enabled, label),
    });
}

/// Shows which control the keyboard is on.
pub fn focus(ui: &Ui, response: &Response, radius: u8) {
    if response.has_focus() {
        let stroke = Stroke::new(2.0, accent(ui.ctx()));
        ui.painter()
            .rect_stroke(response.rect, radius, stroke, StrokeKind::Outside);
    }
}

/// A round button with only an icon. `label` says what it does on hover and to screen readers.
pub fn icon_button(ui: &mut Ui, icon: &str, label: &str, on: Option<bool>) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
    let name = label.split(" (").next().unwrap_or(label);
    describe(&response, Role::Button, name, on);
    if on == Some(true) {
        drop(ui.painter(), rect, 21);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 21, white(0.08));
    }
    let color = if on == Some(true) || response.hovered() {
        TEXT
    } else {
        SOFT
    };
    let area = Rect::from_center_size(rect.center(), Vec2::splat(20.0));
    icons::draw(ui.painter(), icon, area, color);
    focus(ui, &response, 21);
    response.on_hover_text(label)
}

/// A button with words, and an icon before them if given. `main` marks the usual choice.
pub fn button(ui: &mut Ui, icon: Option<&str>, label: &str, main: bool) -> Response {
    let color = if main { PAGE } else { TEXT };
    let font = if main { bold(15.0) } else { text(15.0) };
    let words = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    let before = if icon.is_some() { 29.0 } else { 0.0 };
    let size = vec2(words.size().x + before + 34.0, 42.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    describe(&response, Role::Button, label, None);
    let hover = response.hovered();
    let (fill, edge) = match (main, hover) {
        (true, false) => (TEXT, TEXT),
        (true, true) => (Color32::WHITE, Color32::WHITE),
        (false, false) => (PANEL, white(0.16)),
        (false, true) => (CHOSEN, white(0.26)),
    };
    ui.painter()
        .rect(rect, 21, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    if let Some(icon) = icon {
        let at = Rect::from_min_size(
            pos2(rect.left() + 16.0, rect.center().y - 10.0),
            Vec2::splat(20.0),
        );
        icons::draw(ui.painter(), icon, at, color);
    }
    let at = pos2(
        rect.left() + 17.0 + before,
        rect.center().y - words.size().y / 2.0,
    );
    ui.painter().galley(at, words, color);
    focus(ui, &response, 21);
    response
}

/// A small button among others, such as a genre.
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> Response {
    let words = ui
        .painter()
        .layout_no_wrap(label.to_owned(), text(14.0), TEXT);
    let size = vec2(words.size().x + 24.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    describe(&response, Role::Button, label, on.then_some(true));
    if on {
        drop(ui.painter(), rect, 15);
    } else {
        let strength = if response.hovered() { 0.12 } else { 0.06 };
        ui.painter().rect_filled(rect, 15, white(strength));
    }
    let at = rect.center() - words.size() / 2.0;
    ui.painter().galley(at, words, TEXT);
    focus(ui, &response, 15);
    response
}

/// How much room a `choice` takes.
#[derive(Clone, Copy, PartialEq)]
pub enum Room {
    /// All of this width, shared evenly.
    All(f32),
    /// What its icons and words need.
    Words,
    /// Icons alone, with the words shown on hover.
    Icons,
}

/// One choice out of a few, side by side. Returns whether it changed.
pub fn choice<T: PartialEq + Copy>(
    ui: &mut Ui,
    name: &str,
    value: &mut T,
    options: &[(T, Option<&str>, &str)],
    room: Room,
) -> bool {
    let words_too = room != Room::Icons;
    let width = if let Room::All(width) = room {
        Some(width)
    } else {
        None
    };
    let (height, size, pad) = if width.is_some() {
        (38.0, 14.0, 0.0)
    } else {
        (42.0, 15.0, 30.0)
    };
    let before = |icon: Option<&str>| match icon {
        Some(_) if words_too => 28.0,
        Some(_) => 20.0,
        None => 0.0,
    };
    let mut rects = Vec::new();
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let words: Vec<_> = options
            .iter()
            .map(|o| {
                let words = if words_too { o.2 } else { "" };
                ui.painter().layout_no_wrap(words.into(), text(size), TEXT)
            })
            .collect();
        let widths: Vec<f32> = match width {
            Some(all) => vec![all / options.len() as f32; options.len()],
            None => options
                .iter()
                .zip(&words)
                .map(|(o, w)| w.size().x + pad + before(o.1))
                .collect(),
        };
        let total = vec2(widths.iter().sum(), height);
        let (area, _) = ui.allocate_exact_size(total, Sense::hover());
        if width.is_some() {
            ui.painter()
                .rect(area, 19, PANEL, Stroke::new(1.0, LINE), StrokeKind::Inside);
        }
        let mut left = area.left();
        for (option, width) in options.iter().zip(&widths) {
            let rect = Rect::from_min_size(pos2(left, area.top()), vec2(*width, height));
            left += width;
            let response = ui.interact(rect, ui.scope_id().with((name, option.2)), Sense::click());
            describe(
                &response,
                Role::RadioButton,
                option.2,
                Some(*value == option.0),
            );
            if response.clicked() && *value != option.0 {
                *value = option.0;
                changed = true;
            }
            focus(ui, &response, 18);
            rects.push(rect);
            if !words_too {
                response.on_hover_text(option.2);
            }
        }
        if let Some(now) = options.iter().position(|o| *value == o.0) {
            let id = ui.scope_id().with((name, "drop"));
            let x = ui
                .ctx()
                .animate_value_with_time(id, rects[now].left() - area.left(), 0.16);
            let rect = rects[now].translate(vec2(area.left() + x - rects[now].left(), 0.0));
            drop(ui.painter(), rect, 18);
        }
        for ((option, rect), words) in options.iter().zip(&rects).zip(words) {
            let before = before(option.1);
            let start = rect.center().x - (words.size().x + before) / 2.0;
            if let Some(icon) = option.1 {
                let at = pos2(start, rect.center().y - 10.0);
                let area = Rect::from_min_size(at, Vec2::splat(20.0));
                icons::draw(ui.painter(), icon, area, TEXT);
            }
            let at = pos2(start + before, rect.center().y - words.size().y / 2.0);
            ui.painter().galley(at, words, TEXT);
        }
    });
    changed
}

/// A line to drag along. With `backwards`, it starts on the right, as in Japanese books.
pub fn slider(
    ui: &mut Ui,
    label: &str,
    rect: Rect,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    backwards: bool,
) -> Response {
    let (low, high) = (*range.start(), *range.end());
    let id = ui.scope_id().with(label);
    let mut response = ui.interact(rect, id, Sense::click_and_drag());
    let line = Rect::from_center_size(rect.center(), vec2(rect.width() - 18.0, 6.0));
    let old = *value;
    if let Some(at) = response.interact_pointer_pos() {
        *value = low + share_at(line, at, backwards) * (high - low);
    }
    if *value != old {
        response.mark_changed();
    }
    let now = *value;
    response.widget_info(|| WidgetInfo::slider(true, now.into(), label));
    let share = ((now - low) / (high - low).max(f32::EPSILON)).clamp(0.0, 1.0);
    let x = if backwards {
        line.right() - share * line.width()
    } else {
        line.left() + share * line.width()
    };
    ui.painter().rect_filled(line, 3, white(0.16));
    let mut full = line;
    if backwards {
        full.min.x = x;
    } else {
        full.max.x = x;
    }
    ui.painter().rect_filled(full, 3, accent(ui.ctx()));
    ui.painter()
        .circle_filled(pos2(x, line.center().y), 9.0, Color32::WHITE);
    focus(ui, &response, 10);
    response
}

/// How far along a slider's line a point is, from 0 to 1.
pub fn share_at(line: Rect, at: Pos2, backwards: bool) -> f32 {
    let share = ((at.x - line.left()) / line.width().max(1.0)).clamp(0.0, 1.0);
    if backwards { 1.0 - share } else { share }
}

/// A line with a switch at its end.
pub fn switch(ui: &mut Ui, label: &str, on: &mut bool) -> Response {
    let size = vec2(ui.available_width(), 42.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    describe(&response, Role::Switch, label, Some(*on));
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        label,
        text(15.0),
        SOFT,
    );
    knob(ui, rect, &response, *on);
    focus(ui, &response, 12);
    response
}

/// Something in `area` is on its way, and so many percent of it are there if that is known.
pub fn loading(ui: &Ui, area: Rect, percent: Option<u8>) {
    let spinner = egui::Spinner::new().color(FAINT);
    // Nothing has come yet, or the site does not say how much there is.
    let Some(percent) = percent.filter(|p| *p > 0) else {
        spinner.paint_at(ui, Rect::from_center_size(area.center(), Vec2::splat(34.0)));
        return;
    };
    let painter = ui.painter();
    painter.circle_filled(area.center(), 32.0, Color32::from_black_alpha(150));
    let ring = |share: f32| -> Vec<Pos2> {
        let steps = (share * 64.0).ceil().max(1.0);
        let turn = |step: f32| (step / steps * share - 0.25) * std::f32::consts::TAU;
        (0..=steps as usize)
            .map(|step| area.center() + Vec2::angled(turn(step as f32)) * 26.0)
            .collect()
    };
    painter.add(Shape::line(ring(1.0), Stroke::new(4.0, white(0.2))));
    let share = f32::from(percent) / 100.0;
    painter.add(Shape::line(ring(share), Stroke::new(4.0, accent(ui.ctx()))));
    painter.text(
        area.center(),
        Align2::CENTER_CENTER,
        format!("{percent}%"),
        text(14.0),
        TEXT,
    );
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(50));
}

/// The switch itself, at the right end of `rect`.
pub fn knob(ui: &Ui, rect: Rect, response: &Response, on: bool) {
    let way = ui.ctx().animate_bool_responsive(response.id, on);
    let body = Rect::from_min_size(
        pos2(rect.right() - 44.0, rect.center().y - 13.0),
        vec2(44.0, 26.0),
    );
    let fill = if on { accent(ui.ctx()) } else { white(0.17) };
    ui.painter().rect_filled(body, 13, fill);
    let knob = pos2(body.left() + 13.0 + way * 18.0, body.center().y);
    ui.painter().circle_filled(knob, 10.0, Color32::WHITE);
}

/// One line of text that ends in "…" where it does not fit.
pub fn one_line(
    ui: &Ui,
    words: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(words.to_owned(), font, color);
    job.wrap.max_width = width.max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    ui.painter().layout_job(job)
}

/// A picture over a whole rectangle, in the colours `tint` lets through.
pub fn picture(texture: egui::TextureId, rect: Rect, tint: Color32) -> Shape {
    let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    Shape::image(texture, rect, whole, tint)
}

/// A name for a control that stays the same from frame to frame.
pub fn id(name: &str) -> Id {
    Id::unique(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::brightness;

    #[test]
    fn text_is_readable_even_over_white_pages() {
        for glass in [GLASS, DENSE] {
            let through = 1.0 - f32::from(glass.a()) / 255.0;
            let over_white =
                [glass.r(), glass.g(), glass.b()].map(|c| f32::from(c) / 255.0 + through);
            let text = brightness([FAINT.r(), FAINT.g(), FAINT.b()].map(|c| f32::from(c) / 255.0));
            let contrast = (text + 0.05) / (brightness(over_white) + 0.05);
            assert!(contrast >= 4.5, "{contrast}");
        }
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| brightness([c.r(), c.g(), c.b()].map(|c| f32::from(c) / 255.0));
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn oled_colours() {
        assert_eq!(PAGE, Color32::BLACK);
        assert_eq!(ACCENT, Color32::from_rgb(122, 162, 255));
        for (name, front, back) in [
            ("text", TEXT, PAGE),
            ("faint", FAINT, PAGE),
            ("faint on panels", FAINT, PANEL),
            ("soft on chosen", SOFT, CHOSEN),
            ("on accent", ON_ACCENT, ACCENT),
            ("main button", PAGE, TEXT),
        ] {
            let contrast = contrast(front, back);
            assert!(contrast >= 4.5, "{name}: {contrast}");
        }
    }
}
