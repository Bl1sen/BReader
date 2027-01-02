//! Choosing a profile, and what belongs to each.

use super::{
    icons,
    online::field,
    settings::{button as found, heading, line, words},
    theme,
};
use crate::{
    library::{Library, Series},
    profiles::Profile,
    store::Settings,
};
use eframe::egui::{self, PopupCloseBehavior, Rect, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use std::collections::BTreeSet;

/// The open profile, at the top of the shelves. A click offers the others. Returns whether their
/// settings are wanted.
pub fn button(ui: &mut Ui, settings: &mut Settings) -> bool {
    let size = vec2(ui.available_width(), 42.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let name = settings.profile_title().to_owned();
    let label = format!("Profile {name}");
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let strength = if response.hovered() { 0.2 } else { 0.1 };
    ui.painter().rect_filled(rect, 18, theme::white(strength));
    let icon = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), Vec2::splat(18.0));
    icons::draw(ui.painter(), icons::PERSON, icon, theme::SOFT);
    let fold = Rect::from_center_size(
        pos2(rect.right() - 21.0, rect.center().y),
        Vec2::splat(14.0),
    );
    icons::draw(ui.painter(), icons::UNFOLDED, fold, theme::FAINT);
    let room = rect.width() - 42.0 - 38.0;
    let words = theme::one_line(ui, &name, theme::bold(15.0), theme::TEXT, room);
    let at = pos2(rect.left() + 42.0, rect.center().y - words.size().y / 2.0);
    ui.painter().galley(at, words, theme::TEXT);
    theme::focus(ui, &response, 18);
    let response = response.on_hover_text("Each profile has its own manga and categories");

    let mut more = false;
    let mut open = settings.profile;
    egui::Popup::menu(&response).show(|ui| {
        for profile in &settings.profiles {
            ui.radio_value(&mut open, profile.id, profile.title());
        }
        ui.separator();
        more = ui.button("New or change").clicked();
    });
    settings.open_profile(open);
    more
}

/// The profile's line in a menu, with the list of profiles beside it. Returns whether their
/// settings were asked for.
pub fn menu_line(ui: &mut Ui, settings: &mut Settings) -> bool {
    let label = format!("Profile {}", settings.profile_title());
    let mut more = false;
    let mut open = settings.profile;
    ui.menu_button(label, |ui| {
        for profile in &settings.profiles {
            ui.radio_value(&mut open, profile.id, profile.title());
        }
        ui.separator();
        more = ui.button("New or change").clicked();
    })
    .response
    .on_hover_text("Each profile has its own manga and categories");
    settings.open_profile(open);
    more
}

/// The part of a menu that puts series into profiles.
pub fn of_series(ui: &mut Ui, settings: &mut Settings, series: &[&Series]) {
    let homes = |s: &&Series| settings.homes_of_series(&s.key, s.folder);
    let mut homes: Vec<_> = series.iter().map(homes).collect();
    if boxes(ui, &settings.profiles, &mut homes) {
        for (one, homes) in series.iter().zip(homes) {
            if homes != settings.homes_of_series(&one.key, one.folder) {
                settings.homes.series.insert(one.key.clone(), homes);
            }
        }
    }
}

/// A box for each profile, for all of `homes` together. Each of them stays in one profile at
/// least. Returns whether any changed.
fn boxes(ui: &mut Ui, profiles: &[Profile], homes: &mut [BTreeSet<u32>]) -> bool {
    let mut changed = false;
    for profile in profiles {
        let id = profile.id;
        let inside = homes.iter().filter(|h| h.contains(&id)).count();
        let mut on = inside == homes.len();
        let only = on && homes.iter().all(|h| h.len() == 1);
        let some = !on && inside > 0;
        let line = egui::Checkbox::new(&mut on, profile.title()).indeterminate(some);
        if ui.add_enabled(!only, line).changed() {
            changed = true;
            for one in &mut *homes {
                if on {
                    one.insert(id);
                } else if one.len() > 1 {
                    one.remove(&id);
                }
            }
        }
    }
    changed
}

/// The section of the settings.
#[derive(Default)]
pub struct Profiles {
    /// The name of the one to be made.
    new: String,
    /// Was asked to delete this one, and waits for a second click.
    deleting: Option<u32>,
}

impl Profiles {
    pub fn show(&mut self, ui: &mut Ui, library: &Library, settings: &mut Settings) {
        heading(ui, "Profiles");
        words(
            ui,
            "Each profile shows its own manga and has its own categories. Your place in every \
             chapter, your stats and all other settings are shared.",
        );
        ui.add_space(6.0);
        let (mut open, mut delete) = (None, None);
        for at in 0..settings.profiles.len() {
            let id = settings.profiles[at].id;
            let all = library.series.iter();
            let inside = |s: &&Series| settings.homes_of_series(&s.key, s.folder).contains(&id);
            let series = all.filter(inside).count();
            let note = match settings.categories_in(&settings.profiles[at]) {
                1 => format!("{series} series, 1 category"),
                count => format!("{series} series, {count} categories"),
            };
            let title = settings.profiles[at].title().to_owned();
            let several = settings.has_profiles();
            line(
                ui,
                &title,
                &note,
                440.0_f32.min(ui.available_width() * 0.7),
                |ui| {
                    if several {
                        let sure = self.deleting == Some(id);
                        let label = if sure { "Really delete" } else { "Delete" };
                        let button = theme::button(ui, None, label, false);
                        button.widget_info(|| {
                            WidgetInfo::labeled(Role::Button, true, format!("{label} {title}"))
                        });
                        let hint = "Its manga stays in the library. What is in no other profile goes \
                                to the first one. Its categories are deleted.";
                        if button.on_hover_text(hint).clicked() {
                            if sure {
                                delete = Some(id);
                            } else {
                                self.deleting = Some(id);
                            }
                        }
                        if settings.profile != id {
                            let button = theme::button(ui, None, "Open", false);
                            button.widget_info(|| {
                                WidgetInfo::labeled(Role::Button, true, format!("Open {title}"))
                            });
                            if button.clicked() {
                                open = Some(id);
                            }
                        }
                    }
                    let width = ui.available_width();
                    let name = &mut settings.profiles[at].name;
                    field(ui, &format!("profile {id}"), name, "Name", width, true);
                },
            );
        }
        if let Some(id) = open {
            settings.open_profile(id);
        }
        if let Some(id) = delete {
            settings.remove_profile(id);
            self.deleting = None;
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 170.0).min(300.0);
            let typed = field(
                ui,
                "new profile",
                &mut self.new,
                "Name of a new one",
                width,
                true,
            );
            let enter = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let named = !self.new.trim().is_empty();
            let add = ui.add_enabled_ui(named, |ui| {
                found(ui, Some(icons::PLUS), "Add profile", true).clicked()
            });
            if named && (add.inner || enter) {
                settings.add_profile(&self.new);
                self.new.clear();
            }
        });
        if !settings.has_profiles() {
            return;
        }
        ui.add_space(6.0);
        words(
            ui,
            "To choose for one series, right-click it in the library. Online series go into the \
             profile that is open when you add them.",
        );
        if library.folders.is_empty() {
            return;
        }
        ui.add_space(18.0);
        heading(ui, "Manga folders");
        words(
            ui,
            "Everything in a folder is in these profiles, also what comes later, except for series \
             that you chose profiles for.",
        );
        for folder in &library.folders {
            let path = folder.path.display().to_string();
            line(ui, &path, "", 240.0, |ui| {
                let mut homes = settings.homes_of_folder(folder.number);
                let names: Vec<&str> = settings
                    .profiles
                    .iter()
                    .filter(|p| homes.contains(&p.id))
                    .map(Profile::title)
                    .collect();
                let label = match names[..] {
                    [one] if one.chars().count() <= 20 => one.to_owned(),
                    [_] => "1 profile".to_owned(),
                    _ => format!("{} profiles", names.len()),
                };
                let button = theme::button(ui, None, &label, false);
                button.widget_info(|| {
                    WidgetInfo::labeled(Role::Button, true, format!("Profiles of {path}"))
                });
                egui::Popup::menu(&button)
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        if boxes(ui, &settings.profiles, std::slice::from_mut(&mut homes)) {
                            settings.homes.folders.insert(folder.number, homes.clone());
                        }
                    });
            });
        }
    }
}
