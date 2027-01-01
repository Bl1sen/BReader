//! Manga in EPUB: a list of web pages that each show one picture.

use super::{Direction, names::is_picture, zipped::Zipped};
use crate::about::About;
use anyhow::{Context, Result, bail};
use quick_xml::{Reader, events::Event};
use std::collections::HashMap;

/// The package file, which also says who made the book.
fn package(zip: &Zipped) -> Result<(String, String)> {
    let damaged = "This EPUB is damaged";
    let container = zip.text(zip.find("META-INF/container.xml").context(damaged)?)?;
    let mut package = None;
    each_tag(&container, |tag, get| {
        if tag == "rootfile" && package.is_none() {
            package = get("full-path");
        }
    });
    let package = package.context(damaged)?;
    let text = zip.text(zip.find(&package).context(damaged)?)?;
    Ok((package, text))
}

pub fn about(zip: &Zipped) -> Result<About> {
    Ok(About::from_epub(&package(zip)?.1))
}

pub fn open(zip: Zipped) -> Result<(Zipped, Option<Direction>)> {
    if let Some(place) = zip.find("META-INF/encryption.xml") {
        // Scrambled fonts are listed here as well, and do not matter for pictures.
        let list = zip.text(place)?.to_lowercase();
        if [".jpg", ".jpeg", ".png", ".webp", ".xhtml", ".html"]
            .iter()
            .any(|ending| list.contains(ending))
        {
            bail!("This EPUB is copy-protected, so only the shop's own app can open it");
        }
    }
    let (package, text) = package(&zip)?;

    let mut items = HashMap::new();
    let mut order = Vec::new();
    let mut direction = None;
    each_tag(&text, |tag, get| match tag {
        "item" => {
            if let (Some(id), Some(href)) = (get("id"), get("href")) {
                items.insert(id, resolve(&package, &href));
            }
        }
        "itemref" => order.extend(get("idref")),
        "spine" => {
            direction = match get("page-progression-direction").as_deref() {
                Some("rtl") => Some(Direction::RightToLeft),
                Some("ltr") => Some(Direction::LeftToRight),
                _ => None,
            }
        }
        _ => {}
    });

    let (mut pages, mut only_text) = (Vec::new(), 0);
    for name in order.iter().filter_map(|id| items.get(id)) {
        if is_picture(name) {
            pages.extend(zip.find(name));
            continue;
        }
        let Some(place) = zip.find(name) else {
            continue;
        };
        let before = pages.len();
        each_tag(&zip.text(place)?, |tag, get| {
            let link = match tag {
                "img" => get("src"),
                "image" => get("href"),
                _ => None,
            };
            if let Some(found) = link.and_then(|l| zip.find(&resolve(name, &l)))
                && !pages[before..].contains(&found)
            {
                pages.push(found);
            }
        });
        only_text += usize::from(pages.len() == before);
    }
    if only_text > pages.len() {
        bail!("This EPUB is mostly text. This app shows chapters made of pictures.");
    }
    Ok((zip.with_pages(pages), direction))
}

/// Calls `see` with every tag and a way to read its attributes, both without namespaces.
fn each_tag(xml: &str, mut see: impl FnMut(&str, &dyn Fn(&str) -> Option<String>)) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag) | Event::Empty(tag)) => {
                let get = |name: &str| {
                    tag.html_attributes().flatten().find_map(|a| {
                        let key = a.key.local_name();
                        (key.as_ref() == name).then(|| unescape(&a.value))
                    })
                };
                see(&tag.local_name().as_ref().to_ascii_lowercase(), &get);
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn unescape(value: &str) -> String {
    quick_xml::escape::unescape(value).map_or_else(|_| value.to_owned(), |v| v.into_owned())
}

/// Where a link inside a file leads, as a name in the archive.
fn resolve(from: &str, link: &str) -> String {
    let link = link.split(['#', '?']).next().unwrap_or_default();
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    if link.starts_with('/') {
        parts.clear();
    }
    let link = percent_decoded(link);
    for part in link.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    parts.join("/")
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_lead_to_names_in_the_archive() {
        assert_eq!(
            resolve("OEBPS/text/p1.xhtml", "../images/a%20b.jpg#x"),
            "OEBPS/images/a b.jpg"
        );
        assert_eq!(resolve("p1.xhtml", "/i/1.png"), "i/1.png");
        assert_eq!(resolve("p1.xhtml", "100%.png"), "100%.png");
    }
}
