//! The page with missing volumes and books that are there twice.

use super::{
    library::{Wish, place_for},
    online::{faint, page, row, side, title, words},
    pane,
    pictures::Pictures,
    theme,
};
use crate::{
    finder::{Copies, Gap, Unit, ranges},
    library::Library,
    store::Settings,
};
use eframe::egui::{Rect, Ui, vec2};
use std::path::{Path, PathBuf};

/// How many are neither hidden nor ignored.
pub fn count(library: &Library, settings: &Settings) -> usize {
    library.findings.only(settings, false).count()
}

fn missing(gap: &Gap) -> String {
    let one = gap.missing.len() == 1 && gap.missing[0].0 == gap.missing[0].1;
    let unit = match (gap.unit, one) {
        (Unit::Volume, true) => "Volume",
        (Unit::Volume, false) => "Volumes",
        (Unit::Chapter, true) => "Chapter",
        (Unit::Chapter, false) => "Chapters",
        (Unit::Book, true) => "Number",
        (Unit::Book, false) => "Numbers",
    };
    format!(
        "{unit} {} missing. You have {} of {}",
        ranges(&gap.missing),
        gap.have,
        gap.all
    )
}

pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / f64::from(1 << 20);
    match mb {
        0.0..0.1 => format!("{} KB", bytes.div_ceil(1024)),
        0.1..10.0 => format!("{mb:.1} MB"),
        10.0..1000.0 => format!("{mb:.0} MB"),
        _ => format!("{:.1} GB", mb / 1024.0),
    }
}

/// Returns the place of a series to open.
pub fn show(
    ui: &mut Ui,
    library: &Library,
    settings: &mut Settings,
    pictures: &mut Pictures,
    area: (f32, f32),
    wish: &mut Wish,
) -> Option<usize> {
    let found = library.findings.only(settings, false);
    let hidden = library.findings.only(settings, true);
    let mut open = None;
    page(ui, "finder", area, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        title(ui, &format!("Missing ({})", found.gaps.len()));
        if found.gaps.is_empty() {
            words(ui, "No volume or chapter seems to be missing.");
        } else {
            faint(
                ui,
                "Worked out from the numbers in your file names, and from how many volumes a \
                 series has.",
            );
        }
        for gap in &found.gaps {
            let (line, choice) = gap_row(ui, library, gap, pictures, false);
            match choice {
                Some(Choice::Hide) => gap.hide(&mut settings.hidden),
                Some(Choice::Ignore) => _ = settings.ignored.insert(gap.key.clone()),
                _ if line => open = Some(gap.series[0]),
                _ => {}
            }
        }
        ui.add_space(20.0);
        title(ui, &format!("There twice ({})", found.copies.len()));
        if found.copies.is_empty() {
            words(ui, "No chapter seems to be there twice.");
        } else {
            faint(
                ui,
                "Nothing is deleted here. \"Show file\" opens its folder, where you can decide.",
            );
        }
        for copies in &found.copies {
            let key = copies.key.clone();
            match copies_rows(ui, library, copies, pictures, false, wish) {
                Some(Choice::Hide) => _ = settings.hidden.insert(key),
                Some(Choice::Ignore) => _ = settings.ignored.insert(key),
                _ => {}
            }
        }
        if hidden.count() == 0 {
            return;
        }
        ui.add_space(20.0);
        let id = ui.scope_id().with("hidden");
        let mut shown = ui.data(|d| d.get_temp(id).unwrap_or(false));
        let verb = if shown { "Close" } else { "Show" };
        let label = format!("{verb} hidden ({})", hidden.count());
        if theme::button(ui, None, &label, false).clicked() {
            shown = !shown;
            ui.data_mut(|d| d.insert_temp(id, shown));
        }
        if !shown {
            return;
        }
        for gap in &hidden.gaps {
            let (line, choice) = gap_row(ui, library, gap, pictures, true);
            match choice {
                Some(Choice::ShowAgain) => gap.show_again(&mut settings.hidden),
                Some(Choice::Ignore) => _ = settings.ignored.insert(gap.key.clone()),
                _ if line => open = Some(gap.series[0]),
                _ => {}
            }
        }
        for copies in &hidden.copies {
            let key = copies.key.clone();
            match copies_rows(ui, library, copies, pictures, true, wish) {
                Some(Choice::ShowAgain) => _ = settings.hidden.remove(&key),
                Some(Choice::Ignore) => _ = settings.ignored.insert(key),
                _ => {}
            }
        }
    });
    open
}

#[derive(Clone, Copy)]
enum Choice {
    Hide,
    ShowAgain,
    Ignore,
}

/// Whether the series was clicked, and which button was.
fn gap_row(
    ui: &mut Ui,
    library: &Library,
    gap: &Gap,
    pictures: &mut Pictures,
    hidden: bool,
) -> (bool, Option<Choice>) {
    let series = &library.series[gap.series[0]];
    let (name, cover) = (&series.title, series.cover());
    let line = row(ui, name, &missing(gap), &cover, pictures, true);
    (line.clicked(), decide(ui, line.rect, hidden))
}

/// Returns which button was clicked.
fn copies_rows(
    ui: &mut Ui,
    library: &Library,
    copies: &Copies,
    pictures: &mut Pictures,
    hidden: bool,
    wish: &mut Wish,
) -> Option<Choice> {
    let (s, v) = copies.books[0];
    let first = &library.series[s];
    let label = &first.volumes[v].label;
    let name = if *label == first.title {
        label.clone()
    } else {
        format!("{}, {label}", first.title)
    };
    let why = if copies.same {
        "Exactly the same size, so most likely the same chapter"
    } else {
        "Named alike. They may be different editions"
    };
    let line = row(ui, &name, why, &first.cover(), pictures, false);
    let choice = decide(ui, line.rect, hidden);
    for &(s, v) in &copies.books {
        let volume = &library.series[s].volumes[v];
        let mut about = Vec::new();
        about.extend(volume.pages.map(|n| format!("{n} pages")));
        about.extend(volume.size.map(size));
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            if theme::chip(ui, "Show file", false).clicked() {
                let path = PathBuf::from(&volume.id);
                *wish = Wish::ask(pane::Wish::Reveal(path));
            }
            if theme::chip(ui, "Read", false).clicked() {
                *wish = Wish::open(&volume.id, place_for(ui));
            }
            let text = format!("{}   {}", volume.id, about.join(", "));
            let font = theme::text(14.0);
            let room = ui.available_width();
            let text = theme::one_line(ui, &text, font, theme::SOFT, room);
            ui.label(text).on_hover_text(&volume.id);
        });
    }
    ui.add_space(8.0);
    choice
}

/// The buttons at the end of a row. Returns which one was clicked.
fn decide(ui: &mut Ui, line: Rect, hidden: bool) -> Option<Choice> {
    if !ui.is_rect_visible(line) {
        return None;
    }
    let end = Rect::from_min_max(line.right_top() - vec2(220.0, 0.0), line.max);
    let ui = &mut side(ui, end);
    ui.spacing_mut().item_spacing.x = 8.0;
    let (choice, label, hint) = if hidden {
        (
            Choice::ShowAgain,
            "Show again",
            "Puts this back on the list",
        )
    } else {
        (
            Choice::Hide,
            "Hide",
            "Puts this away. You find it at the end of the page",
        )
    };
    let mut chosen = None;
    // From right to left.
    for (choice, label, hint) in [
        (
            Choice::Ignore,
            "Ignore",
            "Removes this from the list for good. Your files stay as they are",
        ),
        (choice, label, hint),
    ] {
        let button = theme::chip(ui, label, false).on_hover_text(hint);
        if button.clicked() {
            chosen = Some(choice);
        }
    }
    chosen
}

/// Opens the folder of a file, with the file marked.
pub fn reveal(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // It reads its line by itself, so the quotes have to be exactly here.
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()?;
    }
    #[cfg(not(windows))]
    {
        let folder = path.parent().unwrap_or(path);
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(program).arg(folder).spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        for (bytes, expected) in [
            (10, "1 KB"),
            (1_500_000, "1.4 MB"),
            (150 << 20, "150 MB"),
            (2 << 30, "2.0 GB"),
        ] {
            assert_eq!(size(bytes), expected);
        }
    }
}
