//! What is known about a series: from the files themselves, from its source, or looked up.

use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    /// The title first, then others it is known by.
    pub names: Vec<String>,
    pub description: String,
    /// Writers and artists.
    pub makers: Vec<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub year: Option<u32>,
    /// "Ongoing", "Completed" and so on.
    pub status: String,
    /// How many there are in all.
    pub volumes: Option<u32>,
    pub chapters: Option<u32>,
    /// From 0 to 100.
    pub score: Option<u32>,
    /// A picture on the internet.
    pub cover: String,
    /// Its page, and its number there.
    pub link: String,
    pub number: Option<u64>,
    /// Who translated this one book. Not the same for the whole series, so it is kept elsewhere.
    #[serde(skip)]
    pub translator: String,
}

fn add(to: &mut Vec<String>, new: impl IntoIterator<Item = String>) {
    for one in new {
        let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
        if !one.is_empty() && !to.iter().any(|old| old.eq_ignore_ascii_case(&one)) {
            to.push(one);
        }
    }
}

fn list(text: &str) -> impl Iterator<Item = String> {
    text.split([',', ';']).map(str::to_owned)
}

impl About {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Fills in what is missing here. Genres and the like are put together.
    pub fn join(&mut self, other: &Self) {
        add(&mut self.names, other.names.iter().cloned());
        if self.makers.is_empty() {
            self.makers.clone_from(&other.makers);
        }
        add(&mut self.genres, other.genres.iter().cloned());
        add(&mut self.tags, other.tags.iter().cloned());
        for (mine, theirs) in [
            (&mut self.description, &other.description),
            (&mut self.status, &other.status),
            (&mut self.cover, &other.cover),
            (&mut self.link, &other.link),
        ] {
            if mine.is_empty() {
                mine.clone_from(theirs);
            }
        }
        self.year = self.year.or(other.year);
        self.volumes = self.volumes.max(other.volumes);
        self.chapters = self.chapters.max(other.chapters);
        self.score = self.score.or(other.score);
        self.number = self.number.or(other.number);
    }

    /// From the ComicInfo.xml that many programs put into comic files.
    pub fn from_comic_info(xml: &str) -> Self {
        let mut about = Self::default();
        each_text(xml, |tag, text| match tag {
            "series" | "localizedseries" => add(&mut about.names, [text]),
            "summary" => about.description = plain(&text),
            "writer" | "penciller" => add(&mut about.makers, list(&text)),
            "genre" => add(&mut about.genres, list(&text)),
            "tags" => add(&mut about.tags, list(&text)),
            "year" => about.year = year(&text),
            "translator" => about.translator = text,
            "scaninformation" if about.translator.is_empty() => about.translator = text,
            "count" => about.volumes = text.parse().ok().filter(|n| *n > 0),
            "communityrating" => {
                // From 0 to 5.
                let score = text.parse::<f32>().ok().filter(|n| *n > 0.0 && *n <= 5.0);
                about.score = score.map(|n| (n * 20.0).round() as u32);
            }
            _ => {}
        });
        about
    }

    /// From the package file of an EPUB. Its title is that of one volume, so it is left out.
    pub fn from_epub(xml: &str) -> Self {
        let mut about = Self::default();
        each_text(xml, |tag, text| match tag {
            "creator" => add(&mut about.makers, [text]),
            "description" => about.description = plain(&text),
            "subject" => add(&mut about.genres, list(&text)),
            "date" => about.year = about.year.or(year(&text)),
            _ => {}
        });
        about
    }

    pub fn from_online(manga: &crate::online::Manga) -> Self {
        let mut about = Self {
            description: plain(manga.description()),
            status: manga.status().to_owned(),
            ..Default::default()
        };
        add(&mut about.names, [manga.title().to_owned()]);
        add(&mut about.makers, list(&manga.makers()));
        add(&mut about.genres, list(manga.genres()));
        about
    }
}

fn year(text: &str) -> Option<u32> {
    let year = text.trim().get(..4)?.parse().ok()?;
    (1800..2200).contains(&year).then_some(year)
}

/// Calls `see` with the name of every tag, in small letters, and the text directly inside it.
fn each_text(xml: &str, mut see: impl FnMut(&str, String)) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let (mut tag, mut text) = (String::new(), String::new());
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                tag = start.local_name().as_ref().to_ascii_lowercase();
                text.clear();
            }
            Ok(Event::Text(part)) => text += &part,
            Ok(Event::CData(part)) => text += &part,
            Ok(Event::GeneralRef(name)) => {
                let whole = format!("&{};", &*name);
                text += &quick_xml::escape::unescape(&whole).unwrap_or_default();
            }
            Ok(Event::End(_)) => {
                let text = std::mem::take(&mut text);
                if !text.trim().is_empty() {
                    see(&tag, text.trim().to_owned());
                }
                tag.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

/// Descriptions often hold some HTML.
pub fn plain(text: &str) -> String {
    let mut all = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        all += &rest[..at];
        let tag = &rest[at + 1..];
        let begins = tag.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        match tag.find('>').filter(|_| begins) {
            Some(end) => {
                let name = tag[..end].trim_start_matches('/').to_ascii_lowercase();
                if name.starts_with("br") || name == "p" || name.starts_with("p ") {
                    all.push('\n');
                }
                rest = &tag[end + 1..];
            }
            None => {
                all.push('<');
                rest = tag;
            }
        }
    }
    all += rest;
    for (code, letter) in [
        ("&quot;", "\""),
        ("&#039;", "'"),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&nbsp;", " "),
        ("&mdash;", "—"),
        ("&ndash;", "–"),
        ("&hellip;", "…"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&amp;", "&"),
    ] {
        all = all.replace(code, letter);
    }
    let mut lines: Vec<&str> = all.lines().map(str::trim).collect();
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comic_files_say_what_they_are() {
        let about = About::from_comic_info(
            "<?xml version='1.0'?><ComicInfo><Title>One</Title><Series>Dungeon &amp; Co</Series>
             <Count>14</Count><Writer>A. Kui, B</Writer><Penciller>A. Kui</Penciller>
             <Genre>Comedy, Fantasy</Genre><Year>2014</Year>
             <Summary>They &lt;b&gt;eat&lt;/b&gt; it.</Summary>
             <Translator>Some Group</Translator><ScanInformation>Scan</ScanInformation>
             <CommunityRating>4.5</CommunityRating><Pages><Page Image='0'/></Pages></ComicInfo>",
        );
        assert_eq!(about.names, ["Dungeon & Co"]);
        assert_eq!(about.translator, "Some Group");
        assert_eq!(about.makers, ["A. Kui", "B"]);
        assert_eq!(about.genres, ["Comedy", "Fantasy"]);
        assert_eq!(about.description, "They eat it.");
        assert_eq!(
            (about.year, about.volumes, about.score),
            (Some(2014), Some(14), Some(90))
        );
        assert!(About::from_comic_info("not xml <").is_empty());
    }

    #[test]
    fn epub_says_who_made_it() {
        let about = About::from_epub(
            "<package><metadata xmlns:dc='x'><dc:title>V 1</dc:title>
             <dc:creator id='a'>Somebody</dc:creator><dc:date>1999-02-01</dc:date>
             <dc:subject>Drama</dc:subject></metadata><manifest/></package>",
        );
        assert_eq!((&about.makers[0][..], about.year), ("Somebody", Some(1999)));
        assert!(about.names.is_empty());
    }

    #[test]
    fn files_come_first_and_gaps_are_filled() {
        let mut file = About {
            description: "Mine".into(),
            genres: vec!["Action".into()],
            ..Default::default()
        };
        file.join(&About {
            description: "Theirs".into(),
            genres: vec!["action".into(), "Drama".into()],
            year: Some(1990),
            ..Default::default()
        });
        assert_eq!(file.description, "Mine");
        assert_eq!(file.genres, ["Action", "Drama"]);
        assert_eq!(file.year, Some(1990));
    }

    #[test]
    fn html_is_taken_out() {
        assert_eq!(
            plain("A <i>B</i><br><br>\n\nC &amp; 1 < 2"),
            "A B\n\nC & 1 < 2"
        );
    }
}
