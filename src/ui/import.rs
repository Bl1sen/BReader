//! What the app does to import a backup, and to go back to how the library was before.

use super::{App, online::Task, start};
use crate::{
    home::{self, COPIES},
    library::{Ask, ONLINE},
    mihon::{Backup, Needed},
    mine::{Gone, Mine},
    profiles::Profile,
    store::{
        Settings, Store,
        import::{Imported, Restored, Way},
    },
};
use anyhow::Result;
use eframe::egui::{Context, ViewportId};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

enum Done {
    Imported(Way, Imported, Vec<Needed>),
    Restored(Box<Restored>),
}

/// The library is changed on another thread, and the settings once that is done.
pub struct Importing {
    window: ViewportId,
    mine: Mine,
    gone: Gone,
    /// The profile that was open before one was made for the backup.
    before: Option<u32>,
    task: Task<Done>,
}

impl Importing {
    /// Changes the settings like the library.
    fn settle(&self, done: &Done, settings: &mut Settings) {
        // Another profile may have been opened meanwhile.
        let open = settings.profile;
        settings.open_profile(self.mine.profile);
        match done {
            Done::Imported(way, done, _) => {
                if *way == Way::Replace {
                    self.mine.leave(&self.gone, settings);
                }
                for (id, there) in &done.series {
                    if !there {
                        settings.put_series(id);
                    } else if !settings.has_series(id, ONLINE) {
                        settings.share_series(id, ONLINE);
                    }
                }
                settings.categories.clone_from(&done.categories);
            }
            Done::Restored(done) => {
                self.mine.leave(&self.gone, settings);
                let there = |key: &str| done.there.contains(key);
                done.mine.back(&done.folders, there, settings);
            }
        }
        settings.open_profile(open);
    }
}

/// `new` is the name of the profile that was made for the backup.
fn describe(done: &Done, new: Option<&str>) -> String {
    let Done::Imported(way, done, _) = done else {
        return "Your library is as it was before.".to_owned();
    };
    let all = done.series.len();
    let mut text = match way {
        _ if let Some(new) = new => format!("{all} series came into the new profile “{new}”."),
        Way::Replace => format!("Your library was replaced. It has {all} series now."),
        Way::Union if done.new == all => format!("{all} series were added."),
        Way::Union => format!(
            "{} series were added. {} were in your library already.",
            done.new,
            all - done.new
        ),
    };
    if done.empty > 0 {
        text += &format!(
            " {} came without chapters, and show up once their sources were asked for them.",
            done.empty
        );
    }
    text
}

impl App {
    /// Shows what can be done with a backup.
    pub fn read_backup(&mut self, file: &Path, window: ViewportId, ctx: &Context) {
        let at = self.panes.iter().position(|p| p.id == window);
        self.panes[at.unwrap_or(0)].card.read_backup(file, ctx);
    }

    pub(super) fn import(
        &mut self,
        backup: Arc<Backup>,
        way: Way,
        new: Option<String>,
        window: ViewportId,
        ctx: &Context,
    ) {
        if self.importing.is_some() {
            return;
        }
        // It is open and empty, so the backup cannot change what the others have, and going back
        // empties it again.
        let before = new.map(|name| {
            let before = self.settings.profile;
            let id = self.settings.add_profile(&name);
            self.settings.open_profile(id);
            before
        });
        self.change(window, ctx, move |store, mine, gone, copies| {
            let done = store.import(&backup, way, mine, gone, copies)?;
            Ok(Done::Imported(way, done, backup.needed()))
        });
        if let Some(importing) = &mut self.importing {
            importing.before = before;
        }
    }

    pub(super) fn restore(&mut self, copy: PathBuf, window: ViewportId, ctx: &Context) {
        self.change(window, ctx, move |store, mine, gone, copies| {
            let done = store.restore(&copy, mine, gone, copies)?;
            Ok(Done::Restored(Box::new(done)))
        });
    }

    fn change(
        &mut self,
        window: ViewportId,
        ctx: &Context,
        work: impl FnOnce(&mut Store, &Mine, &Gone, &Path) -> Result<Done> + Send + 'static,
    ) {
        if self.importing.is_some() {
            return;
        }
        // The copy has to be complete.
        self.save_all(true);
        self.save_settings();
        self.reload();
        let mine = Mine::of(&self.library, &self.settings);
        let gone = mine.gone(&self.library, &self.settings);
        let (database, for_mine, for_gone) = (self.database.clone(), mine.clone(), gone.clone());
        let using = home::using(&database);
        let task = Task::new(ctx, move || {
            let _using = using;
            let copies = database.with_file_name(COPIES);
            work(&mut Store::open(&database)?, &for_mine, &for_gone, &copies)
        });
        self.importing = Some(Importing {
            window,
            mine,
            gone,
            before: None,
            task,
        });
        for pane in &mut self.panes {
            pane.card.import.work();
        }
    }

    /// Looks whether the library was changed. As the app ends, there is no `ctx`, and this waits.
    pub(super) fn collect_import(&mut self, ctx: Option<&Context>) {
        let Some(importing) = &self.importing else {
            return;
        };
        let result = match ctx {
            Some(_) => importing.task.ready(),
            None => importing.task.wait(),
        };
        let Some(result) = result else { return };
        let Some(importing) = self.importing.take() else {
            return;
        };
        let mut empty = false;
        let shown = match result {
            Ok(done) => {
                importing.settle(&done, &mut self.settings);
                self.save_settings();
                self.recent = start::recent(&self.store);
                self.reload();
                // Folders that came back may hold something else by now.
                self.librarian.ask(Ask::Scan);
                let made = importing.before.and_then(|_| {
                    let mut all = self.settings.profiles.iter();
                    all.find(|p| p.id == importing.mine.profile)
                });
                let text = describe(&done, made.map(Profile::title));
                let needed = match done {
                    Done::Imported(_, done, needed) => {
                        empty = done.empty > 0;
                        needed
                    }
                    Done::Restored(_) => Vec::new(),
                };
                Ok((text, needed))
            }
            Err(error) => {
                if let Some(before) = importing.before {
                    if self.settings.profile == importing.mine.profile {
                        self.settings.open_profile(before);
                    }
                    self.settings.remove_profile(importing.mine.profile);
                    self.save_settings();
                    self.reload();
                }
                Err(format!("{error:#}."))
            }
        };
        let mut told = false;
        for pane in &mut self.panes {
            if pane.id == importing.window && pane.card.is_open() {
                pane.card.import.finish(shown.clone());
                told = true;
            } else {
                pane.card.import.end();
            }
        }
        if !told {
            let text = shown.map_or_else(|why| why, |(text, _)| text);
            self.say(importing.window, text);
        }
        if let Some(ctx) = ctx.filter(|_| empty) {
            self.update_online(|series| series.chapters.is_empty(), ctx);
        }
    }
}
