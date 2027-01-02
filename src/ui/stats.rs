//! The page with reading statistics.

use super::theme::{self, Room};
use crate::{
    library::{Library, is_finished},
    online,
    store::{Bucket, Stats},
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Rect, ScrollArea, Sense, Ui, UiBuilder, pos2, vec2,
};
use std::collections::HashMap;

const CHART: f32 = 250.0;
/// Room for the numbers beside the chart and the days under it.
const AXIS: f32 = 78.0;
const DAYS: f32 = 28.0;
const TOP: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Span {
    #[default]
    Days,
    Months,
    All,
}

/// `top` is the room for the bar above.
pub fn show(ui: &mut Ui, stats: &Stats, library: &Library, span: &mut Span, width: f32, top: f32) {
    ScrollArea::vertical()
        .id_salt("stats")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.set_width(width);
            ui.add_space(top);
            if stats.seconds == 0 {
                heading(ui, "Nothing to show yet");
                let words =
                    "The time you spend reading is counted from now on. It stays on this PC.";
                line(ui, words, 16.0, theme::SOFT);
                return;
            }
            tiles(ui, stats, library);
            ui.add_space(24.0);
            let (row, _) = ui.allocate_exact_size(vec2(width, 42.0), Sense::hover());
            ui.painter().text(
                row.left_center(),
                Align2::LEFT_CENTER,
                "Reading time",
                theme::bold(20.0),
                theme::TEXT,
            );
            let room = (width - 130.0).min(330.0);
            let area = Rect::from_min_max(pos2(row.right() - room, row.top()), row.max);
            let mut choice = ui.new_child(UiBuilder::new().id_salt("span").max_rect(area));
            let spans = [
                (Span::Days, None, "30 days"),
                (Span::Months, None, "12 months"),
                (Span::All, None, "All time"),
            ];
            theme::choice(&mut choice, "span", span, &spans, Room::All(room));
            ui.add_space(10.0);
            let buckets = match span {
                Span::Days => &stats.days,
                Span::Months => &stats.months,
                Span::All => &stats.all,
            };
            chart(ui, buckets);
            ui.add_space(24.0);
            heading(ui, "Read most");
            most(ui, stats, library);
            ui.add_space(30.0 + super::dock::HEIGHT);
        });
}

fn heading(ui: &mut Ui, words: &str) {
    line(ui, words, 20.0, theme::TEXT);
    ui.add_space(8.0);
}

fn line(ui: &mut Ui, words: &str, size: f32, color: Color32) {
    let font = if size > 18.0 {
        theme::bold(size)
    } else {
        theme::text(size)
    };
    ui.label(egui::RichText::new(words).font(font).color(color));
}

/// The numbers that matter most.
fn tiles(ui: &mut Ui, stats: &Stats, library: &Library) {
    let volumes = library.series.iter().flat_map(|s| &s.volumes);
    let finished = volumes.filter(|v| is_finished(v)).count();
    let days = |n: usize| format!("{n} {}", if n == 1 { "day" } else { "days" });
    let all = [
        (time(stats.seconds), "read in all"),
        (stats.pages.to_string(), "pages turned"),
        (finished.to_string(), "chapters finished"),
        (days(stats.streak), "in a row"),
    ];
    let width = ui.available_width();
    let columns = if width < 640.0 { 2 } else { 4 };
    let one = (width - 12.0 * (columns - 1) as f32) / columns as f32;
    let rows = all.len().div_ceil(columns);
    let size = vec2(width, rows as f32 * 98.0 - 12.0);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    for (place, (number, label)) in all.iter().enumerate() {
        let at = vec2(
            (place % columns) as f32 * (one + 12.0),
            (place / columns) as f32 * 98.0,
        );
        let rect = Rect::from_min_size(area.min + at, vec2(one, 86.0));
        theme::glass(ui.painter(), rect, 18, true);
        let inside = rect.shrink2(vec2(18.0, 13.0));
        let number = theme::one_line(ui, number, theme::bold(27.0), theme::TEXT, inside.width());
        ui.painter().galley(inside.min, number, theme::TEXT);
        ui.painter().text(
            inside.left_bottom(),
            Align2::LEFT_BOTTOM,
            label,
            theme::text(14.0),
            theme::FAINT,
        );
    }
}

fn chart(ui: &mut Ui, buckets: &[Bucket]) {
    let size = vec2(ui.available_width(), CHART);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let plot = Rect::from_min_max(
        pos2(area.left() + AXIS, area.top() + 8.0),
        pos2(area.right(), area.bottom() - DAYS),
    );
    let most = buckets.iter().map(|b| b.seconds).max().unwrap_or(0);
    let step = step(most);
    let steps = (most.div_ceil(step)).max(1);
    let painter = ui.painter().clone();
    for n in 0..=steps {
        let y = plot.bottom() - plot.height() * n as f32 / steps as f32;
        let tint = theme::white(if n == 0 { 0.3 } else { 0.1 });
        painter.hline(plot.x_range(), y, egui::Stroke::new(1.0, tint));
        painter.text(
            pos2(plot.left() - 10.0, y),
            Align2::RIGHT_CENTER,
            if n == 0 { "0".into() } else { time(step * n) },
            theme::text(13.0),
            theme::FAINT,
        );
    }
    let column = plot.width() / buckets.len().max(1) as f32;
    let bar = (column - 4.0).clamp(2.0, 28.0);
    // As many labels as fit, always with the last one, which is today.
    let longest = buckets.iter().map(|b| b.label.len()).max().unwrap_or(0);
    let room = if longest > 6 { 72.0 } else { 54.0 };
    let every = (room / column).ceil().max(1.0) as usize;
    for (place, bucket) in buckets.iter().enumerate() {
        let left = plot.left() + place as f32 * column;
        let hit = Rect::from_min_max(pos2(left, plot.top()), pos2(left + column, area.bottom()));
        let response = ui.interact(hit, ui.scope_id().with(("bar", place)), Sense::hover());
        let middle = left + column / 2.0;
        if response.hovered() {
            painter.rect_filled(
                Rect::from_min_max(hit.min, pos2(hit.right(), plot.bottom())),
                4,
                theme::white(0.07),
            );
        }
        if bucket.seconds > 0 {
            let share = bucket.seconds as f32 / (step * steps) as f32;
            // A minute should still be seen.
            let height = (plot.height() * share).max(3.0);
            let rect = Rect::from_min_max(
                pos2(middle - bar / 2.0, plot.bottom() - height),
                pos2(middle + bar / 2.0, plot.bottom()),
            );
            let round = CornerRadius {
                nw: 4,
                ne: 4,
                sw: 0,
                se: 0,
            };
            painter.rect_filled(rect, round, theme::accent(ui.ctx()));
        }
        if (buckets.len() - 1 - place).is_multiple_of(every) {
            let (font, tint) = (theme::text(13.0), theme::FAINT);
            let words = painter.layout_no_wrap(bucket.label.clone(), font, tint);
            let size = words.size();
            // The last one may be wider than its bar, and stays inside the window.
            let left = (middle - size.x / 2.0).min(area.right() - size.x);
            let at = pos2(left, area.bottom() - DAYS / 2.0 + 2.0 - size.y / 2.0);
            painter.galley(at, words, tint);
        }
        let pages = format!(
            "{} {}",
            bucket.pages,
            if bucket.pages == 1 { "page" } else { "pages" }
        );
        response.on_hover_text(if bucket.seconds == 0 {
            format!("{}\nNothing read", bucket.label)
        } else {
            format!("{}\n{}, {pages}", bucket.label, time(bucket.seconds))
        });
    }
}

/// The time spent on each series, most first. `in_library` gives the title of the series a book
/// is in. Chapters of an online series that is not in the library go together as well; a book
/// outside it that is not online stands alone.
fn totals(
    books: &[(String, String, u64)],
    in_library: impl Fn(&str) -> Option<String>,
) -> Vec<(String, u64)> {
    // By library title, online series or book, with the saved titles of the chapters.
    let mut groups: HashMap<String, (Option<String>, Vec<&str>, u64)> = HashMap::new();
    for (id, title, seconds) in books {
        let (key, name) = match in_library(id) {
            Some(name) => (format!("library:{name}"), Some(name)),
            None => match online::series_of(id) {
                Some(series) => (series.to_owned(), None),
                None => (id.clone(), Some(title.clone())),
            },
        };
        let group = groups.entry(key).or_insert((name, Vec::new(), 0));
        group.1.push(title);
        group.2 += seconds;
    }
    let mut all: Vec<(String, u64)> = groups
        .into_values()
        .map(|(name, titles, seconds)| (name.unwrap_or_else(|| series_title(&titles)), seconds))
        .collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    all
}

/// The series in "Solo Leveling, Chapter 12" and the like: what the titles have in common, up to
/// the last comma in it.
fn series_title(titles: &[&str]) -> String {
    let first = titles.first().copied().unwrap_or_default();
    let mut same = first.len();
    for title in titles {
        let common = first.char_indices().zip(title.chars());
        let upto = common.take_while(|((_, a), b)| a == b).last();
        same = same.min(upto.map_or(0, |((i, c), _)| i + c.len_utf8()));
    }
    let common = &first[..same];
    common
        .rfind(", ")
        .map_or(first, |end| &first[..end])
        .to_owned()
}

/// The series, or books outside the library, with the most time spent.
fn most(ui: &mut Ui, stats: &Stats, library: &Library) {
    let mut all = totals(&stats.books, |id| {
        library.find(id).map(|(series, _)| series.title.clone())
    });
    all.truncate(TOP);
    let longest = all.first().map_or(1, |a| a.1).max(1);
    for (title, seconds) in all {
        let size = vec2(ui.available_width(), 32.0);
        let (row, _) = ui.allocate_exact_size(size, Sense::hover());
        let names = (row.width() * 0.36).min(300.0);
        let words = theme::one_line(ui, &title, theme::text(15.0), theme::TEXT, names - 14.0);
        let at = pos2(row.left(), row.center().y - words.size().y / 2.0);
        ui.painter().galley(at, words, theme::TEXT);
        let room = row.width() - names - 100.0;
        let bar = Rect::from_min_size(
            pos2(row.left() + names, row.center().y - 7.0),
            vec2((room * seconds as f32 / longest as f32).max(3.0), 14.0),
        );
        let round = CornerRadius {
            nw: 0,
            ne: 4,
            sw: 0,
            se: 4,
        };
        ui.painter()
            .rect_filled(bar, round, theme::accent(ui.ctx()));
        ui.painter().text(
            pos2(bar.right() + 10.0, row.center().y),
            Align2::LEFT_CENTER,
            time(seconds),
            theme::text(14.0),
            theme::SOFT,
        );
    }
}

/// "3 h 20 min", or "45 min".
fn time(seconds: u64) -> String {
    // Not "0 min" for a short look.
    let minutes = if seconds == 0 {
        0
    } else {
        seconds.div_ceil(60)
    };
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// The distance between two lines, so that there are at most five and all are round numbers.
fn step(most: u64) -> u64 {
    const MINUTES: [u64; 10] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600];
    let fits = |step: &u64| most.div_ceil(*step) <= 5;
    MINUTES
        .map(|m| m * 60)
        .into_iter()
        .find(fits)
        .unwrap_or_else(|| {
            let hours = most.div_ceil(5 * 3600);
            hours.div_ceil(10) * 10 * 3600
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_is_added_up_by_series() {
        let id = |series: &str, chapter: &str| {
            let series = online::series_id("7", series);
            online::chapter_id(&series, chapter)
        };
        let books = [
            (id("kept", "1"), "Kept, Chapter 1".to_owned(), 60),
            (id("kept", "2"), "Kept, Chapter 2".to_owned(), 60),
            (id("gone", "1"), "Gone, Too, Chapter 1".to_owned(), 100),
            (id("gone", "2"), "Gone, Too, Chapter 2".to_owned(), 100),
            (id("lone", "9"), "Lone, Chapter 9".to_owned(), 30),
            (r"D:\\a.cbz".to_owned(), "a".to_owned(), 50),
            (r"D:\\b.cbz".to_owned(), "b".to_owned(), 40),
        ];
        let in_library = |id: &str| id.contains("kept").then(|| "Kept in library".to_owned());
        assert_eq!(
            totals(&books, in_library),
            [
                ("Gone, Too".to_owned(), 200),
                ("Kept in library".to_owned(), 120),
                ("a".to_owned(), 50),
                ("b".to_owned(), 40),
                ("Lone".to_owned(), 30),
            ]
        );
    }

    #[test]
    fn times_are_short_and_steps_are_round() {
        assert_eq!(time(0), "0 min");
        assert_eq!(time(20), "1 min");
        assert_eq!(time(3600), "1 h");
        assert_eq!(time(12_000), "3 h 20 min");
        for (most, expected) in [
            (0, 60),
            (299, 60),
            (3000, 600),
            (7000, 1800),
            (400_000, 108_000),
        ] {
            assert_eq!(step(most), expected, "{most}");
            assert!(most.div_ceil(step(most)) <= 5);
        }
    }
}
