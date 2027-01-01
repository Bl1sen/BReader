//! The page with the books opened last, by day.

use super::{
    library::place_for,
    online::{page, row, side, title, words},
    pane::Place,
    pictures::Pictures,
    theme,
};
use crate::store::Seen;
use eframe::egui::{Rect, Ui, vec2};

/// How many are shown.
pub const MOST: usize = 300;

/// What was read, with today and yesterday as its days are written.
pub struct History {
    pub seen: Vec<Seen>,
    pub today: (String, String),
}

pub enum Choice {
    Open(String, Place),
    Forget(String),
}

fn state(seen: &Seen) -> String {
    let p = &seen.progress;
    let at = if p.finished {
        "Finished".to_owned()
    } else if p.pages > 0 {
        format!("Page {} of {}", p.page + 1, p.pages)
    } else {
        format!("Page {}", p.page + 1)
    };
    format!("{at}, at {}", seen.time)
}

pub fn show(
    ui: &mut Ui,
    history: &History,
    pictures: &mut Pictures,
    area: (f32, f32),
) -> Option<Choice> {
    let mut chosen = None;
    page(ui, "history", area, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        title(ui, "History");
        if history.seen.is_empty() {
            words(ui, "Nothing read yet.");
            return;
        }
        let mut day = None;
        for seen in &history.seen {
            if day != Some(&seen.day) {
                day = Some(&seen.day);
                ui.add_space(8.0);
                let (today, yesterday) = &history.today;
                let name = match &seen.day {
                    d if d == today => "Today",
                    d if d == yesterday => "Yesterday",
                    d => d.as_str(),
                };
                words(ui, name);
            }
            let name = if seen.progress.title.is_empty() {
                &seen.id
            } else {
                &seen.progress.title
            };
            let line = row(ui, name, &state(seen), "", pictures, false);
            if !ui.is_rect_visible(line.rect) {
                continue;
            }
            let end = Rect::from_min_max(line.rect.right_top() - vec2(240.0, 0.0), line.rect.max);
            let mut ui = side(ui, end);
            ui.push_id(&seen.id, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let forget = format!("Remove {name} from the history");
                if theme::icon_button(ui, super::icons::CROSS, &forget, None).clicked() {
                    chosen = Some(Choice::Forget(seen.id.clone()));
                }
                if theme::button(ui, Some(super::icons::PLAY), "Continue", false).clicked() {
                    chosen = Some(Choice::Open(seen.id.clone(), place_for(ui)));
                }
            });
        }
    });
    chosen
}
