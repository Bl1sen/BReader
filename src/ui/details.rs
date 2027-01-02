//! What is known about a series, under its cover, and the page to look it up by hand.

use super::{
    icons,
    library::Wish,
    online::{Task, field, page, row, take, trouble, words},
    pane,
    pictures::Pictures,
    theme,
};
use crate::{
    about::About,
    library::Series,
    online::{self, Online, catalogue::Question},
    store::Looked,
};
use eframe::egui::{self, OpenUrl, RichText, Ui, vec2};
use std::sync::Arc;

/// Lines of a description before "Read more".
const LINES: usize = 4;
const TAGS: usize = 6;

/// How the details are shown, kept between two frames.
#[derive(Default)]
pub struct Shown {
    /// The whole description.
    pub all: bool,
    pub height: f32,
}

pub enum Do {
    Nothing,
    Search(String),
    Find,
}

/// "1997, Completed, 27 volumes"
fn facts(about: &About) -> String {
    let count = |n: Option<u32>, one: &str| match n {
        None | Some(0) => String::new(),
        Some(1) => format!("1 {one}"),
        Some(n) => format!("{n} {one}s"),
    };
    let all = [
        about.makers.join(", "),
        about.year.map_or(String::new(), |y| y.to_string()),
        about.status.clone(),
        count(about.volumes, "volume"),
        about
            .score
            .map_or(String::new(), |s| format!("score {s} %")),
    ];
    let all: Vec<String> = all.into_iter().filter(|t| !t.is_empty()).collect();
    all.join(", ")
}

pub fn show(ui: &mut Ui, series: &Series, shown: &mut Shown, wish: &mut Wish) -> Do {
    let about = &series.about;
    let mut what = Do::Nothing;
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    let facts = facts(about);
    if !facts.is_empty() {
        words(ui, &facts);
    }
    let own = crate::search::fold(&series.title);
    let others = about.names.iter().filter(|n| crate::search::fold(n) != own);
    let others: Vec<&str> = others.take(3).map(String::as_str).collect();
    if !others.is_empty() {
        super::online::faint(ui, &format!("Also called {}", others.join(", ")));
    }
    if !about.genres.is_empty() || !about.tags.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for name in about.genres.iter().chain(about.tags.iter().take(TAGS)) {
                let chip = theme::chip(ui, name, false);
                if chip.on_hover_text("Show everything like this").clicked() {
                    what = Do::Search(format!("genre:\"{name}\""));
                }
            }
        });
    }
    if !about.description.is_empty() {
        let mut text = egui::text::LayoutJob::simple(
            about.description.clone(),
            theme::text(15.0),
            theme::SOFT,
            ui.available_width(),
        );
        if !shown.all {
            text.wrap.max_rows = LINES;
        }
        let text = ui.painter().layout_job(text);
        let long = text.elided || shown.all && text.rows.len() > LINES;
        ui.label(text);
        if long {
            let label = if shown.all { "Read less" } else { "Read more" };
            if theme::chip(ui, label, false).clicked() {
                shown.all = !shown.all;
            }
        }
    }
    ui.horizontal_wrapped(|ui| {
        let looked = series.looked.as_ref();
        let known = looked.is_some_and(|l| l.about.is_some());
        let label = if known {
            "Wrong details?"
        } else {
            "Find details"
        };
        if theme::chip(ui, label, false).clicked() {
            what = Do::Find;
        }
        cover_chip(ui, series, "Use the first page as cover", wish);
        if about.link.starts_with("https://") && theme::chip(ui, "Open on AniList", false).clicked()
        {
            ui.ctx().open_url(OpenUrl::new_tab(&about.link));
        }
    });
    what
}

/// Changes between the cover from AniList and its own one, which `own` offers.
pub fn cover_chip(ui: &mut Ui, series: &Series, own: &str, wish: &mut Wish) {
    let (Some(looked), Some(poster)) = (series.looked.as_ref(), series.has_poster()) else {
        return;
    };
    let label = if poster {
        own
    } else {
        "Use the cover from AniList"
    };
    if theme::chip(ui, label, false).clicked() {
        let looked = Looked {
            cover: Some(!poster),
            ..looked.clone()
        };
        *wish = Wish::ask(pane::Wish::Look(series.key.clone(), Box::new(looked)));
    }
}

/// Looks a series up by hand.
pub struct Matcher {
    key: String,
    /// The title that looking up by itself would use.
    title: String,
    text: String,
    old: Looked,
    task: Option<Task<Vec<About>>>,
    found: Option<Vec<About>>,
    problem: Option<String>,
}

impl Matcher {
    pub fn new(series: &Series, online: &Arc<Online>, ctx: &egui::Context) -> Self {
        let mut matcher = Self {
            key: series.key.clone(),
            title: series.search.clone(),
            text: series.search.clone(),
            old: series.looked.clone().unwrap_or_default(),
            task: None,
            found: None,
            problem: None,
        };
        matcher.ask(online, ctx);
        matcher
    }

    fn ask(&mut self, online: &Arc<Online>, ctx: &egui::Context) {
        let (online, text) = (online.clone(), self.text.trim().to_owned());
        if text.is_empty() {
            return;
        }
        (self.found, self.problem) = (None, None);
        self.task = Some(Task::new(ctx, move || {
            online.look_up(&Question::Title(&text))
        }));
    }

    /// Returns true once something was chosen.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        online: &Arc<Online>,
        pictures: &mut Pictures,
        size: (f32, f32),
        wish: &mut Wish,
    ) -> bool {
        match take(&mut self.task) {
            Some(Ok(found)) => self.found = Some(found),
            Some(Err(error)) => self.problem = Some(format!("{error:#}.")),
            None => {}
        }
        let mut chosen = None;
        page(ui, "matcher", size, |ui| {
            words(
                ui,
                "Choose the right one. Only the title you type here is sent to AniList.",
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let room = (ui.available_width() - 130.0).min(520.0);
                let field = field(ui, "details title", &mut self.text, "Title", room, true);
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if theme::button(ui, None, "Search", true).clicked() || enter {
                    self.ask(online, &ui.ctx().clone());
                }
            });
            ui.add_space(10.0);
            if self.task.is_some() {
                ui.add(egui::Spinner::new().size(24.0));
            }
            if let Some(problem) = &self.problem {
                trouble(ui, problem);
            }
            if self.found.as_ref().is_some_and(Vec::is_empty) {
                words(ui, "Nothing found. Try the title in another language.");
            }
            for about in self.found.iter().flatten() {
                let icon = online::icon_id(&about.cover);
                let name = about.names.first().map_or("No title", |n| n);
                if row(ui, name, &facts(about), &icon, pictures, true).clicked() {
                    chosen = Some(Some(about.clone()));
                }
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            if theme::button(ui, Some(icons::CROSS), "Use no details", false).clicked() {
                chosen = Some(None);
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("Details that are in the files themselves always stay.")
                    .font(theme::text(14.0))
                    .color(theme::FAINT),
            );
        });
        let Some(about) = chosen else { return false };
        let looked = Looked {
            title: self.title.clone(),
            about,
            chosen: true,
            cover: self.old.cover,
            ..Default::default()
        };
        *wish = Wish::ask(pane::Wish::Look(self.key.clone(), Box::new(looked)));
        true
    }
}
