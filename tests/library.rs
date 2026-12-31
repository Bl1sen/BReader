//! The librarian with real files, without a window.

use manga_reader::{
    library::{Ask, Librarian, News, State},
    store::Store,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn page(path: &Path, colour: [u8; 3]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_pixel(70, 100, image::Rgb(colour))
        .save(path)
        .unwrap();
}

/// Waits for news in which everything is done and `fits`.
fn wait(librarian: &Librarian, limit: u64, fits: impl Fn(&News) -> bool) -> News {
    let start = Instant::now();
    loop {
        if let Some(news) = librarian.news() {
            let news = news.unwrap();
            if news.busy.is_none() && fits(&news) {
                return news;
            }
        }
        assert!(start.elapsed() < Duration::from_secs(limit), "no news");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn new_changed_and_missing_books_are_noticed() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Manga");
    let database = folder.path().join("reader.db");
    page(&root.join("Akira/Volume 1/1.png"), [200, 30, 30]);
    page(&root.join("Akira/Volume 1/2.png"), [200, 30, 30]);
    std::fs::write(root.join("Akira/Volume 2.cbz"), b"not a book").unwrap();
    let mut store = Store::open(&database).unwrap();
    store.add_folder(&root).unwrap();
    let librarian = Librarian::new(database, folder.path().join("covers.db"), || {});
    librarian.ask(Ask::Scan);
    let news = wait(&librarian, 20, |n| !n.library.series.is_empty());
    let akira = &news.library.series[0];
    assert_eq!((akira.title.as_str(), akira.volumes.len()), ("Akira", 2));
    assert_eq!(akira.state(), State::Unread);
    assert_eq!(akira.volumes[0].pages, Some(2));
    let [r, g, b] = akira.volumes[0].accent.unwrap();
    assert!(r > g && r > b);
    assert!(
        akira.volumes[1].problem.is_some(),
        "the damaged one says so"
    );

    // A book opened later is the same one as in the library.
    let opened = manga_reader::book::open(&root.join("Akira/Volume 1")).unwrap();
    let whole = manga_reader::book::whole_path(&root);
    if whole == root {
        assert_eq!(opened.id, akira.volumes[0].id);
    }

    page(&root.join("Berserk/1.png"), [30, 30, 200]);
    std::fs::remove_file(root.join("Akira/Volume 2.cbz")).unwrap();
    librarian.ask(Ask::Scan);
    let news = wait(&librarian, 20, |n| n.library.series.len() == 2);
    assert_eq!(news.library.series[0].volumes.len(), 1);

    // An unplugged drive does not empty the library.
    std::fs::rename(&root, folder.path().join("away")).unwrap();
    librarian.ask(Ask::Scan);
    let news = wait(&librarian, 20, |n| !n.library.folders[0].there);
    assert_eq!(news.library.series.len(), 2);
}

/// `cargo test --release --test library speed -- --ignored --nocapture`
#[test]
#[ignore = "measures"]
fn speed() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Manga");
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(1400, 2000, |x, y| {
        image::Rgb([(x * y % 251) as u8, (x / 6) as u8, (y / 8) as u8])
    })
    .write_to(&mut jpeg, image::ImageFormat::Jpeg)
    .unwrap();
    for series in 0..1000 {
        let place = root.join(format!("Series {series:04} title"));
        std::fs::create_dir_all(&place).unwrap();
        for volume in 1..=10 {
            let book = place.join(format!("Volume {volume}"));
            std::fs::create_dir(&book).unwrap();
            // Only some have a real cover, to save time.
            let bytes: &[u8] = if series < 20 { jpeg.get_ref() } else { b"x" };
            std::fs::write(book.join("1.jpg"), bytes).unwrap();
        }
    }
    let start = Instant::now();
    let found = manga_reader::shelf::find(&root).unwrap();
    println!("walk of {}: {:?}", found.len(), start.elapsed());
    let database = folder.path().join("reader.db");
    let mut store = Store::open(&database).unwrap();
    store.add_folder(&root).unwrap();
    let start = Instant::now();
    store.save_found(1, &found).unwrap();
    println!("save: {:?}", start.elapsed());
    let start = Instant::now();
    let library = manga_reader::library::Library::load(&store).unwrap();
    println!("load of {}: {:?}", library.series.len(), start.elapsed());
    let start = Instant::now();
    let librarian = Librarian::new(database, folder.path().join("covers.db"), || {});
    librarian.ask(Ask::Scan);
    wait(&librarian, 200, |n| {
        n.library.series.len() == 1000 && n.library.series[0].volumes[0].pages.is_some()
    });
    println!("everything, with 200 real covers: {:?}", start.elapsed());
}
