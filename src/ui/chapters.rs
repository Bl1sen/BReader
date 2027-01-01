//! What can be done with the chapters of a series: downloading them, and choosing whose
//! translations are shown.

use super::{icons, theme};
use crate::{
    downloads::State,
    library::{Library, Series, is_finished},
    online,
    store::Volume,
};
use eframe::egui::{Popup, PopupCloseBehavior, Ui};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
};

/// Chapters that are waiting, being loaded, or have failed, with their series.
pub type Loading = HashMap<String, (String, State)>;

/// Chapters offered at once.
const SOME: usize = 5;

/// Lets the user choose whose translations are shown, if there are several. Returns the choice
/// when it changes. An empty one shows all. `one_each` becomes whether an online series is to show
/// each number once, when that changes.
pub fn translators(
    ui: &mut Ui,
    series: &Series,
    one_each: &mut Option<bool>,
) -> Option<BTreeSet<String>> {
    let all = series.translators();
    if all.len() < 2 {
        return None;
    }
    let name = |name: &str| match name {
        "" => "Not named".to_owned(),
        name => name.to_owned(),
    };
    let mut on: BTreeSet<String> = series.chosen.clone();
    on.retain(|one| all.iter().any(|(name, _)| name == one));
    let label = match (on.len(), on.first()) {
        (0, _) | (_, None) => "All translators".to_owned(),
        (1, Some(one)) => name(one).chars().take(28).collect(),
        (count, _) => format!("{count} translators"),
    };
    let button = theme::button(ui, Some(icons::TUNE), &label, false)
        .on_hover_text("Choose whose translations are shown");
    let before = on.clone();
    Popup::menu(&button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            if series.folder == crate::library::ONLINE {
                let mut once = series.one_each;
                if ui.checkbox(&mut once, "One chapter per number").changed() {
                    *one_each = Some(once);
                }
                ui.separator();
            }
            if ui.radio(on.is_empty(), "All translators").clicked() {
                on.clear();
            }
            ui.separator();
            eframe::egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    for (one, count) in &all {
                        let mut has = on.contains(one);
                        let words = format!("{} ({count})", name(one));
                        if ui.checkbox(&mut has, words).changed() {
                            if has {
                                on.insert(one.clone());
                            } else {
                                on.remove(one);
                            }
                        }
                    }
                });
        });
    (on != before).then_some(on)
}

/// What the user wants to do with downloads.
#[derive(Debug, PartialEq)]
pub enum Do {
    Load(Vec<String>),
    /// Stops those that are on their way, and deletes those that are there.
    Drop(Vec<String>),
    Show(PathBuf),
}

/// The chapters to offer: each number once, unless translators are chosen, and none that is there
/// or on its way.
fn missing(
    series: &Series,
    chapters: &[online::Chapter],
    there: impl Fn(&str) -> bool,
) -> Vec<usize> {
    let number = |at: usize| chapters[at].number().map(f64::to_bits);
    let shown = series.shown();
    let filtered = shown.len() < series.volumes.len();
    let here = shown.iter().filter(|&&at| there(&series.volumes[at].id));
    let mut seen: HashSet<u64> = here.filter_map(|&at| number(at)).collect();
    shown
        .into_iter()
        .filter(|&at| !there(&series.volumes[at].id))
        .filter(|&at| filtered || number(at).is_none_or(|n| seen.insert(n)))
        .collect()
}

/// The button to download several chapters. `chapters` belong to the volumes of `series`.
pub fn several(
    ui: &mut Ui,
    series: &Series,
    chapters: &[online::Chapter],
    library: &Library,
    loading: &Loading,
) -> Option<Do> {
    let mut wish = None;
    let mine: Vec<(&String, &State)> = loading
        .iter()
        .filter(|(_, (of, _))| *of == series.key)
        .map(|(chapter, (_, state))| (chapter, state))
        .collect();
    let failed: Vec<String> = mine
        .iter()
        .filter(|(_, state)| matches!(state, State::Failed(_)))
        .map(|(chapter, _)| (*chapter).clone())
        .collect();
    let going = mine.len() - failed.len();
    let label = match going {
        0 => "Download".to_owned(),
        1 => "Downloading 1".to_owned(),
        count => format!("Downloading {count}"),
    };
    let button = theme::button(ui, Some(icons::DOWN), &label, false);
    Popup::menu(&button).show(|ui| {
        let busy = |id: &str| {
            let state = loading.get(id).map(|(_, state)| state);
            library.downloads.contains_key(id)
                || state.is_some_and(|s| !matches!(s, State::Failed(_)))
        };
        let all = missing(series, chapters, busy);
        // From the one to read on with.
        let from = series.current().unwrap_or(series.volumes.len());
        let ahead: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&at| at >= from && !is_finished(&series.volumes[at]))
            .collect();
        let ids = |some: &[usize]| -> Vec<String> {
            some.iter()
                .map(|&at| series.volumes[at].id.clone())
                .collect()
        };
        let mut offer = |ui: &mut Ui, label: String, some: &[usize]| {
            if !some.is_empty() && ui.button(label).clicked() {
                wish = Some(Do::Load(ids(some)));
            }
        };
        offer(ui, "Next chapter".into(), &ahead[..ahead.len().min(1)]);
        if ahead.len() > SOME {
            offer(ui, format!("Next {SOME} chapters"), &ahead[..SOME]);
        }
        if ahead.len() > 1 {
            offer(
                ui,
                format!("All unread from there ({})", ahead.len()),
                &ahead,
            );
        }
        offer(ui, format!("All chapters ({})", all.len()), &all);
        if all.is_empty() && mine.is_empty() {
            ui.label("Everything shown is downloaded.");
        }
        if !failed.is_empty() && ui.button(format!("Try {} again", failed.len())).clicked() {
            wish = Some(Do::Load(failed.clone()));
        }
        if !mine.is_empty() && ui.button("Stop all of this series").clicked() {
            wish = Some(Do::Drop(mine.iter().map(|(id, _)| (*id).clone()).collect()));
        }
    });
    wish
}

/// The ids of those that can be downloaded, and of those that are there or on their way.
pub fn split(
    volumes: &[&Volume],
    library: &Library,
    loading: &Loading,
) -> (Vec<String>, Vec<String>) {
    let ids = volumes.iter().map(|v| v.id.clone());
    ids.partition(|id| {
        let state = loading.get(id).map(|(_, state)| state);
        !library.downloads.contains_key(id) && state.is_none_or(|s| matches!(s, State::Failed(_)))
    })
}

/// How a chapter is coming along, in words.
pub fn state(volume: &Volume, loading: &Loading) -> Option<String> {
    Some(match &loading.get(&volume.id)?.1 {
        State::Waiting => "Waiting".to_owned(),
        State::Loading(share) => format!("Downloading, {:.0}%", share * 100.0),
        State::Failed(_) => "Not downloaded".to_owned(),
    })
}

/// The button at the end of the line of a chapter.
pub fn one(ui: &mut Ui, volume: &Volume, library: &Library, loading: &Loading) -> Option<Do> {
    let id = || vec![volume.id.clone()];
    let name = &volume.label;
    let mut wish = None;
    if let Some(file) = library.downloads.get(&volume.id) {
        let label = format!("{name} is downloaded");
        let button = theme::icon_button(ui, icons::CHECK, &label, None);
        Popup::menu(&button).show(|ui| {
            if ui.button("Show in its folder").clicked() {
                wish = Some(Do::Show(file.clone()));
            }
            if ui.button("Delete the file").clicked() {
                wish = Some(Do::Drop(id()));
            }
        });
        return wish;
    }
    let (icon, label, then) = match loading.get(&volume.id).map(|(_, state)| state) {
        None => (icons::DOWN, format!("Download {name}"), Do::Load(id())),
        Some(State::Failed(why)) => {
            let label = format!("Download {name} again (it did not work: {why})");
            (icons::AGAIN, label, Do::Load(id()))
        }
        Some(_) => (icons::CROSS, format!("Stop {name}"), Do::Drop(id())),
    };
    let button = theme::icon_button(ui, icon, &label, None);
    button.clicked().then_some(then)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::ONLINE;
    use serde_json::json;

    #[test]
    fn each_chapter_is_offered_once() {
        let chapters: Vec<online::Chapter> = [(1, "A"), (1, "B"), (2, "B"), (3, "A"), (3, "B")]
            .iter()
            .map(|(n, by)| online::Chapter(json!({"chapterNumber": n, "scanlator": by})))
            .collect();
        let volume = |(at, chapter): (usize, &online::Chapter)| Volume {
            id: at.to_string(),
            label: chapter.name(),
            added_at: 0,
            pages: None,
            accent: None,
            size: None,
            problem: None,
            progress: None,
            read_at: 0,
            translator: chapter.group().to_owned(),
        };
        let volumes = chapters.iter().enumerate().map(volume).collect();
        let mut series = Series::new("s".into(), "S".into(), ONLINE, volumes);
        assert_eq!(missing(&series, &chapters, |_| false), [0, 2, 3]);
        assert_eq!(missing(&series, &chapters, |id| id == "1"), [2, 3]);
        series.chosen = BTreeSet::from(["B".to_owned()]);
        assert_eq!(missing(&series, &chapters, |_| false), [1, 2, 4]);
    }
}
