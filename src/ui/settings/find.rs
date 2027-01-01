//! Searching the settings: what there is, what fits the words typed, and showing where it is.

use super::{Around, SECTIONS, Section, row};
use crate::{
    search::{fold, is_near},
    ui::{
        controls::{self, Kind},
        theme,
    },
};
use eframe::egui::{
    self, Align, Context, Id, Rect, Role, Stroke, StrokeKind, Ui, WidgetInfo, epaint::Color32,
};

/// Seconds for which a setting that was found stands out.
const GLOW: f64 = 2.4;
/// Seconds in which the page scrolls there. Its height is not known in the first frame.
const SCROLL: f64 = 0.3;

/// Something to find. `label` is what its line or button is called, where `mark` looks for it.
pub struct Entry {
    pub section: Section,
    /// The heading it is under, or the keys of a shortcut.
    part: String,
    pub label: &'static str,
    /// What else people may call it.
    words: &'static str,
}

/// Everything that the card shows now.
pub fn all(around: &Around<'_>) -> Vec<Entry> {
    use Section::*;
    let mut list = Vec::new();
    let mut add = |section, part: &str, entries: &[(&'static str, &'static str)]| {
        list.extend(entries.iter().map(|&(label, words)| Entry {
            section,
            part: part.to_owned(),
            label,
            words,
        }));
    };
    add(
        Reading,
        "Chapters",
        &[
            (
                "Direction",
                "right to left, left to right, rtl, ltr, japanese, western",
            ),
            (
                "Layout",
                "one page, two pages, single, double, spread, side by side",
            ),
            ("Fit", "page, width, full size, zoom, scale"),
            ("Space between pages", "gap, margin"),
            ("Crop borders", "margins, white edges, trim, cut"),
            (
                "Continue to the next chapter",
                "automatic, auto, volume, carry on",
            ),
            ("Panel by panel", "guided view, zoom"),
        ],
    );
    add(
        Reading,
        "Webtoons",
        &[
            (
                "Spot webtoons by themselves",
                "detect, long strip, manhwa, vertical",
            ),
            ("Strip width", "webtoon, size"),
            ("Auto-scroll speed", "automatic, autoscroll, fast, slow"),
            ("Reset reading settings", "default, restore"),
        ],
    );
    add(
        Look,
        "Window",
        &[
            (
                "Colours from covers",
                "colors, theme, accent, background, appearance",
            ),
            ("Cover size", "grid, bigger, smaller, thumbnails"),
        ],
    );
    add(
        Look,
        "Pages",
        &[
            (
                "Behind the page",
                "background, black, grey, gray, paper, white, dark, color",
            ),
            ("Brightness", "dim, dark, night, light"),
            ("Warmth", "blue light, night, eyes, sepia, yellow"),
            ("Scaling", "sharp, smooth, pixels, quality, blurry"),
            ("Reset look", "default, restore, appearance"),
        ],
    );
    add(
        Library,
        "Manga folders",
        &[
            ("Add a manga folder", "directory, path, location"),
            (
                "Look for new chapters",
                "books, scan, refresh, rescan, update",
            ),
        ],
    );
    add(
        Library,
        "Series",
        &[
            ("Sort by", "order, last read, title, newest, rating"),
            (
                "Look up details",
                "anilist, metadata, authors, genres, descriptions, privacy",
            ),
        ],
    );
    if !around.settings.ignored.is_empty() {
        let hidden = "ignored, missing and duplicates, gaps, hidden";
        add(Library, "Series", &[("List again", hidden)]);
    }
    add(
        Library,
        "Mihon backup",
        &[(
            "Import a backup",
            "tachiyomi, tachibk, restore, go back, phone, new profile",
        )],
    );
    add(
        Library,
        "Save folder",
        &[
            (
                "Change save folder",
                "move, storage, location, data, database, path",
            ),
            ("Show in Explorer", "save folder, data, files"),
        ],
    );
    add(
        Profiles,
        "Profiles",
        &[(
            "Add profile",
            "new, user, account, rename, delete, switch, open",
        )],
    );
    if around.settings.has_profiles() && !around.library.folders.is_empty() {
        let words = "which profile a folder is in";
        add(Profiles, "Profiles", &[("Manga folders", words)]);
    }
    add(
        Online,
        "Extensions",
        &[
            ("Language", "english, japanese, translation, sources"),
            ("Show 18+ extensions", "adult, nsfw, mature"),
            (
                "Stores and extensions",
                "sources, repo, repository, install, link, keiyoushi",
            ),
        ],
    );
    if around.online.has_sessions() {
        let words = "forget, sign out, log out, login, cookies, cloudflare, browser";
        add(Online, "Sites", &[("Site sessions", words)]);
    }
    add(Updates, "Updates", &[("Version", "about, check now, new")]);
    if around.update.is_some() {
        let words = "automatic, auto, download, new version, github";
        add(Updates, "Updates", &[("Update by itself", words)]);
    }
    for row in &controls::ALL {
        let mut keys = Vec::new();
        for (kind, name) in controls::KINDS {
            let input = controls::input(around.settings, row.action, kind);
            if !input.is_empty() && kind != Kind::Mouse {
                keys.push(format!(
                    "{} on the {}",
                    controls::shown(input),
                    name.to_lowercase()
                ));
            }
        }
        let keys = keys.join(", ");
        let words = "shortcut, key, button, hotkey, keyboard, mouse, controller, xbox";
        add(Shortcuts, &keys, &[(row.label, words)]);
    }
    list
}

/// How well an entry fits, the lower the better. `None` if some word is not in it.
fn rank(entry: &Entry, typed: &str) -> Option<u8> {
    let label = fold(entry.label);
    let others = format!("{} {}", fold(entry.words), fold(name(entry.section)));
    let others = match entry.section {
        // The keys would fit nearly everything, as single letters.
        Section::Shortcuts => others,
        _ => format!("{others} {}", fold(&entry.part)),
    };
    let starts = |text: &str, word: &str| text.split(' ').any(|w| w.starts_with(word));
    let all = |fits: &dyn Fn(&str) -> bool| typed.split(' ').all(fits);
    let near = |word: &str| {
        let words = label.split(' ').chain(others.split(' '));
        words.into_iter().any(|w| is_near(word, w))
    };
    if label.starts_with(typed) {
        Some(0)
    } else if all(&|word| starts(&label, word)) {
        Some(1)
    } else if all(&|word| starts(&label, word) || starts(&others, word)) {
        Some(2)
    } else if all(&|word| word.len() > 2 && (label.contains(word) || others.contains(word))) {
        Some(3)
    } else if all(&|word| starts(&label, word) || starts(&others, word) || near(word)) {
        Some(4)
    } else {
        None
    }
}

/// The entries that fit what was typed, the best first.
pub fn find(all: Vec<Entry>, typed: &str) -> Vec<Entry> {
    let typed = fold(typed);
    if typed.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, Entry)> = all
        .into_iter()
        .filter_map(|entry| Some((rank(&entry, &typed)?, entry)))
        .collect();
    let best = found.iter().map(|f| f.0).min();
    // Guesses only help where nothing else is found.
    found.retain(|f| f.0 < 4 || best == Some(4));
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

fn name(section: Section) -> &'static str {
    let one = SECTIONS.iter().find(|s| s.0 == section);
    one.map_or("", |s| s.2)
}

/// One line of what was found.
pub fn result(ui: &mut Ui, entry: &Entry) -> egui::Response {
    let section = name(entry.section);
    let place = match entry.part.as_str() {
        "" => section.to_owned(),
        part if part == section => section.to_owned(),
        part => format!("{section}: {part}"),
    };
    let (end, response) = row(ui, entry.label, &place, 30.0, egui::Sense::click());
    response.widget_info(|| {
        let label = format!("{}, {section}", entry.label);
        WidgetInfo::labeled(Role::Link, true, label)
    });
    let area = Rect::from_center_size(end.center(), egui::Vec2::splat(16.0));
    let strong = response.hovered() || response.has_focus();
    let color = if strong { theme::TEXT } else { theme::FAINT };
    crate::ui::icons::draw(ui.painter(), crate::ui::icons::FOLDED, area, color);
    theme::focus(ui, &response, 12);
    response
}

#[derive(Clone)]
struct Found {
    label: &'static str,
    since: f64,
}

fn found_id(ctx: &Context) -> Id {
    Id::unique(("found setting", ctx.viewport_id()))
}

/// Lets the setting with this label stand out for a moment.
pub fn show(ctx: &Context, label: &'static str) {
    let since = ctx.input(|i| i.time);
    let id = found_id(ctx);
    ctx.data_mut(|d| d.insert_temp(id, Found { label, since }));
    ctx.request_repaint();
}

/// Called for every setting, with the place it has. Returns whether it is the one that was found.
pub fn mark(ui: &Ui, rect: Rect, label: &str) -> bool {
    let ctx = ui.ctx();
    let id = found_id(ctx);
    let Some(found) = ctx.data(|d| d.get_temp::<Found>(id)) else {
        return false;
    };
    let age = ctx.input(|i| i.time) - found.since;
    if found.label != label || age > GLOW {
        return false;
    }
    #[cfg(test)]
    ctx.data_mut(|d| d.insert_temp(Id::unique("seen"), true));
    if age < SCROLL {
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    // Steady at first, and then fading.
    let strength = ((GLOW - age) / (GLOW * 0.5)).clamp(0.0, 1.0) as f32;
    let accent = theme::accent(ctx);
    let around = rect.expand2(egui::vec2(8.0, 0.0));
    let fill: Color32 = accent.gamma_multiply(0.14 * strength);
    let edge = Stroke::new(1.5, accent.gamma_multiply(0.9 * strength));
    ui.painter()
        .rect(around, 14, fill, edge, StrokeKind::Inside);
    ctx.request_repaint();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        online::Online,
        store::Settings,
        ui::{Toast, online, settings::Card},
        update::Now,
    };
    use std::{path::Path, sync::Arc};

    /// Calls `check` with a card that has everything there is to find.
    fn with_all(mut check: impl FnMut(&Context, &mut Card, Around<'_>)) {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("browser")).unwrap();
        let online = Arc::new(Online::new(folder.path().into()));
        let mut settings = Settings::default();
        settings.ignored.insert("one".into());
        settings.add_profile("Second");

        let mut library = crate::library::Library::default();
        library.folders = vec![crate::library::Folder {
            number: 1,
            path: folder.path().into(),
            there: true,
        }];
        let ctx = Context::default();
        theme::install(&ctx);
        check(
            &ctx,
            &mut Card::default(),
            Around {
                library: &library,
                settings: &mut settings,
                online: &mut online::Page::new(online),
                saved_in: Path::new("/saved"),
                update: Some(&Now::Newest),
                pads: &[],
                toast: &mut Toast::default(),
            },
        );
    }

    #[test]
    fn everything_found_is_where_the_search_leads() {
        with_all(|ctx, card, around| {
            let entries = all(&around);
            assert!(entries.len() > 50);
            for entry in entries {
                card.close();
                card.toggle(Some(entry.section));
                ctx.data_mut(|d| d.insert_temp(Id::unique("seen"), false));
                show(ctx, entry.label);
                let size = egui::vec2(1200.0, 800.0);
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    let again = Around {
                        library: around.library,
                        settings: around.settings,
                        online: around.online,
                        saved_in: around.saved_in,
                        update: around.update,
                        pads: around.pads,
                        toast: around.toast,
                    };
                    card.show(ui, ui.max_rect(), again);
                });
                // There is no screen to draw them on.
                output.textures_delta.clear();
                let seen = ctx.data(|d| d.get_temp::<bool>(Id::unique("seen")));
                assert_eq!(seen, Some(true), "{}", entry.label);
            }
        });
    }

    #[test]
    fn settings_are_found_by_what_people_call_them() {
        with_all(|_, _, around| {
            let first = |typed: &str| {
                let found = find(all(&around), typed);
                found.first().map(|e| (e.section, e.label))
            };
            for (typed, section, label) in [
                ("crop", Section::Reading, "Crop borders"),
                ("  Borders CROP ", Section::Reading, "Crop borders"),
                ("rtl", Section::Reading, "Direction"),
                ("color", Section::Look, "Colours from covers"),
                ("brightnes", Section::Look, "Brightness"),
                ("brihgtness", Section::Look, "Brightness"),
                ("night", Section::Look, "Brightness"),
                ("anilist", Section::Library, "Look up details"),
                ("tachiyomi", Section::Library, "Import a backup"),
                ("nsfw", Section::Online, "Show 18+ extensions"),
                ("magnifier", Section::Shortcuts, "Magnifier"),
            ] {
                assert_eq!(first(typed), Some((section, label)), "{typed}");
            }
            assert_eq!(first("qqqq"), None);
            assert_eq!(first(" , "), None);
            // Exact words leave out what is only alike.
            let found = find(all(&around), "warmth");
            assert_eq!(found.len(), 1);
        });
    }
}
