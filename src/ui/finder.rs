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

/// How many are not hidden.
pub fn count(library: &Library, settings: &Settings) -> usize {
    let found = &library.findings;
    let gaps = found.gaps.iter().map(|g| &g.key);
    let keys = gaps.chain(found.copies.iter().map(|c| &c.key));
    keys.filter(|key| !settings.hidden.contains(*key)).count()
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
    let found = &library.findings;
    let seen = |key: &String| !settings.hidden.contains(key);
    let gaps: Vec<&Gap> = found.gaps.iter().filter(|g| seen(&g.key)).collect();
    let copies: Vec<&Copies> = found.copies.iter().filter(|c| seen(&c.key)).collect();
    let hidden = found.gaps.len() + found.copies.len() - gaps.len() - copies.len();
    let mut open = None;
    page(ui, "finder", area, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        title(ui, &format!("Missing ({})", gaps.len()));
        if gaps.is_empty() {
            words(ui, "No volume or chapter seems to be missing.");
        } else {
            faint(
                ui,
                "Worked out from the numbers in your file names, and from how many volumes a \
                 series has.",
            );
        }
        for gap in gaps {
            let series = &library.series[gap.series[0]];
            let line = row(
                ui,
                &series.title,
                &missing(gap),
                &series.cover(),
                pictures,
                true,
            );
            hide(ui, line.rect, &gap.key, settings);
            if line.clicked() {
                open = Some(gap.series[0]);
            }
        }
        ui.add_space(20.0);
        title(ui, &format!("There twice ({})", copies.len()));
        if copies.is_empty() {
            words(ui, "No book seems to be there twice.");
        } else {
            faint(
                ui,
                "Nothing is deleted here. \"Show file\" opens its folder, where you can decide.",
            );
        }
        for copies in copies {
            let (s, v) = copies.books[0];
            let first = &library.series[s];
            let label = &first.volumes[v].label;
            let name = if *label == first.title {
                label.clone()
            } else {
                format!("{}, {label}", first.title)
            };
            let why = if copies.same {
                "Exactly the same size, so most likely the same book"
            } else {
                "Named alike. They may be different editions"
            };
            let line = row(ui, &name, why, &first.cover(), pictures, false);
            hide(ui, line.rect, &copies.key, settings);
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
        }
        if hidden > 0 {
            ui.add_space(14.0);
            let label = format!("Show {hidden} hidden");
            if theme::button(ui, None, &label, false).clicked() {
                settings.hidden.clear();
            }
        }
    });
    open
}

fn hide(ui: &mut Ui, line: Rect, key: &str, settings: &mut Settings) {
    if !ui.is_rect_visible(line) {
        return;
    }
    let end = Rect::from_min_max(line.right_top() - vec2(120.0, 0.0), line.max);
    let hide = theme::chip(&mut side(ui, end), "Hide", false);
    if hide
        .on_hover_text("This is fine, so do not show it again")
        .clicked()
    {
        settings.hidden.insert(key.to_owned());
    }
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
