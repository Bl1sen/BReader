//! A library that the app saved before there were ratings, downloads, translators and profiles.
//! `files/library-4.db` was written by that version.

use manga_reader::{
    library::Library,
    online::{Chapter, Series},
    profiles::Profile,
    store::{Stars, Store},
};
use std::path::Path;

const AKIRA: &str = "/manga/Akira/[Group] 1.cbz";

fn assert_all_there(store: &Store) {
    let library = Library::load(store).unwrap();
    let titles: Vec<&str> = library.series.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Akira", "Chobits", "Online one"]);
    assert_eq!(library.series[0].volumes.len(), 2);
    assert_eq!(library.folders.len(), 1);
    assert_eq!(store.progress(AKIRA).unwrap().unwrap().page, 7);
    let online = library.series[2].online.as_ref().unwrap();
    assert_eq!(online.chapters.len(), 2);
    let first = online.chapter_id(&online.chapters[0]);
    assert_eq!(store.progress(&first).unwrap().unwrap().page, 3);

    let settings = store.settings().unwrap();
    assert_eq!((settings.gap, &settings.language[..]), (12.0, "ja"));
    assert!(!settings.look_up);
    assert!(settings.hidden.contains("old gap"));
    assert_eq!(settings.categories.len(), 1);
    assert!(settings.categories[0].picked.contains("Akira"));
    // Everything is in the one profile that there is.
    assert_eq!(settings.profiles, [Profile::main()]);
    assert!(library.in_profile(&settings).is_none());
}

#[test]
fn an_older_library_keeps_everything() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("manga-reader.db");
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/library-4.db");
    std::fs::copy(old, &file).unwrap();
    let mut store = Store::open(&file).unwrap();
    assert_all_there(&store);
    // And again, now that it is a new one.
    store = {
        drop(store);
        Store::open(&file).unwrap()
    };
    assert_all_there(&store);

    // What is new works with what was there.
    store.rate(&["Akira"], Some(Stars::NONE)).unwrap();
    let library = Library::load(&store).unwrap();
    assert!(library.series[0].stars.is_some());
    let online: Series = library.series[2].online.as_deref().unwrap().clone();
    let ids: Vec<String> = online
        .chapters
        .iter()
        .map(|c: &Chapter| online.chapter_id(c))
        .collect();
    store.want(&online.id(), &ids).unwrap();
    assert_eq!(store.wanted().unwrap().len(), 2);

    // A second profile starts empty, and the first one still has it all.
    let mut settings = store.settings().unwrap();
    let second = settings.add_profile("Second");
    settings.open_profile(second);
    store.save_settings(&settings).unwrap();
    let mut settings = store.settings().unwrap();
    assert!(settings.categories.is_empty());
    let library = Library::load(&store).unwrap();
    assert!(library.in_profile(&settings).unwrap().series.is_empty());
    settings.open_profile(1);
    assert_eq!(settings.categories.len(), 1);
    assert_eq!(library.in_profile(&settings).unwrap().series.len(), 3);
}
