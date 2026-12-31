//! Finding the empty border around a page.

use crate::picture::Picture;

/// Part of a page, in its own pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub fn all(page: &Picture) -> Self {
        Self {
            x: 0,
            y: 0,
            width: page.width,
            height: page.height,
        }
    }
}

/// Never cut more than this share from one side, or an almost empty page would be blown up.
const MOST: f32 = 0.3;
/// How far a pixel may be from the paper's colour. Scans and JPEGs are never quite even.
const EVEN: u8 = 30;
/// The share of a line that may be dust.
const DUST: f32 = 0.004;

pub fn content(page: &Picture) -> Area {
    let (w, h) = (page.width, page.height);
    if w < 16 || h < 16 {
        return Area::all(page);
    }
    let row = |y: u32| (0..w).map(move |x| (x, y));
    let top = margin(page, h, |i| row(i).collect());
    let bottom = margin(page, h, |i| row(h - 1 - i).collect());
    // Columns only look at the rows that are left, so a page number does not hide a wide margin.
    let rows = top..h - bottom;
    let left = margin(page, w, |i| rows.clone().map(|y| (i, y)).collect());
    let right = margin(page, w, |i| rows.clone().map(|y| (w - 1 - i, y)).collect());
    Area {
        x: left,
        y: top,
        width: w - left - right,
        height: h - top - bottom,
    }
}

/// How many lines from one side are empty, less a little so the art does not touch the edge.
fn margin(page: &Picture, across: u32, line: impl Fn(u32) -> Vec<(u32, u32)>) -> u32 {
    let light = |(x, y)| {
        let [r, g, b] = page.rgb(x, y);
        ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8) as u8
    };
    let mut first: Vec<u8> = line(0).into_iter().map(light).collect();
    let middle = first.len() / 2;
    let paper = *first.select_nth_unstable(middle).1;
    // Paper is white and page edges are black. Anything between is part of the drawing.
    if (50..205).contains(&paper) {
        return 0;
    }
    let most = (across as f32 * MOST) as u32;
    let empty = (0..most)
        .take_while(|&i| {
            let line = line(i);
            let allowed = (line.len() as f32 * DUST) as usize;
            line.into_iter()
                .filter(|&at| light(at).abs_diff(paper) > EVEN)
                .nth(allowed)
                .is_none()
        })
        .count() as u32;
    empty.saturating_sub(across / 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of `paper` with a dark block from 60,90 to 340,480.
    fn page(paper: u8) -> Picture {
        let mut page = Picture {
            width: 400,
            height: 600,
            grey: true,
            bytes: vec![paper; 240_000],
        };
        for y in 90..480 {
            for x in 60..340 {
                page.bytes[y * 400 + x] = 128;
            }
        }
        page
    }

    #[test]
    fn white_and_black_borders_are_found() {
        for paper in [255, 246, 4] {
            let area = content(&page(paper));
            assert_eq!((area.x, area.y), (58, 87), "paper {paper}");
            assert_eq!((area.width, area.height), (284, 396), "paper {paper}");
        }
    }

    #[test]
    fn dust_does_not_stop_the_crop() {
        let mut page = page(255);
        page.bytes[20 * 400 + 200] = 0;
        assert_eq!(content(&page).y, 87);
    }

    #[test]
    fn grey_backgrounds_and_full_pages_are_kept() {
        let full = page(150);
        assert_eq!(content(&full), Area::all(&full));
    }

    #[test]
    fn an_empty_page_is_not_cut_to_nothing() {
        let empty = Picture {
            width: 400,
            height: 600,
            grey: true,
            bytes: vec![255; 240_000],
        };
        let area = content(&empty);
        assert!(area.width > 150 && area.height > 230, "{area:?}");
    }
}
