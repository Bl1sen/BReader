//! Your own rating of a series: showing its stars, and giving them.

use super::{icons, library::Wish, pane, theme};
use crate::{library::Series, store::Stars};
use eframe::egui::{
    self, Color32, Mesh, Painter, Pos2, Rect, Role, Sense, Shape, Stroke, Ui, WidgetInfo,
    epaint::PathShape, pos2, vec2,
};

const MOST: u8 = Stars::MOST.halves() / 2;

/// The ten corners of a star, beginning at its top.
fn corners(area: Rect) -> Vec<Pos2> {
    let outer = area.width() / 2.0;
    // A star looks too high when its middle is that of its area.
    let middle = area.center() + vec2(0.0, outer * 0.06);
    (0..10)
        .map(|n| {
            let angle = (n as f32 * 36.0 - 90.0).to_radians();
            let far = if n % 2 == 0 { outer } else { outer * 0.46 };
            middle + vec2(angle.cos(), angle.sin()) * far
        })
        .collect()
}

/// A full star. egui fills only convex shapes, so it is put together from triangles.
fn full(painter: &Painter, area: Rect, color: Color32) {
    let corners = corners(area);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(area.center(), color);
    for &corner in &corners {
        mesh.colored_vertex(corner, color);
    }
    for n in 0..10 {
        mesh.add_triangle(0, n + 1, (n + 1) % 10 + 1);
    }
    painter.add(Shape::mesh(mesh));
    // Triangles have rough edges.
    painter.add(PathShape::closed_line(corners, Stroke::new(1.0, color)));
}

/// One star of a row, which begins with star 0.
fn star(painter: &Painter, area: Rect, place: u8, halves: u8, color: Color32, empty: Color32) {
    let edge = Stroke::new(area.width() / 18.0, empty);
    painter.add(PathShape::closed_line(corners(area.shrink(1.0)), edge));
    match halves.saturating_sub(place * 2) {
        0 => {}
        1 => {
            let mut left = area.expand(1.0);
            left.max.x = area.center().x;
            let left = painter.with_clip_rect(left.intersect(painter.clip_rect()));
            full(&left, area, color);
        }
        _ => full(painter, area, color),
    }
}

/// A small star and a number, which end at `right`. Returns where they begin.
pub fn small(ui: &Ui, right: Pos2, stars: Stars, color: Color32) -> f32 {
    let words = ui
        .painter()
        .layout_no_wrap(stars.number(), theme::text(14.0), theme::SOFT);
    let at = right - vec2(words.size().x, 0.0);
    let middle = at.y + words.size().y / 2.0;
    ui.painter().galley(at, words, theme::SOFT);
    let area = Rect::from_center_size(pos2(at.x - 10.0, middle), vec2(13.0, 13.0));
    star(
        ui.painter(),
        area,
        0,
        stars.halves().min(2),
        color,
        theme::SOFT,
    );
    area.left()
}

/// The rating of a series, to see and to change.
pub fn rate(ui: &mut Ui, series: &Series, wish: &mut Wish) {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let now = series.stars;
        let size = ((ui.available_width() - 150.0) / f32::from(MOST)).clamp(20.0, 30.0);

        let (rect, none) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        let on = now == Some(Stars::NONE);
        none.widget_info(|| WidgetInfo::selected(Role::Button, true, on, "Rate 0 stars"));
        if on {
            theme::drop(ui.painter(), rect, 14);
        } else if none.hovered() {
            ui.painter().rect_filled(rect, 14, theme::white(0.12));
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "0",
            theme::text(15.0),
            if on { theme::TEXT } else { theme::SOFT },
        );
        theme::focus(ui, &none, 14);
        if none.on_hover_text("0 stars").clicked() {
            chosen = Some(Some(Stars::NONE));
        }

        let all = vec2(size * f32::from(MOST), 32.0);
        let (row, _) = ui.allocate_exact_size(all, Sense::hover());
        let mut shown = now.map_or(0, Stars::halves);
        let mut focus = None;
        // Each half is a button of its own, for the keyboard and a controller too.
        for halves in 1..=Stars::MOST.halves() {
            let stars = Stars::of_halves(halves);
            let left = row.left() + f32::from(halves - 1) * size / 2.0;
            let half = Rect::from_min_size(pos2(left, row.top()), vec2(size / 2.0, row.height()));
            let response = ui.interact(half, ui.scope_id().with(("star", halves)), Sense::click());
            let name = format!("Rate {stars}");
            let on = now == Some(stars);
            response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &name));
            if response.hovered() || response.has_focus() {
                shown = halves;
            }
            if response.has_focus() {
                focus = Some(half);
            }
            if response.on_hover_text(stars.to_string()).clicked() {
                chosen = Some(Some(stars));
            }
        }
        let color = theme::accent(ui.ctx());
        for place in 0..MOST {
            let middle = pos2(row.left() + (f32::from(place) + 0.5) * size, row.center().y);
            let area = Rect::from_center_size(middle, vec2(size, size) - vec2(5.0, 5.0));
            star(ui.painter(), area, place, shown, color, theme::FAINT);
        }
        if let Some(half) = focus {
            let edge = Stroke::new(2.0, theme::TEXT);
            let kind = egui::StrokeKind::Outside;
            ui.painter().rect_stroke(half, 4, edge, kind);
        }

        let words = now.map_or("Not rated".to_owned(), |stars| stars.to_string());
        ui.label(
            egui::RichText::new(words)
                .font(theme::text(15.0))
                .color(theme::SOFT),
        );
        if now.is_some() {
            let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Remove rating"));
            if response.hovered() {
                ui.painter().rect_filled(rect, 14, theme::white(0.12));
            }
            let area = Rect::from_center_size(rect.center(), vec2(12.0, 12.0));
            icons::draw(ui.painter(), icons::CROSS, area, theme::SOFT);
            theme::focus(ui, &response, 14);
            if response.on_hover_text("Remove rating").clicked() {
                chosen = Some(None);
            }
        }
    });
    if let Some(stars) = chosen {
        *wish = Wish::ask(pane::Wish::Rate(vec![series.key.clone()], stars));
    }
}

/// The same choice in a menu, for all of these series.
pub fn choices(ui: &mut Ui, series: &[&Series], wish: &mut Wish) {
    let all = (0..=Stars::MOST.halves()).rev().map(Stars::of_halves);
    for stars in all.map(Some).chain([None]) {
        let words = stars.map_or("Not rated".to_owned(), |stars| stars.to_string());
        let on = series.iter().all(|s| s.stars == stars);
        if ui.radio(on, words).clicked() {
            let keys = series.iter().map(|s| s.key.clone()).collect();
            *wish = Wish::ask(pane::Wish::Rate(keys, stars));
            ui.close();
        }
    }
}
