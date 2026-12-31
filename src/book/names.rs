use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
};

/// AVIF and JPEG XL cannot be shown yet. They count, so that a missing page is seen and not hidden.
const PICTURES: [&str; 9] = [
    "jpg", "jpeg", "jfif", "png", "webp", "gif", "bmp", "avif", "jxl",
];
const BOOKS: [&str; 9] = [
    "cbz", "zip", "cbr", "rar", "cb7", "7z", "pdf", "epub", "kepub",
];

fn ending(name: &str) -> Option<String> {
    let file = name.rsplit(['/', '\\']).next()?;
    Some(file.rsplit_once('.')?.1.to_lowercase())
}

/// Whether a file inside a book is a page. macOS adds hidden copies that are not.
pub fn is_picture(name: &str) -> bool {
    ending(name).is_some_and(|e| PICTURES.contains(&e.as_str()))
        && !name
            .split(['/', '\\'])
            .any(|part| part == "__MACOSX" || part.starts_with("._"))
}

pub fn is_book(path: &Path) -> bool {
    let name = path.to_string_lossy();
    ending(&name).is_some_and(|e| BOOKS.contains(&e.as_str()))
        && !path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

pub fn title(path: &Path) -> String {
    let name = if path.is_dir() {
        path.file_name()
    } else {
        path.file_stem()
    };
    name.map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The book files directly inside a folder, in reading order.
pub fn books_in(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_book(path) && path.is_file())
        .collect();
    found.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
    found
}

/// Sorts "page 2" before "page 10", ignores letter case, and keeps each folder together.
pub fn natural(a: &str, b: &str) -> Ordering {
    let mut left = a.split(['/', '\\']);
    let mut right = b.split(['/', '\\']);
    loop {
        match (left.next(), right.next()) {
            (Some(l), Some(r)) => match part(l, r) {
                Ordering::Equal => {}
                other => return other,
            },
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
        }
    }
}

fn part(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().flat_map(char::to_lowercase).peekable();
    let mut b = b.chars().flat_map(char::to_lowercase).peekable();
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |from: &mut dyn FnMut() -> Option<char>| {
                    let mut digits = String::new();
                    while let Some(d) = from() {
                        digits.push(d);
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let x = number(&mut || a.next_if(char::is_ascii_digit));
                let y = number(&mut || b.next_if(char::is_ascii_digit));
                // Compared as text, because the number may be longer than any integer.
                match x.len().cmp(&y.len()).then_with(|| x.cmp(&y)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) if x == y => {
                a.next();
                b.next();
            }
            (x, y) => return x.cmp(&y),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_sort_the_way_people_count() {
        let mut names = [
            "v1/page10.jpg",
            "v10/page1.jpg",
            "v1/Page2.jpg",
            "v2/page1.jpg",
            "v1/page002b.jpg",
        ];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(
            names,
            [
                "v1/Page2.jpg",
                "v1/page002b.jpg",
                "v1/page10.jpg",
                "v2/page1.jpg",
                "v10/page1.jpg"
            ]
        );
    }

    #[test]
    fn hidden_copies_are_not_pages() {
        assert!(is_picture("a/001.JPG"));
        assert!(!is_picture("__MACOSX/a/._001.jpg"));
        assert!(!is_picture("a/ComicInfo.xml"));
        assert!(!is_picture("jpg"));
    }
}
