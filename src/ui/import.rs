//! What the app does to import a backup, and to go back to how the library was before.

use super::{App, Changed, online::Task, start};
use crate::{
    home::{self, COPIES},
    library::Ask,
    mihon::Backup,
    store::{
        Store,
        import::{Mine, Way},
    },
};
use anyhow::Result;
use eframe::egui::{Context, ViewportId};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

impl App {
    /// Shows what can be done with a backup.
    pub fn read_backup(&mut self, file: &Path, window: ViewportId, ctx: &Context) {
        let at = self.panes.iter().position(|p| p.id == window);
        self.panes[at.unwrap_or(0)].card.read_backup(file, ctx);
    }

    /// Everything that is in the library.
    fn mine(&self) -> Mine {
        Mine {
            count: self.library.series.len() + self.library.empty.len(),
            series: self.library.from_online().map(|s| s.id()).collect(),
            folders: self.library.folders.iter().map(|f| f.number).collect(),
            categories: self.settings.categories.clone(),
        }
    }

    pub(super) fn import(
        &mut self,
        backup: Arc<Backup>,
        way: Way,
        window: ViewportId,
        ctx: &Context,
    ) {
        self.change(window, ctx, move |store, mine, copies| {
            let done = store.import(&backup, way, mine, copies)?;
            let mut text = match way {
                Way::Replace => format!(
                    "Your library was replaced. It has {} series now.",
                    done.series.len()
                ),
                Way::Union => format!(
                    "{} series were added. {} were in your library already.",
                    done.new,
                    done.series.len() - done.new
                ),
            };
            if done.empty > 0 {
                text += &format!(
                    " {} came without chapters, and show up once their sources were asked for them.",
                    done.empty
                );
            }
            Ok(Changed {
                categories: done.categories,
                text,
                needed: backup.needed(),
                empty: done.empty > 0,
            })
        });
    }

    pub(super) fn restore(&mut self, copy: PathBuf, window: ViewportId, ctx: &Context) {
        self.change(window, ctx, move |store, mine, copies| {
            Ok(Changed {
                categories: store.restore(&copy, mine, copies)?,
                text: "Your library is as it was before.".to_owned(),
                needed: Vec::new(),
                empty: false,
            })
        });
    }

    fn change(
        &mut self,
        window: ViewportId,
        ctx: &Context,
        work: impl FnOnce(&mut Store, &Mine, &Path) -> Result<Changed> + Send + 'static,
    ) {
        if self.importing.is_some() {
            return;
        }
        // The copy has to be complete.
        self.save_all(true);
        self.save_settings();
        self.reload();
        let mine = self.mine();
        let database = self.database.clone();
        let using = home::using(&database);
        let task = Task::new(ctx, move || {
            let _using = using;
            let copies = database.with_file_name(COPIES);
            work(&mut Store::open(&database)?, &mine, &copies)
        });
        self.importing = Some((window, task));
        for pane in &mut self.panes {
            pane.card.import.work();
        }
    }

    pub(super) fn finish_import(
        &mut self,
        window: ViewportId,
        result: Result<Changed>,
        ctx: Option<&Context>,
    ) {
        let mut empty = false;
        let shown = match result {
            Ok(changed) => {
                empty = changed.empty;
                self.settings.categories = changed.categories;
                self.save_settings();
                self.recent = start::recent(&self.store);
                self.reload();
                // Folders that came back may hold something else by now.
                self.librarian.ask(Ask::Scan);
                Ok((changed.text, changed.needed))
            }
            Err(error) => Err(format!("{error:#}.")),
        };
        for pane in &mut self.panes {
            if pane.id == window && pane.card.is_open() {
                pane.card.import.finish(shown.clone());
            } else {
                pane.card.import.finish(Ok(Default::default()));
                pane.card.import.forget();
            }
        }
        let window = self.panes.iter().find(|p| p.id == window);
        if !window.is_some_and(|p| p.card.is_open()) {
            let text = shown.map_or_else(|why| why, |(text, _)| text);
            self.say(ViewportId::ROOT, text);
        }
        if let Some(ctx) = ctx.filter(|_| empty) {
            self.update_online(|series| series.chapters.is_empty(), ctx);
        }
    }
}
