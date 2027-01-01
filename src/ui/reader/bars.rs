//! The bars, the display options, and the cards that open over the pages.

use super::{PANEL, Reader, Wish, centered};
use crate::{
    book::Direction,
    pairing::Spread,
    picture::Scaling,
    store::{Behind, Fit, Layout, Settings, Turn},
    ui::{
        controls::{Action, hint},
        icons,
        theme::{self, Room},
    },
};
use eframe::egui::{
    self, Align, Align2, Color32, Order, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2,
};

type Layouting = egui::Layout;

impl Reader {
    /// Returns what was asked for with a button.
    pub fn bars(&mut self, ui: &mut Ui, window: Rect, settings: &mut Settings) -> Option<Action> {
        let mut wish = None;
        let top = Rect::from_min_max(
            window.min + vec2(18.0, 18.0),
            pos2(window.right() - 18.0, window.top() + 74.0),
        );
        self.top_bar(ui, top, settings, &mut wish);
        let bottom = Rect::from_min_max(
            pos2(window.left() + 18.0, window.bottom() - 74.0),
            window.max - vec2(18.0, 18.0),
        );
        self.bottom_bar(ui, bottom, settings, &mut wish);
        if self.panel {
            let area = Rect::from_min_max(
                pos2(window.right() - 18.0 - PANEL, window.top() + 86.0),
                pos2(window.right() - 18.0, window.bottom() - 86.0),
            );
            self.options(ui, area, settings, &mut wish);
        }
        wish
    }

    fn top_bar(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        settings: &mut Settings,
        wish: &mut Option<Action>,
    ) {
        theme::solid(ui, area, "top");
        theme::glass(ui.painter(), area, 28, false);
        let layout = self.layout(settings);
        let room = if area.width() > 1000.0 {
            Room::Words
        } else {
            Room::Icons
        };
        let inside = area.shrink(7.0);
        let mut row = ui.new_child(
            UiBuilder::new()
                .id_salt("top row")
                .max_rect(inside)
                .layout(Layouting::right_to_left(Align::Center)),
        );
        let ui = &mut row;
        let mut button = |ui: &mut Ui, icon, action, label, on| {
            if theme::icon_button(ui, icon, &hint(settings, action, label), on).clicked() {
                *wish = Some(action);
            }
        };
        button(ui, icons::HIDE, Action::Full, "Full screen", None);
        button(
            ui,
            icons::TUNE,
            Action::Panel,
            "Display options",
            Some(self.panel),
        );
        button(ui, icons::GEAR, Action::Options, "Settings", None);
        button(ui, icons::LENS, Action::Lens, "Magnifier", Some(self.lens));
        // In a narrow window there is only the switch in the display options.
        if room == Room::Words {
            button(
                ui,
                icons::CROP,
                Action::Crop,
                "Crop borders",
                Some(settings.crop),
            );
        }
        if layout != Layout::Strip {
            button(
                ui,
                icons::PANELS,
                Action::Guide,
                "Panel by panel",
                Some(settings.guided),
            );
        }
        let mut chosen = layout;
        let options = [
            (Layout::Single, Some(icons::ONE), "Single"),
            (Layout::Double, Some(icons::TWO), "Double"),
            (Layout::Strip, Some(icons::STRIP), "Webtoon"),
        ];
        let changed = theme::choice(ui, "layout", &mut chosen, &options, room);
        if layout == Layout::Double {
            let on = !self.progress.fixes.is_empty();
            button(
                ui,
                icons::SHIFT,
                Action::Shift,
                "Shift page pairs",
                Some(on),
            );
        }
        if layout == Layout::Strip {
            let icon = if self.auto { icons::PAUSE } else { icons::DOWN };
            button(ui, icon, Action::Scroll, "Auto-scroll", Some(self.auto));
        }
        let mut left = Rect::from_min_max(inside.min, pos2(ui.min_rect().left(), inside.bottom()));
        let mut row = ui.new_child(
            UiBuilder::new()
                .id_salt("title")
                .max_rect(left)
                .layout(Layouting::left_to_right(Align::Center)),
        );
        if theme::button(&mut row, Some(icons::BACK), "Close", false).clicked() {
            *wish = Some(Action::Back);
            // This button always closes, whatever else the key would close first.
            self.lens = false;
        }
        let label = hint(
            settings,
            Action::NewTab,
            "Library, keeping this chapter in a tab",
        );
        if theme::icon_button(&mut row, icons::PLUS, &label, None).clicked() {
            *wish = Some(Action::NewTab);
        }
        left.min.x = row.min_rect().right() + 14.0;
        if !self.all_measured
            && let Some(percent) = self.book.arriving()
        {
            let words = format!("Loading {percent}%");
            let words = ui
                .painter()
                .layout_no_wrap(words, theme::text(14.0), theme::SOFT);
            // Always as wide, or the title would jump about.
            left.max.x -= 110.0;
            let at = pos2(left.right(), left.center().y - words.size().y / 2.0);
            ui.painter().galley(at, words, theme::SOFT);
        }
        let title = theme::one_line(
            ui,
            &self.book.title,
            theme::bold(15.0),
            theme::TEXT,
            left.width() - 14.0,
        );
        let at = pos2(left.left(), left.center().y - title.size().y / 2.0);
        ui.painter().galley(at, title, theme::TEXT);
        if changed {
            self.set_layout(chosen, settings);
        }
    }

    fn bottom_bar(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        settings: &mut Settings,
        wish: &mut Option<Action>,
    ) {
        theme::solid(ui, area, "bottom");
        theme::glass(ui.painter(), area, 28, false);
        let backwards = self.backwards(settings);
        let strip = self.layout(settings) == Layout::Strip;
        let count = self.book.len();
        let window = ui.max_rect();
        let spreads = self.spreads(settings);
        let here = spreads
            .iter()
            .position(|s| s.contains(self.page))
            .unwrap_or_default();
        let place = if strip {
            Spread {
                first: self.page_in_view(self.stage(window), settings),
                pair: false,
            }
        } else {
            spreads[here]
        };
        let (left, right) = if backwards {
            ("Next page", "Previous page")
        } else {
            ("Previous page", "Next page")
        };
        let mut inside = area.shrink(7.0);
        for (side, icon, label, action) in [
            (Align::Min, icons::BACK, left, Action::Left),
            (Align::Max, icons::FORWARD, right, Action::Right),
        ] {
            let layout = if side == Align::Min {
                Layouting::left_to_right(Align::Center)
            } else {
                Layouting::right_to_left(Align::Center)
            };
            let mut end = ui.new_child(
                UiBuilder::new()
                    .id_salt(label)
                    .max_rect(area.shrink(7.0))
                    .layout(layout),
            );
            if theme::icon_button(&mut end, icon, &hint(settings, action, label), None).clicked() {
                *wish = Some(action);
            }
        }
        inside = inside.shrink2(vec2(52.0, 0.0));
        let words = format!("{} of {count}", numbers(place));
        let words = ui
            .painter()
            .layout_no_wrap(words, theme::text(15.0), theme::TEXT);
        // Always as wide as the longest, or the slider would jump about.
        let digits = count.to_string().len() as f32;
        let room = digits * 3.0 * 9.0 + 62.0;
        let middle = area.center().y - words.size().y / 2.0;
        // The number stands where the book begins to be read.
        if backwards {
            ui.painter()
                .galley(pos2(inside.left(), middle), words, theme::TEXT);
            inside.min.x += room;
        } else {
            let at = pos2(inside.right() - words.size().x, middle);
            ui.painter().galley(at, words, theme::TEXT);
            inside.max.x -= room;
        }

        let track = Rect::from_center_size(inside.center(), vec2(inside.width(), 32.0));
        let last = (spreads.len() - 1) as f32;
        let mut value = if strip {
            self.page as f32 + self.within
        } else {
            here as f32
        };
        let most = if strip { count as f32 } else { last.max(1.0) };
        let response = theme::slider(ui, "Page", track, &mut value, 0.0..=most, backwards);
        if response.changed() {
            self.auto = false;
            if strip {
                self.go(value as usize);
                self.within = value.fract();
            } else {
                self.go(spreads[(value.round() as usize).min(spreads.len() - 1)].first);
            }
        }
        if let Some(at) = response.hover_pos().filter(|_| !response.dragged()) {
            let line = track.shrink2(vec2(9.0, 0.0));
            let share = theme::share_at(line, at, backwards);
            let spread = if strip {
                Spread {
                    first: ((share * count as f32) as usize).min(count - 1),
                    pair: false,
                }
            } else {
                spreads[(share * last).round() as usize]
            };
            let half = 96.0;
            let x =
                at.x.clamp(window.left() + half + 8.0, window.right() - half - 8.0);
            let card = Rect::from_min_max(
                pos2(x - half, area.top() - 202.0),
                pos2(x + half, area.top() - 8.0),
            );
            let painter = ui
                .ctx()
                .layer_painter(egui::LayerId::new(Order::Tooltip, theme::id("preview")));
            theme::glass(&painter, card, 16, true);
            let mut pages = card.shrink(8.0);
            pages.max.y -= 22.0;
            self.preview(ui, &painter, spread, pages, settings);
            painter.text(
                pos2(card.center().x, card.bottom() - 17.0),
                Align2::CENTER_CENTER,
                numbers(spread),
                theme::text(14.0),
                theme::TEXT,
            );
        }
    }

    fn options(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        settings: &mut Settings,
        wish: &mut Option<Action>,
    ) {
        theme::solid(ui, area, "options");
        theme::glass(ui.painter(), area, 28, true);
        let layout = self.layout(settings);
        let width = PANEL - 40.0;
        let mut inside = ui.new_child(
            UiBuilder::new()
                .id_salt("options")
                .max_rect(area.shrink2(vec2(20.0, 16.0))),
        );
        egui::ScrollArea::vertical().show(&mut inside, |ui| {
            ui.set_width(width);
            heading(ui, "Display options");
            self.keep_buttons(ui);
            if layout == Layout::Strip {
                range(
                    ui,
                    "Strip width",
                    &mut settings.strip_width,
                    20.0..=100.0,
                    "%",
                );
                range(
                    ui,
                    "Auto-scroll speed",
                    &mut settings.scroll_speed,
                    1.0..=10.0,
                    "",
                );
            } else {
                caption(ui, "Fit");
                let fits = [
                    (Fit::Page, None, "Page"),
                    (Fit::Width, None, "Width"),
                    (Fit::Full, None, "Full size"),
                ];
                if theme::choice(ui, "fit", &mut settings.fit, &fits, Room::All(width)) {
                    self.go(self.page);
                }
                caption(ui, "Read");
                let mut direction = if self.backwards(settings) {
                    Direction::RightToLeft
                } else {
                    Direction::LeftToRight
                };
                let ways = [
                    (Direction::RightToLeft, None, "Right to left"),
                    (Direction::LeftToRight, None, "Left to right"),
                ];
                if theme::choice(ui, "read", &mut direction, &ways, Room::All(width)) {
                    self.set_direction(direction, settings);
                }
            }
            if layout == Layout::Double {
                range(
                    ui,
                    "Space between pages",
                    &mut settings.gap,
                    0.0..=40.0,
                    " px",
                );
            }
            ui.add_space(6.0);
            if layout != Layout::Strip {
                let before = settings.guided;
                theme::switch(ui, "Panel by panel", &mut settings.guided);
                if before != settings.guided {
                    self.go(self.page);
                }
            }
            theme::switch(ui, "Continue to the next chapter", &mut settings.carry_on);
            theme::switch(ui, "Crop borders", &mut settings.crop);
            theme::switch(ui, "Magnifier", &mut self.lens);
            theme::switch(
                ui,
                "Spot webtoons by themselves",
                &mut settings.spot_webtoons,
            );
            caption(ui, "Behind the page");
            let colours = [
                (Behind::Cover, None, "Cover"),
                (Behind::Black, None, "Black"),
                (Behind::Grey, None, "Grey"),
                (Behind::Paper, None, "Paper"),
            ];
            theme::choice(
                ui,
                "behind",
                &mut settings.behind,
                &colours,
                Room::All(width),
            );
            range(
                ui,
                "Brightness",
                &mut settings.brightness,
                30.0..=100.0,
                "%",
            );
            range(ui, "Warmth", &mut settings.warmth, 0.0..=80.0, "%");
            if layout != Layout::Strip {
                caption(ui, "Page turn");
                let turns = [
                    (Turn::None, None, "None"),
                    (Turn::Slide, None, "Slide"),
                    (Turn::Fade, None, "Fade"),
                ];
                theme::choice(ui, "turn", &mut settings.turn, &turns, Room::All(width));
            }
            caption(ui, "Scaling");
            let ways = [
                (Scaling::Sharp, None, "Sharp"),
                (Scaling::Smooth, None, "Smooth"),
                (Scaling::Pixels, None, "Pixels"),
            ];
            theme::choice(
                ui,
                "scaling",
                &mut settings.scaling,
                &ways,
                Room::All(width),
            );
            ui.add_space(14.0);
            if theme::button(ui, None, "Reset display options", false).clicked() {
                // Not what this panel does not show.
                let (direction, layout) = (settings.direction, settings.layout);
                let (follow, cover_size) = (settings.follow, settings.cover_size);
                let carry_on = settings.carry_on;
                settings.reset_reading();
                settings.reset_look();
                (settings.direction, settings.layout) = (direction, layout);
                (settings.follow, settings.cover_size) = (follow, cover_size);
                settings.carry_on = carry_on;
                *wish = None;
                self.go(self.page);
            }
        });
    }

    /// Keeps the display options for the series or a category, or lets go of them.
    fn keep_buttons(&mut self, ui: &mut Ui) {
        let keep = &mut self.keep;
        ui.horizontal_wrapped(|ui| {
            if let Some(by) = &keep.by {
                ui.label(format!("Kept for {by}"));
                if theme::button(ui, None, "Stop keeping", false).clicked() {
                    keep.asked = Some(super::KeepAsk::Stop);
                }
                return;
            }
            if keep.series && theme::button(ui, None, "Keep for this series", false).clicked() {
                keep.asked = Some(super::KeepAsk::Series);
            }
            if keep.categories.is_empty() {
                return;
            }
            let button = theme::button(ui, None, "Keep for a category", false);
            egui::Popup::menu(&button).show(|ui| {
                for (at, name) in &keep.categories {
                    if ui.button(name).clicked() {
                        keep.asked = Some(super::KeepAsk::Category(*at));
                    }
                }
            });
        });
        ui.add_space(6.0);
    }

    /// Shown at the end of the book.
    pub fn cards(&mut self, ui: &mut Ui, window: Rect, settings: &Settings) -> Option<Wish> {
        if !self.end {
            return None;
        }
        let veil = ui.interact(window, ui.scope_id().with("veil"), Sense::click_and_drag());
        ui.painter()
            .rect_filled(window, 0, Color32::from_black_alpha(130));
        if veil.clicked() {
            self.end = false;
        }
        let area = centered(window, vec2(480.0, 156.0));
        theme::solid(ui, area, "end");
        theme::glass(ui.painter(), area, 30, true);
        let mut inside = ui.new_child(
            UiBuilder::new()
                .id_salt("end")
                .max_rect(area.shrink2(vec2(26.0, 24.0))),
        );
        let ui = &mut inside;
        let mut wish = None;
        let online = self.book.path.is_none();
        let title = format!("{} finished", self.book.title);
        let title = theme::one_line(ui, &title, theme::bold(20.0), theme::TEXT, 428.0);
        ui.label(title);
        let words = match &self.next {
            Some(next) if online => format!("{} is next.", next.name),
            Some(next) => format!("{} is next in this folder.", next.name),
            None if online => "That was the newest chapter.".to_owned(),
            None => "That was the last one in this folder.".to_owned(),
        };
        let words = theme::one_line(ui, &words, theme::text(15.0), theme::SOFT, 428.0);
        ui.label(words);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if self.next.is_some() && theme::button(ui, None, "Read the next one", true).clicked() {
                self.go_on(&ui.ctx().clone(), settings);
            }
            if theme::button(ui, None, "Close chapter", false).clicked() {
                wish = Some(Wish::Close);
            }
        });
        wish
    }
}

fn numbers(spread: Spread) -> String {
    if spread.pair {
        format!("{} and {}", spread.first + 1, spread.last() + 1)
    } else {
        (spread.first + 1).to_string()
    }
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::bold(18.0))
            .color(theme::TEXT),
    );
    ui.add_space(4.0);
}

fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(text)
            .font(theme::text(15.0))
            .color(theme::SOFT),
    );
}

fn range(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    unit: &str,
) {
    ui.add_space(8.0);
    let width = ui.available_width();
    let (line, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let (font, color) = (theme::text(15.0), theme::SOFT);
    ui.painter().text(
        line.left_center(),
        Align2::LEFT_CENTER,
        label,
        font.clone(),
        color,
    );
    ui.painter().text(
        line.right_center(),
        Align2::RIGHT_CENTER,
        format!("{}{unit}", value.round()),
        font,
        color,
    );
    let (area, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
    theme::slider(ui, label, area, value, range, false);
}
