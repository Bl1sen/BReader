//! The card that lists all shortcuts and changes them.

use super::{
    Toast,
    controls::{self, KINDS, Kind, Row},
    pad::Button,
    theme,
};
use crate::store::Settings;
use eframe::egui::{
    self, Align2, Color32, Event, Key, PointerButton, Rect, RichText, Role, ScrollArea, Sense, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};

const CHIP: f32 = 116.0;

#[derive(Default)]
pub struct Shortcuts {
    pub open: bool,
    /// Waiting for a button for this row and column.
    waiting: Option<(usize, Kind)>,
}

impl Shortcuts {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.waiting = None;
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// Takes the button that was pressed for the one being changed.
    fn listen(&mut self, ui: &Ui, settings: &mut Settings, pads: &[Button], toast: &mut Toast) {
        let Some((place, kind)) = self.waiting else {
            return;
        };
        let events = ui.ctx().input(|i| i.events.clone());
        let mut new = None;
        for event in &events {
            match event {
                Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } => match key {
                    Key::Escape => {
                        self.waiting = None;
                        return;
                    }
                    Key::Delete => new = Some(String::new()),
                    _ if kind == Kind::Key => new = Some(controls::key_text(*modifiers, *key)),
                    _ => {}
                },
                Event::PointerButton {
                    button,
                    pressed: true,
                    ..
                } if *button != PointerButton::Primary && kind == Kind::Mouse => {
                    new = controls::mouse_text(*button).map(str::to_owned);
                }
                _ => {}
            }
        }
        if kind == Kind::Pad
            && let Some(button) = pads.first()
        {
            new = Some(button.name().to_owned());
        }
        if let Some(new) = new {
            let row = &controls::ALL[place];
            if let Some(before) = controls::assign(settings, row, kind, &new) {
                toast.say(format!("“{before}” has no {} button now.", kind_name(kind)));
            }
            self.waiting = None;
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        window: Rect,
        settings: &mut Settings,
        pads: &[Button],
        toast: &mut Toast,
    ) {
        if !self.open {
            return;
        }
        self.listen(ui, settings, pads, toast);
        let veil = ui.interact(window, ui.scope_id().with("veil"), Sense::click_and_drag());
        ui.painter()
            .rect_filled(window, 0, Color32::from_black_alpha(130));
        if veil.clicked() {
            if self.waiting.take().is_none() {
                self.open = false;
            }
            return;
        }
        let size = vec2(700.0, 820.0).min(window.size() - vec2(24.0, 24.0));
        let area = Rect::from_center_size(window.center(), size);
        let area = Rect::from_min_size(area.min.round(), size);
        theme::solid(ui, area, "shortcuts");
        theme::glass(ui.painter(), area, 30, true);
        let inside = area.shrink2(vec2(26.0, 20.0));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("shortcuts").max_rect(inside));
        let ui = &mut ui;
        ui.label(
            RichText::new("Shortcuts")
                .font(theme::bold(20.0))
                .color(theme::TEXT),
        );
        ui.label(
            RichText::new(match self.waiting {
                Some((_, Kind::Key)) => {
                    "Press the new key now. Delete leaves it empty, Esc cancels."
                }
                Some((_, Kind::Mouse)) => {
                    "Click with the new mouse button now. Delete leaves it empty, Esc cancels."
                }
                Some((_, Kind::Pad)) => {
                    "Press the new controller button now. Delete leaves it empty, Esc cancels."
                }
                None => "Choose a button to change it.",
            })
            .font(theme::text(15.0))
            .color(if self.waiting.is_some() {
                theme::accent(ui.ctx())
            } else {
                theme::SOFT
            }),
        );
        ui.add_space(6.0);
        let (heads, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        for (column, (_, name)) in KINDS.iter().enumerate() {
            ui.painter().text(
                pos2(chip(heads, column).center().x, heads.center().y),
                Align2::CENTER_CENTER,
                name,
                theme::text(14.0),
                theme::FAINT,
            );
        }
        let changed =
            !(settings.keys.is_empty() && settings.mouse.is_empty() && settings.pad.is_empty());
        let foot = if changed { 118.0 } else { 70.0 };
        ScrollArea::vertical()
            .max_height(ui.available_height() - foot)
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (place, row) in controls::ALL.iter().enumerate() {
                    self.row(ui, place, row, settings);
                }
            });
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Always there: click a side of the page to turn it, or the middle to hide the \
                 controls. The wheel turns pages, and Ctrl with the wheel zooms. The sticks of a \
                 controller scroll, or move the magnifier.",
            )
            .font(theme::text(14.0))
            .color(theme::FAINT),
        );
        if changed && theme::button(ui, None, "Reset all shortcuts", false).clicked() {
            settings.keys.clear();
            settings.mouse.clear();
            settings.pad.clear();
        }
    }

    fn row(&mut self, ui: &mut Ui, place: usize, row: &Row, settings: &Settings) {
        let size = vec2(ui.available_width(), 34.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            row.label,
            theme::text(15.0),
            theme::SOFT,
        );
        for (column, (kind, _)) in KINDS.iter().enumerate() {
            let area = chip(rect, column);
            let id = ui.scope_id().with((row.name, column));
            let response = ui.interact(area, id, Sense::click());
            let name = format!("{}, {}", row.label, kind_name(*kind));
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
            let waiting = self.waiting == Some((place, *kind));
            let input = controls::input(settings, row.action, *kind);
            if waiting {
                ui.painter().rect_filled(area, 9, theme::accent(ui.ctx()));
            } else if response.hovered() || !input.is_empty() {
                theme::drop(ui.painter(), area, 9);
            } else {
                ui.painter().rect_filled(area, 9, theme::white(0.05));
            }
            let (words, tint) = if waiting {
                ("Press…".to_owned(), theme::ON_ACCENT)
            } else {
                (controls::shown(input), theme::TEXT)
            };
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                words,
                theme::text(14.0),
                tint,
            );
            theme::focus(ui, &response, 9);
            if response.clicked() {
                self.waiting = if waiting { None } else { Some((place, *kind)) };
                // Or Space and Enter would press this again instead of being taken.
                response.surrender_focus();
            }
        }
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Key => "keyboard",
        Kind::Mouse => "mouse",
        Kind::Pad => "controller",
    }
}

fn chip(row: Rect, column: usize) -> Rect {
    let from_right = (KINDS.len() - column) as f32 * (CHIP + 8.0);
    egui::Rect::from_min_size(
        pos2(row.right() - from_right, row.center().y - 14.0),
        vec2(CHIP, 28.0),
    )
}
