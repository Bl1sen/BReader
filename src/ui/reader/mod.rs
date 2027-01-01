//! One open book. `stage` places and paints the pages, `bars` holds the controls around them.

mod bars;
mod guide;
mod join;
mod stage;

use super::{
    Toast,
    controls::{self, Action},
};
use crate::{
    book::{Book, Direction},
    crop::Area,
    loader::{Job, Loader, Looked, News, Shape},
    pairing::{self, Spread},
    picture::Scaling,
    store::{Layout, Progress, Settings, Sitting},
};
use eframe::egui::{
    Context, Event, MouseWheelUnit, PointerButton, Pos2, Rect, Sense, TextureHandle,
    TextureOptions, Ui, Vec2, pos2, vec2,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Enough pages to tell a webtoon from a manga without waiting for the whole book.
const ENOUGH: usize = 12;
/// Room for the bars above and below the pages.
const BARS: f32 = 84.0;
const PANEL: f32 = 292.0;
/// Without any movement for longer than this, nobody is reading.
const LONGEST_PAGE: Duration = Duration::from_secs(120);
const SHORTEST: Duration = Duration::from_secs(5);
const SAVE_SITTING: Duration = Duration::from_secs(30);
/// This many pages before the end, the next book is opened and its first pages are made.
const NEAR: usize = 5;
const SECOND: Duration = Duration::from_secs(1);

pub enum Wish {
    Stay,
    Close,
    /// Opens the book after this one, for `get_ready`.
    Ahead(PathBuf),
    /// Something for the window around it.
    Do(Action),
}

/// What was pressed in this frame, and the sticks of a controller.
pub struct Input<'a> {
    pub actions: &'a [Action],
    pub left: Vec2,
    pub right: Vec2,
    /// A card lies over the book.
    pub asleep: bool,
}

/// Which end of a spread to show first, when it does not fit on the screen.
#[derive(Clone, Copy, PartialEq)]
enum Arrive {
    Start,
    End,
}

/// Whether the next book was asked for.
#[derive(Clone, Copy, PartialEq)]
enum Asked {
    No,
    Waiting,
    Failed,
}

/// The book to read after this one.
pub struct Next {
    pub path: PathBuf,
    pub name: String,
}

impl Next {
    pub fn file(path: PathBuf) -> Self {
        let name = path.file_stem().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        Self { path, name }
    }
}

/// Whom the display options are kept for, and what the user asks about that.
#[derive(Default)]
pub struct Keep {
    /// "this series", or "the category Night", while they are kept.
    pub by: Option<String>,
    /// The book is in a series, so they can be kept for it.
    pub series: bool,
    /// Categories its series is in, by place and name.
    pub categories: Vec<(usize, String)>,
    pub asked: Option<KeepAsk>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeepAsk {
    Series,
    Category(usize),
    Stop,
}

pub struct Reader {
    pub book: Arc<Book>,
    /// Set before it is shown.
    pub keep: Keep,
    next: Option<Next>,
    loader: Loader,
    progress: Progress,
    changed: Option<Instant>,
    opened: Instant,

    sizes: Vec<Option<(u32, u32)>>,
    measured: usize,
    all_measured: bool,
    webtoon: bool,
    looked: HashMap<usize, Looked>,
    failed: HashMap<usize, String>,
    textures: HashMap<usize, Vec<(Shape, TextureHandle)>>,
    /// What this frame painted or asked for. Everything else is let go.
    used: HashSet<(usize, Shape)>,
    wants: Vec<Job>,
    backdrop: Option<TextureHandle>,
    accent: Option<[u8; 3]>,

    sitting: Sitting,
    /// When the time was last counted, and whether the window was in front then.
    counted: (Instant, bool),
    sitting_saved: Duration,

    /// The page at the top or on the first side, and how far down it the window begins.
    page: usize,
    within: f32,
    zoom: f32,
    scroll: Vec2,
    /// How far the current spread can be scrolled.
    room: Vec2,
    arrive: Option<Arrive>,
    /// Scrolling still to be done, smoothly.
    glide: f32,
    wheel: f32,
    guide: guide::Guide,
    /// When the page was turned and to which side, for the short slide.
    turned: Option<(f64, f32)>,
    /// How the pages were last fitted, and since when.
    fitted: ([i32; 4], f64),
    /// Whether everything on screen is sharp.
    shown: bool,

    controls: bool,
    panel: bool,
    lens: bool,
    /// Where a controller moved the magnifier to.
    lens_at: Option<Pos2>,
    /// The stick has turned a page and is still held to the side.
    flicked: bool,
    auto: bool,
    /// Since when the end of a strip is in the window.
    bottom: Option<f64>,
    /// The next book, ready to be read on into, and the one just read.
    ahead: Option<Box<Reader>>,
    behind: Option<Box<Reader>>,
    asked: Asked,
    /// The next book follows as soon as it is there.
    leaving: bool,
    /// It has no layout of its own, so it takes that of the book before it.
    follows: bool,
    /// Left behind for good, but perhaps not stored yet.
    done: Vec<Reader>,
    /// The card at the end of the book is open.
    end: bool,
}

impl Reader {
    pub fn new(book: Book, next: Option<Next>, mut progress: Progress, ctx: &Context) -> Self {
        let book = Arc::new(book);
        let count = book.len();
        if progress.finished {
            // Reading it again.
            progress.finished = false;
            progress.page = 0;
            progress.within = 0.0;
        }
        if let Some(start) = book.start {
            progress.page = start;
            progress.within = 0.0;
        }
        progress.title.clone_from(&book.title);
        progress.pages = count;
        let page = progress.page.min(count - 1);
        let ctx = ctx.clone();
        Self {
            loader: Loader::new(book.clone(), move || ctx.request_repaint()),
            next,
            page,
            within: progress.within.clamp(0.0, 1.0),
            progress,
            // Opening a book already makes it the one read last.
            changed: Some(Instant::now()),
            opened: Instant::now(),
            sizes: vec![None; count],
            measured: 0,
            all_measured: false,
            webtoon: false,
            looked: HashMap::new(),
            failed: HashMap::new(),
            textures: HashMap::new(),
            used: HashSet::new(),
            wants: Vec::new(),
            backdrop: None,
            accent: None,
            sitting: Sitting {
                started_at: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |t| t.as_millis() as i64),
                time: Duration::ZERO,
                pages: 0,
            },
            counted: (Instant::now(), true),
            sitting_saved: Duration::ZERO,
            zoom: 1.0,
            scroll: Vec2::ZERO,
            room: Vec2::ZERO,
            arrive: Some(Arrive::Start),
            glide: 0.0,
            wheel: 0.0,
            guide: guide::Guide::default(),
            turned: None,
            fitted: ([0; 4], 0.0),
            shown: false,
            controls: true,
            panel: false,
            lens: false,
            lens_at: None,
            flicked: false,
            auto: false,
            bottom: None,
            ahead: None,
            behind: None,
            keep: Keep::default(),
            asked: Asked::No,
            leaving: false,
            follows: false,
            done: Vec::new(),
            end: false,
            book,
        }
    }

    pub fn page(&self) -> usize {
        self.page
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// The progress to save, once it has been left alone for a moment.
    pub fn unsaved(&mut self, after: Duration) -> Option<Progress> {
        self.changed.take_if(|at| at.elapsed() >= after)?;
        Some(self.progress.clone())
    }

    /// The colour that goes with the cover.
    pub fn accent(&self) -> Option<[u8; 3]> {
        self.accent
    }

    /// This sitting, if there is more of it than was saved. Just looking in does not count.
    pub fn unsaved_sitting(&mut self, now: bool) -> Option<Sitting> {
        let new = self.sitting.time - self.sitting_saved;
        if self.sitting.time < SHORTEST || new < if now { SECOND } else { SAVE_SITTING } {
            return None;
        }
        self.sitting_saved = self.sitting.time;
        Some(self.sitting.clone())
    }

    /// The window is only drawn when something happens, so the time since then was spent on a page.
    fn count_time(&mut self, focused: bool) {
        let (since, was_focused) = self.counted;
        if was_focused {
            self.sitting.time += since.elapsed().min(LONGEST_PAGE);
        }
        self.counted = (Instant::now(), focused);
    }

    pub fn has_controls(&self) -> bool {
        self.controls
    }

    /// Uses as little memory as possible while another tab is shown.
    pub fn rest(&mut self) {
        self.loader.rest();
        self.textures.clear();
        self.shown = false;
        self.auto = false;
        // The time until it is shown again was not spent reading it.
        self.counted.1 = false;
        for other in self.neighbours() {
            other.rest();
        }
    }

    pub fn finish(mut self) {
        let others = [self.ahead.take(), self.behind.take()];
        for other in others.into_iter().flatten() {
            other.finish();
        }
        self.loader.finish();
    }

    fn layout(&self, settings: &Settings) -> Layout {
        match self.progress.layout {
            Some(layout) => layout,
            None if settings.spot_webtoons && self.webtoon => Layout::Strip,
            None => settings.layout,
        }
    }

    /// Whether the pages go from right to left.
    fn backwards(&self, settings: &Settings) -> bool {
        let direction = self
            .progress
            .direction
            .or(self.book.direction)
            .unwrap_or(settings.direction);
        direction == Direction::RightToLeft && self.layout(settings) != Layout::Strip
    }

    fn wide(&self) -> Vec<bool> {
        self.sizes
            .iter()
            .map(|size| size.is_some_and(pairing::is_wide))
            .collect()
    }

    fn spreads(&self, settings: &Settings) -> Vec<Spread> {
        match self.layout(settings) {
            Layout::Double => pairing::double(&self.wide(), &self.progress.fixes),
            _ => pairing::single(self.book.len()),
        }
    }

    /// The part of a page that is shown, in its own pixels.
    fn part(&self, page: usize, settings: &Settings) -> Vec2 {
        if settings.crop
            && let Some(Looked { content, .. }) = self.looked.get(&page)
        {
            let Area { width, height, .. } = *content;
            return vec2(width as f32, height as f32);
        }
        // Pages not measured yet are probably like the others.
        self.sizes[page]
            .or_else(|| self.sizes.iter().flatten().next().copied())
            .map_or(vec2(1000.0, 1420.0), |(w, h)| vec2(w as f32, h as f32))
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        settings: &mut Settings,
        toast: &mut Toast,
        input: &Input<'_>,
    ) -> Wish {
        let ctx = ui.ctx().clone();
        self.collect(&ctx, settings);
        self.count_time(ctx.input(|i| i.focused));
        self.used.clear();
        self.wants.clear();
        self.meet_neighbours(&ctx, settings);
        let window = ui.max_rect();
        let mut wish = Wish::Stay;
        let mut actions = input.actions.to_vec();

        self.backdrop(ui, window, settings);
        let stage = self.stage(window);
        let touch = ui.interact(window, ui.scope_id().with("stage"), Sense::click_and_drag());
        if !input.asleep && !self.end {
            actions.extend(self.mouse(&touch, stage, &ctx, settings));
            actions.extend(self.sticks(input, stage, &ctx, settings));
        }
        for action in actions {
            if let Some(new) = self.act(action, window, &ctx, settings, toast) {
                wish = new;
            }
        }
        // For slow archives and drives: do not pair pages before knowing which are wide.
        if self.all_measured || self.opened.elapsed() > Duration::from_millis(500) {
            self.pages(ui, stage, settings);
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.controls
            && let Some(action) = self.bars(ui, window, settings)
            && let Some(new) = self.act(action, window, &ctx, settings, toast)
        {
            wish = new;
        }
        if let Some(new) = self.cards(ui, window, settings) {
            wish = new;
        }
        // The mouse takes the magnifier back from the controller as soon as it moves.
        if ctx.input(|i| i.pointer.is_moving()) {
            self.lens_at = None;
        }
        let pointer = ctx
            .input(|i| i.pointer.hover_pos())
            .filter(|_| touch.hovered());
        if self.lens
            && let Some(at) = self.lens_at.or(pointer)
        {
            self.magnifier(ui, stage, settings, at);
        }
        if matches!(wish, Wish::Stay)
            && let Some(path) = self.ask(settings)
        {
            wish = Wish::Ahead(path);
        }
        self.remember(settings);
        self.let_go();
        self.loader.want(self.wants.clone());
        for other in self.neighbours() {
            other.let_go();
            if other.used.is_empty() && other.wants.is_empty() {
                other.loader.rest();
            } else {
                other.loader.want(other.wants.clone());
            }
        }
        wish
    }

    fn stage(&self, window: Rect) -> Rect {
        let mut stage = window;
        if self.controls {
            stage = stage.shrink2(vec2(0.0, BARS));
            if self.panel && window.width() > 900.0 {
                stage.max.x -= PANEL + 36.0;
            }
        }
        stage
    }

    fn collect(&mut self, ctx: &Context, settings: &Settings) {
        while let Some(news) = self.loader.news() {
            match news {
                News::Size(page, size) => {
                    self.sizes[page] = size;
                    self.measured = page + 1;
                }
                News::AllSizes => self.all_measured = true,
                News::Looked(page, looked) => {
                    self.sizes[page] = Some(looked.size);
                    self.looked.insert(page, looked);
                }
                News::Drawn(page, shape, image) => {
                    let options = if shape.scaling == Scaling::Pixels {
                        TextureOptions::NEAREST
                    } else {
                        TextureOptions::LINEAR
                    };
                    let texture = ctx.load_texture("page", image, options);
                    let textures = self.textures.entry(page).or_default();
                    textures.retain(|(old, _)| *old != shape);
                    textures.push((shape, texture));
                }
                News::Backdrop(image, accent) => {
                    self.accent = accent;
                    self.backdrop =
                        Some(ctx.load_texture("backdrop", image, TextureOptions::LINEAR));
                }
                News::Failed(page, why) => {
                    self.failed.insert(page, why);
                }
            }
        }
        if !self.webtoon && (self.all_measured || self.measured >= ENOUGH) {
            let known: Vec<_> = self.sizes.iter().flatten().copied().collect();
            self.webtoon = settings.spot_webtoons && pairing::looks_like_webtoon(&known);
        }
    }

    /// Drops pictures that were neither painted nor asked for.
    fn let_go(&mut self) {
        let used = &self.used;
        let waiting: HashSet<usize> = self.wants.iter().map(|job| job.page()).collect();
        self.textures.retain(|page, all| {
            // While a sharp one is on its way, an older one stands in for it.
            if !waiting.contains(page) || !used.iter().any(|(p, _)| p == page) {
                all.retain(|(shape, _)| used.contains(&(*page, *shape)));
            }
            !all.is_empty()
        });
    }

    fn remember(&mut self, settings: &Settings) {
        let within = if self.layout(settings) == Layout::Strip {
            self.within
        } else {
            0.0
        };
        let now = (self.page, within);
        if (self.progress.page, self.progress.within) != now {
            // Jumps with the slider are not reading.
            let on = self.page.saturating_sub(self.progress.page);
            if on <= 2 {
                self.sitting.pages += on;
            }
            (self.progress.page, self.progress.within) = now;
            self.touch();
        }
    }

    fn touch(&mut self) {
        self.changed = Some(Instant::now());
    }

    fn act(
        &mut self,
        action: Action,
        window: Rect,
        ctx: &Context,
        settings: &mut Settings,
        toast: &mut Toast,
    ) -> Option<Wish> {
        let layout = self.layout(settings);
        let view = self.stage(window).height();
        if action.is_general() && action != Action::Back {
            return Some(Wish::Do(action));
        }
        if self.end {
            match action {
                Action::Next if self.next.is_some() => {
                    self.go_on(ctx, settings);
                }
                Action::Back
                | Action::Left
                | Action::Right
                | Action::Up
                | Action::Previous
                | Action::First => {
                    self.end = false;
                }
                _ => {}
            }
            if action != Action::First {
                return None;
            }
        }
        match action {
            Action::Left | Action::Right => {
                let forward = (action == Action::Right) != self.backwards(settings);
                self.step(forward, view, ctx, settings);
            }
            Action::Up | Action::Down => {
                let down = action == Action::Down;
                if layout == Layout::Strip || self.can_scroll(down, settings) {
                    if down && self.bottom.is_some() {
                        self.leave(ctx, settings);
                    }
                    self.glide += if down { 140.0 } else { -140.0 };
                } else {
                    self.step(down, view, ctx, settings);
                }
            }
            Action::Next => {
                if layout != Layout::Strip && self.can_scroll(true, settings) {
                    self.glide += view * 0.85;
                } else {
                    self.step(true, view, ctx, settings);
                }
            }
            Action::Previous => {
                if layout != Layout::Strip && self.can_scroll(false, settings) {
                    self.glide -= view * 0.85;
                } else {
                    self.step(false, view, ctx, settings);
                }
            }
            Action::First => self.go(0),
            Action::Last => {
                self.go(self.book.len() - 1);
                if layout == Layout::Strip {
                    // Its last window full, not the top of its last page.
                    self.within = 1.0;
                    self.arrive = Some(Arrive::End);
                }
            }
            Action::Shift if layout == Layout::Double => {
                let wide = self.wide();
                let spreads = pairing::double(&wide, &self.progress.fixes);
                let here = spreads.iter().find(|s| s.contains(self.page)).copied()?;
                if pairing::shift(&wide, &mut self.progress.fixes, here) {
                    self.page = here.first;
                    self.touch();
                    toast.say(if self.progress.fixes.is_empty() {
                        "Pairs back to normal."
                    } else {
                        "Pairs shifted from this page on. Remembered for this chapter."
                    });
                } else {
                    toast.say("This page has no neighbour to pair with.");
                }
            }
            Action::Shift => toast.say("Page pairs only matter with two pages side by side."),
            Action::Layout => {
                let next = match layout {
                    Layout::Single => Layout::Double,
                    Layout::Double => Layout::Strip,
                    Layout::Strip => Layout::Single,
                };
                self.set_layout(next, settings);
            }
            Action::Guide if layout == Layout::Strip => {
                toast.say("Panel by panel works on pages, not on webtoons.");
            }
            Action::Guide => {
                settings.guided = !settings.guided;
                self.go(self.page);
            }
            Action::Crop => settings.crop = !settings.crop,
            Action::Lens => self.lens = !self.lens,
            Action::Scroll if layout == Layout::Strip => self.auto = !self.auto,
            Action::Scroll => toast.say("Auto-scroll works in the webtoon layout."),
            Action::Panel => {
                self.panel = !(self.panel && self.controls);
                self.controls = true;
            }
            Action::Hide => self.controls = !self.controls,
            Action::Back => {
                if self.lens {
                    self.lens = false;
                } else if !self.controls {
                    self.controls = true;
                } else {
                    return Some(Wish::Close);
                }
            }
            // Done above.
            _ => {}
        }
        None
    }

    fn set_layout(&mut self, layout: Layout, settings: &mut Settings) {
        self.progress.layout = Some(layout);
        // A strip is right for this book, not for every manga after it.
        if layout != Layout::Strip && !self.webtoon {
            settings.layout = layout;
        }
        self.auto = false;
        self.go(self.page);
        self.touch();
    }

    fn set_direction(&mut self, direction: Direction, settings: &mut Settings) {
        self.progress.direction = Some(direction);
        settings.direction = direction;
        self.arrive = Some(Arrive::Start);
        self.touch();
    }

    pub fn go(&mut self, page: usize) {
        self.page = page.min(self.book.len() - 1);
        self.leaving = false;
        self.bottom = None;
        self.within = 0.0;
        self.zoom = 1.0;
        self.glide = 0.0;
        self.arrive = Some(Arrive::Start);
    }

    /// Never from panel to panel, because there the view follows the panels.
    fn can_scroll(&self, down: bool, settings: &Settings) -> bool {
        if self.is_guided(settings) {
            return false;
        }
        let to = self.scroll.y + self.glide;
        if down {
            to < self.room.y - 1.0
        } else {
            to > 1.0
        }
    }

    /// One spread on or back, or most of a window in a strip.
    fn step(&mut self, forward: bool, view: f32, ctx: &Context, settings: &Settings) {
        if !forward {
            self.leaving = false;
        }
        if self.layout(settings) == Layout::Strip {
            if forward && self.bottom.is_some() {
                self.leave(ctx, settings);
            } else {
                self.glide += view * if forward { 0.75 } else { -0.75 };
            }
            return;
        }
        if self.next_panel(forward, settings) {
            return;
        }
        let spreads = self.spreads(settings);
        let here = spreads
            .iter()
            .position(|s| s.contains(self.page))
            .unwrap_or_default();
        let there = if forward {
            here + 1
        } else {
            let Some(there) = here.checked_sub(1) else {
                if settings.carry_on && self.turn(false, ctx, settings) {
                    self.arrive = Some(Arrive::End);
                    self.slide(false, ctx, settings);
                }
                return;
            };
            there
        };
        let Some(spread) = spreads.get(there) else {
            self.leave(ctx, settings);
            return;
        };
        self.go(spread.first);
        if !forward {
            self.arrive = Some(Arrive::End);
        }
        self.slide(forward, ctx, settings);
    }

    fn slide(&mut self, forward: bool, ctx: &Context, settings: &Settings) {
        let side = if forward != self.backwards(settings) {
            1.0
        } else {
            -1.0
        };
        // Held down, pages go by too fast to be shown turning.
        let held = ctx.input(|i| {
            let held = |e: &eframe::egui::Event| {
                matches!(e, eframe::egui::Event::Key { repeat: true, .. })
            };
            i.events.iter().any(held)
        });
        self.turned = (!held).then(|| (ctx.input(|i| i.time), side));
    }

    fn mouse(
        &mut self,
        touch: &eframe::egui::Response,
        stage: Rect,
        ctx: &Context,
        settings: &mut Settings,
    ) -> Vec<Action> {
        let strip = self.layout(settings) == Layout::Strip;
        let actions = [
            PointerButton::Secondary,
            PointerButton::Middle,
            PointerButton::Extra1,
            PointerButton::Extra2,
        ]
        .into_iter()
        .filter(|&button| touch.clicked_by(button))
        .filter_map(|button| controls::of_mouse(settings, button))
        .collect();
        if touch.clicked_by(PointerButton::Primary)
            && let Some(at) = touch.interact_pointer_pos()
        {
            let share = (at.x - stage.left()) / stage.width();
            if strip || (0.36..=0.64).contains(&share) {
                self.controls = !self.controls;
            } else {
                let forward = (share > 0.5) != self.backwards(settings);
                self.step(forward, stage.height(), ctx, settings);
            }
        }
        if touch.dragged_by(PointerButton::Primary) {
            self.auto = false;
            self.glide = 0.0;
            if strip {
                let by = -touch.drag_delta().y;
                self.scroll_strip(by, stage, ctx, settings);
            } else {
                self.scroll -= touch.drag_delta();
            }
        }
        if !touch.hovered() {
            return actions;
        }
        let (zoom, moved, notches, at) = ctx.input(|i| {
            let notches: f32 = i
                .events
                .iter()
                .map(|event| match event {
                    Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if !modifiers.ctrl && !modifiers.command => match unit {
                        MouseWheelUnit::Point => delta.y / 60.0,
                        _ => delta.y,
                    },
                    _ => 0.0,
                })
                .sum();
            (
                i.zoom_delta(),
                i.smooth_scroll_delta(),
                notches,
                i.pointer.hover_pos(),
            )
        });
        if zoom != 1.0 {
            if strip {
                settings.strip_width = (settings.strip_width * zoom).clamp(20.0, 100.0);
            } else {
                let old = self.zoom;
                self.zoom = (old * zoom).clamp(0.25, 8.0);
                // Keep what is under the pointer where it is.
                let at = at.unwrap_or(stage.center()) - stage.min;
                self.scroll = (self.scroll + at) * (self.zoom / old) - at;
            }
            return actions;
        }
        if strip {
            if moved.y != 0.0 {
                self.glide = 0.0;
                self.scroll_strip(-moved.y, stage, ctx, settings);
            }
            return actions;
        }
        let down = notches < 0.0;
        if notches != 0.0 && !self.can_scroll(down, settings) {
            // A change of direction begins to count again.
            if (self.wheel < 0.0) != down {
                self.wheel = 0.0;
            }
            self.wheel += notches;
            if self.wheel.abs() >= 0.99 {
                self.wheel = 0.0;
                self.step(down, stage.height(), ctx, settings);
                return actions;
            }
        }
        self.scroll -= moved;
        actions
    }

    /// Both sticks move the magnifier or scroll. Where nothing scrolls, the left one turns pages.
    fn sticks(
        &mut self,
        input: &Input<'_>,
        stage: Rect,
        ctx: &Context,
        settings: &Settings,
    ) -> Option<Action> {
        let push = if input.left.length() > input.right.length() {
            input.left
        } else {
            input.right
        };
        if input.left.x.abs() < 0.3 {
            self.flicked = false;
        }
        if push == Vec2::ZERO {
            return None;
        }
        ctx.request_repaint();
        // Slow near the middle, for small movements.
        let by = push * push.length() * ctx.input(|i| i.stable_dt.min(0.1));
        if self.lens {
            let at = self.lens_at.unwrap_or(stage.center()) + by * 900.0;
            self.lens_at = Some(at.clamp(stage.min, stage.max));
            return None;
        }
        self.glide = 0.0;
        if self.layout(settings) == Layout::Strip {
            self.auto = false;
            self.scroll_strip(by.y * 2200.0, stage, ctx, settings);
            return None;
        }
        self.scroll += by * 1800.0;
        if (self.room.x < 1.0 || self.is_guided(settings))
            && input.left.x.abs() > 0.7
            && !self.flicked
        {
            // Once for each push.
            self.flicked = true;
            return Some(if input.left.x < 0.0 {
                Action::Left
            } else {
                Action::Right
            });
        }
        None
    }

    /// Moves a strip by this many points.
    fn scroll_strip(&mut self, by: f32, stage: Rect, ctx: &Context, settings: &Settings) {
        let width = self.strip_width(stage, settings);
        let count = self.book.len();
        let height = |this: &Self, page: usize| {
            let part = this.part(page, settings);
            width * part.y / part.x
        };
        let mut page = self.page;
        let mut y = self.within * height(self, page) + by;
        while y < 0.0 && page > 0 {
            page -= 1;
            y += height(self, page);
        }
        if y < 0.0 && by < 0.0 && self.joins(false, settings) && self.turn(false, ctx, settings) {
            // Its end is where this one begins.
            self.within = 1.0;
            self.scroll_strip(y, stage, ctx, settings);
            return;
        }
        // At the end, unless the next book goes on there.
        let open = self.joins(true, settings) && self.arrive != Some(Arrive::End);
        // Not past the end: the last page stays at the bottom of the window.
        let mut below = -y;
        let mut last = page;
        // The height of a page is a guess until it has been looked at.
        let mut known = true;
        while below < stage.height() && last < count {
            known &= last < self.measured
                || self.sizes[last].is_some()
                || self.failed.contains_key(&last);
            below += height(self, last);
            last += 1;
        }
        // Rounding must not move it away from the end.
        let at_end = last == count && below <= stage.height() + 0.5;
        if at_end && !open {
            y -= stage.height() - below;
            self.glide = 0.0;
        }
        while y < 0.0 && page > 0 {
            page -= 1;
            y += height(self, page);
        }
        while y >= height(self, page) && page + 1 < count {
            y -= height(self, page);
            page += 1;
        }
        let over = y - height(self, page);
        if over >= 0.0 && open && self.turn(true, ctx, settings) {
            self.scroll_strip(over, stage, ctx, settings);
            return;
        }
        let y = y.max(0.0);
        self.within = y / height(self, page);
        self.page = page;
        if at_end && known {
            self.finished();
        }
        if at_end && known && !open {
            self.bottom = self.bottom.or(Some(ctx.input(|i| i.time)));
            if by > 0.0 && self.asked == Asked::Failed {
                // Another try, as scrolling on is all one would do here.
                self.leave(ctx, settings);
            }
        } else {
            self.bottom = None;
            self.leaving = false;
        }
    }

    fn finished(&mut self) {
        if !self.progress.finished {
            self.progress.finished = true;
            self.touch();
        }
    }

    fn strip_width(&self, stage: Rect, settings: &Settings) -> f32 {
        (stage.width() * settings.strip_width / 100.0)
            .max(300.0)
            .min(stage.width())
    }

    /// The page to name in a strip: the one a little above the middle of the window.
    fn page_in_view(&self, stage: Rect, settings: &Settings) -> usize {
        let width = self.strip_width(stage, settings);
        let height = |page| {
            let part = self.part(page, settings);
            width * part.y / part.x
        };
        let mut y = height(self.page) * (1.0 - self.within);
        let mut page = self.page;
        while y < stage.height() * 0.4 && page + 1 < self.book.len() {
            page += 1;
            y += height(page);
        }
        page
    }
}

/// The part of `window` where a card of this size is in the middle.
fn centered(window: Rect, size: Vec2) -> Rect {
    let size = size.min(window.size() - vec2(24.0, 24.0));
    let at = window.center() - size / 2.0;
    Rect::from_min_size(pos2(at.x.round(), at.y.round()), size)
}
