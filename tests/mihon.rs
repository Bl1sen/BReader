//! Backups of Mihon, and what importing them does to a library.

mod backup;

use backup::{bytes, chapter, manga, packed, page, read, sample};
use breader::{
    library::{Library, State, is_finished},
    mihon::{self, Backup},
    mine::{Gone, Mine},
    online::{Manga, Series},
    store::{
        Category, Progress, Settings, Store,
        import::{self, Way},
    },
};
use serde_json::json;
use std::path::Path;

fn store(folder: &Path) -> Store {
    Store::open(&folder.join("reader.db")).unwrap()
}

fn category(name: &str, rule: &str, picked: &[&str]) -> Category {
    Category {
        name: name.into(),
        rule: rule.into(),
        picked: picked.iter().map(|&s| s.into()).collect(),
        look: None,
        auto_download: false,
    }
}

/// A library with one folder, "Blue Sea" up to its fourth chapter, and a series of its own.
fn fill(folder: &Path, store: &mut Store) -> Settings {
    let books = folder.join("Manga/Akira/Volume 1");
    std::fs::create_dir_all(&books).unwrap();
    std::fs::write(books.join("1.png"), "a page").unwrap();
    store.add_folder(&folder.join("Manga")).unwrap();
    let number = store.folders().unwrap()[0].0;
    let found = breader::shelf::find(&folder.join("Manga")).unwrap();
    store.save_found(number, &found).unwrap();
    let series = |url: &str, title: &str, chapters: &[&str]| Series {
        source: "7".into(),
        site: "Site".into(),
        manga: Manga(json!({"url": url, "title": title, "memo": {"kept": true}})),
        chapters: chapters
            .iter()
            .map(|n| {
                let chapter = json!({"url": format!("/C/{n}"), "name": format!("Mine {n}")});
                serde_json::from_value(chapter).unwrap()
            })
            .collect(),
    };
    let blue = series("/m/1", "Blue Sea", &["2", "3", "4"]);
    let own = series("/m/9", "My own", &["1"]);
    store.save_online(&blue).unwrap();
    store.save_online(&own).unwrap();
    let place = |page, finished| Progress {
        title: "mine".into(),
        page,
        pages: 20,
        finished,
        ..Default::default()
    };
    // The app is ahead in chapter 3, and behind in chapter 2.
    store
        .save_progress(&blue.chapter_id(&blue.chapters[1]), &place(0, true))
        .unwrap();
    store
        .save_progress(&blue.chapter_id(&blue.chapters[0]), &place(4, false))
        .unwrap();
    store.save_progress(&found[0].id, &place(5, false)).unwrap();
    Settings {
        categories: vec![
            category("best", "genre:action", &[&own.id()]),
            category("Mine", "is:unread", &[]),
        ],
        ..Default::default()
    }
}

fn mine(store: &Store, settings: &Settings) -> (Mine, Gone) {
    let library = Library::load(store).unwrap();
    let mine = Mine::of(&library, settings);
    let gone = mine.gone(&library, settings);
    (mine, gone)
}

fn of<'a>(library: &'a Library, title: &str) -> &'a breader::library::Series {
    library.series.iter().find(|s| s.title == title).unwrap()
}

fn titles(library: &Library) -> Vec<&str> {
    library.series.iter().map(|s| &s.title[..]).collect()
}

fn labels(series: &breader::library::Series) -> Vec<&str> {
    series.volumes.iter().map(|v| &v.label[..]).collect()
}

#[test]
fn a_backup_is_read_whole() {
    let backup = mihon::read(&sample()).unwrap();
    assert_eq!(backup.categories, ["Best", "Later"], "in Mihon's order");
    assert_eq!((backup.kept(), backup.local), (2, 1));
    let blue = &backup.entries[0];
    assert_eq!(blue.categories, [1], "by the order, not by the place");
    assert_eq!(blue.series.site, "Site");
    let about = &blue.series.manga;
    assert_eq!(
        (about.title(), about.genres(), about.status()),
        ("Blue Sea", "Action, Drama", "Ongoing")
    );
    let chapters = &blue.series.chapters;
    let numbers: Vec<_> = chapters.iter().map(|c| c.number().unwrap()).collect();
    assert_eq!(numbers, [1.0, 2.0, 2.5, 3.0], "in reading order");
    assert_eq!(chapters[0].group(), "Some Group");
    assert_eq!(chapters[0].url(), "/C/1");
    assert_eq!(blue.chapters_added_at[0], 1_700_000_000);
    let begun = &blue.places["/C/2.5"];
    assert_eq!((begun.finished, begun.page), (false, 11));
    assert!(!blue.places.contains_key("/C/3"));
    assert!(!backup.entries[2].kept);

    let needed = backup.needed();
    let needed: Vec<_> = needed.iter().map(|n| (&n.id[..], &n.name[..])).collect();
    assert_eq!(needed, [("-9", "Gone Site"), ("7", "Site")]);

    let tenth = packed(&[manga(7, "/m", "A", &[chapter(10.1, 0, &[])])]);
    let tenth = mihon::read(&tenth).unwrap();
    assert_eq!(tenth.entries[0].series.chapters[0].number(), Some(10.1));
}

#[test]
fn anything_else_is_refused() {
    let whole = sample();
    for wrong in [
        &b""[..],
        b"PK\x03\x04 a comic",
        b"{\"version\": 2}",
        b"\x1f\x8bnothing",
        &whole[..whole.len() / 2],
        &bytes(1, b"\xff\xff"),
    ] {
        assert!(mihon::read(wrong).is_err());
    }
    for (name, is) in [
        ("app.mihon_2026-12-31_10-00.tachibk", true),
        ("Tachiyomi.PROTO.GZ", true),
        ("Akira.cbz", false),
    ] {
        assert_eq!(mihon::is_backup(Path::new(name)), is);
    }
}

#[test]
fn a_union_keeps_both_and_the_furthest_place() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = store(folder.path());
    let mut settings = fill(folder.path(), &mut store);
    let (mine, gone) = crate::mine(&store, &settings);
    let copies = folder.path().join("copies");
    let backup = mihon::read(&sample()).unwrap();
    let done = store
        .import(&backup, Way::Union, &mine, &gone, &copies)
        .unwrap();
    assert_eq!((done.new, done.series.len(), done.empty), (1, 2, 0));

    let library = Library::load(&store).unwrap();
    assert_eq!(
        titles(&library),
        ["Akira", "Blue Sea", "My own", "Red Hill"]
    );
    let blue = of(&library, "Blue Sea");
    assert_eq!(
        labels(blue),
        ["Chapter 1", "Mine 2", "Chapter 2.5", "Mine 3", "Mine 4"]
    );
    assert_eq!(
        blue.online.as_ref().unwrap().manga.0["memo"]["kept"],
        true,
        "what the source said stays"
    );
    let finished: Vec<bool> = blue.volumes.iter().map(is_finished).collect();
    assert_eq!(finished, [true, true, false, true, false]);
    assert_eq!(blue.volumes[2].progress.as_ref().unwrap().page, 11);
    assert_eq!(blue.volumes[2].pages, None, "a backup does not know");
    assert_eq!(blue.volumes[2].read_at, 1_700_000_002_000);
    let akira = of(&library, "Akira");
    assert_eq!(akira.volumes[0].progress.as_ref().unwrap().page, 5);

    let (blue, red) = (&done.series[0], &done.series[1]);
    assert_eq!((blue.1, red.1), (true, false));
    let own = &library
        .series
        .iter()
        .find(|s| s.title == "My own")
        .unwrap()
        .key;
    let best = category("best", "genre:action", &[own, &red.0]);
    let expected = [
        best,
        category("Mine", "is:unread", &[]),
        category("Later", "", &[&blue.0]),
    ];
    assert_eq!(done.categories, expected);

    // Once more changes nothing.
    settings.categories.clone_from(&done.categories);
    let (mine, gone) = crate::mine(&store, &settings);
    let again = store
        .import(&backup, Way::Union, &mine, &gone, &copies)
        .unwrap();
    assert_eq!((again.new, &again.categories), (0, &done.categories));
    assert_eq!(Library::load(&store).unwrap(), library);
    assert_eq!(import::copies(&copies).len(), 2);
}

#[test]
fn a_replaced_library_can_be_brought_back() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = store(folder.path());
    let mut settings = fill(folder.path(), &mut store);
    let (mine, gone) = crate::mine(&store, &settings);
    let copies = folder.path().join("copies");
    let before = Library::load(&store).unwrap();
    let backup = mihon::read(&sample()).unwrap();
    let done = store
        .import(&backup, Way::Replace, &mine, &gone, &copies)
        .unwrap();

    let library = Library::load(&store).unwrap();
    assert_eq!(titles(&library), ["Blue Sea", "Red Hill"]);
    assert!(library.folders.is_empty());
    let page = folder.path().join("Manga/Akira/Volume 1/1.png");
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "a page");
    let blue = of(&library, "Blue Sea");
    assert_eq!(
        labels(blue),
        ["Chapter 1", "Chapter 2", "Chapter 2.5", "Chapter 3"]
    );
    let finished: Vec<bool> = blue.volumes.iter().map(is_finished).collect();
    assert_eq!(finished, [true, true, false, false], "as in the backup");
    assert_eq!(blue.state(), State::Reading);
    let names: Vec<_> = done.categories.iter().map(|c| &c.name[..]).collect();
    assert_eq!(names, ["Best", "Later"]);

    // Read after the import, which going back does not undo.
    let red = of(&library, "Red Hill").volumes[0].id.clone();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let place = Progress {
        page: 3,
        pages: 9,
        ..Default::default()
    };
    store.save_progress(&red, &place).unwrap();

    let all = import::copies(&copies);
    assert_eq!((all[0].series, all[0].folders), (3, 1));
    settings.categories.clone_from(&done.categories);
    let (now, now_gone) = crate::mine(&store, &settings);
    let back = store
        .restore(&all[0].file, &now, &now_gone, &copies)
        .unwrap();
    assert_eq!(back.mine, mine);
    assert_eq!(back.folders, mine.folders);
    assert!(back.there.is_empty());
    let after = Library::load(&store).unwrap();
    assert_eq!(after.online[&red].0, place);
    assert_eq!(after.series, before.series);
    assert_eq!(after.folders, before.folders);

    // And forth again.
    let all = import::copies(&copies);
    assert_eq!(all.len(), 2);
    store.restore(&all[0].file, &mine, &gone, &copies).unwrap();
    assert_eq!(
        titles(&Library::load(&store).unwrap()),
        ["Blue Sea", "Red Hill"]
    );
}

#[test]
fn replacing_one_profile_leaves_the_others_alone() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = store(folder.path());
    let mut settings = fill(folder.path(), &mut store);
    let copies = folder.path().join("copies");
    let blue = mine(&store, &settings)
        .0
        .series
        .iter()
        .find_map(|(key, _)| {
            let library = Library::load(&store).unwrap();
            (of(&library, "Blue Sea").key == *key).then(|| key.clone())
        });
    let blue = blue.unwrap();
    // The second profile has "Blue Sea" too, and nothing else.
    let second = settings.add_profile("Second");
    settings.open_profile(second);
    settings.share_series(&blue, 0);
    settings.open_profile(1);

    let (mine, gone) = crate::mine(&store, &settings);
    let backup = mihon::read(&packed(&[manga(7, "/m/5", "New", &[chapter(1.0, 0, &[])])])).unwrap();
    store
        .import(&backup, Way::Replace, &mine, &gone, &copies)
        .unwrap();
    let library = Library::load(&store).unwrap();
    assert_eq!(titles(&library), ["Blue Sea", "New"]);
    assert_eq!(
        labels(of(&library, "Blue Sea")),
        ["Mine 2", "Mine 3", "Mine 4"]
    );

    let copy = &import::copies(&copies)[0];
    assert_eq!((copy.profile, &copy.name[..]), (1, "Main"));
    mine.leave(&gone, &mut settings);
    settings.put_series(&backup.entries[0].series.id());
    let (now, gone) = crate::mine(&store, &settings);
    assert_eq!(now.series.len(), 1);
    let back = store.restore(&copy.file, &now, &gone, &copies).unwrap();
    assert!(back.there.contains(&blue), "it never left");
    assert_eq!(
        titles(&Library::load(&store).unwrap()),
        ["Akira", "Blue Sea", "My own"]
    );
}

#[test]
fn nothing_changes_without_a_copy() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = store(folder.path());
    let settings = fill(folder.path(), &mut store);
    let (mine, gone) = crate::mine(&store, &settings);
    let before = Library::load(&store).unwrap();
    // A file is where the folder should be.
    let copies = folder.path().join("copies");
    std::fs::write(&copies, "").unwrap();
    let backup = mihon::read(&sample()).unwrap();
    store
        .import(&backup, Way::Replace, &mine, &gone, &copies)
        .unwrap_err();
    assert_eq!(Library::load(&store).unwrap(), before);
}

#[test]
fn series_without_chapters_wait_for_their_source() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = store(folder.path());
    let backup = mihon::read(&packed(&[manga(7, "/m/1", "Blue Sea", &[])])).unwrap();
    let (mine, gone) = (Mine::default(), Gone::default());
    let copies = folder.path().join("copies");
    let done = store
        .import(&backup, Way::Union, &mine, &gone, &copies)
        .unwrap();
    assert_eq!(done.empty, 1);
    let library = Library::load(&store).unwrap();
    assert!(library.series.is_empty());
    assert_eq!(library.from_online().count(), 1);
}

#[test]
fn a_large_backup_is_imported_quickly() {
    let chapters: Vec<_> = (0..100)
        .map(|n| chapter(n as f32, 100 - n, &[if n < 50 { read() } else { page(2) }]))
        .collect();
    let all: Vec<_> = (0..1000)
        .map(|n| manga(7, &format!("/m/{n}"), &format!("Series {n}"), &chapters))
        .collect();
    let backup: Backup = mihon::read(&packed(&all)).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut store = store(folder.path());
    let (mine, gone) = (Mine::default(), Gone::default());
    let copies = folder.path().join("copies");
    let start = std::time::Instant::now();
    let done = store
        .import(&backup, Way::Replace, &mine, &gone, &copies)
        .unwrap();
    println!("100,000 chapters in {:?}", start.elapsed());
    assert_eq!(done.new, 1000);
    assert!(start.elapsed().as_secs() < 60);
}
