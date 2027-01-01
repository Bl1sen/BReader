//! Sources that series of the library need, but whose extensions are not installed. This happens
//! with series from a backup, or after an extension was removed.

use super::{Around, Go, Page, View, faint, install, row, shop, side, title};
use crate::{mihon, online, ui::theme};
use eframe::egui::Ui;
use std::sync::Arc;

impl Page {
    pub fn has(&self, source: &str) -> bool {
        self.online.state().source(source).is_some()
    }

    pub(super) fn missing(
        &mut self,
        ui: &mut Ui,
        state: &online::State,
        around: &mut Around<'_>,
    ) -> Option<Go> {
        let series = around.library.from_online().map(Arc::as_ref);
        let mut needed = mihon::needed(series);
        needed.retain(|n| state.source(&n.id).is_none());
        if needed.is_empty() {
            return None;
        }
        let mut go = None;
        ui.add_space(18.0);
        title(ui, "Missing sources");
        faint(
            ui,
            "Series in your library need these. Install their extensions to read them.",
        );
        ui.add_space(6.0);
        for source in needed {
            // Stores do not say the numbers of their sources, so only the name can tell.
            let same = |offer: &&shop::Extension| {
                let name = source.name.to_lowercase();
                let mut sources = offer.sources.iter();
                offer.jar.is_some()
                    && state.installed.iter().all(|i| i.package != offer.package)
                    && sources.any(|s| s.name.to_lowercase() == name)
            };
            let offers = state.stores.iter().zip(&state.offers);
            let mut offers = offers
                .flat_map(|(store, all)| all.iter().filter(same).map(move |one| (one, &store.key)));
            let only = offers.next().filter(|_| offers.next().is_none());
            let under = match only.and_then(|(one, _)| self.problems.get(&one.package)) {
                Some(problem) => problem.clone(),
                None => format!("{} series in your library", source.series),
            };
            let line = row(ui, &source.name, &under, "", around.pictures, false);
            let mut buttons = side(ui, line.rect);
            match only {
                Some((one, _)) if self.busy.contains_key(&one.package) => {
                    buttons.add_space(12.0);
                    buttons.add(eframe::egui::Spinner::new().size(24.0));
                }
                Some((one, key)) => {
                    let button = theme::button(&mut buttons, None, "Install", true);
                    if button
                        .on_hover_text(format!("Install {}", one.name))
                        .clicked()
                    {
                        let task = install(ui.ctx(), &self.online, one, key);
                        self.problems.remove(&one.package);
                        self.busy.insert(one.package.clone(), task);
                    }
                }
                None => {
                    let button = theme::button(&mut buttons, None, "Find", false);
                    if button
                        .on_hover_text(format!("Look for {} among the extensions", source.name))
                        .clicked()
                    {
                        self.search.clone_from(&source.name);
                        go = Some(Go::To(View::Stores));
                    }
                }
            }
        }
        go
    }
}
