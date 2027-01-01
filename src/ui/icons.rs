//! Line icons on a 20 × 20 grid, written like SVG paths. Knows only straight lines.

use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke, epaint::PathShape, vec2};

pub const BACK: &str = "M12 4l-6 6 6 6";
pub const FORWARD: &str = "M8 4l6 6-6 6";
pub const FOLDER: &str = "M2.5 5h5l2 2h8v9h-15z";
pub const FILE: &str = "M5 2.5h6l4 4v11h-10zM11 2.5v4h4";
pub const ONE: &str = "M5 3h10v14h-10z";
pub const TWO: &str = "M2 4h8v12h-8zM10 4h8v12h-8z";
pub const STRIP: &str = "M6 1v18M14 1v18M6 7h8M6 13h8";
pub const SHIFT: &str = "M2 5h5v10h-5zM13 5h5v10h-5zM8.5 10h3M10 8.5l1.5 1.5-1.5 1.5";
pub const CROP: &str = "M5 1v14h14M1 5h14v14";
pub const LENS: &str =
    "M8.5 3l3.9 1.6 1.6 3.9-1.6 3.9-3.9 1.6-3.9-1.6-1.6-3.9 1.6-3.9zM12.6 12.6l5 5M8.5 6v5M6 8.5h5";
pub const TUNE: &str = "M3 5h14M3 10h14M3 15h14M7 3v4M13 8v4M8 13v4";
/// A funnel.
pub const FILTER: &str = "M2 3h16l-6 7.5v5.5l-4 2v-7.5z";
pub const GEAR: &str = "M8.4 4.1l0.3-2.6 2.6 0 0.3 2.6 1.4 0.6 2.1-1.7 1.9 1.9-1.7 2 0.6 1.5 2.6 0.3 0 2.6-2.6 0.3-0.6 1.4 1.7 2.1-1.9 1.9-2.1-1.7-1.4 0.6-0.3 2.6-2.6 0-0.3-2.6-1.5-0.6-2 1.7-1.9-1.9 1.7-2-0.6-1.5-2.6-0.3 0-2.6 2.6-0.3 0.6-1.5-1.7-2 1.9-1.9 2 1.7z\
                        M11 7.5l1.5 1.5 0 2-1.5 1.5-2 0-1.5-1.5 0-2 1.5-1.5z";
pub const HIDE: &str = "M3 7v-4h4M13 3h4v4M17 13v4h-4M7 17h-4v-4";
pub const PAUSE: &str = "M7 4v12M13 4v12";
pub const DOWN: &str = "M10 3v13M5 11l5 5 5-5";

pub const WORLD: &str = "M17 10l-2 5-5 2-5-2-2-5 2-5 5-2 5 2zM3 10h14M10 3l-3 7 3 7 3-7z";
/// Books on a shelf.
pub const SHELF: &str = "M3 3h3.5v14h-3.5zM6.5 3h3.5v14h-3.5zM12 4l2.8-0.8 3.2 12.6-2.8 0.8z";
pub const OPEN: &str = "M10 5.5v11M10 5.5l-2.5-1.5h-5.5v11h5.5l2.5 1.5 2.5-1.5h5.5v-11h-5.5z";
pub const SHUT: &str = "M4 3h12v14h-12zM7 3v14";
pub const BARS: &str = "M4 17v-6M10 17v-13M16 17v-9";
/// Moves something up or down a list.
pub const MOVE: &str = "M10 2v16M6 6l4-4 4 4M6 14l4 4 4-4";
/// Where new things come in.
pub const INBOX: &str = "M3 11h4l1 2h4l1-2h4M3 11l2-7h10l2 7v5h-14z";
/// Two books, and room for one between them.
pub const MISSING: &str = "M2.5 4h4v12h-4zM13.5 4h4v12h-4zM10 4v2M10 9v2M10 14v2";
pub const TAG: &str = "M3 3h7l7 7-7 7-7-7zM6 6h1.5";
pub const SEEK: &str =
    "M8.5 3l3.9 1.6 1.6 3.9-1.6 3.9-3.9 1.6-3.9-1.6-1.6-3.9 1.6-3.9zM12.6 12.6l5 5";
pub const UNFOLDED: &str = "M5 8l5 5 5-5";
pub const FOLDED: &str = "M8 5l5 5-5 5";
pub const PIN: &str = "M6 3h8M8 3v5l-3 4h10l-3-4v-5M10 12v6";
pub const MENU: &str = "M3 5h14M3 10h14M3 15h14";
pub const CROSS: &str = "M4 4l12 12M16 4l-12 12";
pub const PANELS: &str = "M3 3h14v14h-14zM3 9h14M11 9v8";
pub const PLUS: &str = "M10 4v12M4 10h12";
pub const PLAY: &str = "M6 3.5l10 6.5-10 6.5z";
pub const PERSON: &str = "M8.5 3h3l2 2v3l-2 2h-3l-2-2v-3zM3.5 17v-2l2.5-2h8l2.5 2v2";
pub const CHECK: &str = "M3.5 10.5l4.5 4.5 8.5-10";
pub const SORT: &str = "M6 3v14M3 14l3 3 3-3M11 5h7M11 10h5M11 15h3";
pub const AGAIN: &str = "M16.5 10l-2 4.5-4.5 2-4.5-2-2-4.5 2-4.5 4.5-2 4.5 2 1.5 2M16.5 3v4.5h-4.5";

pub fn draw(painter: &Painter, icon: &str, area: Rect, color: Color32) {
    let scale = area.width() / 20.0;
    let stroke = Stroke::new(1.7 * scale, color);
    for (points, closed) in lines(icon) {
        let points: Vec<Pos2> = points
            .into_iter()
            .map(|(x, y)| area.min + vec2(x, y) * scale)
            .collect();
        painter.add(if closed {
            PathShape::closed_line(points, stroke)
        } else {
            PathShape::line(points, stroke)
        });
    }
}

type Line = (Vec<(f32, f32)>, bool);

fn lines(path: &str) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut at = (0.0, 0.0);
    let mut rest = path;
    while let Some(command) = rest.chars().next() {
        rest = &rest[1..];
        let end = rest.find(char::is_alphabetic).unwrap_or(rest.len());
        let numbers = numbers(&rest[..end]);
        rest = &rest[end..];
        match command {
            'M' => {
                at = (numbers[0], numbers[1]);
                lines.push((vec![at], false));
                continue;
            }
            'z' => {
                if let Some(line) = lines.last_mut() {
                    line.1 = true;
                }
                continue;
            }
            _ => {}
        }
        let steps: Vec<(f32, f32)> = match command {
            'h' => numbers.iter().map(|&x| (x, 0.0)).collect(),
            'v' => numbers.iter().map(|&y| (0.0, y)).collect(),
            _ => numbers
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| (p[0], p[1]))
                .collect(),
        };
        for (x, y) in steps {
            at = (at.0 + x, at.1 + y);
            if let Some(line) = lines.last_mut() {
                line.0.push(at);
            }
        }
    }
    lines
}

/// "6-6 6" is three numbers: a minus sign also begins a new one.
fn numbers(text: &str) -> Vec<f32> {
    text.replace('-', " -")
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_understood() {
        assert_eq!(
            lines("M12 4l-6 6 6-6M1 1h2v3z"),
            [
                (vec![(12.0, 4.0), (6.0, 10.0), (12.0, 4.0)], false),
                (vec![(1.0, 1.0), (3.0, 1.0), (3.0, 4.0)], true)
            ]
        );
    }
}
