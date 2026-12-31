//! Reading from panel to panel: the view moves from one to the next and dims the rest.

use super::{Arrive, Reader};
use crate::{
    loader::Job,
    pairing::Spread,
    panels,
    store::{Layout, Settings},
};
use eframe::egui::{Color32, Painter, Rect, Ui, Vec2, pos2, vec2};

const MOVE: f64 = 0.32;
/// The panel gets this much of the window. The rest shows a little of what is around it.
const SHARE: f32 = 0.94;
/// A tiny panel is not blown up beyond this.
const LARGEST: f32 = 5.0;
const EVERYTHING: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

#[derive(Default)]
pub struct Guide {
    /// The pages on screen, and which of their panels is shown.
    spread: Option<Spread>,
    at: usize,
    count: usize,
    /// Where the view comes from, and since when it moves.
    from: Option<(Rect, f64)>,
    /// Shares of the spread, as all places here.
    shown: Option<Rect>,
    /// To be moved on from here, because another panel was chosen.
    moved: bool,
}

impl Reader {
    pub fn is_guided(&self, settings: &Settings) -> bool {
        settings.guided && self.layout(settings) != Layout::Strip
    }

    /// Looks for the panels of these pages. Returns whether they are known.
    pub fn learn(&mut self, spread: Spread) -> bool {
        let mut known = true;
        for page in spread.first..=spread.last() {
            if !self.looked.contains_key(&page) && !self.failed.contains_key(&page) {
                self.wants.push(Job::Look(page));
                known = false;
            }
        }
        known
    }

    /// Goes to another panel of the same pages, if there is one on that side.
    pub fn next_panel(&mut self, forward: bool, settings: &Settings) -> bool {
        if !self.is_guided(settings) || !self.guide.spread.is_some_and(|s| s.contains(self.page)) {
            return false;
        }
        if self.guide.count == 0 {
            // Not known yet, which takes a moment. Going on now would leave out all of them.
            return true;
        }
        let to = if forward {
            self.guide.at + 1
        } else {
            self.guide.at.wrapping_sub(1)
        };
        if to >= self.guide.count {
            return false;
        }
        (self.guide.at, self.guide.moved) = (to, true);
        true
    }

    /// For tests: the panel shown now, counted from 0, and how many these pages have.
    pub fn panel(&self) -> (usize, usize) {
        (self.guide.at, self.guide.count)
    }

    /// The panels of these pages in reading order. A page without clear panels counts as one.
    fn spread_panels(&self, spread: Spread, stage: Rect, settings: &Settings) -> Vec<Rect> {
        let (pages, total) = self.lay_out(spread, stage, settings, 1.0, 1.0);
        let backwards = self.backwards(settings);
        let mut left = 0.0;
        let mut all = Vec::new();
        for (page, size) in pages {
            let place = Rect::from_min_size(pos2(left, 0.0), size);
            left += size.x + settings.gap;
            let mut found = self
                .looked
                .get(&page)
                .map_or(Vec::new(), |looked| looked.panels.clone());
            panels::sort(&mut found, backwards);
            let part = self.part(page, settings);
            let corner = match self.looked.get(&page) {
                Some(looked) if settings.crop => {
                    vec2(looked.content.x as f32, looked.content.y as f32)
                }
                _ => Vec2::ZERO,
            };
            let of_page = |a: &crate::crop::Area| {
                let min = (vec2(a.x as f32, a.y as f32) - corner) / part * size;
                let size = vec2(a.width as f32, a.height as f32) / part * size;
                Rect::from_min_size(place.min + min, size).intersect(place)
            };
            let mut here: Vec<Rect> = found.iter().map(of_page).collect();
            if here.is_empty() {
                here.push(place);
            }
            all.push(here);
        }
        // Laid out from left to right, but read from the other side.
        if backwards {
            all.reverse();
        }
        let share = |r: Rect| {
            Rect::from_min_max(
                (r.min.to_vec2() / total).to_pos2(),
                (r.max.to_vec2() / total).to_pos2(),
            )
        };
        all.into_iter().flatten().map(share).collect()
    }

    /// Sets the zoom for the panel to show, and returns its place. `None` when reading whole pages.
    pub fn follow_panel(
        &mut self,
        ui: &Ui,
        spread: Spread,
        stage: Rect,
        settings: &Settings,
        now: f64,
    ) -> Option<Rect> {
        if !self.is_guided(settings) {
            self.guide = Guide::default();
            return None;
        }
        let same = self.guide.spread == Some(spread);
        let mut target = EVERYTHING;
        if self.learn(spread) {
            let all = self.spread_panels(spread, stage, settings);
            self.guide.count = all.len();
            if let Some(arrive) = self.arrive.take() {
                self.guide.at = match arrive {
                    Arrive::Start => 0,
                    Arrive::End => all.len() - 1,
                };
                self.guide.moved = same;
            }
            self.guide.at = self.guide.at.min(all.len() - 1);
            target = all[self.guide.at];
        } else {
            (self.guide.at, self.guide.count) = (0, 0);
            self.shown = false;
        }
        if !same {
            // Another page slides in by itself.
            (self.guide.from, self.guide.moved) = (None, false);
            self.guide.spread = Some(spread);
        }
        if std::mem::take(&mut self.guide.moved) {
            self.guide.from = self.guide.shown.map(|shown| (shown, now));
        }
        let mut focus = target;
        if let Some((from, start)) = self.guide.from {
            let share = ((now - start) / MOVE).min(1.0) as f32;
            if share < 1.0 {
                let eased = share * share * (3.0 - 2.0 * share);
                focus = Rect::from_min_max(
                    from.min + (target.min - from.min) * eased,
                    from.max + (target.max - from.max) * eased,
                );
                ui.ctx().request_repaint();
            } else {
                self.guide.from = None;
            }
        }
        self.guide.shown = Some(focus);
        let (_, total) = self.lay_out(spread, stage, settings, 1.0, ui.pixels_per_point());
        let room = stage.size() * SHARE / (focus.size() * total);
        self.zoom = room.x.min(room.y).clamp(1.0, LARGEST);
        Some(focus)
    }
}

/// Darkens everything but the panel. Not completely, as a bubble may reach out of it.
pub fn shade(painter: &Painter, stage: Rect, pages: Rect, focus: Rect) {
    let panel = Rect::from_min_max(
        pages.min + focus.min.to_vec2() * pages.size(),
        pages.min + focus.max.to_vec2() * pages.size(),
    );
    let around = [
        Rect::from_min_max(stage.min, pos2(stage.right(), panel.top())),
        Rect::from_min_max(pos2(stage.left(), panel.bottom()), stage.max),
        Rect::from_min_max(
            pos2(stage.left(), panel.top()),
            pos2(panel.left(), panel.bottom()),
        ),
        Rect::from_min_max(
            pos2(panel.right(), panel.top()),
            pos2(stage.right(), panel.bottom()),
        ),
    ];
    for part in around {
        let part = part.intersect(pages);
        if part.is_positive() {
            painter.rect_filled(part, 0, Color32::from_black_alpha(125));
        }
    }
}
