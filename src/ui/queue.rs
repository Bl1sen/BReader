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
use eframe::egui::{self, Rect, Sense, Ui, Vec2, vec2};

/// What was clicked.
pub enum Choice {
    /// The series at this place in the library.
    Open(usize),
    Cancel(Vec<String>),
    Retry(Vec<String>),
    Pause(bool),
    /// Moves these waiting chapters to before the one named, or to the end.
    Put(Vec<String>, Option<String>),
}

/// What is dragged: waiting chapters, in the order they go.
#[derive(Clone)]
struct Moving(Vec<String>);

/// Where `moving` goes when dropped on `target`: after it if it comes from before, or else before
/// it. `waiting` is every waiting chapter in the order it goes.
fn landing(waiting: &[&str], moving: &[String], target: &[String]) -> Option<Option<String>> {
    let at = |chapter: &str| waiting.iter().position(|w| *w == chapter);
    let from = moving.iter().filter_map(|c| at(c)).min()?;
    let first = target.iter().filter_map(|c| at(c)).min()?;
    let last = target.iter().filter_map(|c| at(c)).max()?;
    if from < first {
        let later = waiting[last + 1..]
            .iter()
            .find(|w| !moving.iter().any(|m| m == *w));
        Some(later.map(|w| (*w).to_owned()))
    } else {
        Some(Some(waiting[first].to_owned()))
    }
}

/// A handle to drag waiting chapters by.
fn handle(ui: &mut Ui, label: &str, moving: Vec<String>) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::drag());
    theme::describe(&response, egui::Role::Button, label, None);
    let color = if response.hovered() || response.dragged() {
        theme::TEXT
    } else {
        theme::SOFT
    };
    let area = Rect::from_center_size(rect.center(), Vec2::splat(20.0));
    super::icons::draw(ui.painter(), super::icons::MOVE, area, color);
    response.dnd_set_drag_payload(Moving(moving));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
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
    (paused, held): (bool, bool),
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
        let waiting: Vec<&str> = items
            .iter()
            .filter(|i| i.state == State::Waiting)
            .map(|i| i.chapter.as_str())
            .collect();
        ui.horizontal(|ui| {
            let (label, icon) = if paused {
                ("Resume", super::icons::PLAY)
            } else {
                ("Pause", super::icons::PAUSE)
            };
            if theme::button(ui, Some(icon), label, false).clicked() {
                chosen = Some(Choice::Pause(!paused));
            }
            let words = if paused {
                "Paused. Nothing more downloads until you resume."
            } else if held {
                "Waiting for a network that isn't metered."
            } else {
                "One chapter at a time, in this order. Drag to change it."
            };
            faint(ui, words);
        });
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
            let mine: Vec<String> = chapters
                .iter()
                .filter(|c| c.state == State::Waiting)
                .map(|c| c.chapter.clone())
                .collect();
            if let Some(Moving(moving)) = line.dnd_release_payload::<Moving>().as_deref()
                && let Some(before) = landing(&waiting, moving, &mine)
            {
                chosen = Some(Choice::Put(moving.clone(), before));
            }
            if line.clicked()
                && let Some(place) = place
            {
                chosen = Some(Choice::Open(place));
            }
            let all: Vec<String> = chapters.iter().map(|c| c.chapter.clone()).collect();
            let buttons = ends(ui, line.rect, ("series", at), |ui| {
                let mut choice = None;
                if !mine.is_empty() {
                    handle(ui, &format!("Move {name}"), mine.clone());
                }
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
                let waits = chapter.state == State::Waiting;
                if let Some(Moving(moving)) = line.dnd_release_payload::<Moving>().as_deref()
                    && waits
                    && let Some(before) = landing(&waiting, moving, &one)
                {
                    chosen = Some(Choice::Put(moving.clone(), before));
                }
                let failed = matches!(chapter.state, State::Failed(_));
                let buttons = ends(ui, line.rect, ("chapter", &chapter.chapter), |ui| {
                    let mut choice = None;
                    if waits {
                        handle(ui, &format!("Move {label}"), one.clone());
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_dragged_lands_beside_its_target() {
        let waiting = ["a1", "a2", "b1", "c1"];
        let some = |all: &[&str]| -> Vec<String> { all.iter().map(|&s| s.to_owned()).collect() };
        // Up, it goes before the target.
        assert_eq!(
            landing(&waiting, &some(&["b1"]), &some(&["a1", "a2"])),
            Some(Some("a1".into()))
        );
        // Down, after it.
        assert_eq!(
            landing(&waiting, &some(&["a1", "a2"]), &some(&["b1"])),
            Some(Some("c1".into()))
        );
        assert_eq!(
            landing(&waiting, &some(&["a1"]), &some(&["c1"])),
            Some(None)
        );
        // Nothing that waits, nowhere.
        assert_eq!(landing(&waiting, &some(&["x"]), &some(&["a1"])), None);
    }
}
