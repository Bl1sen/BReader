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

#[cfg(test)]
mod tests {
    use super::*;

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
