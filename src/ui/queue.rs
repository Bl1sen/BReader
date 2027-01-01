//! The page with what is being downloaded, over all series.

use super::{
    online::{faint, page, row, side, title, words},
    pictures::Pictures,
    theme,
};
use crate::{
    downloads::{Item, State},
    library::Library,
};
use eframe::egui::{Rect, Ui, vec2};

/// What was clicked.
pub enum Choice {
    /// The series at this place in the library.
    Open(usize),
    Cancel(Vec<String>),
    Retry(Vec<String>),
}

/// How many are still to come.
pub fn count(items: &[Item]) -> usize {
    let coming = |i: &&Item| !matches!(i.state, State::Failed(_));
    items.iter().filter(coming).count()
}

fn state(state: &State) -> String {
    match state {
        State::Waiting => "Waiting".to_owned(),
        State::Loading(share) => format!("Downloading, {:.0}%", share * 100.0),
        State::Failed(why) => format!("Didn't download: {why}"),
    }
}

/// The series of those in `items`, in the order their first chapter goes.
fn by_series(items: &[Item]) -> Vec<(&str, Vec<&Item>)> {
    let mut all: Vec<(&str, Vec<&Item>)> = Vec::new();
    for item in items {
        match all.iter_mut().find(|(series, _)| *series == item.series) {
            Some((_, some)) => some.push(item),
            None => all.push((&item.series, vec![item])),
        }
    }
    all
}

pub fn show(
    ui: &mut Ui,
    items: &[Item],
    library: &Library,
    pictures: &mut Pictures,
    area: (f32, f32),
) -> Option<Choice> {
    let mut chosen = None;
    page(ui, "downloads", area, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        title(ui, "Downloads");
        if items.is_empty() {
            words(ui, "Nothing is downloading.");
            return;
        }
        faint(ui, "One chapter at a time, in this order.");
        for (at, (series, chapters)) in by_series(items).into_iter().enumerate() {
            ui.add_space(8.0);
            let found = chapters
                .iter()
                .find_map(|c| library.find(&c.chapter))
                .map(|(s, _)| s);
            let place = found.and_then(|s| library.series.iter().position(|o| o.key == s.key));
            let name = found.map_or(series, |s| s.title.as_str());
            let cover = found.map(|s| s.cover()).unwrap_or_default();
            let failed: Vec<String> = chapters
                .iter()
                .filter(|c| matches!(c.state, State::Failed(_)))
                .map(|c| c.chapter.clone())
                .collect();
            let left = chapters.len() - failed.len();
            let mut about = Vec::new();
            if left > 0 {
                about.push(format!("{left} left"));
            }
            if !failed.is_empty() {
                about.push(format!("{} failed", failed.len()));
            }
            let line = row(ui, name, &about.join(", "), &cover, pictures, true);
            if line.clicked()
                && let Some(place) = place
            {
                chosen = Some(Choice::Open(place));
            }
            let all: Vec<String> = chapters.iter().map(|c| c.chapter.clone()).collect();
            let buttons = ends(ui, line.rect, ("series", at), |ui| {
                let mut choice = None;
                if theme::button(ui, None, "Cancel all", false).clicked() {
                    choice = Some(Choice::Cancel(all.clone()));
                }
                if !failed.is_empty() && theme::button(ui, None, "Retry all", false).clicked() {
                    choice = Some(Choice::Retry(failed.clone()));
                }
                choice
            });
            if buttons.is_some() {
                chosen = buttons;
            }
            for chapter in chapters {
                let label = library
                    .find(&chapter.chapter)
                    .map_or("Chapter", |(s, v)| s.volumes[v].label.as_str());
                let line = row(ui, label, &state(&chapter.state), "", pictures, false);
                let one = vec![chapter.chapter.clone()];
                let failed = matches!(chapter.state, State::Failed(_));
                let buttons = ends(ui, line.rect, ("chapter", &chapter.chapter), |ui| {
                    let mut choice = None;
                    let cancel = format!("Cancel {label}");
                    if theme::icon_button(ui, super::icons::CROSS, &cancel, None).clicked() {
                        choice = Some(Choice::Cancel(one.clone()));
                    }
                    let retry = format!("Retry {label}");
                    if failed && theme::icon_button(ui, super::icons::AGAIN, &retry, None).clicked()
                    {
                        choice = Some(Choice::Retry(one.clone()));
                    }
                    choice
                });
                if buttons.is_some() {
                    chosen = buttons;
                }
            }
        }
    });
    chosen
}

/// Buttons at the right end of a line, from right to left.
fn ends<T>(
    ui: &mut Ui,
    line: Rect,
    salt: impl std::hash::Hash + std::fmt::Debug,
    content: impl FnOnce(&mut Ui) -> Option<T>,
) -> Option<T> {
    if !ui.is_rect_visible(line) {
        return None;
    }
    let end = Rect::from_min_max(line.right_top() - vec2(260.0, 0.0), line.max);
    let mut ui = side(ui, end);
    ui.push_id(salt, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        content(ui)
    })
    .inner
}
