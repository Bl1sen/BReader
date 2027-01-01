//! Searching the library. The same language describes what belongs in a category:
//! `genre:action,comedy -is:finished year:1990-2005 "exact words"`.

use crate::{
    library::{ONLINE, Series, State},
    store::Status,
};

/// What a series can be found by, in simple letters. Every entry is a line of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    title: String,
    by: String,
    genre: String,
}

/// Small letters without accents, and single spaces instead of everything else.
pub fn fold(text: &str) -> String {
    let mut all = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'è'..='ë' | 'ē' | 'ę' | 'ě' => 'e',
            'ì'..='ï' | 'ī' => 'i',
            'ñ' | 'ń' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ù'..='ü' | 'ū' | 'ů' => 'u',
            'ś' | 'š' => 's',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            '×' => 'x',
            // "Hunter's" is found by "hunters".
            '\'' | '’' | '\u{300}'..='\u{36f}' => continue,
            c => c,
        };
        if c.is_alphanumeric() {
            all.push(c);
        } else if !all.is_empty() && !all.ends_with(' ') {
            all.push(' ');
        }
    }
    all.truncate(all.trim_end().len());
    all
}

fn lines<'a>(all: impl IntoIterator<Item = &'a String>) -> String {
    all.into_iter().map(|one| fold(one) + "\n").collect()
}

impl Words {
    pub fn of(series: &Series) -> Self {
        let about = &series.about;
        Self {
            title: lines(std::iter::once(&series.title).chain(&about.names)),
            by: lines(&about.makers),
            genre: lines(about.genres.iter().chain(&about.tags)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Text {
    text: String,
    /// In quotes, so it is not only a part of something longer.
    whole: bool,
}

impl Text {
    fn is_in(&self, lines: &str) -> bool {
        if self.whole {
            lines.lines().any(|line| line == self.text)
        } else {
            lines.contains(&self.text)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Test {
    Any(Text),
    Title(Text),
    By(Text),
    Genre(Text),
    Status(String),
    Year(u32, u32),
    Score(u32, u32),
    /// Your own rating, in half stars.
    Stars(u32, u32),
    Rated(bool),
    Is(State),
    /// What you said you mean to do with it.
    Marked(Status),
    Note(Text),
    Online(bool),
    Missing,
    /// Not understood, so nothing fits.
    Never,
}

/// One of `tests` has to fit, or none of them.
#[derive(Clone, Debug, PartialEq)]
struct Term {
    not: bool,
    tests: Vec<Test>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    terms: Vec<Term>,
}

const FIELDS: [(&str, &str); 14] = [
    ("note", "note"),
    ("title", "title"),
    ("by", "by"),
    ("author", "by"),
    ("artist", "by"),
    ("genre", "genre"),
    ("tag", "genre"),
    ("status", "status"),
    ("year", "year"),
    ("score", "score"),
    ("rating", "score"),
    ("stars", "stars"),
    ("is", "is"),
    ("has", "is"),
];

/// "1990-2005", "1990-", ">1990", "<80" or "1990".
fn range(text: &str) -> Option<(u32, u32)> {
    range_of(text, |t| t.parse().ok())
}

/// "4.5" stars are 9 halves. There is nothing between two halves.
fn halves(text: &str) -> Option<u32> {
    let halves = text.parse::<f32>().ok()? * 2.0;
    (halves >= 0.0 && halves.fract() == 0.0).then_some(halves as u32)
}

fn range_of(text: &str, number: impl Fn(&str) -> Option<u32>) -> Option<(u32, u32)> {
    let number = |t: &str| number(t.trim());
    if let Some(rest) = text.strip_prefix(">=").or(text.strip_suffix(['-', '+'])) {
        return Some((number(rest)?, u32::MAX));
    }
    if let Some(rest) = text.strip_prefix("<=") {
        return Some((0, number(rest)?));
    }
    if let Some(rest) = text.strip_prefix('>') {
        return Some((number(rest)?.saturating_add(1), u32::MAX));
    }
    if let Some(rest) = text.strip_prefix('<') {
        return Some((0, number(rest)?.checked_sub(1)?));
    }
    match text.split_once('-') {
        Some((from, to)) => Some((number(from)?, number(to)?)),
        None => number(text).map(|n| (n, n)),
    }
}

fn test(field: &str, raw: &str, whole: bool) -> Test {
    let text = Text {
        text: fold(raw),
        whole,
    };
    match field {
        "title" => Test::Title(text),
        "by" => Test::By(text),
        "genre" => Test::Genre(text),
        "status" => Test::Status(text.text),
        "note" => Test::Note(text),
        "year" => range(raw).map_or(Test::Never, |(a, b)| Test::Year(a, b)),
        "score" => range(raw).map_or(Test::Never, |(a, b)| Test::Score(a, b)),
        "stars" => range_of(raw, halves).map_or(Test::Never, |(a, b)| Test::Stars(a, b)),
        "is" => match &text.text[..] {
            "unread" | "new" => Test::Is(State::Unread),
            "reading" | "begun" | "started" => Test::Is(State::Reading),
            "finished" | "read" => Test::Is(State::Finished),
            "online" => Test::Online(true),
            "local" | "file" | "files" => Test::Online(false),
            "planned" | "plan" | "planning" => Test::Marked(Status::Planned),
            "hold" | "onhold" | "held" | "paused" => Test::Marked(Status::OnHold),
            "dropped" => Test::Marked(Status::Dropped),
            "rated" => Test::Rated(true),
            "unrated" => Test::Rated(false),
            "missing" | "gaps" | "incomplete" => Test::Missing,
            _ => Test::Never,
        },
        _ => Test::Any(Text {
            whole: false,
            ..text
        }),
    }
}

/// Words, with what is in quotes kept together. Says where quotes were.
fn split(text: &str) -> Vec<Vec<(String, bool)>> {
    let mut words = Vec::new();
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut open = false;
    for c in text.chars() {
        match c {
            '"' | '“' | '”' => {
                open = !open;
                if open {
                    parts.push((String::new(), true));
                }
            }
            c if c.is_whitespace() && !open => {
                if !parts.is_empty() {
                    words.push(std::mem::take(&mut parts));
                }
            }
            c => match parts.last_mut() {
                Some((part, quoted)) if *quoted == open => part.push(c),
                _ => parts.push((c.to_string(), open)),
            },
        }
    }
    if !parts.is_empty() {
        words.push(parts);
    }
    words
}

/// The words of a search that a site can look for.
/// Filters are left out, as are words that must not be there, and quotes.
pub fn words(text: &str) -> String {
    let mut all = Vec::new();
    for mut parts in split(text) {
        let not =
            !parts[0].1 && parts[0].0.starts_with('-') && (parts[0].0.len() > 1 || parts.len() > 1);
        if not {
            continue;
        }
        let first = &mut parts[0];
        if !first.1
            && let Some((name, rest)) = first.0.split_once(':')
            && let Some(known) = FIELDS.iter().find(|f| f.0.eq_ignore_ascii_case(name))
        {
            if known.1 != "title" {
                continue;
            }
            first.0 = rest.to_owned();
        }
        let word: Vec<&str> = parts.iter().map(|(part, _)| part.trim()).collect();
        let word = word.join(" ");
        if !word.trim().is_empty() {
            all.push(word.trim().to_owned());
        }
    }
    all.join(" ")
}

impl Query {
    pub fn parse(text: &str) -> Self {
        let terms = split(text).into_iter().filter_map(|mut parts| {
            let first = &mut parts[0];
            let not =
                !first.1 && first.0.starts_with('-') && (first.0.len() > 1 || parts.len() > 1);
            let first = &mut parts[0];
            if not {
                first.0.remove(0);
            }
            let mut field = "";
            if !first.1
                && let Some((name, rest)) = first.0.split_once(':')
                && let Some(known) = FIELDS.iter().find(|f| f.0.eq_ignore_ascii_case(name))
            {
                field = known.1;
                first.0 = rest.to_owned();
            }
            let mut tests = Vec::new();
            for (part, quoted) in &parts {
                let some: Vec<&str> = if *quoted || field.is_empty() {
                    vec![part]
                } else {
                    part.split(',').collect()
                };
                for one in some.into_iter().filter(|t| !fold(t).is_empty()) {
                    tests.push(test(field, one, *quoted));
                }
            }
            // "genre:" alone is still being typed.
            (!tests.is_empty()).then_some(Term { not, tests })
        });
        Self {
            terms: terms.collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn fits(&self, series: &Series) -> bool {
        self.terms
            .iter()
            .all(|term| term.not != term.tests.iter().any(|t| t.fits(series, false)))
    }

    /// Lets one wrong letter pass, or two in a long word.
    pub fn nearly_fits(&self, series: &Series) -> bool {
        self.terms
            .iter()
            .all(|term| term.not != term.tests.iter().any(|t| t.fits(series, !term.not)))
    }
}

impl Test {
    fn fits(&self, series: &Series, loose: bool) -> bool {
        let words = &series.words;
        let found = |text: &Text, lines: &str| {
            text.is_in(lines)
                || loose
                    && text
                        .text
                        .split(' ')
                        .all(|one| lines.split_whitespace().any(|w| is_near(one, w)))
        };
        match self {
            Self::Any(text) => {
                [&words.title, &words.by, &words.genre]
                    .iter()
                    .any(|lines| found(text, lines))
                    || !series.note.is_empty() && text.is_in(&fold(&series.note))
            }
            Self::Note(text) => text.is_in(&fold(&series.note)),
            Self::Marked(status) => series.status == Some(*status),
            Self::Title(text) => found(text, &words.title),
            Self::By(text) => found(text, &words.by),
            Self::Genre(text) => found(text, &words.genre),
            Self::Status(text) => fold(&series.about.status).starts_with(&text[..]),
            Self::Year(from, to) => series
                .about
                .year
                .is_some_and(|y| (*from..=*to).contains(&y)),
            Self::Score(from, to) => series
                .about
                .score
                .is_some_and(|s| (*from..=*to).contains(&s)),
            Self::Stars(from, to) => series
                .stars
                .is_some_and(|s| (*from..=*to).contains(&s.halves().into())),
            Self::Rated(rated) => series.stars.is_some() == *rated,
            Self::Is(state) => series.state() == *state,
            Self::Online(online) => (series.folder == ONLINE) == *online,
            Self::Missing => series.gaps,
            Self::Never => false,
        }
    }
}

pub fn is_near(typed: &str, word: &str) -> bool {
    let typed: Vec<char> = typed.chars().collect();
    let word: Vec<char> = word.chars().collect();
    let allowed = match typed.len() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    };
    typed.len().abs_diff(word.len()) <= allowed && distance(&typed, &word) <= allowed
}

/// Letters to add, leave out, change, or swap with the next one.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            rows[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let change = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
                let mut best = change.min(rows[i - 1][j] + 1).min(rows[i][j - 1] + 1);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(rows[i - 2][j - 2] + 1);
                }
                best
            };
        }
    }
    rows[a.len()][b.len()]
}

/// How much alike two titles are, from 0 to 1, by the pairs of letters they share.
pub fn likeness(a: &str, b: &str) -> f32 {
    let (a, b) = (fold(a).replace(' ', ""), fold(b).replace(' ', ""));
    if a == b {
        return if a.is_empty() { 0.0 } else { 1.0 };
    }
    let pairs =
        |text: &str| -> Vec<(char, char)> { text.chars().zip(text.chars().skip(1)).collect() };
    let (a, mut b) = (pairs(&a), pairs(&b));
    let all = a.len() + b.len();
    let mut shared = 0;
    for pair in a {
        if let Some(at) = b.iter().position(|p| *p == pair) {
            b.swap_remove(at);
            shared += 2;
        }
    }
    shared as f32 / all.max(1) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_go_to_sources() {
        assert_eq!(words("Solo Leveling"), "Solo Leveling");
        assert_eq!(words("genre:action is:finished"), "");
        assert_eq!(
            words("\"One Piece\" -is:read title:Naruto -x"),
            "One Piece Naruto"
        );
        assert_eq!(words("Ore no: Kanojo"), "Ore no: Kanojo");
        assert_eq!(words("進撃の巨人"), "進撃の巨人");
    }
    use crate::{about::About, store::Stars};

    fn series() -> Series {
        let mut series = Series::new("k".into(), "Hunter's Café".into(), 1, Vec::new());
        series.describe(About {
            names: vec!["狩人".into()],
            makers: vec!["Kentarō Miura".into()],
            genres: vec!["Action".into(), "Slice of Life".into()],
            tags: vec!["Romance Subplot".into()],
            year: Some(1998),
            score: Some(82),
            status: "Completed".into(),
            ..Default::default()
        });
        series
    }

    #[test]
    fn a_search_understands_fields_quotes_and_exclusions() {
        let series = series();
        for (text, expected) in [
            ("", true),
            ("hunters cafe", true),
            ("狩人", true),
            ("kentaro", true),
            ("cafe romance", true),
            ("cafe horror", false),
            ("-horror", true),
            ("-action", false),
            ("genre:horror,action", true),
            ("genre:slice", true),
            ("genre:\"slice\"", false),
            ("genre:\"Slice of Life\"", true),
            ("genre:\"Horror\",\"Action\"", true),
            ("tag:\"romance\"", false),
            ("\"slice of life\"", true),
            ("title:miura", false),
            ("author:miura", true),
            ("year:1990-2000", true),
            ("year:>1998", false),
            ("year:1998-", true),
            ("score:>=82", true),
            ("-score:<50", true),
            ("status:completed", true),
            ("is:nonsense", false),
            // Still being typed, or not one of ours.
            ("genre:", true),
            ("-", true),
            ("re:zero", false),
            ("\"", true),
        ] {
            assert_eq!(Query::parse(text).fits(&series), expected, "{text}");
        }
        assert!(Query::parse("  genre: ").is_empty());
    }

    #[test]
    fn own_stars_can_be_searched() {
        let rated = |halves: Option<u8>| {
            let mut series = series();
            series.stars = halves.map(Stars::of_halves);
            series
        };
        for (text, none, zero, some) in [
            ("stars:4.5", false, false, true),
            ("stars:>4", false, false, true),
            ("stars:>4.5", false, false, false),
            ("stars:4-5", false, false, true),
            ("stars:<1", false, true, false),
            ("stars:0", false, true, false),
            ("stars:4.3", false, false, false),
            ("is:rated", false, true, true),
            ("is:unrated", true, false, false),
            // What others think stays apart.
            ("score:82", true, true, true),
        ] {
            let query = Query::parse(text);
            assert_eq!(query.fits(&rated(None)), none, "{text}, not rated");
            assert_eq!(query.fits(&rated(Some(0))), zero, "{text}, 0 stars");
            assert_eq!(query.fits(&rated(Some(9))), some, "{text}, 4.5 stars");
        }
    }

    #[test]
    fn a_status_and_notes_can_be_searched() {
        let mut series = series();
        series.status = Some(Status::OnHold);
        series.note = "Wait for the anime".into();
        for (text, expected) in [
            ("is:hold", true),
            ("is:onhold", true),
            ("is:dropped", false),
            ("-is:planned", true),
            ("note:anime", true),
            ("note:manga", false),
            // A word alone looks in notes as well.
            ("anime", true),
        ] {
            assert_eq!(Query::parse(text).fits(&series), expected, "{text}");
        }
        series.status = None;
        assert!(!Query::parse("is:hold").fits(&series));
    }

    #[test]
    fn small_mistakes_are_forgiven() {
        let series = series();
        for (text, expected) in [
            ("huntres", true),
            ("kentaro muira", true),
            ("hnt", false),
            ("berserk", false),
        ] {
            assert_eq!(Query::parse(text).nearly_fits(&series), expected, "{text}");
        }
        assert!(!Query::parse("huntres").fits(&series));
    }

    #[test]
    fn titles_are_compared() {
        assert_eq!(likeness("Spy×Family", "SPY x FAMILY!"), 1.0);
        assert_eq!(likeness("One Piece", "ONE-PIECE"), 1.0);
        assert!(likeness("Monster", "Monster Musume") < 0.8);
    }
}
