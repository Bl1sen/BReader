//! Online books and pictures are named like files, so that the rest of the app can treat them alike:
//! `online:<source>/<manga>` for a series, and `|<chapter>` after it for a chapter.

const BOOK: &str = "online:";
const COVER: &str = "cover:";
const ICON: &str = "icon:";

/// The store does not tell capital letters apart, so they are written as numbers too.
fn encode(text: &str) -> String {
    let mut all = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                all.push(char::from(byte));
            }
            _ => all += &format!("%{byte:02x}"),
        }
    }
    all
}

fn decode(text: &str) -> Option<String> {
    let mut all = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            all.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
        } else {
            all.push(byte);
        }
    }
    String::from_utf8(all).ok()
}

pub fn is_online(id: &str) -> bool {
    id.starts_with(BOOK)
}

pub fn series_id(source: &str, manga: &str) -> String {
    format!("{BOOK}{}/{}", encode(source), encode(manga))
}

pub fn chapter_id(series: &str, chapter: &str) -> String {
    format!("{series}|{}", encode(chapter))
}

/// The series of a chapter.
pub fn series_of(chapter: &str) -> Option<&str> {
    let (series, _) = chapter.split_once('|')?;
    is_online(series).then_some(series)
}

pub fn cover_id(source: &str, link: &str) -> String {
    format!("{COVER}{}/{}", encode(source), encode(link))
}

pub fn cover_of(id: &str) -> Option<(String, String)> {
    let (source, link) = id.strip_prefix(COVER)?.split_once('/')?;
    Some((decode(source)?, decode(link)?)).filter(|(_, link)| !link.is_empty())
}

pub fn icon_id(link: &str) -> String {
    format!("{ICON}{}", encode(link))
}

pub fn icon_of(id: &str) -> Option<String> {
    decode(id.strip_prefix(ICON)?).filter(|link| !link.is_empty())
}

/// Whether `Online::picture` can load it.
pub fn is_picture(id: &str) -> bool {
    id.starts_with(COVER) || id.starts_with(ICON)
}

/// A picture, and the one to take if the first has not the shape of a cover or is not there.
pub fn either(first: &str, other: &str) -> String {
    format!("{first} {other}")
}

/// The pictures that an id from `either` names, or the id alone. Files can have spaces too.
pub fn choices(id: &str) -> impl Iterator<Item = &str> {
    let (first, other) = match id.split_once(' ') {
        Some((first, other)) if is_picture(id) => (first, Some(other)),
        _ => (id, None),
    };
    std::iter::once(first).chain(other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_everything_apart() {
        let link = "https://a.test/Ab|c%20/本?x=1";
        assert_eq!(
            cover_of(&cover_id("42", link)),
            Some(("42".into(), link.into()))
        );
        assert_eq!(icon_of(&icon_id(link)).as_deref(), Some(link));
        assert_eq!(cover_of(&cover_id("42", "")), None);
        let series = series_id("42", "/title/A|b");
        assert_ne!(
            series.to_lowercase(),
            series_id("42", "/title/a|b").to_lowercase()
        );
        let chapter = chapter_id(&series, "/c/1|2");
        assert_eq!(series_of(&chapter), Some(&series[..]));
        assert_eq!(series_of(&series), None);
        assert_eq!(series_of("D:\\a|b"), None);
    }
}
