//! Importing a backup of Mihon, as a part of the library's settings.

use super::{Around, Wish, heading, line, words};
use crate::{
    home::COPIES,
    mihon::{self, Backup, Needed},
    mine::Mine,
    store::{
        Settings,
        import::{self, Copy, Way},
    },
    ui::{
        Picking, icons,
        online::{self, Task, take, trouble},
        pane, theme,
    },
};
use eframe::egui::{Context, Ui};
use std::{path::Path, sync::Arc};

/// Sources named one by one. The page with online sources has all of them.
const NAMED: usize = 8;

#[derive(Default)]
enum Step {
    #[default]
    Nothing,
    Reading(Option<Task<Backup>>),
    /// What to do with the backup.
    Choose {
        backup: Arc<Backup>,
        way: Way,
        /// It goes into a new profile instead.
        apart: bool,
        /// The name of that one.
        name: String,
        /// "Replace" was clicked, and has to be confirmed.
        sure: bool,
    },
    /// Whether to go back to this copy.
    Back(Copy),
    Working,
    Done {
        text: String,
        needed: Vec<Needed>,
    },
    Failed(String),
}

#[derive(Default)]
pub struct Import {
    step: Step,
    /// Read from the disk when they are first shown.
    copies: Option<Vec<Copy>>,
}

fn series(count: usize) -> String {
    format!("{count} series")
}

fn folders(count: usize) -> String {
    match count {
        1 => "1 folder".to_owned(),
        count => format!("{count} folders"),
    }
}

impl Import {
    pub fn read(&mut self, file: &Path, ctx: &Context) {
        if matches!(self.step, Step::Working) {
            return;
        }
        let file = file.to_owned();
        let task = Task::new(ctx, move || mihon::open(&file));
        self.step = Step::Reading(Some(task));
    }

    /// Whether it needs the place of the other settings.
    pub fn is_open(&self) -> bool {
        !matches!(self.step, Step::Nothing)
    }

    /// The library is being changed.
    pub fn work(&mut self) {
        self.step = Step::Working;
    }

    /// Shows what came of it. `needed` are the sources that the series use.
    pub fn finish(&mut self, result: Result<(String, Vec<Needed>), String>) {
        self.copies = None;
        self.step = match result {
            Ok((text, needed)) => Step::Done { text, needed },
            Err(why) => Step::Failed(why),
        };
    }

    /// It is over, and another window tells about it.
    pub fn end(&mut self) {
        self.step = Step::Nothing;
        self.copies = None;
    }

    /// The card was closed. Nothing stays half chosen.
    pub fn forget(&mut self) {
        self.copies = None;
        if !matches!(self.step, Step::Working) {
            self.step = Step::Nothing;
        }
    }

    /// Among the other settings of the library.
    pub fn line(&mut self, ui: &mut Ui, around: &Around<'_>, wish: &mut Wish) {
        heading(ui, "Mihon backup");
        let note = "Brings in the series, chapters, categories and your places from a backup that \
                    you made in Mihon.";
        line(ui, "Import a backup", note, 150.0, |ui| {
            if theme::button(ui, Some(icons::FILE), "Choose file", false).clicked() {
                *wish = Wish::Ask(pane::Wish::Pick(Picking::Backup));
            }
        });
        let folder = around.saved_in.join(COPIES);
        let copies = self.copies.get_or_insert_with(|| import::copies(&folder));
        // Each profile goes back to its own. Those of deleted ones can be used in any.
        let settings = &around.settings;
        let known = |id: u32| settings.profiles.iter().any(|p| p.id == id);
        let mut copies = copies
            .iter()
            .filter(|c| c.profile == settings.profile || !known(c.profile))
            .peekable();
        if copies.peek().is_none() {
            return;
        }
        ui.add_space(10.0);
        words(ui, "Your library was saved before each import:");
        for copy in copies {
            let held = format!("{} and {}", series(copy.series), folders(copy.folders));
            let note = format!("{}. It had {held}.", copy.why);
            line(ui, &copy.made, &note, 130.0, |ui| {
                let button = theme::button(ui, None, "Go back", false);
                let name = format!("Go back to {}", copy.made);
                if button.on_hover_text(name).clicked() {
                    self.step = Step::Back(copy.clone());
                }
            });
        }
    }

    /// In the place of the other settings, from the choice of a file to what came of it.
    pub fn show(&mut self, ui: &mut Ui, around: &Around<'_>, wish: &mut Wish) {
        if let Step::Reading(task) = &mut self.step
            && let Some(result) = take(task)
        {
            self.step = match result {
                Ok(backup) => Step::Choose {
                    backup: Arc::new(backup),
                    way: Way::Union,
                    apart: false,
                    name: free_name(around.settings),
                    sure: false,
                },
                Err(error) => Step::Failed(format!("{error:#}.")),
            };
        }
        heading(ui, "Mihon backup");
        ui.add_space(6.0);
        let mut next = None;
        match &mut self.step {
            Step::Nothing => {}
            Step::Reading(_) => wait(ui, "Reading the backup."),
            Step::Working => wait(ui, "Changing your library. Keep the app open."),
            Step::Choose {
                backup, way, sure, ..
            } if *sure => {
                let mine = Mine::of(around.library, around.settings);
                let whose = match mine.name.is_empty() {
                    true => "your library".to_owned(),
                    false => format!("the library of the profile “{}”", mine.name),
                };
                online::words(
                    ui,
                    &format!(
                        "Replace {whose}? All {} and {} leave it, and your categories too. The {} \
                         from the backup take their place.",
                        series(mine.series.len()),
                        folders(mine.folders.len()),
                        series(backup.kept()),
                    ),
                );
                if !mine.name.is_empty() {
                    ui.add_space(4.0);
                    online::words(ui, "Other profiles keep everything they have.");
                }
                ui.add_space(4.0);
                online::words(
                    ui,
                    "Your manga files are not touched. Your library is saved first, and you can go \
                     back to it here.",
                );
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    if theme::button(ui, None, "Cancel", false).clicked() {
                        *sure = false;
                    }
                    if theme::button(ui, None, "Yes, replace my library", true).clicked() {
                        *wish = Wish::Ask(pane::Wish::Import(backup.clone(), *way, None));
                    }
                });
            }
            Step::Choose {
                backup,
                way,
                apart,
                name: new,
                sure,
            } => {
                online::words(ui, &contents(backup));
                if around.settings.has_profiles() {
                    ui.add_space(4.0);
                    let name = around.settings.profile_title();
                    let text = match apart {
                        true => "It goes into a new profile.".to_owned(),
                        false => format!("It goes into the open profile, “{name}”."),
                    };
                    online::words(ui, &text);
                }
                ui.add_space(14.0);
                for (one, name, note) in [
                    (
                        Way::Union,
                        "Combine",
                        "Keeps everything you have and adds what is in the backup. Where both have \
                         a chapter, the one read further counts.",
                    ),
                    (
                        Way::Replace,
                        "Replace",
                        "Takes everything out of your library first, so that it holds only what is \
                         in the backup. Your files stay on the disk.",
                    ),
                ] {
                    if super::option(ui, name, note, !*apart && *way == one).clicked() {
                        (*way, *apart) = (one, false);
                    }
                }
                let note = "Makes a profile that holds only what is in the backup, and opens it. \
                            Your other profiles keep their manga and categories. Your places are \
                            shared, so where both have a chapter, the one read further counts.";
                if super::option(ui, "New profile", note, *apart).clicked() {
                    (*way, *apart) = (Way::Union, true);
                }
                if *apart {
                    ui.add_space(8.0);
                    let width = ui.available_width().min(300.0);
                    online::field(
                        ui,
                        "backup profile",
                        new,
                        "Name of the profile",
                        width,
                        true,
                    );
                }
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    if theme::button(ui, None, "Cancel", false).clicked() {
                        next = Some(Step::Nothing);
                    }
                    let label = match way {
                        _ if *apart => "Import as a new profile",
                        Way::Union => "Combine with my library",
                        Way::Replace => "Replace my library",
                    };
                    let ready = !*apart || !new.trim().is_empty();
                    let go = ui
                        .add_enabled_ui(ready, |ui| theme::button(ui, None, label, true).clicked());
                    if go.inner {
                        match way {
                            Way::Union => {
                                let name = apart.then(|| new.clone());
                                let ask = pane::Wish::Import(backup.clone(), *way, name);
                                *wish = Wish::Ask(ask);
                            }
                            Way::Replace => *sure = true,
                        }
                    }
                });
                missing(ui, &backup.needed(), around, wish);
            }
            Step::Back(copy) => {
                online::words(
                    ui,
                    &format!(
                        "Go back to your library of {}? It had {} and {}. What is in your library \
                         now leaves it.",
                        copy.made,
                        series(copy.series),
                        folders(copy.folders),
                    ),
                );
                ui.add_space(4.0);
                online::words(
                    ui,
                    "Your manga files are not touched. Your library of today is saved first too.",
                );
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    if theme::button(ui, None, "Yes, go back", true).clicked() {
                        *wish = Wish::Ask(pane::Wish::Restore(copy.file.clone()));
                    }
                    if theme::button(ui, None, "Cancel", false).clicked() {
                        next = Some(Step::Nothing);
                    }
                });
            }
            Step::Done { text, needed } => {
                online::words(ui, text);
                ui.add_space(14.0);
                if theme::button(ui, Some(icons::CHECK), "Done", true).clicked() {
                    next = Some(Step::Nothing);
                }
                missing(ui, needed, around, wish);
            }
            Step::Failed(why) => {
                trouble(ui, why);
                ui.add_space(14.0);
                if theme::button(ui, None, "Close", false).clicked() {
                    next = Some(Step::Nothing);
                }
            }
        }
        if let Some(next) = next {
            self.step = next;
        }
    }
}

/// For the profile of a backup, and not taken yet.
fn free_name(settings: &Settings) -> String {
    let taken = |name: &str| settings.profiles.iter().any(|p| p.title() == name);
    let mut name = "Mihon".to_owned();
    let mut number = 2;
    while taken(&name) {
        name = format!("Mihon {number}");
        number += 1;
    }
    name
}

fn wait(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        online::words(ui, text);
    });
}

fn contents(backup: &Backup) -> String {
    let chapters: usize = backup.entries.iter().map(|e| e.series.chapters.len()).sum();
    let mut text = format!(
        "This backup has {}, {chapters} chapters and {}.",
        series(backup.kept()),
        match backup.categories.len() {
            1 => "1 category".to_owned(),
            count => format!("{count} categories"),
        }
    );
    if backup.local > 0 {
        text += &format!(
            " {} more {} made of files on your phone. They are not in the backup, so copy them \
             to a manga folder on this PC.",
            series(backup.local),
            if backup.local == 1 { "is" } else { "are" },
        );
    }
    text
}

/// The sources whose extensions are not installed.
fn missing(ui: &mut Ui, needed: &[Needed], around: &Around<'_>, wish: &mut Wish) {
    let missing: Vec<&Needed> = needed
        .iter()
        .filter(|n| !around.online.has(&n.id))
        .collect();
    if missing.is_empty() {
        return;
    }
    ui.add_space(20.0);
    heading(ui, "Missing sources");
    words(
        ui,
        "These series come into your library, but they can only be read once the extensions of \
         their sources are installed.",
    );
    for one in missing.iter().take(NAMED) {
        line(ui, &one.name, &series(one.series), 0.0, |_| {});
    }
    if missing.len() > NAMED {
        ui.add_space(6.0);
        words(ui, &format!("And {} more.", missing.len() - NAMED));
    }
    ui.add_space(10.0);
    if theme::button(ui, Some(icons::WORLD), "Show in Online sources", false).clicked() {
        *wish = Wish::Sources;
    }
}
