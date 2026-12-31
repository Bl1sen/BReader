//! Which pages belong side by side.
//!
//! A printed spread always begins on an even page. So where a file holds a spread as one wide
//! picture, the pages before it must come out even, which tells how the pairs fall.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the reader decided by hand, by the page it was decided on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fix {
    /// This page stands alone, and the pairs after it move along by one.
    Alone,
    /// This page is paired with the next, although it would stand alone.
    Joined,
}

pub type Fixes = BTreeMap<usize, Fix>;

/// First page and, for a pair, the one after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spread {
    pub first: usize,
    pub pair: bool,
}

impl Spread {
    pub fn last(self) -> usize {
        self.first + usize::from(self.pair)
    }

    pub fn contains(self, page: usize) -> bool {
        (self.first..=self.last()).contains(&page)
    }
}

pub fn is_wide(size: (u32, u32)) -> bool {
    size.0 as f32 > size.1 as f32 * 1.05
}

pub fn single(count: usize) -> Vec<Spread> {
    (0..count)
        .map(|first| Spread { first, pair: false })
        .collect()
}

/// `wide` says for each page whether it already is a spread.
pub fn double(wide: &[bool], fixes: &Fixes) -> Vec<Spread> {
    // Without a wide page there is nothing to go by, and the cover alone is the usual way.
    let first_wide = wide.iter().position(|&w| w);
    let odd_one = first_wide.is_some_and(|n| n > 0 && n % 2 == 0);
    let mut spreads = Vec::new();
    let mut at = 0;
    while at < wide.len() {
        let can_pair = !wide[at] && wide.get(at + 1) == Some(&false);
        let alone = match fixes.get(&at) {
            Some(Fix::Alone) => true,
            Some(Fix::Joined) => false,
            // The cover, and one more page where the first spread would otherwise be off by one.
            None => at == 0 || (at == 1 && odd_one),
        };
        let pair = can_pair && !alone;
        spreads.push(Spread { first: at, pair });
        at += 1 + usize::from(pair);
    }
    spreads
}

/// Moves the pairs by one, from `spread` on. Returns whether anything changed.
pub fn shift(wide: &[bool], fixes: &mut Fixes, spread: Spread) -> bool {
    let before = double(wide, fixes);
    let undo = match fixes.get(&spread.first) {
        Some(Fix::Alone) => !spread.pair,
        Some(Fix::Joined) => spread.pair,
        None => false,
    };
    // Later decisions were made for the old pairs, up to the next wide page.
    let end = (spread.first..wide.len())
        .find(|&p| wide[p])
        .unwrap_or(wide.len());
    let old = fixes.clone();
    fixes.retain(|&page, _| page < spread.first || page >= end);
    if !undo {
        let fix = if spread.pair { Fix::Alone } else { Fix::Joined };
        fixes.insert(spread.first, fix);
    }
    if double(wide, fixes) == before {
        *fixes = old;
        return false;
    }
    true
}

/// Webtoons are strips cut into tall pieces. A manga page is about 1.4 times as tall as wide.
pub fn looks_like_webtoon(sizes: &[(u32, u32)]) -> bool {
    let mut tall: Vec<f32> = sizes.iter().map(|s| s.1 as f32 / s.0 as f32).collect();
    if tall.is_empty() {
        return false;
    }
    tall.sort_by(f32::total_cmp);
    let very_tall = tall.iter().filter(|&&t| t > 2.5).count();
    tall[tall.len() / 2] > 1.9 || very_tall * 4 >= tall.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "1 23 4W 56": pages from one, W for wide ones.
    fn shown(wide: &[usize], count: usize, fixes: &Fixes) -> String {
        let wide = flags(wide, count);
        double(&wide, fixes)
            .iter()
            .map(|s| match (s.pair, wide[s.first]) {
                (true, _) => format!("{}-{}", s.first + 1, s.first + 2),
                (_, true) => format!("{}W", s.first + 1),
                _ => format!("{}", s.first + 1),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn flags(wide: &[usize], count: usize) -> Vec<bool> {
        (1..=count).map(|p| wide.contains(&p)).collect()
    }

    #[test]
    fn the_cover_stands_alone() {
        assert_eq!(shown(&[], 6, &Fixes::new()), "1 2-3 4-5 6");
    }

    #[test]
    fn a_wide_page_shows_how_the_pairs_fall() {
        assert_eq!(shown(&[6], 8, &Fixes::new()), "1 2-3 4-5 6W 7-8");
        // One page too many before the spread: the usual pairs would leave page 4 hanging.
        assert_eq!(shown(&[5], 9, &Fixes::new()), "1 2 3-4 5W 6-7 8-9");
        assert_eq!(shown(&[1], 3, &Fixes::new()), "1W 2-3");
        assert_eq!(shown(&[3], 5, &Fixes::new()), "1 2 3W 4-5");
    }

    #[test]
    fn shifting_moves_the_pairs_from_here_on_and_back() {
        let wide = flags(&[8], 12);
        let mut fixes = Fixes::new();
        let usual = "1 2-3 4-5 6-7 8W 9-10 11-12";
        assert_eq!(shown(&[8], 12, &fixes), usual);
        let here = Spread {
            first: 3,
            pair: true,
        };
        assert!(shift(&wide, &mut fixes, here));
        assert_eq!(shown(&[8], 12, &fixes), "1 2-3 4 5-6 7 8W 9-10 11-12");
        let now = Spread {
            first: 3,
            pair: false,
        };
        assert!(shift(&wide, &mut fixes, now));
        assert_eq!(shown(&[8], 12, &fixes), usual);
        assert!(fixes.is_empty());
    }

    #[test]
    fn a_file_without_a_cover_can_start_on_a_pair() {
        let wide = flags(&[], 5);
        let mut fixes = Fixes::new();
        let cover = Spread {
            first: 0,
            pair: false,
        };
        assert!(shift(&wide, &mut fixes, cover));
        assert_eq!(shown(&[], 5, &fixes), "1-2 3-4 5");
        assert!(shift(
            &wide,
            &mut fixes,
            Spread {
                first: 0,
                pair: true
            }
        ));
        assert_eq!(shown(&[], 5, &fixes), "1 2-3 4-5");
    }

    #[test]
    fn a_wide_page_cannot_be_shifted() {
        let wide = flags(&[2], 4);
        let mut fixes = Fixes::new();
        assert!(!shift(
            &wide,
            &mut fixes,
            Spread {
                first: 1,
                pair: false
            }
        ));
        assert!(fixes.is_empty());
    }

    #[test]
    fn every_page_is_shown_once() {
        for bits in 0..1u32 << 9 {
            let wide: Vec<bool> = (0..9).map(|i| bits >> i & 1 == 1).collect();
            let mut pages = Vec::new();
            for spread in double(&wide, &Fixes::new()) {
                pages.extend(spread.first..=spread.last());
            }
            assert_eq!(pages, (0..9).collect::<Vec<_>>());
        }
    }

    #[test]
    fn strips_are_told_from_pages() {
        assert!(looks_like_webtoon(&[(800, 5000), (800, 4000), (800, 1000)]));
        assert!(!looks_like_webtoon(&[(1000, 1450); 20]));
        // A few long credits pages do not make a strip.
        let mut manga = vec![(1000, 1450); 20];
        manga.extend([(1000, 4000); 2]);
        assert!(!looks_like_webtoon(&manga));
    }
}
