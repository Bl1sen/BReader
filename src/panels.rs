//! Finding the panels of a page by the gutters between them.
//!
//! The gutters are the paper that can be reached from the edge of the page. What is left are the
//! panels, even slanted ones. Speech bubbles often lie across a gutter and join two panels, so
//! joined ones are cut again where a line is almost entirely gutter.

use crate::{crop::Area, picture::Picture};
use std::ops::Range;

/// Pages are looked at in this many rows or columns, whichever is more.
const CELLS: u32 = 700;
/// How far a pixel may be from the paper's colour.
const EVEN: u8 = 40;
/// The share of a line that has to be gutter to cut there. The rest is a bubble or a sound.
const CUT: f32 = 0.66;
/// The same for the edges of a panel. Lower than all of it, so that dust does not matter.
const TRIM: f32 = 0.9;
/// Shares of the page. Anything smaller is a page number or a word beside the panels.
const SMALLEST: f32 = 0.012;
const NARROWEST: f32 = 0.05;
const MOST: usize = 16;
/// Together, panels fill this share of the space they span. Gutters are narrow.
const FILLED: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cells {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Cells {
    fn width(self) -> usize {
        self.right.saturating_sub(self.left)
    }

    fn height(self) -> usize {
        self.bottom.saturating_sub(self.top)
    }

    fn size(self) -> usize {
        self.width() * self.height()
    }

    fn shared(self, other: Self) -> usize {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
        .size()
    }
}

struct Page {
    width: usize,
    height: usize,
    /// Gutters and margins.
    open: Vec<bool>,
}

/// The panels in no particular order. Empty if the page has only one, or if they cannot be told
/// apart with confidence. Showing the whole page is better than showing half a drawing.
pub fn find(picture: &Picture) -> Vec<Area> {
    let (w, h) = (picture.width, picture.height);
    if w < 64 || h < 64 {
        return Vec::new();
    }
    let step = w.max(h).div_ceil(CELLS);
    let light: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let [r, g, b] = picture.rgb(x, y);
            ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8) as u8
        })
        .collect();
    let edge = || {
        let row = move |y: u32| (0..w).map(move |x| y * w + x);
        let column = move |x: u32| (0..h).map(move |y| y * w + x);
        let all = row(0).chain(row(h - 1)).chain(column(0));
        all.chain(column(w - 1)).map(|at| light[at as usize])
    };
    // White paper, or the black one of flashbacks.
    for range in [180..=255_u8, 0..=60] {
        let mut paper: Vec<u8> = edge().filter(|l| range.contains(l)).collect();
        if paper.len() < 8 {
            continue;
        }
        let middle = paper.len() / 2;
        let paper = *paper.select_nth_unstable(middle).1;
        let page = Page::new(&light, w as usize, h as usize, step as usize, paper);
        let found = page.panels();
        if !found.is_empty() {
            let step = step as usize;
            let area = |c: Cells| Area {
                x: (c.left * step) as u32,
                y: (c.top * step) as u32,
                width: ((c.right * step).min(w as usize) - c.left * step) as u32,
                height: ((c.bottom * step).min(h as usize) - c.top * step) as u32,
            };
            return found.into_iter().map(area).collect();
        }
    }
    Vec::new()
}

impl Page {
    fn new(light: &[u8], w: usize, h: usize, step: usize, paper: u8) -> Self {
        let (width, height) = (w.div_ceil(step), h.div_ceil(step));
        // A thin line has to stay closed, or the paper inside a panel would count as gutter.
        let mut ink = vec![0_usize; width * height];
        for (y, row) in light.chunks_exact(w).enumerate() {
            for (x, l) in row.iter().enumerate() {
                if l.abs_diff(paper) > EVEN {
                    ink[y / step * width + x / step] += 1;
                }
            }
        }
        let enough = (step / 2).max(1);
        let paper: Vec<bool> = ink.into_iter().map(|n| n < enough).collect();
        let mut open = vec![false; width * height];
        let mut next: Vec<usize> = (0..width)
            .flat_map(|x| [x, (height - 1) * width + x])
            .chain((0..height).flat_map(|y| [y * width, y * width + width - 1]))
            .collect();
        while let Some(at) = next.pop() {
            if !paper[at] || open[at] {
                continue;
            }
            open[at] = true;
            next.extend(around(at, width, height));
        }
        Self {
            width,
            height,
            open,
        }
    }

    fn panels(&self) -> Vec<Cells> {
        let page = self.width * self.height;
        let smallest = (page as f32 * SMALLEST) as usize;
        let mut found = Vec::new();
        for part in self.parts() {
            if part.size() >= smallest {
                self.cut(part, &mut found);
            }
        }
        found.retain(|c| {
            c.size() >= smallest
                && c.width() as f32 >= self.width as f32 * NARROWEST
                && c.height() as f32 >= self.height as f32 * NARROWEST
        });
        // One inside another is a picture within the panel.
        found.sort_by_key(|c| std::cmp::Reverse(c.size()));
        let mut panels: Vec<Cells> = Vec::new();
        for c in found {
            if panels.iter().all(|p| p.shared(c) * 2 < c.size()) {
                panels.push(c);
            }
        }
        if self.is_sure(&panels) {
            panels
        } else {
            Vec::new()
        }
    }

    /// Drawings without a frame break into odd pieces that leave much out or are mostly paper.
    fn is_sure(&self, panels: &[Cells]) -> bool {
        if !(2..=MOST).contains(&panels.len()) {
            return false;
        }
        let whole = Cells {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        let full = |c: &Cells| c.size() - self.count(*c);
        let inside: usize = panels.iter().map(full).sum();
        let area: usize = panels.iter().map(|c| c.size()).sum();
        let span = panels.iter().fold(panels[0], |all, c| Cells {
            left: all.left.min(c.left),
            top: all.top.min(c.top),
            right: all.right.max(c.right),
            bottom: all.bottom.max(c.bottom),
        });
        let all = full(&whole);
        inside as f32 >= all as f32 * 0.85
            && inside as f32 >= area as f32 * 0.8
            && area as f32 >= span.size() as f32 * FILLED
            && panels.iter().all(|c| full(c) * 2 >= c.size())
    }

    /// How much of this is gutter.
    fn count(&self, c: Cells) -> usize {
        (c.top..c.bottom)
            .map(|y| {
                let row = &self.open[y * self.width + c.left..y * self.width + c.right];
                row.iter().filter(|open| **open).count()
            })
            .sum()
    }

    /// The bounds of everything that hangs together.
    fn parts(&self) -> Vec<Cells> {
        let mut seen = self.open.clone();
        let mut parts = Vec::new();
        for start in 0..seen.len() {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let mut next = vec![start];
            let mut part = Cells {
                left: usize::MAX,
                top: usize::MAX,
                right: 0,
                bottom: 0,
            };
            while let Some(at) = next.pop() {
                let (x, y) = (at % self.width, at / self.width);
                part.left = part.left.min(x);
                part.top = part.top.min(y);
                part.right = part.right.max(x + 1);
                part.bottom = part.bottom.max(y + 1);
                for near in around(at, self.width, self.height) {
                    if !std::mem::replace(&mut seen[near], true) {
                        next.push(near);
                    }
                }
            }
            parts.push(part);
        }
        parts
    }

    /// The share of gutter in each row or column.
    fn shares(&self, c: Cells, rows: bool) -> Vec<f32> {
        let line = |at: usize| {
            let line = if rows {
                Cells {
                    top: at,
                    bottom: at + 1,
                    ..c
                }
            } else {
                Cells {
                    left: at,
                    right: at + 1,
                    ..c
                }
            };
            self.count(line) as f32 / line.size().max(1) as f32
        };
        let range = if rows {
            c.top..c.bottom
        } else {
            c.left..c.right
        };
        range.map(line).collect()
    }

    fn trimmed(&self, mut c: Cells) -> Cells {
        for rows in [true, false] {
            let shares = self.shares(c, rows);
            let edge = |all: &mut dyn Iterator<Item = &f32>| all.take_while(|s| **s > TRIM).count();
            let (start, end) = (
                edge(&mut shares.iter()),
                edge(&mut shares.iter().rev()).min(shares.len()),
            );
            if start + end >= shares.len() {
                return Cells { right: c.left, ..c };
            }
            if rows {
                (c.top, c.bottom) = (c.top + start, c.bottom - end);
            } else {
                (c.left, c.right) = (c.left + start, c.right - end);
            }
        }
        c
    }

    fn cut(&self, c: Cells, found: &mut Vec<Cells>) {
        let c = self.trimmed(c);
        if c.size() == 0 {
            return;
        }
        let best = |rows: bool| {
            let least = if rows { self.height } else { self.width } as f32 * NARROWEST;
            let shares = self.shares(c, rows);
            gutters(&shares)
                .into_iter()
                .filter(|(at, _)| {
                    at.start as f32 >= least && (shares.len() - at.end) as f32 >= least
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
        };
        let (across, down) = (best(true), best(false));
        let strength = |g: &Option<(Range<usize>, f32)>| g.as_ref().map_or(0.0, |g| g.1);
        let rows = strength(&across) >= strength(&down);
        let Some((at, _)) = (if rows { across } else { down }) else {
            found.push(c);
            return;
        };
        let (mut a, mut b) = (c, c);
        if rows {
            (a.bottom, b.top) = (c.top + at.start, c.top + at.end);
        } else {
            (a.right, b.left) = (c.left + at.start, c.left + at.end);
        }
        self.cut(a, found);
        self.cut(b, found);
    }
}

/// Runs of lines that are mostly gutter, with the highest share in each.
fn gutters(shares: &[f32]) -> Vec<(Range<usize>, f32)> {
    let mut all: Vec<(Range<usize>, f32)> = Vec::new();
    for (at, &share) in shares.iter().enumerate() {
        if share < CUT {
            continue;
        }
        match all.last_mut() {
            Some((run, most)) if run.end == at => {
                run.end = at + 1;
                *most = most.max(share);
            }
            _ => all.push((at..at + 1, share)),
        }
    }
    all
}

fn around(at: usize, width: usize, height: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (at % width, at / width);
    [
        (x > 0).then(|| at - 1),
        (x + 1 < width).then_some(at + 1),
        (y > 0).then(|| at.wrapping_sub(width)),
        (y + 1 < height).then_some(at + width),
    ]
    .into_iter()
    .flatten()
}

/// Puts panels in the order they are read: row by row, and in each row from the side where
/// reading begins. A tall panel beside several others comes before or after all of them.
pub fn sort(panels: &mut [Area], backwards: bool) {
    if panels.len() < 2 {
        return;
    }
    let down = |a: &Area| (a.y, a.y + a.height);
    let along = |a: &Area| (a.x, a.x + a.width);
    if let Some(at) = split(panels, down) {
        let (first, rest) = panels.split_at_mut(at);
        sort(first, backwards);
        sort(rest, backwards);
    } else if let Some(at) = split(panels, along) {
        if backwards {
            panels.rotate_left(at);
            let count = panels.len();
            let (first, rest) = panels.split_at_mut(count - at);
            sort(first, backwards);
            sort(rest, backwards);
        } else {
            let (first, rest) = panels.split_at_mut(at);
            sort(first, backwards);
            sort(rest, backwards);
        }
    } else {
        panels.sort_by_key(|a| {
            let side = if backwards {
                u32::MAX - a.x - a.width
            } else {
                a.x
            };
            (a.y, side)
        });
    }
}

/// Sorts along one direction and returns how many come before the first gap. Slanted panels may
/// overlap a little.
fn split(panels: &mut [Area], ends: impl Fn(&Area) -> (u32, u32)) -> Option<usize> {
    let mut sorted = panels.to_vec();
    sorted.sort_by_key(|a| {
        let (start, end) = ends(a);
        start + end
    });
    let at = (1..sorted.len()).find(|&at| {
        let (before, after) = sorted.split_at(at);
        before.iter().all(|a| {
            after.iter().all(|b| {
                let ((from, to), (start, end)) = (ends(a), ends(b));
                to.saturating_sub(start) * 5 <= (to - from).min(end - start)
            })
        })
    })?;
    panels.copy_from_slice(&sorted);
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 800;
    const H: usize = 1180;

    fn paper(light: u8) -> Picture {
        Picture {
            width: W as u32,
            height: H as u32,
            grey: true,
            bytes: vec![light; W * H],
        }
    }

    /// Fills what lies between two slanted lines, with a frame or as a plain block.
    fn draw(page: &mut Picture, x: Range<usize>, y: Range<usize>, slant: f32, frame: Option<u8>) {
        for py in 0..H {
            for px in x.clone() {
                let shift = ((px as f32 - W as f32 / 2.0) * slant) as i32;
                let at = py as i32 - shift;
                let (top, bottom) = (y.start as i32, y.end as i32);
                if !(top..bottom).contains(&at) {
                    continue;
                }
                let line = px < x.start + 4 || px + 4 >= x.end || at < top + 4 || at + 4 >= bottom;
                page.bytes[py * W + px] = match frame {
                    Some(inside) if !line => inside,
                    _ => 90,
                };
            }
        }
    }

    fn order(page: &Picture, backwards: bool) -> Vec<(u32, u32)> {
        let mut found = find(page);
        sort(&mut found, backwards);
        // Rounded to tell the panels apart easily.
        let round = |n: u32| (n + 25) / 50 * 50;
        found.iter().map(|a| (round(a.x), round(a.y))).collect()
    }

    #[test]
    fn framed_panels_are_read_from_the_right() {
        let mut page = paper(252);
        draw(&mut page, 50..750, 50..400, 0.0, Some(252));
        draw(&mut page, 50..390, 410..750, 0.0, Some(252));
        draw(&mut page, 400..750, 410..750, 0.0, None);
        draw(&mut page, 50..750, 760..1130, 0.0, Some(252));
        assert_eq!(
            order(&page, true),
            [(50, 50), (400, 400), (50, 400), (50, 750)]
        );
        assert_eq!(
            order(&page, false),
            [(50, 50), (50, 400), (400, 400), (50, 750)]
        );
    }

    #[test]
    fn a_bubble_across_the_gutter_does_not_join_panels() {
        let mut page = paper(255);
        draw(&mut page, 50..750, 50..550, 0.0, Some(255));
        draw(&mut page, 50..750, 562..1130, 0.0, None);
        draw(&mut page, 500..660, 480..640, 0.0, Some(255));
        assert_eq!(order(&page, true), [(50, 50), (50, 550)]);
    }

    #[test]
    fn slanted_and_black_gutters_are_understood() {
        for (light, inside) in [(255, 255), (0, 200)] {
            let mut page = paper(light);
            draw(&mut page, 50..750, 150..500, 0.12, Some(inside));
            draw(&mut page, 50..750, 515..1000, 0.12, Some(inside));
            assert_eq!(find(&page).len(), 2, "paper {light}");
            assert!(order(&page, true)[0].1 < 200);
        }
    }

    #[test]
    fn a_tall_panel_comes_before_or_after_its_neighbours() {
        let mut page = paper(255);
        draw(&mut page, 410..750, 50..1130, 0.0, None);
        draw(&mut page, 50..400, 50..580, 0.0, None);
        draw(&mut page, 50..400, 592..1130, 0.0, None);
        assert_eq!(order(&page, true), [(400, 50), (50, 50), (50, 600)]);
        assert_eq!(order(&page, false), [(50, 50), (50, 600), (400, 50)]);
    }

    #[test]
    fn pages_without_clear_panels_stay_whole() {
        assert!(find(&paper(255)).is_empty());
        assert!(find(&paper(90)).is_empty());
        let mut one = paper(255);
        draw(&mut one, 50..750, 50..1130, 0.0, None);
        assert!(find(&one).is_empty());
        // Lines drawn on bare paper, beside one real panel.
        let mut loose = paper(255);
        draw(&mut loose, 50..750, 50..300, 0.0, None);
        for n in 0..9 {
            let y = 380 + n * 80;
            draw(&mut loose, 100 + n * 40..300 + n * 40, y..y + 14, 0.3, None);
        }
        for n in 0..5 {
            draw(
                &mut loose,
                600..640 + n * 20,
                380 + n * 150..470 + n * 150,
                1.0,
                None,
            );
        }
        assert!(find(&loose).is_empty(), "{:?}", find(&loose));
    }

    /// Draws what was found: `SAMPLE=folder cargo test --lib panels -- --ignored`.
    #[test]
    #[ignore = "needs pages"]
    fn sample() {
        let folder = std::env::var("SAMPLE").unwrap();
        let out = std::path::Path::new(&folder).join("../panels");
        std::fs::create_dir_all(&out).unwrap();
        for file in std::fs::read_dir(&folder).unwrap() {
            let file = file.unwrap().path();
            let page = crate::picture::decode(&std::fs::read(&file).unwrap()).unwrap();
            let start = std::time::Instant::now();
            let mut found = find(&page);
            sort(&mut found, true);
            println!(
                "{} {} in {:?}",
                file.display(),
                found.len(),
                start.elapsed()
            );
            let mut image = image::open(&file).unwrap().to_rgb8();
            for (n, a) in found.iter().enumerate() {
                for (x, y, pixel) in image.enumerate_pixels_mut() {
                    let inside = |b: u32| {
                        (a.x + b..a.x + a.width - b).contains(&x)
                            && (a.y + b..a.y + a.height - b).contains(&y)
                    };
                    let square = x >= a.x + 12
                        && y >= a.y + 12
                        && y < a.y + 42
                        && (x - a.x - 12) < 40 * (n as u32 + 1)
                        && (x - a.x - 12) % 40 < 30;
                    if inside(0) && !inside(7) || square {
                        *pixel = image::Rgb([255, 0, 80]);
                    }
                }
            }
            image.save(out.join(file.file_name().unwrap())).unwrap();
        }
    }
}
