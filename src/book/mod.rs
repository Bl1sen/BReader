//! Opening books. A `Book` is a list of pages from any `Pages`: files on disk, or a chapter from an
//! online source, so nothing outside this module may assume a file.

mod epub;
mod folder;
mod names;
mod pdf;
mod unpacked;
mod zipped;

use crate::{
    about::About,
    picture::{self, Picture},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub use names::{is_book, is_picture, natural, title};
pub use unpacked::{clear_leftovers, temporary_folder};

/// A single page may not be larger than this once unpacked.
const LARGEST_PAGE: u64 = 512 << 20;
/// Many programs put this file into comics. It describes them.
const INFO: &str = "ComicInfo.xml";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    RightToLeft,
    LeftToRight,
}

/// Where the pages of a book come from. Called from several threads at once.
pub trait Pages: Send + Sync {
    fn count(&self) -> usize;

    /// The page as a picture. May wait, for example until an archive has been unpacked that far.
    fn picture(&self, page: usize) -> Result<Picture>;

    /// Width and height without decoding the whole page.
    fn size(&self, page: usize) -> Result<(u32, u32)>;

    /// How much of the page has arrived, in percent, if it comes from far away.
    fn loaded(&self, _page: usize) -> Option<u8> {
        None
    }

    /// Nobody needs the pages any more. Ends whatever `picture` and `size` may be waiting for.
    fn cancel(&self) {}
}

/// Pages that are picture files, which is all of them except PDF.
pub trait Files: Send + Sync {
    fn count(&self) -> usize;
    fn read(&self, page: usize) -> Result<Vec<u8>>;

    /// The beginning of a file is enough to learn its size.
    fn read_start(&self, page: usize) -> Result<Vec<u8>> {
        self.read(page)
    }

    /// How much of the page has arrived, in percent, if it comes from far away.
    fn loaded(&self, _page: usize) -> Option<u8> {
        None
    }

    fn cancel(&self) {}
}

impl<T: Files> Pages for T {
    fn count(&self) -> usize {
        Files::count(self)
    }

    fn picture(&self, page: usize) -> Result<Picture> {
        picture::decode(&self.read(page)?)
    }

    fn size(&self, page: usize) -> Result<(u32, u32)> {
        // A long colour profile can push the size beyond the start.
        picture::size(&self.read_start(page)?).or_else(|_| picture::size(&self.read(page)?))
    }

    fn loaded(&self, page: usize) -> Option<u8> {
        Files::loaded(self, page)
    }

    fn cancel(&self) {
        Files::cancel(self);
    }
}

pub struct Book {
    /// Names the book in the store. For files this is the path.
    pub id: String,
    pub title: String,
    /// What the book itself says about its reading direction.
    pub direction: Option<Direction>,
    /// The page to begin on when a single picture was opened.
    pub start: Option<usize>,
    pub path: Option<PathBuf>,
    pages: Box<dyn Pages>,
}

impl Book {
    pub fn new(id: String, title: String, pages: Box<dyn Pages>) -> Self {
        Self {
            id,
            title,
            direction: None,
            start: None,
            path: None,
            pages,
        }
    }

    pub fn len(&self) -> usize {
        self.pages.count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn picture(&self, page: usize) -> Result<Picture> {
        crate::no_panic(|| self.pages.picture(page))
    }

    pub fn size(&self, page: usize) -> Result<(u32, u32)> {
        crate::no_panic(|| self.pages.size(page))
    }

    /// How much of the page has arrived, in percent. `None` for what is on this PC already.
    pub fn loaded(&self, page: usize) -> Option<u8> {
        self.pages.loaded(page)
    }

    /// How much of the whole book has arrived, in percent, until everything has.
    pub fn arriving(&self) -> Option<u8> {
        let all: usize = (0..self.len())
            .map(|page| self.loaded(page).map(usize::from))
            .sum::<Option<usize>>()?;
        let percent = all / self.len().max(1);
        (percent < 100).then_some(percent as u8)
    }

    pub fn cancel(&self) {
        self.pages.cancel();
    }
}

/// Opens a folder of pictures, a book file, or the folder around a single picture.
pub fn open(path: &Path) -> Result<Book> {
    crate::no_panic(|| open_any(path))
}

fn open_any(path: &Path) -> Result<Book> {
    let about = std::fs::metadata(path)
        .with_context(|| format!("{} could not be opened", path.display()))?;
    if about.is_dir() {
        // A folder of volumes opens its first volume.
        if let Some(first) = names::books_in(path).into_iter().next() {
            return open_any(&first);
        }
        return finish(path, None, Box::new(folder::Folder::open(path)?));
    }
    if names::is_picture(&path.to_string_lossy()) {
        let around = path.parent().unwrap_or(Path::new("."));
        let folder = folder::Folder::open_flat(around)?;
        let start = folder.position(path);
        let mut book = finish(around, None, Box::new(folder))?;
        book.start = start;
        return Ok(book);
    }
    match kind(path)? {
        Kind::Zip => {
            let zip = zipped::Zipped::open(path)?;
            if zip.is_epub() {
                let (pages, direction) = epub::open(zip)?;
                finish(path, direction, Box::new(pages))
            } else {
                let direction = zip.comic_info().and_then(|x| comic_direction(&x));
                finish(path, direction, Box::new(zip.into_comic()))
            }
        }
        Kind::Rar => finish(path, None, Box::new(unpacked::rar(path)?)),
        Kind::SevenZip => finish(path, None, Box::new(unpacked::seven_zip(path)?)),
        Kind::Pdf => finish(path, None, Box::new(pdf::PdfPages::open(path)?)),
    }
}

/// In bytes. For a folder, that of everything a book in it can hold.
pub fn size_of(path: &Path) -> u64 {
    fn inside(path: &Path, depth: usize) -> u64 {
        let Ok(about) = std::fs::metadata(path) else {
            return 0;
        };
        if !about.is_dir() {
            return about.len();
        }
        let entries = std::fs::read_dir(path).into_iter().flatten().flatten();
        entries
            .filter(|_| depth > 0)
            .map(|e| inside(&e.path(), depth - 1))
            .sum()
    }
    inside(path, 4)
}

/// What the file says about itself and its series, if anything.
pub fn about(path: &Path) -> Option<About> {
    let found = crate::no_panic(|| {
        if path.is_dir() {
            let text = std::fs::read(path.join(INFO))?;
            return Ok(About::from_comic_info(&String::from_utf8_lossy(&text)));
        }
        let xml = match kind(path)? {
            Kind::Zip => {
                let zip = zipped::Zipped::open(path)?;
                if zip.is_epub() {
                    return epub::about(&zip);
                }
                zip.comic_info()
            }
            Kind::Rar => unpacked::rar_info(path)?,
            Kind::SevenZip => unpacked::seven_zip_info(path)?,
            Kind::Pdf => None,
        };
        Ok(xml.map_or_else(About::default, |x| About::from_comic_info(&x)))
    });
    found.ok().filter(|about| !about.is_empty())
}

fn finish(path: &Path, direction: Option<Direction>, pages: Box<dyn Pages>) -> Result<Book> {
    if pages.count() == 0 {
        bail!("There are no pictures in {}", names::title(path));
    }
    let path = whole_path(path);
    Ok(Book {
        id: path.to_string_lossy().into_owned(),
        title: names::title(&path),
        direction,
        start: None,
        path: Some(path),
        pages,
    })
}

/// The full path without Windows' `\\?\` in front, so it is the same however a book was opened.
pub fn whole_path(path: &Path) -> PathBuf {
    let Ok(whole) = std::fs::canonicalize(path) else {
        return path.to_path_buf();
    };
    let name = whole.to_string_lossy();
    if let Some(share) = name.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{share}"))
    } else {
        PathBuf::from(name.strip_prefix(r"\\?\").unwrap_or(&name))
    }
}

enum Kind {
    Zip,
    Rar,
    SevenZip,
    Pdf,
}

/// Looks at the content, because a .cbr is quite often a zip file and the other way round.
fn kind(path: &Path) -> Result<Kind> {
    let mut start = Vec::new();
    File::open(path)
        .with_context(|| format!("{} could not be opened", path.display()))?
        .take(1024)
        .read_to_end(&mut start)?;
    Ok(if start.starts_with(b"PK") {
        Kind::Zip
    } else if start.starts_with(b"Rar!\x1a\x07") {
        Kind::Rar
    } else if start.starts_with(b"7z\xbc\xaf\x27\x1c") {
        Kind::SevenZip
    } else if start.windows(5).any(|w| w == b"%PDF-") {
        Kind::Pdf
    } else {
        bail!(
            "{} is not a chapter this app can open. It opens folders, CBZ, CBR, 7z, PDF and EPUB.",
            names::title(path)
        )
    })
}

/// The book before or after this one in the same folder.
pub fn neighbour(path: &Path, forward: bool) -> Option<PathBuf> {
    let parent = path.parent()?;
    let mut all = names::books_in(parent);
    if path.is_dir() {
        all.extend(folder::picture_folders(parent));
    }
    all.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
    let here = all.iter().position(|p| p.file_name() == path.file_name())?;
    let there = if forward {
        here + 1
    } else {
        here.checked_sub(1)?
    };
    all.get(there).cloned()
}

fn comic_direction(xml: &str) -> Option<Direction> {
    let start = xml.find("<Manga>")? + "<Manga>".len();
    match xml[start..].split('<').next()?.trim() {
        "YesAndRightToLeft" => Some(Direction::RightToLeft),
        "No" => Some(Direction::LeftToRight),
        _ => None,
    }
}
