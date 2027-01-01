//! Making and changing categories.

use super::{
    icons,
    online::{faint, field, page, title, words},
    theme,
};
use crate::{
    library::{Library, Series},
    search::Query,
    store::{Category, Settings},
};
use eframe::egui::{Checkbox, Ui};
use std::{cmp::Reverse, collections::HashMap};

/// Genres offered, the most frequent first.
const GENRES: usize = 20;
const STATES: [(&str, &str); 6] = [
    ("Unread", "is:unread"),
    ("Reading", "is:reading"),
    ("Finished", "is:finished"),
    ("Rated 4 stars or more", "stars:>=4"),
    ("Something missing", "is:missing"),
    ("From the internet", "is:online"),
];

/// Tells whether a series belongs in a category.
pub struct Filter<'a> {
    query: Query,
    category: &'a Category,
}

impl<'a> Filter<'a> {
    pub fn new(category: &'a Category) -> Self {
        let query = Query::parse(&category.rule);
        Self { query, category }
    }

    pub fn by_rule(&self, series: &Series) -> bool {
        !self.query.is_empty() && self.query.fits(series)
    }

    pub fn fits(&self, series: &Series) -> bool {
        self.category.picked.contains(&series.key) || self.by_rule(series)
    }
}

/// A box for each category, to put all of these series in or take them out. Returns whether a new
/// category is wanted for them.
pub fn boxes(ui: &mut Ui, categories: &mut [Category], series: &[&Series]) -> bool {
    for category in categories {
        let filter = Filter::new(category);
        // What fits the rule is always in.
        let by_rule = series.iter().filter(|s| filter.by_rule(s)).count();
        let inside = series.iter().filter(|s| filter.fits(s)).count();
        let mut on = inside == series.len();
        let some = !on && inside > 0;
        let line = Checkbox::new(&mut on, &category.name).indeterminate(some);
        if ui.add_enabled(by_rule < series.len(), line).changed() {
            for one in series {
                if !on {
                    category.picked.remove(&one.key);
                } else if !Filter::new(category).by_rule(one) {
                    category.picked.insert(one.key.clone());
                }
            }
        }
    }
    ui.button("New category").clicked()
}

pub struct Edit {
    /// Its place in the settings, or nothing for a new one.
    pub at: Option<usize>,
    category: Category,
}

pub enum Done {
    Not,
    Cancelled,
    Saved(usize),
    Deleted,
}

/// Puts a part of a rule in, or takes it out.
fn toggle(rule: &mut String, part: &str) {
    if let Some(at) = rule.find(part) {
        rule.replace_range(at..at + part.len(), "");
        *rule = rule
            .split(' ')
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    } else {
        if !rule.is_empty() && !rule.ends_with(' ') {
            rule.push(' ');
        }
        rule.push_str(part);
    }
}

impl Edit {
    pub fn new(rule: &str) -> Self {
        let rule = rule.trim().to_owned();
        // A name to begin with, from a search for one thing.
        let name = rule.split_once(':').map_or(&rule[..], |(_, rest)| rest);
        let simple = !name.contains([':', ',']);
        let name = name.trim_matches('"');
        Self {
            at: None,
            category: Category {
                name: if simple {
                    name.to_owned()
                } else {
                    String::new()
                },
                rule,
                ..Default::default()
            },
        }
    }

    pub fn of(at: usize, category: &Category) -> Self {
        Self {
            at: Some(at),
            category: category.clone(),
        }
    }

    /// With these series in it already.
    pub fn with(series: &[&Series]) -> Self {
        let mut edit = Self::new("");
        let keys = series.iter().map(|s| s.key.clone());
        edit.category.picked.extend(keys);
        edit
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        library: &Library,
        settings: &mut Settings,
        size: (f32, f32),
    ) -> Done {
        let mut done = Done::Not;
        page(ui, "category", size, |ui| {
            let width = ui.available_width().min(620.0);
            title(ui, "Name");
            let name = &mut self.category.name;
            field(ui, "category name", name, "Favourites", width, true);
            ui.add_space(14.0);
            title(ui, "What belongs in it");
            let rule = &mut self.category.rule;
            field(
                ui,
                "category rule",
                rule,
                "genre:action year:1990-2005 -is:finished",
                width,
                true,
            );
            ui.add_space(4.0);
            faint(
                ui,
                "New series that fit come in by themselves. Leave it empty to put series in with \
                 a right-click.",
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for (label, part) in STATES {
                    if theme::chip(ui, label, rule.contains(part)).clicked() {
                        toggle(rule, part);
                    }
                }
            });
            let mut genres: HashMap<&str, usize> = HashMap::new();
            for genre in library.series.iter().flat_map(|s| &s.about.genres) {
                *genres.entry(genre).or_default() += 1;
            }
            let mut genres: Vec<_> = genres.into_iter().collect();
            genres.sort_by_key(|&(name, count)| (Reverse(count), name));
            genres.truncate(GENRES);
            ui.horizontal_wrapped(|ui| {
                for (name, _) in genres {
                    let part = format!("genre:\"{name}\"");
                    if theme::chip(ui, name, rule.contains(&part)).clicked() {
                        toggle(rule, &part);
                    }
                }
            });
            ui.add_space(6.0);
            faint(
                ui,
                "A series has to fit everything here. A comma means either one, as in \
                 genre:action,comedy. A minus leaves out, as in -genre:horror. Also try author:, \
                 year:, score:>80, stars:4-5 and status:completed.",
            );
            ui.add_space(14.0);
            let auto = &mut self.category.auto_download;
            let label = "Download new chapters by themselves";
            if theme::chip(ui, label, *auto).clicked() {
                *auto = !*auto;
            }
            ui.add_space(4.0);
            faint(ui, "Of its online series, once new chapters are found.");
            ui.add_space(14.0);
            let filter = Filter::new(&self.category);
            let fitting: Vec<&str> = library
                .series
                .iter()
                .filter(|s| filter.fits(s))
                .map(|s| &s.title[..])
                .collect();
            let some = fitting[..fitting.len().min(4)].join(", ");
            words(
                ui,
                &match fitting.len() {
                    0 => "Nothing in your library fits yet.".to_owned(),
                    1 => format!("1 series fits: {some}"),
                    n if n <= 4 => format!("{n} series fit: {some}"),
                    n => format!("{n} series fit: {some} and {} more", n - 4),
                },
            );
            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                let named = !self.category.name.trim().is_empty();
                let save = ui.add_enabled_ui(named, |ui| {
                    theme::button(ui, Some(icons::CHECK), "Save category", true)
                });
                if save.inner.clicked() {
                    self.category.name = self.category.name.trim().to_owned();
                    let at = match self.at {
                        Some(at) if at < settings.categories.len() => {
                            settings.categories[at] = self.category.clone();
                            at
                        }
                        _ => {
                            settings.categories.push(self.category.clone());
                            settings.categories.len() - 1
                        }
                    };
                    done = Done::Saved(at);
                }
                if theme::button(ui, None, "Cancel", false).clicked() {
                    done = Done::Cancelled;
                }
                if let Some(at) = self.at
                    && theme::button(ui, None, "Delete category", false)
                        .on_hover_text("The series in it stay in your library")
                        .clicked()
                {
                    if at < settings.categories.len() {
                        settings.categories.remove(at);
                    }
                    done = Done::Deleted;
                }
            });
        });
        done
    }
}

/// The chapters of `found`, the series as its source has it now, that are new to the library and
/// to be downloaded because the series is in a category that asks for it. Only those of the
/// translators chosen, if some are.
pub fn to_download(
    categories: &[Category],
    library: &Library,
    found: &crate::online::Series,
) -> Vec<String> {
    let key = found.id();
    let Some(series) = library.series.iter().find(|s| s.key == key) else {
        return Vec::new();
    };
    let wanted = categories
        .iter()
        .any(|c| c.auto_download && Filter::new(c).fits(series));
    if !wanted {
        return Vec::new();
    }
    let known: std::collections::HashSet<&str> =
        series.volumes.iter().map(|v| v.id.as_str()).collect();
    found
        .chapters
        .iter()
        .filter(|c| series.chosen.is_empty() || series.chosen.contains(c.group()))
        .map(|c| found.chapter_id(c))
        .filter(|id| !known.contains(id.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_chapters_are_downloaded_in_chosen_categories() {
        use crate::online::{Chapter, Manga, Series as Online};
        use serde_json::json;
        let chapter = |n: u32, group: &str| {
            Chapter(
                json!({"url": format!("/{n}"), "name": format!("Chapter {n}"), "scanlator": group}),
            )
        };
        let found = Online {
            source: "7".into(),
            site: "Site".into(),
            manga: Manga(json!({"url": "/m", "title": "Some"})),
            chapters: vec![chapter(1, "A"), chapter(2, "A"), chapter(3, "B")],
        };
        let id = |n: usize| found.chapter_id(&found.chapters[n]);
        let old = crate::store::Volume {
            id: id(0),
            label: "Chapter 1".into(),
            added_at: 0,
            pages: None,
            accent: None,
            size: None,
            problem: None,
            progress: None,
            read_at: 0,
            translator: "A".into(),
        };
        let series = Series::new(found.id(), "Some".into(), 0, vec![old]);
        let mut library = Library::default();
        library.series.push(series);
        let mut picked = Category {
            name: "Keep".into(),
            ..Default::default()
        };
        picked.picked.insert(found.id());
        // Not asked to download.
        assert!(to_download(&[picked.clone()], &library, &found).is_empty());
        picked.auto_download = true;
        assert_eq!(
            to_download(&[picked.clone()], &library, &found),
            [id(1), id(2)]
        );
        // Only those of the translators chosen.
        library.series[0].chosen = ["A".to_owned()].into();
        assert_eq!(to_download(&[picked], &library, &found), [id(1)]);
    }

    #[test]
    fn parts_of_a_rule_go_in_and_out() {
        let mut rule = "-genre:horror".to_owned();
        toggle(&mut rule, "is:unread");
        toggle(&mut rule, "genre:\"Slice of Life\"");
        assert_eq!(rule, "-genre:horror is:unread genre:\"Slice of Life\"");
        toggle(&mut rule, "is:unread");
        assert_eq!(rule, "-genre:horror genre:\"Slice of Life\"");
        assert_eq!(Edit::new("genre:\"Drama\"").category.name, "Drama");
        assert_eq!(Edit::new("genre:a year:5").category.name, "");
    }
}
