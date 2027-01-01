//! Writes backups the way Mihon does, which leaves out whatever has its usual value.

use std::io::Read;

fn varint(mut n: u64) -> Vec<u8> {
    let mut all = Vec::new();
    while n > 127 {
        all.push(n as u8 | 128);
        n >>= 7;
    }
    all.push(n as u8);
    all
}

pub fn number(field: u64, n: i64) -> Vec<u8> {
    [varint(field << 3), varint(n as u64)].concat()
}

pub fn bytes(field: u64, bytes: &[u8]) -> Vec<u8> {
    [
        varint(field << 3 | 2),
        varint(bytes.len() as u64),
        bytes.to_vec(),
    ]
    .concat()
}

fn float(field: u64, n: f32) -> Vec<u8> {
    [varint(field << 3 | 5), n.to_le_bytes().to_vec()].concat()
}

/// `order` counts from the newest.
pub fn chapter(n: f32, order: i64, more: &[Vec<u8>]) -> Vec<u8> {
    let chapter = [
        bytes(1, format!("/C/{n}").as_bytes()),
        bytes(2, format!("Chapter {n}").as_bytes()),
        bytes(3, b"Some Group"),
        number(7, 1_700_000_000_000),
        number(8, 1_600_000_000_000),
        float(9, n),
        number(10, order),
        more.concat(),
    ];
    bytes(16, &chapter.concat())
}

pub fn read() -> Vec<u8> {
    number(4, 1)
}

pub fn page(n: i64) -> Vec<u8> {
    number(6, n)
}

/// When a chapter was read last.
pub fn history(n: f32, at: i64) -> Vec<u8> {
    let url = bytes(1, format!("/C/{n}").as_bytes());
    bytes(104, &[url, number(2, at)].concat())
}

pub fn manga(source: i64, url: &str, title: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let manga = [
        number(1, source),
        bytes(2, url.as_bytes()),
        bytes(3, title.as_bytes()),
        bytes(5, b"Some Author"),
        bytes(7, b"Action"),
        bytes(7, b"Drama"),
        number(8, 1),
        number(13, 1_650_000_000_000),
        more.concat(),
    ];
    bytes(1, &manga.concat())
}

pub fn category(name: &str, order: i64) -> Vec<u8> {
    bytes(2, &[bytes(1, name.as_bytes()), number(2, order)].concat())
}

pub fn source(name: &str, id: i64) -> Vec<u8> {
    bytes(101, &[bytes(1, name.as_bytes()), number(2, id)].concat())
}

pub fn packed(parts: &[Vec<u8>]) -> Vec<u8> {
    let (plain, mut all) = (parts.concat(), Vec::new());
    flate2::read::GzEncoder::new(&plain[..], flate2::Compression::fast())
        .read_to_end(&mut all)
        .unwrap();
    all
}

/// Two series from two sources, one that was only read, and one from files on the phone.
pub fn sample() -> Vec<u8> {
    packed(&[
        manga(
            7,
            "/m/1",
            "Blue Sea",
            &[
                // The newest first, as on a site.
                chapter(3.0, 0, &[]),
                chapter(2.5, 1, &[page(11)]),
                chapter(2.0, 2, &[read()]),
                chapter(1.0, 3, &[read()]),
                number(17, 5),
                history(2.0, 1_700_000_001_000),
                history(2.5, 1_700_000_002_000),
            ],
        ),
        manga(
            -9,
            "/m/2",
            "Red Hill",
            &[chapter(1.0, 0, &[]), number(17, 2)],
        ),
        manga(
            7,
            "/m/3",
            "Only looked at",
            &[chapter(1.0, 0, &[read()]), number(100, 0)],
        ),
        manga(0, "Own", "Own files", &[]),
        category("Later", 5),
        category("Best", 2),
        source("Site", 7),
        source("Gone Site", -9),
    ])
}
