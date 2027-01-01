//! The page with the chapters that came after the first ones of their series, by day.

use super::{
    library::place_for,
    online::{page, row, title, words},
    pane::Place,
    pictures::Pictures,
};
use crate::library::{Library, is_finished};
use eframe::egui::Ui;

const DAY: i64 = 86_400;

/// The day a time in seconds since 1970 falls on, here, with the clock `offset` milliseconds
/// ahead of UTC, as a number of days since 1970.
pub fn day(seconds: i64, offset: i64) -> i64 {
    (seconds + offset / 1000).div_euclid(DAY)
}

/// A day since 1970 written as the year, month and day.
pub fn date(day: i64) -> String {
    // From Howard Hinnant's days_from_civil, turned round.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * of_year + 2) / 153;
    let d = of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year}-{month:02}-{d:02}")
}

/// How many of the updates are not read yet.
pub fn unread(library: &Library) -> usize {
    let open = |&(s, v): &(usize, usize)| !is_finished(&library.series[s].volumes[v]);
    library.updates().iter().filter(|p| open(p)).count()
}

/// `offset` is how many milliseconds the clock here is ahead of UTC, and `now` the seconds since
/// 1970.
pub fn show(
    ui: &mut Ui,
    library: &Library,
    (offset, now): (i64, i64),
    pictures: &mut Pictures,
    area: (f32, f32),
) -> Option<(String, Place)> {
    let mut chosen = None;
    page(ui, "updates", area, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        title(ui, "Updates");
        let updates = library.updates();
        if updates.is_empty() {
            words(ui, "No new chapters yet. They show here once they come.");
            return;
        }
        let today = day(now, offset);
        let mut shown = None;
        for &(s, v) in updates {
            let series = &library.series[s];
            let volume = &series.volumes[v];
            let on = day(volume.added_at, offset);
            if shown != Some(on) {
                shown = Some(on);
                ui.add_space(8.0);
                let name = match today - on {
                    0 => "Today".to_owned(),
                    1 => "Yesterday".to_owned(),
                    _ => date(on),
                };
                words(ui, &name);
            }
            let state = if is_finished(volume) {
                "Read"
            } else if volume.progress.is_some() {
                "Begun"
            } else {
                "New"
            };
            let under = format!("{}, {state}", volume.label);
            let line = row(ui, &series.title, &under, &series.cover(), pictures, true);
            if line.clicked() {
                chosen = Some((volume.id.clone(), place_for(ui)));
            }
        }
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_written_as_dates_here() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(19_723), "2024-01-01");
        assert_eq!(date(19_782), "2024-02-29");
        // 23:30 UTC is the next day two hours ahead.
        assert_eq!(day(23 * 3600 + 1800, 2 * 3_600_000), 1);
        assert_eq!(day(23 * 3600 + 1800, 0), 0);
        assert_eq!(day(1800, -3_600_000), -1);
    }
}
