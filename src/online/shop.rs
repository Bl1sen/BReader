//! Extension stores: the list that a store link leads to, in Mihon's `index.pb` format.

use anyhow::{Context, Result, bail};
use std::io::Read;

/// Extensions with sources for adults only.
pub const ADULT: u64 = 3;

/// The list of a large store is under 1 MB.
const LARGEST_LIST: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Shop {
    pub name: String,
    /// SHA-256 of the certificate that all its extensions are signed with.
    pub key: String,
    pub extensions: Vec<Extension>,
    /// Some stores keep their extensions in a second file.
    pub elsewhere: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extension {
    pub name: String,
    pub package: String,
    pub version: String,
    /// Counts up with every version.
    pub code: u64,
    /// From 0, unknown, to `ADULT`.
    pub warning: u64,
    /// Without one, the extension only runs on Android.
    pub jar: Option<String>,
    pub icon: String,
    pub sources: Vec<Offer>,
}

/// A source inside an extension.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub name: String,
    pub language: String,
}

impl Extension {
    /// Whether it has something in this language. An empty one stands for all.
    pub fn speaks(&self, language: &str) -> bool {
        let fits = |s: &Offer| s.language == language || s.language == "all";
        language.is_empty() || self.sources.iter().any(fits)
    }
}

/// The address of the list, from what was pasted: the list itself, or the folder it is in.
pub fn address(pasted: &str) -> Result<String> {
    let link = pasted.trim().trim_end_matches('/');
    if !link.starts_with("https://") {
        bail!("Paste the link of an extension store. It begins with https://");
    }
    let file = link.rsplit('/').next().unwrap_or_default();
    Ok(if file.ends_with(".pb") {
        link.to_owned()
    } else if file.ends_with(".json") {
        // The older kind of list lies next to the new one.
        format!("{}/index.pb", &link[..link.len() - file.len() - 1])
    } else {
        format!("{link}/index.pb")
    })
}

pub fn read(bytes: &[u8]) -> Result<Shop> {
    let bytes = unpacked(bytes)?;
    let fields = fields(&bytes).context("This is not an extension store")?;
    let shop = Shop {
        name: text(&fields, 1),
        key: text(&fields, 3).to_lowercase(),
        elsewhere: Some(text(&fields, 102)).filter(|t| !t.is_empty()),
        extensions: match bytes_of(&fields, 101) {
            Some(list) => extensions(list)?,
            None => Vec::new(),
        },
    };
    if shop.name.is_empty() || !is_key(&shop.key) {
        bail!("This is not an extension store");
    }
    Ok(shop)
}

/// The second file of stores that have one.
pub fn read_elsewhere(bytes: &[u8]) -> Result<Vec<Extension>> {
    extensions(&unpacked(bytes)?)
}

fn is_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

fn unpacked(bytes: &[u8]) -> Result<Vec<u8>> {
    if !bytes.starts_with(b"\x1f\x8b") {
        return Ok(bytes.to_vec());
    }
    let mut all = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(LARGEST_LIST)
        .read_to_end(&mut all)
        .context("The list of this store is damaged")?;
    Ok(all)
}

fn extensions(list: &[u8]) -> Result<Vec<Extension>> {
    let list = fields(list).context("The list of this store is damaged")?;
    let mut all = Vec::new();
    for bytes in every(&list, 1) {
        let one = fields(bytes).context("The list of this store is damaged")?;
        let files = fields(bytes_of(&one, 3).unwrap_or_default()).unwrap_or_default();
        let extension = Extension {
            name: text(&one, 1).trim_start_matches("Tachiyomi: ").to_owned(),
            package: text(&one, 2),
            code: number(&one, 5),
            version: text(&one, 6),
            warning: number(&one, 7),
            jar: Some(text(&files, 501)).filter(|jar| jar.starts_with("https://")),
            icon: text(&files, 2),
            sources: every(&one, 8)
                .filter_map(fields)
                .map(|source| Offer {
                    name: text(&source, 2),
                    language: text(&source, 3),
                })
                .collect(),
        };
        // It becomes part of a file name.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'_';
        if !extension.package.is_empty() && extension.package.bytes().all(plain) {
            all.push(extension);
        }
    }
    all.sort_by_key(|e| e.name.to_lowercase());
    Ok(all)
}

/// Protocol Buffers, as far as these lists need them.
enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

type Fields<'a> = Vec<(u64, Value<'a>)>;

fn fields(mut bytes: &[u8]) -> Option<Fields<'_>> {
    let mut all = Vec::new();
    while !bytes.is_empty() {
        let tag = varint(&mut bytes)?;
        let length = match tag & 7 {
            0 => {
                all.push((tag >> 3, Value::Number(varint(&mut bytes)?)));
                continue;
            }
            1 => 8,
            2 => usize::try_from(varint(&mut bytes)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (field, rest) = bytes.split_at_checked(length)?;
        all.push((tag >> 3, Value::Bytes(field)));
        bytes = rest;
    }
    Some(all)
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for place in 0..10 {
        let (&first, rest) = bytes.split_first()?;
        *bytes = rest;
        number |= u64::from(first & 127) << (7 * place);
        if first < 128 {
            return Some(number);
        }
    }
    None
}

fn every<'a>(fields: &'a Fields<'a>, wanted: u64) -> impl Iterator<Item = &'a [u8]> {
    fields
        .iter()
        .filter_map(move |(number, value)| match value {
            Value::Bytes(bytes) if *number == wanted => Some(*bytes),
            _ => None,
        })
}

fn bytes_of<'a>(fields: &'a Fields<'a>, wanted: u64) -> Option<&'a [u8]> {
    every(fields, wanted).last()
}

fn text(fields: &Fields<'_>, wanted: u64) -> String {
    let bytes = bytes_of(fields, wanted).unwrap_or_default();
    String::from_utf8_lossy(bytes).trim().to_owned()
}

fn number(fields: &Fields<'_>, wanted: u64) -> u64 {
    let all = fields.iter().rev();
    all.filter(|f| f.0 == wanted)
        .find_map(|(_, value)| match value {
            Value::Number(number) => Some(*number),
            Value::Bytes(_) => None,
        })
        .unwrap_or(0)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn field(number: u64, bytes: &[u8]) -> Vec<u8> {
        let mut all = Vec::new();
        for mut n in [number << 3 | 2, bytes.len() as u64] {
            while n > 127 {
                all.push(n as u8 | 128);
                n >>= 7;
            }
            all.push(n as u8);
        }
        [all, bytes.to_vec()].concat()
    }

    fn list() -> Vec<u8> {
        let source = [field(2, b"Some Site"), field(3, b"en")].concat();
        let files = [
            field(1, b"https://a.test/x.apk"),
            field(501, b"https://a.test/x.jar"),
        ]
        .concat();
        let good = [
            field(1, b"Some Site"),
            field(2, b"org.some_site"),
            field(3, &files),
            vec![5 << 3, 0x92, 0x01],
            field(6, b"1.6.2"),
            vec![7 << 3, 3],
            field(8, &source),
        ]
        .concat();
        let bad = [field(1, b"Bad"), field(2, b"../../evil")].concat();
        [field(1, &good), field(1, &bad)].concat()
    }

    #[test]
    fn a_store_is_read_packed_or_not() {
        let key = "AB".repeat(32);
        let plain = [
            field(1, b"Shop"),
            field(3, key.as_bytes()),
            field(101, &list()),
        ]
        .concat();
        let mut packed = Vec::new();
        flate2::read::GzEncoder::new(&plain[..], flate2::Compression::fast())
            .read_to_end(&mut packed)
            .unwrap();
        let shop = read(&packed).unwrap();
        assert_eq!(shop, read(&plain).unwrap());
        assert_eq!((shop.name.as_str(), shop.key), ("Shop", "ab".repeat(32)));
        assert_eq!(
            shop.extensions.len(),
            1,
            "a package cannot lead out of its folder"
        );
        let one = &shop.extensions[0];
        assert_eq!(
            (one.package.as_str(), one.code, one.warning),
            ("org.some_site", 146, ADULT)
        );
        assert_eq!(one.jar.as_deref(), Some("https://a.test/x.jar"));
        assert!(one.speaks("en") && one.speaks("") && !one.speaks("fr"));
        assert_eq!(read_elsewhere(&list()).unwrap(), shop.extensions);
    }

    #[test]
    fn anything_else_is_refused() {
        for bytes in [&b"<html>"[..], b"", b"\x1f\x8bnothing", &field(1, b"Shop")] {
            assert!(read(bytes).is_err());
        }
    }

    #[test]
    fn links_are_understood_however_they_are_pasted() {
        let list = "https://a.test/repo/index.pb";
        for pasted in [
            " https://a.test/repo/index.pb\n",
            "https://a.test/repo/",
            "https://a.test/repo/index.min.json",
        ] {
            assert_eq!(address(pasted).unwrap(), list);
        }
        assert!(address("http://a.test/index.pb").is_err());
        assert!(address("hello").is_err());
    }
}
