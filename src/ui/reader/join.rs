//! Reading on from one book into the next as if they were one.

use super::{Asked, NEAR, Reader};
use crate::store::{Layout, Settings};
use eframe::egui::Context;
use std::{path::PathBuf, time::Instant};

impl Reader {
    /// The books before and after this one that are open.
    pub(super) fn neighbours(&mut self) -> impl Iterator<Item = &mut Self> {
        let all = [self.ahead.as_deref_mut(), self.behind.as_deref_mut()];
        all.into_iter().flatten()
    }

    /// This book and all that hang on it, for storing what was read.
    pub fn each(&mut self, work: &mut dyn FnMut(&mut Self)) {
        work(self);
        for other in self.neighbours() {
            other.each(work);
        }
        for mut other in std::mem::take(&mut self.done) {
            work(&mut other);
        }
    }

    /// The book of this name that waits for the one after it.
    pub fn waiting(&mut self, id: &str) -> Option<&mut Self> {
        if self.asked == Asked::Waiting && self.book.id == id {
            return Some(self);
        }
        self.neighbours().find_map(|other| other.waiting(id))
    }

    /// Whether the window has nothing to show before the next book is there.
    pub fn is_leaving(&self) -> bool {
        self.leaving
    }

    /// Takes the book that was asked for with `Wish::Ahead`.
    pub fn get_ready(&mut self, mut next: Self, settings: &Settings) {
        next.changed = None;
        next.follows = next.progress.layout.is_none();
        if settings.carry_on {
            // The page after the last one is the first one.
            next.go(0);
            next.progress.page = 0;
            next.progress.within = 0.0;
        }
        self.asked = Asked::No;
        self.ahead = Some(Box::new(next));
    }

    /// The next book could not be opened. Returns whether that has to be said.
    pub fn stay(&mut self) -> bool {
        self.asked = Asked::Failed;
        if !std::mem::take(&mut self.leaving) {
            return false;
        }
        self.auto = false;
        self.end = true;
        true
    }

    /// The book to open now, so that it is ready at the end of this one.
    pub(super) fn ask(&mut self, settings: &Settings) -> Option<PathBuf> {
        let soon = settings.carry_on
            && self.asked == Asked::No
            && (self.is_near_end() || self.all_measured && self.page * 2 >= self.book.len());
        if self.ahead.is_some() || self.asked == Asked::Waiting || !(soon || self.leaving) {
            return None;
        }
        let path = self.next.as_ref()?.path.clone();
        self.asked = Asked::Waiting;
        Some(path)
    }

    pub(super) fn is_near_end(&self) -> bool {
        self.page + NEAR >= self.book.len()
    }

    /// At the end of the book: on to the next one, or the card that offers it.
    pub(super) fn leave(&mut self, ctx: &Context, settings: &Settings) {
        if settings.carry_on && self.next.is_some() {
            self.go_on(ctx, settings);
        } else {
            self.auto = false;
            self.end = true;
        }
    }

    /// Into the next book, at once or as soon as it is there.
    pub(super) fn go_on(&mut self, ctx: &Context, settings: &Settings) {
        self.end = false;
        self.leaving = true;
        if self.ahead.is_some() && self.turn(true, ctx, settings) {
            self.slide(true, ctx, settings);
        }
    }

    /// Whether the strip of the next book, or of the last one, goes on where this one ends.
    pub(super) fn joins(&self, forward: bool, settings: &Settings) -> bool {
        let other = if forward { &self.ahead } else { &self.behind };
        let strip = |reader: &Self| reader.layout(settings) == Layout::Strip;
        settings.carry_on && strip(self) && other.as_deref().is_some_and(strip)
    }

    /// Before each frame: what arrived for the neighbours, and how they are to look.
    pub(super) fn meet_neighbours(&mut self, ctx: &Context, settings: &Settings) {
        if let Some(next) = &mut self.ahead {
            next.webtoon |= self.webtoon;
            if next.follows {
                next.progress.layout = self.progress.layout;
                next.progress.direction = self.progress.direction;
            }
        }
        if let Some(last) = &mut self.behind
            && self.follows
        {
            last.progress.layout = self.progress.layout;
            last.progress.direction = self.progress.direction;
        }
        let controls = self.controls;
        for other in self.neighbours() {
            other.controls = controls;
            other.collect(ctx, settings);
            other.used.clear();
            other.wants.clear();
        }
        if self.leaving && self.ahead.is_some() {
            self.leaving = false;
            if !self.joins(true, settings) {
                self.go_on(ctx, settings);
            } else if !self.auto {
                self.glide += self.fitted.0[1] as f32 * 0.75;
            }
        }
    }

    /// Changes places with the next book, or with the last one. Returns whether there was one.
    pub(super) fn turn(&mut self, forward: bool, ctx: &Context, settings: &Settings) -> bool {
        let place = if forward {
            &mut self.ahead
        } else {
            &mut self.behind
        };
        let Some(mut other) = place.take() else {
            return false;
        };
        if forward {
            self.page = self.book.len() - 1;
            self.finished();
        } else {
            self.page = 0;
            self.within = 0.0;
        }
        self.remember(settings);
        self.leaving = false;
        self.count_time(false);
        std::mem::swap(self, &mut other);

        self.go(if forward { 0 } else { self.book.len() - 1 });
        self.glide = other.glide;
        self.auto = other.auto;
        self.controls = other.controls;
        self.panel = other.panel;
        self.lens = other.lens;
        self.lens_at = other.lens_at;
        self.flicked = other.flicked;
        self.wheel = other.wheel;
        self.fitted = other.fitted;
        self.end = false;
        if other.backdrop.is_some() {
            // The colours around the pages do not change in the middle of reading.
            self.backdrop.clone_from(&other.backdrop);
            self.accent = other.accent;
        }
        self.counted = (Instant::now(), true);
        self.touch();
        if forward {
            self.done.append(&mut other.done);
            self.done.extend(other.behind.take().map(|last| *last));
            self.behind = Some(other);
        } else {
            self.ahead = Some(other);
        }
        ctx.request_repaint();
        true
    }
}
