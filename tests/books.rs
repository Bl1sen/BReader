//! Real files of every kind. Each page is one shade of grey, ten times its number.

use manga_reader::book::{self, Book, Direction};
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};
use zip::{ZipWriter, write::SimpleFileOptions};

const PAGES: [(u8, (u32, u32)); 4] = [
    (10, (70, 100)),
    (20, (70, 100)),
    (30, (140, 100)),
    (100, (70, 100)),
];

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

fn png(shade: u8, (w, h): (u32, u32)) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_pixel(w, h, image::Luma([shade]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn check_pages(book: &Book) {
    assert_eq!(book.len(), PAGES.len());
    // Backwards, so that archives which only unpack forwards are tested properly.
    for (number, (shade, size)) in PAGES.iter().enumerate().rev() {
        assert_eq!(book.size(number).unwrap(), *size, "page {number}");
        let page = book.picture(number).unwrap();
        assert_eq!((page.width, page.height), *size);
        assert!(page.grey && page.bytes.iter().all(|b| b == shade));
    }
}

fn error(path: &Path) -> String {
    let book = match book::open(path) {
        Ok(book) => book,
        Err(error) => return format!("{error:#}"),
    };
    format!("{:#}", book.picture(0).err().expect("an error"))
}

fn zip(path: &Path, files: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn rar_and_7z_open() {
    for name in ["solid.cbr", "solid.cb7"] {
        println!("{name}");
        check_pages(&book::open(&file(name)).unwrap());
    }
}

#[test]
fn every_kind_of_comic_says_what_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.cbz");
    let text = b"<ComicInfo><Series>Blue Sea</Series><Genre>Drama</Genre></ComicInfo>";
    zip(&path, &[("1.png", b""), ("ComicInfo.xml", text)]);
    std::fs::write(folder.path().join("ComicInfo.xml"), text).unwrap();
    let files = [
        path,
        folder.path().into(),
        file("info.cbr"),
        file("info.cb7"),
    ];
    for path in files {
        let about = book::about(&path).unwrap_or_default();
        assert_eq!(about.names, ["Blue Sea"], "{}", path.display());
        assert_eq!(about.genres, ["Drama"]);
    }
    for name in ["solid.cbr", "solid.cb7", "pages.pdf", "locked.cbr"] {
        assert_eq!(book::about(&file(name)), None, "{name}");
    }
    assert_eq!(book::size_of(&file("solid.cbr")), 587);
}

#[test]
fn temporary_files_are_removed() {
    let before = leftovers();
    let book = book::open(&file("solid.cb7")).unwrap();
    book.picture(3).unwrap();
    drop(book);
    // Other tests may be unpacking at the same moment, so give those time to end.
    for _ in 0..100 {
        if leftovers() <= before {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("a folder was left behind");
}

fn leftovers() -> usize {
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .contains("manga-reader-pages")
        })
        .count()
}

#[test]
fn passwords_are_explained() {
    for name in ["locked.cbr", "locked.cb7", "locked.cbz"] {
        let error = error(&file(name));
        assert!(error.contains("password"), "{name}: {error}");
    }
}

#[test]
fn pdf_pages_are_drawn() {
    let book = book::open(&file("pages.pdf")).unwrap();
    assert_eq!(book.len(), 4);
    let (w, h) = book.size(2).unwrap();
    assert!(w > h && h > 1500, "{w} × {h}");
    let page = book.picture(2).unwrap();
    assert_eq!((page.width, page.height), (w, h));
    assert_eq!(page.rgb(w / 2, h / 2), [30; 3]);
}

#[test]
fn a_zip_with_the_wrong_ending_opens_and_says_how_it_reads() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("Volume 1.cbr");
    let pages: Vec<Vec<u8>> = PAGES.iter().map(|&(s, z)| png(s, z)).collect();
    zip(
        &path,
        &[
            ("c/page10.png", &pages[3]),
            ("c/page3.png", &pages[2]),
            ("c/page1.png", &pages[0]),
            ("__MACOSX/c/._page1.png", b"junk"),
            ("c/page2.png", &pages[1]),
            (
                "ComicInfo.xml",
                b"<ComicInfo><Manga>YesAndRightToLeft</Manga></ComicInfo>",
            ),
        ],
    );
    let book = book::open(&path).unwrap();
    assert_eq!(book.title, "Volume 1");
    assert_eq!(book.direction, Some(Direction::RightToLeft));
    check_pages(&book);
}

#[test]
fn epub_pages_follow_the_book_and_not_the_file_names() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.epub");
    let pages: Vec<Vec<u8>> = PAGES.iter().map(|&(s, z)| png(s, z)).collect();
    let container = br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="O/book.opf"/></rootfiles></container>"#;
    let package = br#"<opf:package xmlns:opf="x"><opf:manifest>
        <opf:item id="d" href="t/d.xhtml"/><opf:item id="a" href="t/a.xhtml"/>
        <opf:item id="b" href="t/b.xhtml"/><opf:item id="c" href="t/c%20c.xhtml"/></opf:manifest>
        <opf:spine page-progression-direction="rtl"><opf:itemref idref="a"/><opf:itemref idref="b"/>
        <opf:itemref idref="c"/><opf:itemref idref="d"/></opf:spine></opf:package>"#;
    zip(
        &path,
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container),
            ("O/book.opf", package),
            (
                "O/t/a.xhtml",
                b"<html><body>&nbsp;<br><img src='../i/9.png'></body></html>",
            ),
            (
                "O/t/b.xhtml",
                b"<svg:svg xmlns:svg='s'><svg:image xlink:href='../i/8.png'/></svg:svg>",
            ),
            ("O/t/c c.xhtml", b"<img alt='x' src=\"../i/7.png\"/>"),
            ("O/t/d.xhtml", b"<img src='../i/6.png'/>"),
            ("O/i/9.png", &pages[0]),
            ("O/i/8.png", &pages[1]),
            ("O/i/7.png", &pages[2]),
            ("O/i/6.png", &pages[3]),
        ],
    );
    let book = book::open(&path).unwrap();
    assert_eq!(book.direction, Some(Direction::RightToLeft));
    check_pages(&book);
}

#[test]
fn folders_open_and_know_their_neighbours() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = folder.path();
    for volume in ["Vol 1", "Vol 2", "Vol 10"] {
        std::fs::create_dir(shelf.join(volume)).unwrap();
        for (number, &(shade, size)) in [1, 2, 3, 10].iter().zip(&PAGES) {
            let path = shelf.join(volume).join(format!("{number}.png"));
            std::fs::write(path, png(shade, size)).unwrap();
        }
    }
    std::fs::create_dir(shelf.join("Empty")).unwrap();
    let second = shelf.join("Vol 2");
    check_pages(&book::open(&second).unwrap());
    assert_eq!(book::neighbour(&second, true), Some(shelf.join("Vol 10")));
    assert_eq!(book::neighbour(&second, false), Some(shelf.join("Vol 1")));
    assert_eq!(book::neighbour(&shelf.join("Vol 10"), true), None);

    // One picture opens the folder around it, at that picture.
    let book = book::open(&second.join("3.png")).unwrap();
    assert_eq!((book.len(), book.start), (4, Some(2)));
    assert_eq!(book.title, "Vol 2");
    assert!(error(&shelf.join("Empty")).contains("no pictures"));
}

#[test]
fn damaged_files_are_explained() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("bad.cbz");
    for bytes in [
        &b""[..],
        b"hello",
        b"PK\x03\x04 but not really",
        b"%PDF-1.4 no",
    ] {
        std::fs::write(&path, bytes).unwrap();
        assert!(!error(&path).is_empty());
    }
    for name in ["solid.cbr", "solid.cb7"] {
        let whole = std::fs::read(file(name)).unwrap();
        std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        assert!(error(&path).contains("damaged"), "{name}: {}", error(&path));
    }
}
