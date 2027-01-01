//! Placing pages on the screen, asking for them, and painting them.

use super::{Arrive, Asked, NEAR, Reader, guide};
use crate::{
    loader::{Job, PIECE, Shape},
    pairing::Spread,
    store::{Behind, Fit, Layout, Settings, Turn},
    ui::theme,
};
use eframe::egui::{
    self, Align2, Color32, Mesh, Painter, Pos2, Rect, Shape as Paint, Spinner, Stroke, StrokeKind,
    TextureId, Ui, Vec2, epaint::Vertex, pos2, vec2,
};
use std::time::Duration;

const TURN: f64 = 0.17;
/// While the window is being resized or zoomed, pages are not made sharp at every step.
const SETTLE: f64 = 0.12;
const LENS: f32 = 145.0;
const LENS_ZOOM: f32 = 2.3;

/// A page and where it goes, in points.
#[derive(Clone, Copy)]
pub(super) struct Placed {
    pub page: usize,
    pub rect: Rect,
}

impl Reader {
    pub fn backdrop(&mut self, ui: &Ui, window: Rect, settings: &Settings) {
        if self.backdrop.is_none() && !self.failed.contains_key(&0) {
            self.wants.push(Job::Backdrop(0));
        }
        let color = match settings.behind {
            Behind::Cover => {
                if let Some(texture) = &self.backdrop {
                    let picture = theme::picture(texture.id(), window, Color32::WHITE);
                    ui.painter().add(picture);
                }
                return;
            }
            Behind::Black => Color32::BLACK,
            Behind::Grey => Color32::from_rgb(58, 61, 68),
            Behind::Paper => Color32::from_rgb(244, 242, 236),
        };
        ui.painter().rect_filled(window, 0, color);
    }

    pub fn pages(&mut self, ui: &mut Ui, stage: Rect, settings: &Settings) {
        let (now, step) = ui.ctx().input(|i| (i.time, i.stable_dt.min(0.1)));
        let fit = [
            stage.width() as i32,
            stage.height() as i32,
            (self.zoom * 1000.0) as i32,
            (settings.strip_width * 10.0) as i32,
        ];
        if self.fitted.0 != fit {
            self.fitted = (fit, now);
        }
        let mut glide = 0.0;
        if self.glide != 0.0 {
            glide = self.glide * (1.0 - (-14.0 * step).exp());
            self.glide -= glide;
            if self.glide.abs() < 0.5 {
                glide += self.glide;
                self.glide = 0.0;
            }
            ui.ctx().request_repaint();
        }
        self.shown = true;
        let painter = ui.painter().with_clip_rect(stage);
        if self.layout(settings) == Layout::Strip {
            if self.auto {
                let by = settings.scroll_speed * 30.0 * step;
                // Time to read what is in the window at the end.
                let rest = stage.height() * 0.6 / (settings.scroll_speed * 30.0);
                if self
                    .bottom
                    .is_none_or(|since| now - since < f64::from(rest))
                {
                    glide += by;
                } else {
                    self.leave(ui.ctx(), settings);
                }
                ui.ctx().request_repaint();
            }
            self.scroll_strip(glide, stage, ui.ctx(), settings);
            self.arrive = None;
            let placed = self.strip(stage, settings, ui.pixels_per_point());
            self.paint_all(ui, &painter, &placed, stage, settings, Vec2::ZERO, 1.0);
            self.join_strips(ui, &painter, &placed, stage, settings);
            if self.bottom.is_some()
                && self.asked == Asked::Waiting
                && settings.carry_on
                && !self.leaving
            {
                let area = Rect::from_center_size(
                    pos2(stage.center().x, stage.bottom() - 40.0),
                    Vec2::splat(34.0),
                );
                Spinner::new().paint_at(ui, area);
            }
        } else {
            self.scroll.y += glide;
            self.paint_spread(ui, &painter, stage, settings, now);
        }
    }

    fn paint_spread(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        stage: Rect,
        settings: &Settings,
        now: f64,
    ) {
        let spreads = self.spreads(settings);
        let here = spreads
            .iter()
            .position(|s| s.contains(self.page))
            .unwrap_or_default();
        self.page = spreads[here].first;
        if here + 1 == spreads.len() {
            self.finished();
        }
        let scale = ui.pixels_per_point();
        let focus = self.follow_panel(ui, spreads[here], stage, settings, now);
        let (_, total) = self.lay_out(spreads[here], stage, settings, self.zoom, scale);
        self.room = (total - stage.size()).max(Vec2::ZERO);
        if let Some(focus) = focus {
            self.scroll = focus.center().to_vec2() * total - stage.size() / 2.0;
        } else if let Some(arrive) = self.arrive.take() {
            let far_side = (arrive == Arrive::Start) == self.backwards(settings);
            self.scroll = vec2(
                if far_side { self.room.x } else { 0.0 },
                if arrive == Arrive::End {
                    self.room.y
                } else {
                    0.0
                },
            );
        }
        if focus.is_none() {
            self.scroll = self.scroll.clamp(Vec2::ZERO, self.room);
        }
        let placed = self.placed(spreads[here], stage, settings, self.zoom, scale);

        let (mut slide, mut strength) = (Vec2::ZERO, 1.0);
        if let Some((start, side)) = self.turned {
            let share = ((now - start) / TURN) as f32;
            match turning(settings.turn, side, share) {
                Some((by, now)) => {
                    (slide.x, strength) = (by, now);
                    ui.ctx().request_repaint();
                }
                None => self.turned = None,
            }
        }
        self.paint_all(ui, painter, &placed, stage, settings, slide, strength);
        if let Some(focus) = focus
            && let Some(all) = placed.iter().map(|p| p.rect).reduce(Rect::union)
        {
            guide::shade(painter, stage, all.translate(slide), focus);
        }

        // The next pages, so that turning is instant.
        for near in [here + 1, here + 2, here.wrapping_sub(1), here + 3] {
            if let Some(&spread) = spreads.get(near) {
                if settings.guided {
                    self.learn(spread);
                }
                for Placed { page, rect } in self.placed(spread, stage, settings, 1.0, scale) {
                    self.prepare(page, rect, stage, settings, scale);
                }
            }
        }
        if settings.carry_on {
            let (near_end, near_start) = (self.is_near_end(), self.page < NEAR);
            if let Some(next) = self.ahead.as_deref_mut().filter(|_| near_end) {
                next.warm(true, ui, stage, settings);
            }
            if let Some(last) = self.behind.as_deref_mut().filter(|_| near_start) {
                last.warm(false, ui, stage, settings);
            }
        }
    }

    /// Makes the first pages, or the last ones, while the book beside this one is read.
    fn warm(&mut self, start: bool, ui: &Ui, stage: Rect, settings: &Settings) {
        let scale = ui.pixels_per_point();
        if self.layout(settings) == Layout::Strip {
            let page = if start { 0 } else { self.book.len() - 1 };
            let placed = self.strip_from(page, stage.top(), stage, settings, scale);
            for Placed { page, rect } in placed {
                self.prepare(page, rect, stage, settings, scale);
            }
            return;
        }
        let spreads = self.spreads(settings);
        let near = if start {
            &spreads[..spreads.len().min(2)]
        } else {
            &spreads[spreads.len() - 1..]
        };
        for &spread in near {
            if settings.guided {
                self.learn(spread);
            }
            for Placed { page, rect } in self.placed(spread, stage, settings, 1.0, scale) {
                self.prepare(page, rect, stage, settings, scale);
            }
        }
    }

    /// Paints the next book below the last page of this one, and has the end of the one before
    /// it ready above the first page.
    fn join_strips(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        placed: &[Placed],
        stage: Rect,
        settings: &Settings,
    ) {
        let scale = ui.pixels_per_point();
        let (joined, near) = (self.joins(true, settings), self.is_near_end());
        if joined && near {
            let top = self.end_of(placed, stage);
            if let Some(next) = self.ahead.as_deref_mut() {
                let placed = next.strip_from(0, top, stage, settings, scale);
                next.fitted = self.fitted;
                next.paint_all(ui, painter, &placed, stage, settings, Vec2::ZERO, 1.0);
                self.shown &= next.shown || top >= stage.bottom();
            }
        } else if near
            && settings.carry_on
            && let Some(next) = self.ahead.as_deref_mut()
        {
            next.warm(true, ui, stage, settings);
        }
        if self.joins(false, settings) && self.page < NEAR {
            let first = placed.iter().find(|p| p.page == 0);
            let bottom = first.map_or(stage.top(), |p| p.rect.top());
            let bottom = bottom.max(stage.top() - stage.height() / 2.0);
            if let Some(last) = self.behind.as_deref_mut() {
                let page = last.book.len() - 1;
                let height = last.strip_from(page, 0.0, stage, settings, scale)[0]
                    .rect
                    .height();
                let placed = last.strip_from(page, bottom - height, stage, settings, scale);
                last.fitted = self.fitted;
                last.paint_all(ui, painter, &placed, stage, settings, Vec2::ZERO, 1.0);
            }
        }
    }

    /// Where the last page ends, or just below the window if that is further down.
    fn end_of(&self, placed: &[Placed], stage: Rect) -> f32 {
        let below = stage.bottom() + stage.height() / 2.0;
        let last = placed.iter().find(|p| p.page + 1 == self.book.len());
        last.map_or(below, |p| p.rect.bottom().min(below))
    }

    /// Sizes of the pages from left to right, and of all of them together.
    pub(super) fn lay_out(
        &self,
        spread: Spread,
        stage: Rect,
        settings: &Settings,
        zoom: f32,
        scale: f32,
    ) -> (Vec<(usize, Vec2)>, Vec2) {
        let mut pages: Vec<usize> = (spread.first..=spread.last()).collect();
        if self.backwards(settings) {
            pages.reverse();
        }
        let parts: Vec<Vec2> = pages.iter().map(|&p| self.part(p, settings)).collect();
        let gap = if spread.pair { settings.gap } else { 0.0 };
        let fit = if self.is_guided(settings) {
            Fit::Page
        } else {
            settings.fit
        };
        // Both pages get the same height, even if one was scanned larger.
        let aspect: f32 = parts.iter().map(|p| p.x / p.y).sum();
        let by_width = (stage.width() - gap - if self.controls { 28.0 } else { 0.0 }) / aspect;
        let height = match fit {
            Fit::Page => by_width.min(stage.height() - if self.controls { 8.0 } else { 0.0 }),
            Fit::Width => by_width,
            Fit::Full => parts.iter().map(|p| p.y).fold(0.0, f32::max) / scale,
        };
        let height = (height * zoom).max(16.0);
        // Whole pixels, so that the picture is not blurred by a shift of half a pixel.
        let whole = |points: f32| (points * scale).round().max(1.0) / scale;
        let sizes: Vec<_> = pages
            .iter()
            .zip(&parts)
            .map(|(&page, part)| (page, vec2(whole(height * part.x / part.y), whole(height))))
            .collect();
        let width = sizes.iter().map(|s| s.1.x).sum::<f32>() + gap * zoom;
        (sizes, vec2(width, whole(height)))
    }

    fn placed(
        &self,
        spread: Spread,
        stage: Rect,
        settings: &Settings,
        zoom: f32,
        scale: f32,
    ) -> Vec<Placed> {
        let (sizes, total) = self.lay_out(spread, stage, settings, zoom, scale);
        let whole = |points: f32| (points * scale).round() / scale;
        let guided = self.is_guided(settings);
        let start = |stage: f32, room: f32, total: f32, scroll: f32| {
            // A panel is in the middle of the window, even at the edge of its page.
            whole(if total <= room && !guided {
                stage + (room - total) / 2.0
            } else {
                stage - scroll
            })
        };
        let mut left = start(stage.left(), stage.width(), total.x, self.scroll.x);
        let top = start(stage.top(), stage.height(), total.y, self.scroll.y);
        sizes
            .into_iter()
            .map(|(page, size)| {
                let rect = Rect::from_min_size(pos2(left, top), size);
                left = whole(rect.right() + settings.gap * zoom);
                Placed { page, rect }
            })
            .collect()
    }

    /// The pages of a strip around the window, with some above and below to have them ready.
    fn strip(&self, stage: Rect, settings: &Settings, scale: f32) -> Vec<Placed> {
        let width = (self.strip_width(stage, settings) * scale).round() / scale;
        let part = self.part(self.page, settings);
        let height = ((width * part.y / part.x).max(1.0) * scale).round() / scale;
        let top = stage.top() - self.within * height;
        let mut placed = self.strip_from(self.page, top, stage, settings, scale);
        // A strip shorter than the window sits in its middle, if nothing else belongs there.
        let alone = self.behind.is_none() && (self.next.is_none() || !settings.carry_on);
        let bottom = placed.iter().map(|p| p.rect.bottom()).fold(top, f32::max);
        if alone && self.page == 0 && bottom < stage.bottom() && placed.len() == self.book.len() {
            let down = ((stage.bottom() - bottom) / 2.0 * scale).round() / scale;
            for p in &mut placed {
                p.rect = p.rect.translate(vec2(0.0, down));
            }
        }
        placed
    }

    /// The same, with the top of page `from` at `top`.
    fn strip_from(
        &self,
        from: usize,
        top: f32,
        stage: Rect,
        settings: &Settings,
        scale: f32,
    ) -> Vec<Placed> {
        let whole = |points: f32| (points * scale).round() / scale;
        let width = whole(self.strip_width(stage, settings));
        let left = whole(stage.center().x - width / 2.0);
        let height = |page| {
            let part = self.part(page, settings);
            whole((width * part.y / part.x).max(1.0))
        };
        let at = |page, top| Placed {
            page,
            rect: Rect::from_min_size(pos2(left, top), vec2(width, height(page))),
        };
        let mut placed = Vec::new();
        let first = whole(top);
        let mut top = first;
        for page in from..self.book.len() {
            placed.push(at(page, top));
            top += height(page);
            if top > stage.bottom() + stage.height() * 1.5 {
                break;
            }
        }
        let mut top = first;
        for page in (0..from).rev() {
            if top < stage.top() - stage.height() {
                break;
            }
            top -= height(page);
            placed.push(at(page, top));
        }
        placed
    }

    /// How a page of this size on screen is made, whichever piece of it.
    fn shape(&self, page: usize, size: Vec2, settings: &Settings, scale: f32) -> Shape {
        let part = self.part(page, settings);
        let width = size.x * scale;
        // Beyond twice its own size there is nothing more to see, and the graphics card enlarges it.
        let most = (part.x * 2.0).min(8192.0);
        let shrink = (most / width).min(1.0);
        Shape {
            width: ((width * shrink).round() as usize).max(1),
            height: ((size.y * scale * shrink).round() as usize).max(1),
            piece: 0,
            crop: settings.crop,
            scaling: settings.scaling,
        }
    }

    /// Asks for the pieces of a page that are inside `view`. Returns whether all are there.
    fn prepare(
        &mut self,
        page: usize,
        rect: Rect,
        view: Rect,
        settings: &Settings,
        scale: f32,
    ) -> bool {
        if self.failed.contains_key(&page) {
            return true;
        }
        if settings.crop && !self.looked.contains_key(&page) {
            self.wants.push(Job::Look(page));
            return false;
        }
        let base = self.shape(page, rect.size(), settings, scale);
        let mut all = true;
        for (shape, area) in pieces(base, rect) {
            if area.intersects(view) {
                self.used.insert((page, shape));
                if self.texture(page, shape).is_none() {
                    all = false;
                    self.wants.push(Job::Draw(page, shape));
                }
            }
        }
        all
    }

    fn texture(&self, page: usize, shape: Shape) -> Option<TextureId> {
        let all = self.textures.get(&page)?;
        all.iter().find(|t| t.0 == shape).map(|t| t.1.id())
    }

    /// What there is to paint for a page right now: an older version first, then the sharp one.
    fn ready(
        &self,
        page: usize,
        rect: Rect,
        settings: &Settings,
        scale: f32,
    ) -> Vec<(TextureId, Rect)> {
        let Some(all) = self.textures.get(&page) else {
            return Vec::new();
        };
        let now = self.shape(page, rect.size(), settings, scale);
        let place = |shape: Shape| pieces(shape, rect).nth(shape.piece).map(|p| p.1);
        let is_now = |shape: &Shape| Shape { piece: 0, ..*shape } == now;
        let older = all
            .iter()
            .rev()
            .find(|(shape, _)| !is_now(shape))
            .map(|(shape, _)| Shape { piece: 0, ..*shape });
        let of = |wanted: Shape| {
            all.iter()
                .filter(move |(shape, _)| Shape { piece: 0, ..*shape } == wanted)
                .filter_map(|(shape, texture)| Some((texture.id(), place(*shape)?)))
        };
        let count = pieces(now, rect).count();
        let complete = all.iter().filter(|(shape, _)| is_now(shape)).count() == count;
        older
            .filter(|_| !complete)
            .into_iter()
            .chain([now])
            .flat_map(of)
            .collect()
    }

    #[expect(clippy::too_many_arguments)]
    fn paint_all(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        placed: &[Placed],
        stage: Rect,
        settings: &Settings,
        slide: Vec2,
        strength: f32,
    ) {
        let scale = ui.pixels_per_point();
        let tint = tint(settings, strength);
        let now = ui.ctx().input(|i| i.time);
        let strip = self.layout(settings) == Layout::Strip;
        let settling = now - self.fitted.1 < SETTLE;
        for &Placed { page, rect } in placed {
            let seen = rect.intersects(stage);
            let view = if strip {
                stage.expand2(vec2(0.0, stage.height()))
            } else {
                stage
            };
            let ready = self.ready(page, rect, settings, scale);
            let asked = self.wants.len();
            let all = self.prepare(page, rect, view, settings, scale);
            if !all && settling && !ready.is_empty() {
                self.wants.truncate(asked);
                let left = SETTLE - (now - self.fitted.1);
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(left.max(0.0)));
                // Keep the old version until then.
                for (shape, _) in self.textures.get(&page).into_iter().flatten() {
                    self.used.insert((page, *shape));
                }
            }
            if !seen {
                continue;
            }
            self.shown &= all;
            let rect = rect.translate(slide);
            if let Some(why) = self.failed.get(&page) {
                failure(painter, rect, page, why);
            } else if ready.is_empty() {
                painter.rect_filled(rect, 2, theme::white(0.05));
                if now - self.fitted.1 > 0.3 || self.opened.elapsed().as_secs_f32() > 1.0 {
                    // All of it has arrived once it is being decoded.
                    let percent = self.book.loaded(page).filter(|p| *p < 100);
                    theme::loading(ui, rect.intersect(stage), percent);
                }
            }
            for (texture, area) in ready {
                painter.add(theme::picture(texture, area.translate(slide), tint));
            }
        }
    }

    pub fn magnifier(&mut self, ui: &Ui, stage: Rect, settings: &Settings, center: Pos2) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        let scale = ui.pixels_per_point();
        let placed = if self.layout(settings) == Layout::Strip {
            self.strip(stage, settings, scale)
        } else {
            let spreads = self.spreads(settings);
            let Some(&spread) = spreads.iter().find(|s| s.contains(self.page)) else {
                return;
            };
            self.placed(spread, stage, settings, self.zoom, scale)
        };
        // What follows in the same strip is enlarged too.
        let below = (self.joins(true, settings) && self.is_near_end()).then(|| {
            let top = self.end_of(&placed, stage);
            let next = self.ahead.as_deref();
            next.map_or(Vec::new(), |n| n.strip_from(0, top, stage, settings, scale))
        });
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            theme::id("magnifier"),
        ));
        let ring = circle(center, LENS);
        let lens = Rect::from_center_size(center, Vec2::splat(LENS * 2.0));
        painter.circle_filled(center, LENS, Color32::from_rgb(17, 18, 22));
        let tint = tint(settings, 1.0);
        let here = placed.into_iter().map(|p| (false, p));
        let below = below.into_iter().flatten().map(|p| (true, p));
        for (is_next, Placed { page, rect }) in here.chain(below) {
            // Larger around the pointer, so that what is under it stays under it.
            let larger = Rect::from_min_max(
                center + (rect.min - center) * LENS_ZOOM,
                center + (rect.max - center) * LENS_ZOOM,
            );
            if !larger.intersects(lens) {
                continue;
            }
            let reader = match self.ahead.as_deref_mut() {
                Some(next) if is_next => next,
                _ => &mut *self,
            };
            reader.prepare(page, larger, lens, settings, scale);
            for (texture, area) in reader.ready(page, larger, settings, scale) {
                painter.add(cut(&ring, area, texture, tint));
            }
        }
        painter.circle_stroke(center, LENS + 1.0, Stroke::new(3.0, Color32::WHITE));
        painter.circle_stroke(
            center,
            LENS + 3.0,
            Stroke::new(1.0, Color32::from_black_alpha(110)),
        );
    }

    /// A small picture of some pages, for the slider.
    pub fn preview(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        spread: Spread,
        area: Rect,
        settings: &Settings,
    ) {
        let scale = ui.pixels_per_point();
        let fit = Settings {
            fit: Fit::Page,
            gap: 0.0,
            ..settings.clone()
        };
        let (sizes, total) = self.lay_out(spread, area, &fit, 1.0, scale);
        let mut left = area.center().x - total.x / 2.0;
        for (page, size) in sizes {
            let top = area.center().y - size.y / 2.0;
            let rect = Rect::from_min_size(pos2(left, top), size);
            left = rect.right();
            self.prepare(page, rect, rect, settings, scale);
            painter.rect_filled(rect, 0, theme::white(0.08));
            for (texture, area) in self.ready(page, rect, settings, scale) {
                painter.add(theme::picture(texture, area, Color32::WHITE));
            }
        }
    }
}

/// Every piece of a page and where it goes.
fn pieces(base: Shape, rect: Rect) -> impl Iterator<Item = (Shape, Rect)> {
    let row = rect.height() / base.height as f32;
    (0..base.height.div_ceil(PIECE)).map(move |piece| {
        let shape = Shape { piece, ..base };
        let rows = shape.rows();
        let area = Rect::from_min_max(
            pos2(rect.left(), rect.top() + rows.start as f32 * row),
            pos2(rect.right(), rect.top() + rows.end as f32 * row),
        );
        (shape, area)
    })
}

/// How far a page that is turned to is moved to `side`, and how strongly it is shown, `share` of the
/// way through turning. Nothing once it is over, or if pages do not move.
fn turning(turn: Turn, side: f32, share: f32) -> Option<(f32, f32)> {
    if share >= 1.0 {
        return None;
    }
    let left = (1.0 - share.max(0.0)).powi(3);
    match turn {
        Turn::None => None,
        Turn::Slide => Some((side * 120.0 * left, 1.0 - left * 0.75)),
        Turn::Fade => Some((0.0, 1.0 - left)),
    }
}

fn tint(settings: &Settings, strength: f32) -> Color32 {
    let light = settings.brightness / 100.0;
    let warm = settings.warmth / 100.0;
    let part = |less: f32| (255.0 * light * (1.0 - warm * less)) as u8;
    Color32::from_rgb(part(0.0), part(0.22), part(0.62)).gamma_multiply(strength)
}

fn failure(painter: &Painter, rect: Rect, page: usize, why: &str) {
    painter.rect(
        rect,
        2,
        Color32::from_rgb(23, 26, 34),
        Stroke::new(1.0, theme::white(0.16)),
        StrokeKind::Inside,
    );
    let words = painter.layout(
        format!("Page {}\n{why}", page + 1),
        theme::text(15.0),
        theme::SOFT,
        (rect.width() - 40.0).max(80.0),
    );
    let at = Align2::CENTER_CENTER
        .anchor_size(rect.intersect(painter.clip_rect()).center(), words.size())
        .min;
    painter.galley(at, words, theme::SOFT);
}

fn circle(center: Pos2, radius: f32) -> Vec<Pos2> {
    (0..72)
        .map(|i| center + Vec2::angled(i as f32 / 72.0 * std::f32::consts::TAU) * radius)
        .collect()
}

/// The part of a picture that lies inside a round shape.
fn cut(shape: &[Pos2], area: Rect, texture: TextureId, tint: Color32) -> Paint {
    let mut points = shape.to_vec();
    // One edge of the picture at a time; `inside` is positive on the side that stays.
    let edges: [&dyn Fn(Pos2) -> f32; 4] = [
        &|p| p.x - area.left(),
        &|p| area.right() - p.x,
        &|p| p.y - area.top(),
        &|p| area.bottom() - p.y,
    ];
    for inside in edges {
        let mut kept = Vec::new();
        for (i, &a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            let (from, to) = (inside(a), inside(b));
            if from >= 0.0 {
                kept.push(a);
            }
            if (from >= 0.0) != (to >= 0.0) {
                kept.push(a + (b - a) * (from / (from - to)));
            }
        }
        points = kept;
    }
    let mut mesh = Mesh::with_texture(texture);
    for (i, &pos) in points.iter().enumerate() {
        mesh.vertices.push(Vertex {
            pos,
            uv: ((pos - area.min) / area.size()).to_pos2(),
            color: tint,
        });
        if i >= 2 {
            mesh.add_triangle(0, i as u32 - 1, i as u32);
        }
    }
    Paint::mesh(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_turns_as_chosen() {
        // Just turned, forwards to the right.
        assert_eq!(turning(Turn::None, 1.0, 0.0), None);
        assert_eq!(turning(Turn::Slide, 1.0, 0.0), Some((120.0, 0.25)));
        assert_eq!(turning(Turn::Slide, -1.0, 0.0), Some((-120.0, 0.25)));
        assert_eq!(turning(Turn::Fade, 1.0, 0.0), Some((0.0, 0.0)));
        // Half way, and over.
        let (slide, strength) = turning(Turn::Fade, 1.0, 0.5).unwrap();
        assert!(slide == 0.0 && strength > 0.5 && strength < 1.0);
        assert_eq!(turning(Turn::Slide, 1.0, 1.0), None);
    }

    #[test]
    fn a_circle_is_cut_at_the_edge_of_a_page() {
        let ring = circle(pos2(100.0, 100.0), 50.0);
        let page = Rect::from_min_max(pos2(100.0, 0.0), pos2(300.0, 400.0));
        let Paint::Mesh(mesh) = cut(&ring, page, TextureId::default(), Color32::WHITE) else {
            panic!("not a mesh");
        };
        assert!(mesh.vertices.len() > 30);
        for v in &mesh.vertices {
            assert!((99.9..=150.1).contains(&v.pos.x));
            assert!((v.uv.x - (v.pos.x - 100.0) / 200.0).abs() < 1e-3);
        }
        let away = page.translate(vec2(500.0, 0.0));
        let Paint::Mesh(mesh) = cut(&ring, away, TextureId::default(), Color32::WHITE) else {
            panic!("not a mesh");
        };
        assert!(mesh.is_empty());
    }

    #[test]
    fn pieces_cover_the_page_exactly() {
        let base = Shape {
            width: 10,
            height: PIECE * 2 + 5,
            piece: 0,
            crop: false,
            scaling: crate::picture::Scaling::Sharp,
        };
        let rect = Rect::from_min_size(pos2(5.0, 7.0), vec2(10.0, 900.0));
        let all: Vec<_> = pieces(base, rect).collect();
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].0.rows().len(), 5);
        assert!((all[2].1.bottom() - rect.bottom()).abs() < 0.01);
        assert_eq!(all[0].1.bottom(), all[1].1.top());
    }
}
