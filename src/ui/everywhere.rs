//! One search in many online sources at once: all of them, or only the pinned ones.

use super::{
    library::{self, Card, Grid},
    online::{Around, Task, faint, language, page, row, side, take, title, words},
    theme,
};
use crate::{
    online::{
        self, Found, Online, Series, Source, State as Sources,
        browser::{Challenge, host},
    },
    store::Settings,
};
use eframe::egui::{self, Context, Sense, Ui, vec2};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// So many sources are asked at the same time.
const AT_ONCE: usize = 5;

/// The sources in the chosen language with the addresses of their icons, pinned ones first.
pub fn offered<'a>(state: &'a Sources, settings: &Settings) -> Vec<(&'a str, &'a Source)> {
    let mut all = Vec::new();
    for installed in &state.installed {
        let wanted = |s: &&Source| {
            let language = &settings.language;
            language.is_empty()
                || s.lang == *language
                || s.lang == "all"
                || settings.pinned.contains(&s.id)
        };
        let mut some: Vec<_> = installed.sources.iter().filter(wanted).collect();
        if some.is_empty() {
            // It was installed in spite of its language, so it is wanted.
            some = installed.sources.iter().collect();
        }
        all.extend(some.into_iter().map(|s| (installed.icon.as_str(), s)));
    }
    all.sort_by_key(|(_, s)| !settings.pinned.contains(&s.id));
    all
}

/// Chooses where to search. Without a pinned source there is nothing to choose.
pub fn scope(ui: &mut Ui, settings: &mut Settings) {
    let options = [(false, None, "All sources"), (true, None, "Pinned sources")];
    let value = &mut settings.only_pinned;
    theme::choice(ui, "search in", value, &options, theme::Room::Words);
}

/// Whether only pinned sources are searched, out of these.
pub fn is_narrow<'a>(mut sources: impl Iterator<Item = &'a Source>, settings: &Settings) -> bool {
    settings.only_pinned && sources.any(|s| settings.pinned.contains(&s.id))
}

enum State {
    Waiting,
    /// With the site whose check the user is asked for, if it is for that.
    Asking(Option<Task<Found>>, Option<String>),
    /// With its place among those that have found something.
    Found(usize, Found),
    /// This site wants to check its visitor.
    Check(String),
    Failed(String),
}

struct Row {
    source: Source,
    icon: String,
    state: State,
}

impl Row {
    fn is_done(&self) -> bool {
        !matches!(self.state, State::Waiting | State::Asking(..))
    }
}

/// What was clicked.
pub enum Wish {
    Nothing,
    Open(Series),
    /// The series being moved goes to this one.
    Move(Series),
    /// Everything that this source has for the words.
    More(Source, String, Found),
}

pub struct Everywhere {
    /// What is being typed for the next search.
    pub search: String,
    query: String,
    rows: Vec<Row>,
    /// How many have found something so far.
    found: usize,
    stop: Arc<AtomicBool>,
    /// The key of the series that is moved to what is chosen here, if it is for that.
    pub moving: Option<String>,
}

impl Drop for Everywhere {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Everywhere {
    pub fn new(query: &str, online: &Online, settings: &Settings) -> Self {
        let row = |(icon, source): (&str, &Source)| Row {
            source: source.clone(),
            icon: online::icon_id(icon),
            state: State::Waiting,
        };
        Self {
            search: query.to_owned(),
            query: query.to_owned(),
            rows: offered(&online.state(), settings)
                .into_iter()
                .map(row)
                .collect(),
            found: 0,
            stop: Arc::default(),
            moving: None,
        }
    }

    fn ask(&self, at: usize, checked: bool, online: &Arc<Online>, ctx: &Context) -> Task<Found> {
        let (online, query) = (online.clone(), self.query.clone());
        let (id, stop) = (self.rows[at].source.id.clone(), self.stop.clone());
        Task::new(ctx, move || {
            online.search(&id, &query, checked, &|| stop.load(Ordering::Relaxed))
        })
    }

    /// Takes what has arrived, and asks the next ones.
    pub fn go_on(&mut self, online: &Arc<Online>, settings: &Settings, ctx: &Context) {
        let mut open = BTreeSet::new();
        for row in &mut self.rows {
            let State::Asking(task, check) = &mut row.state else {
                continue;
            };
            let result = take(task);
            if result.is_none() && task.is_some() {
                continue;
            }
            open.extend(check.take());
            row.state = match result {
                Some(Ok(found)) => {
                    self.found += usize::from(!found.manga.is_empty());
                    State::Found(self.found, found)
                }
                Some(Err(error)) => match error.downcast_ref::<Challenge>() {
                    Some(challenge) if !challenge.again => {
                        State::Check(host(&challenge.url).to_owned())
                    }
                    _ => State::Failed(format!("{error:#}.")),
                },
                None => State::Failed("The search ended unexpectedly.".to_owned()),
            };
        }
        // Other sources of the same site may work now.
        for row in &mut self.rows {
            if matches!(&row.state, State::Check(site) if open.contains(site)) {
                row.state = State::Waiting;
            }
        }
        // Those that wait for the user do not count.
        let busy = |r: &&Row| matches!(r.state, State::Asking(_, None));
        let free = AT_ONCE.saturating_sub(self.rows.iter().filter(busy).count());
        let next: Vec<usize> = self
            .wanted(settings)
            .filter(|(_, row)| matches!(row.state, State::Waiting))
            .map(|(at, _)| at)
            .take(free)
            .collect();
        for at in next {
            self.rows[at].state = State::Asking(Some(self.ask(at, false, online, ctx)), None);
        }
    }

    fn wanted<'a>(&'a self, settings: &'a Settings) -> impl Iterator<Item = (usize, &'a Row)> {
        let narrow = is_narrow(self.rows.iter().map(|r| &r.source), settings);
        let all = self.rows.iter().enumerate();
        all.filter(move |(_, r)| !narrow || settings.pinned.contains(&r.source.id))
    }

    pub fn show(&mut self, ui: &mut Ui, online: &Arc<Online>, around: Around<'_>) -> Wish {
        let ctx = ui.ctx().clone();
        let mut wish = Wish::Nothing;
        let mut again = None;
        let name = format!("search for {}", self.query);
        page(ui, &name, (around.width, around.top), |ui| {
            if self
                .rows
                .iter()
                .any(|r| around.settings.pinned.contains(&r.source.id))
            {
                scope(ui, around.settings);
                ui.add_space(8.0);
            }
            if self.moving.is_some() {
                title(ui, &format!("Move “{}” to another source", self.query));
                faint(
                    ui,
                    "Choose it where it should come from. What you read and bookmarked goes \
                     with it, by chapter number.",
                );
                ui.add_space(8.0);
            }
            let rows: Vec<(usize, &Row)> = self.wanted(around.settings).collect();
            let done = rows.iter().filter(|(_, r)| r.is_done()).count();
            let (all, query) = (rows.len(), &self.query);
            if done < all {
                let percent = done * 100 / all;
                words(
                    ui,
                    &format!("Searching for “{query}”: {percent}%, {done} of {all} sources"),
                );
                let size = vec2(ui.available_width(), 4.0);
                let (line, _) = ui.allocate_exact_size(size, Sense::hover());
                let share = done as f32 / all as f32;
                library::progress(ui, line, share, theme::accent(&ctx));
            } else {
                let sources = if all == 1 { "source" } else { "sources" };
                words(ui, &format!("Searched {all} {sources} for “{query}”"));
            }
            // They stand under everything that was found.
            let checks = rows
                .iter()
                .filter(|(_, r)| matches!(r.state, State::Check(_)));
            match checks.count() {
                0 => {}
                1 => faint(ui, "1 source wants a check first. You find it below."),
                n => faint(
                    ui,
                    &format!("{n} sources want a check first. You find them below."),
                ),
            }
            ui.add_space(14.0);

            // In the order they came, so that nothing moves away from under the mouse.
            let mut found: Vec<(usize, &Source, &Found)> = Vec::new();
            for (_, row) in &rows {
                if let State::Found(place, some) = &row.state
                    && !some.manga.is_empty()
                {
                    found.push((*place, &row.source, some));
                }
            }
            found.sort_by_key(|f| f.0);
            for (_, source, some) in found {
                let count = some.manga.len();
                let grid = Grid::new(around.width, around.settings.cover_size, count);
                let shown = count.min(grid.columns());
                ui.horizontal(|ui| {
                    title(ui, &source.name);
                    faint(ui, language(&source.lang));
                    // Its own page opens what is clicked, where this moves it.
                    if (some.more || count > shown)
                        && self.moving.is_none()
                        && theme::chip(ui, "Show all", false)
                            .on_hover_text(format!("Show all from {}", source.name))
                            .clicked()
                    {
                        let more = Found {
                            manga: some.manga.clone(),
                            more: some.more,
                        };
                        wish = Wish::More(source.clone(), query.clone(), more);
                    }
                });
                let size = vec2(around.width, grid.rect(0).height() + 16.0);
                let (area, _) = ui.allocate_exact_size(size, Sense::hover());
                // One more on each side, for the keyboard.
                if !area.expand2(vec2(0.0, size.y)).intersects(ui.clip_rect()) {
                    continue;
                }
                for (place, manga) in some.manga.iter().take(shown).enumerate() {
                    let id = online::cover_id(&source.id, manga.cover());
                    let series = online::series_id(&source.id, manga.url());
                    let known = around.library.series.iter().any(|s| s.key == series);
                    let card = Card {
                        id: &id,
                        title: manga.title(),
                        under: if known { "In your library" } else { "" }.to_owned(),
                        share: 0.0,
                        accent: None,
                        problem: None,
                        finished: false,
                        stars: None,
                        spare: None,
                        badges: (0, 0),
                        bookmark: None,
                    };
                    let rect = grid.rect(place).translate(area.min.to_vec2());
                    let response = ui
                        .push_id((&source.id, place), |ui| {
                            library::card(ui, around.pictures, rect, &card, around.settings)
                        })
                        .inner;
                    around.first.get_or_insert(response.id);
                    if response.clicked() {
                        let series = Series {
                            source: source.id.clone(),
                            site: source.name.clone(),
                            manga: manga.clone(),
                            chapters: Vec::new(),
                        };
                        wish = match self.moving {
                            Some(_) => Wish::Move(series),
                            None => Wish::Open(series),
                        };
                    }
                }
            }

            for (at, row_of) in &rows {
                let (under, label, site) = match &row_of.state {
                    State::Check(site) => {
                        let under = format!("{site} wants to check your browser first");
                        (under, "Complete check", Some(site.clone()))
                    }
                    State::Failed(why) => (why.clone(), "Try again", None),
                    _ => continue,
                };
                let name = &row_of.source.name;
                let line = row(ui, name, &under, &row_of.icon, around.pictures, false);
                line.clone().on_hover_text(&under);
                let mut buttons = side(ui, line.rect);
                if theme::button(&mut buttons, None, label, false)
                    .on_hover_text(format!("{label}: {name}"))
                    .clicked()
                {
                    again = Some((*at, site));
                }
            }

            let names = |fits: &dyn Fn(&State) -> bool| {
                let some = rows.iter().filter(|(_, r)| fits(&r.state));
                let names: Vec<&str> = some.map(|(_, r)| r.source.name.as_str()).collect();
                names.join(", ")
            };
            let asking = names(&|s| matches!(s, State::Asking(..)));
            if !asking.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Spinner::new().size(20.0));
                    faint(ui, &format!("Waiting for {asking}"));
                });
            }
            let nothing = names(&|s| matches!(s, State::Found(_, f) if f.manga.is_empty()));
            if !nothing.is_empty() {
                ui.add_space(6.0);
                faint(ui, &format!("Nothing found in {nothing}"));
            }
        });
        if let Some((at, site)) = again {
            // The user is there now, so the site may open the browser window.
            let task = self.ask(at, true, online, &ctx);
            let site = site.unwrap_or_default();
            self.rows[at].state = State::Asking(Some(task), Some(site));
        }
        wish
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pinned_sources_come_first_and_can_be_the_only_ones() {
        let source = |id: &str, lang: &str| json!({"id": id, "name": id, "lang": lang});
        let installed = |sources: Vec<serde_json::Value>| {
            json!({"package": "p", "name": "P", "version": "1", "code": 1, "key": "k",
                   "icon": "i", "adult": false, "sources": sources})
        };
        let state: Sources = serde_json::from_value(json!({"installed": [
            installed(vec![source("1", "en"), source("2", "fr"), source("3", "all")]),
            installed(vec![source("4", "de")]),
            installed(vec![source("5", "en"), source("6", "ja")]),
        ]}))
        .unwrap();
        let mut settings = Settings {
            only_pinned: true,
            ..Default::default()
        };
        let ids = |settings: &Settings| -> Vec<String> {
            let all = offered(&state, settings);
            all.iter().map(|(_, s)| s.id.clone()).collect()
        };
        let narrow = |settings: &Settings| {
            is_narrow(offered(&state, settings).into_iter().map(|s| s.1), settings)
        };
        assert_eq!(ids(&settings), ["1", "3", "4", "5"]);
        assert!(!narrow(&settings), "without pins, all are searched");
        // One in another language stays, as somebody wanted it.
        settings.pinned = ["5".to_owned(), "6".to_owned()].into();
        assert_eq!(ids(&settings), ["5", "6", "1", "3", "4"]);
        assert!(narrow(&settings));
        settings.only_pinned = false;
        assert!(!narrow(&settings));
    }
}
