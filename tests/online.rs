//! Online sources with a runner that only pretends, and once with the real one.

use anyhow::{Result, bail};
use breader::{
    about::About,
    downloads::{self, Downloader},
    library::{Library, ONLINE},
    online::{
        self, Answers, List, Manga, Online, Reason, Series,
        browser::{self, Challenge, Session},
    },
    store::{Looked, Progress, Store},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

struct Site {
    folder: PathBuf,
    loads: AtomicUsize,
    downloads: AtomicUsize,
}

impl Answers for Site {
    fn call(&self, what: &str, with: Value, _: &dyn Fn() -> bool) -> Result<Value> {
        let chapter = |n: u32| json!({"url": format!("/c/{n}"), "name": "", "chapterNumber": n});
        Ok(match what {
            "load" => {
                assert_eq!(with["signingKey"], "ab");
                self.loads.fetch_add(1, Ordering::Relaxed);
                json!([{"id": "7", "name": "Site", "lang": "en", "supportsLatest": true}])
            }
            "search" => json!({"mangas": [
                {"url": "/m/1", "title": with["query"], "memo": {"kept": true}}, {"title": "?"},
            ], "hasNextPage": true}),
            "update" => {
                assert_eq!(
                    with["manga"]["memo"]["kept"], true,
                    "sources get back all they sent"
                );
                json!({"manga": {"url": "/m/1", "title": ""},
                       "chapters": [chapter(3), chapter(2), chapter(2), chapter(1)]})
            }
            "pages" => json!([{"index": 0}, {"index": 1}]),
            "download" => {
                let count = self.downloads.fetch_add(1, Ordering::Relaxed);
                if count == 0 {
                    bail!("It fails once");
                }
                let file = self.folder.join(format!("{count}.png"));
                image::RgbImage::new(20, 30).save(&file)?;
                json!(file)
            }
            _ => bail!("{what}?"),
        })
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn site(folder: &Path) -> (Arc<Site>, Arc<Online>) {
    let list = json!({"installed": [{
        "package": "a.b", "name": "Site", "version": "1", "code": 1, "key": "ab", "icon": "",
        "adult": false, "sources": [{"id": "7", "name": "Site", "lang": "en"}],
    }]});
    std::fs::write(folder.join("online.json"), list.to_string()).unwrap();
    let site = Arc::new(Site {
        folder: folder.into(),
        loads: AtomicUsize::new(0),
        downloads: AtomicUsize::new(0),
    });
    let runner = site.clone();
    let online = Online::with(folder.into(), move |_| Ok(runner.clone()));
    (site, Arc::new(online))
}

#[test]
fn a_series_is_found_read_and_kept() {
    let folder = tempfile::tempdir().unwrap();
    let (site, online) = site(folder.path());
    let found = online.list("7", &List::Search("Akira".into()), 1).unwrap();
    assert!(found.more);
    assert_eq!(found.manga.len(), 1, "one without an address is left out");
    let series = Series {
        source: "7".into(),
        site: "Site".into(),
        manga: found.manga[0].clone(),
        chapters: Vec::new(),
    };
    let series = online.update(&series, Reason::Opened).unwrap();
    assert_eq!(
        series.manga.title(),
        "Akira",
        "the title from the list stays"
    );
    let names: Vec<String> = series.chapters.iter().map(|c| c.name()).collect();
    assert_eq!(names, ["Chapter 1", "Chapter 2", "Chapter 3"]);

    let book = online.open(&series, 1).unwrap();
    assert_eq!((book.len(), book.title.as_str()), (2, "Akira, Chapter 2"));
    assert_eq!(book.id, series.chapter_id(&series.chapters[1]));
    assert_eq!((book.loaded(1), book.arriving()), (Some(0), Some(0)));
    assert_eq!(book.size(1).unwrap(), (20, 30));
    assert_eq!((book.loaded(1), book.arriving()), (Some(100), Some(50)));
    assert_eq!(book.picture(1).unwrap().width, 20);
    // Once in vain and once for real, and then never again.
    assert_eq!(site.downloads.load(Ordering::Relaxed), 2);
    assert_eq!(site.loads.load(Ordering::Relaxed), 1);
    book.cancel();
    assert!(book.picture(0).is_err());

    let error = online.list("8", &List::Popular, 1).unwrap_err();
    assert!(error.to_string().contains("not installed"));
}

#[test]
fn online_series_stand_in_the_library() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(&folder.path().join("reader.db")).unwrap();
    let chapter = |n: u32| {
        serde_json::from_value(json!({"url": format!("/C/{n}"), "name": format!("Chapter {n}")}))
            .unwrap()
    };
    let mut series = Series {
        source: "7".into(),
        site: "Site".into(),
        manga: Manga(
            json!({"url": "/m/1", "title": "Some manga", "thumbnailUrl": "https://a.test/1.jpg"}),
        ),
        chapters: vec![chapter(1), chapter(2), chapter(10)],
    };
    assert_eq!(store.save_online(&series).unwrap(), 3);
    let ids: Vec<String> = series
        .chapters
        .iter()
        .map(|c| series.chapter_id(c))
        .collect();
    let read = Progress {
        page: 3,
        pages: 9,
        finished: true,
        ..Default::default()
    };
    store.save_progress(&ids[0], &read).unwrap();

    series.chapters.push(chapter(11));
    assert_eq!(store.save_online(&series).unwrap(), 1, "only one is new");
    let library = Library::load(&store).unwrap();
    let found = &library.series[0];
    assert_eq!((found.folder, found.title.as_str()), (ONLINE, "Some manga"));
    assert_eq!(found.online.as_deref(), Some(&series));
    let labels: Vec<&str> = found.volumes.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Chapter 1", "Chapter 2", "Chapter 10", "Chapter 11"]
    );
    assert_eq!(
        found.current(),
        Some(1),
        "the next chapter follows a finished one"
    );
    assert_eq!(library.going[0].id, ids[1]);
    assert_eq!(library.going[0].cover, series.cover_id());
    assert_eq!(library.find(&ids[1]).unwrap().1, 1);

    // The cover from AniList comes first, unless it is not wanted.
    let about = About {
        cover: "https://b.test/2.jpg".into(),
        ..Default::default()
    };
    let mut looked = Looked {
        title: "Some manga".into(),
        about: Some(about),
        ..Default::default()
    };
    let mut covers = |cover| {
        looked.cover = cover;
        store.save_looked(&series.id(), &looked).unwrap();
        let cover = Library::load(&store).unwrap().series[0].cover();
        online::choices(&cover)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let theirs = online::icon_id("https://b.test/2.jpg");
    assert_eq!(covers(None), [theirs, series.cover_id()]);
    assert_eq!(covers(Some(false)), [series.cover_id()]);

    store.remove_online(&series.id()).unwrap();
    let library = Library::load(&store).unwrap();
    assert!(library.series.is_empty() && library.going.is_empty());
    assert_eq!(library.online[&ids[0]].0, read, "the place is kept");
}

/// Waits for an answer that is not `None`.
fn wait<T>(what: &str, ask: impl Fn() -> Option<T>) -> T {
    let start = std::time::Instant::now();
    loop {
        if let Some(answer) = ask() {
            return answer;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A series with three chapters, of which two are the same one by two groups.
fn several(store: &mut Store) -> (Series, Vec<String>) {
    let chapter = |url: &str, n: u32, by: &str| {
        serde_json::from_value(json!({"url": url, "name": format!("Chapter {n}"), "scanlator": by}))
            .unwrap()
    };
    let series = Series {
        source: "7".into(),
        site: "Site".into(),
        manga: Manga(json!({"url": "/m/1", "title": "Some: manga"})),
        chapters: vec![
            chapter("/a", 1, "Ash"),
            chapter("/b", 1, "Birch"),
            chapter("/c", 2, "Ash"),
        ],
    };
    store.save_online(&series).unwrap();
    let ids = series.chapters.iter().map(|c| series.chapter_id(c));
    let ids = ids.collect();
    (series, ids)
}

#[test]
fn chapters_are_downloaded_into_folders() {
    let folder = tempfile::tempdir().unwrap();
    let (_, online) = site(folder.path());
    let root = breader::book::whole_path(folder.path());
    let database = root.join("reader.db");
    let mut store = Store::open(&database).unwrap();
    let (series, ids) = several(&mut store);
    // Asked for before the app was closed.
    store.want(&series.id(), &ids[..1]).unwrap();
    let loader = Downloader::new(database, online, || {}, || {});
    store.want(&series.id(), &ids).unwrap();
    loader.add(&series.id(), &ids);
    let files = wait("files", || {
        Some(store.downloads().unwrap()).filter(|all| all.len() == 3)
    });
    let place = root.join("Site").join("Some manga");
    assert_eq!(files[&ids[0]], place.join("Chapter1 [Ash].cbz"));
    assert_eq!(files[&ids[1]], place.join("Chapter1 [Birch].cbz"));
    assert_eq!(files[&ids[2]], place.join("Chapter2.cbz"));
    wait("the end", || loader.states().is_empty().then_some(()));
    for file in files.values() {
        assert_eq!(breader::book::open(file).unwrap().len(), 2);
    }

    // Also with the save folder in the library, every series is there once.
    store.add_folder(&root).unwrap();
    let found = breader::shelf::find(&root).unwrap();
    assert_eq!(found.len(), 3);
    store.save_found(1, &found).unwrap();
    let library = Library::load(&store).unwrap();
    assert_eq!(library.series.len(), 1);
    assert_eq!(library.series[0].folder, ONLINE);
    assert_eq!(*library.downloads, files);
    // Until it is taken out, which leaves the files.
    store.remove_online(&series.id()).unwrap();
    let library = Library::load(&store).unwrap();
    assert_eq!(library.series.len(), 1);
    assert_eq!(library.series[0].title, "Some manga");
    assert_eq!(library.series[0].volumes.len(), 3);
    assert_eq!(library.series[0].volumes[0].translator, "Ash");
}

#[test]
fn only_chosen_translators_are_read() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(&folder.path().join("reader.db")).unwrap();
    let (series, _) = several(&mut store);
    // Every copy of a chapter, which is what translators are chosen among.
    let mut settings = store.settings().unwrap();
    settings.one_each = false;
    store.save_settings(&settings).unwrap();
    let load = |store: &Store| Library::load(store).unwrap().series.remove(0);
    let all = load(&store);
    assert_eq!(all.translators(), [("Ash".into(), 2), ("Birch".into(), 1)]);
    assert_eq!((all.shown(), all.current()), (vec![0, 1, 2], Some(0)));

    let mut settings = store.settings().unwrap();
    let chosen = |name: &str| std::collections::BTreeSet::from([name.to_owned()]);
    settings.translators.insert(series.id(), chosen("Birch"));
    store.save_settings(&settings).unwrap();
    let some = load(&store);
    assert_eq!((some.shown(), some.current()), (vec![1], Some(1)));
    store.mark(&some.volumes[1..2], true).unwrap();
    assert_eq!(load(&store).state(), breader::library::State::Finished);
    assert_eq!(series.next(0, |c| c.group() == "Ash"), Some(2));
    assert_eq!(series.next(0, |c| c.group() == "Birch"), None);

    // One that has nothing here any more hides nothing.
    settings.translators.insert(series.id(), chosen("Cedar"));
    store.save_settings(&settings).unwrap();
    assert_eq!(load(&store).shown().len(), 3);
}

#[test]
fn a_download_that_fails_says_why_and_can_be_given_up() {
    let folder = tempfile::tempdir().unwrap();
    let (opened, online) = strict(folder.path(), &Arc::new(AtomicBool::new(true)));
    let database = folder.path().join("reader.db");
    let mut store = Store::open(&database).unwrap();
    let (series, ids) = several(&mut store);
    // Nobody waits for what goes on from last time, so no window opens for it.
    store.want(&series.id(), &ids[..1]).unwrap();
    let loader = Downloader::new(database, online, || {}, || {});
    let why = |at: usize| match loader.states().remove(&ids[at]) {
        Some((_, downloads::State::Failed(why))) => Some(why),
        _ => None,
    };
    wait("a failure", || why(0));
    assert!(opened.lock().unwrap().is_empty());

    store.want(&series.id(), &ids[1..2]).unwrap();
    loader.add(&series.id(), &ids[1..2]);
    assert!(wait("a failure", || why(1)).contains("It fails"));
    assert!(!opened.lock().unwrap().is_empty());
    assert!(store.downloads().unwrap().is_empty());
    assert_eq!(
        store.wanted().unwrap().len(),
        2,
        "they are tried again next time"
    );
    loader.cancel(&ids);
    assert!(loader.states().is_empty());
}

/// Needs the internet, Java, and the runner built with Gradle:
/// `MANGA_STORE=<link> MANGA_EXTENSION=<package> cargo test --test online -- --ignored`
#[test]
#[ignore = "needs the internet and the runner"]
fn a_real_extension_is_installed() {
    let folder = tempfile::tempdir().unwrap();
    let online = Online::new(folder.path().into());
    let link = std::env::var("MANGA_STORE").unwrap();
    println!("added {}", online.add_store(&link).unwrap());
    online.refresh().unwrap();
    let state = online.state();
    println!("{} extensions", state.offers[0].len());
    let package = std::env::var("MANGA_EXTENSION").unwrap();
    let offer = state.offers[0]
        .iter()
        .find(|e| e.package == package)
        .unwrap();
    let error = online.install(offer, &"00".repeat(32)).unwrap_err();
    assert!(
        error.to_string().contains("not signed by its store"),
        "{error}"
    );
    assert!(online.state().installed.is_empty());
    online.install(offer, &state.stores[0].key).unwrap();
    let source = online.state().installed[0].sources[0].clone();
    println!(
        "{source:?}: {:?}",
        online.settings(&source.id).unwrap().len()
    );
    drop(online);
    // A second start finds it again, and loads it by itself.
    let online = Online::new(folder.path().into());
    online.settings(&source.id).unwrap();
    online.uninstall(&package).unwrap();
    assert!(online.settings(&source.id).is_err());
}

/// A site that checks its visitors. Its pictures come from another one that does too.
#[derive(Default)]
struct Strict {
    /// The sites that were given a session.
    let_in: Mutex<Vec<String>>,
}

impl Answers for Strict {
    fn call(&self, what: &str, with: Value, _: &dyn Fn() -> bool) -> Result<Value> {
        let mut let_in = self.let_in.lock().unwrap();
        let site = match what {
            "load" => {
                return Ok(json!([{"id": "7", "name": "Site", "lang": "en",
                                  "baseUrl": "https://a.test"}]));
            }
            "session" => {
                // Whoever closes the window too early has no cookies.
                if with["cookies"] == json!(["cf_clearance=1"]) {
                    assert_eq!(with["agent"], "Window");
                    let_in.push(with["url"].as_str().unwrap().to_owned());
                }
                return Ok(json!(true));
            }
            "forgetSessions" => {
                let_in.clear();
                return Ok(json!(true));
            }
            "download" => "https://img.test/1.png",
            _ => "https://a.test/list",
        };
        if !let_in
            .iter()
            .any(|known| browser::host(known) == browser::host(site))
        {
            let again = false;
            return Err(Challenge {
                url: site.into(),
                again,
            }
            .into());
        }
        Ok(match what {
            "pages" => json!([{"index": 0}, {"index": 1}, {"index": 2}]),
            "download" => bail!("It fails"),
            _ => json!({"mangas": [{"url": "/m/1"}]}),
        })
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The addresses that the window was opened for, and the app with that window.
/// Checks are passed while `pass` is set.
fn strict(folder: &Path, pass: &Arc<AtomicBool>) -> (Arc<Mutex<Vec<String>>>, Arc<Online>) {
    site(folder);
    let runner: Arc<dyn Answers> = Arc::new(Strict::default());
    let opened = Arc::new(Mutex::new(Vec::new()));
    let (seen, pass) = (opened.clone(), pass.clone());
    let online = Online::with(folder.into(), move |_| Ok(runner.clone()));
    let online = online.browsing(move |visit, _| {
        seen.lock().unwrap().push(visit.url.clone());
        std::fs::create_dir_all(&visit.folder)?;
        std::thread::sleep(Duration::from_millis(50));
        let pass = pass.load(Ordering::Relaxed);
        Ok(Session {
            agent: "Window".into(),
            cookies: pass
                .then(|| "cf_clearance=1".to_owned())
                .into_iter()
                .collect(),
        })
    });
    (opened, Arc::new(online))
}

#[test]
fn a_check_is_passed_once_for_everybody() {
    let folder = tempfile::tempdir().unwrap();
    let (opened, online) = strict(folder.path(), &Arc::new(AtomicBool::new(true)));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let found = online.list("7", &List::Popular, 1).unwrap();
                assert_eq!(found.manga.len(), 1);
            });
        }
    });
    assert_eq!(*opened.lock().unwrap(), ["https://a.test/list"]);
    assert_eq!((online.checks(), online.checking()), (1, None));

    // What nobody waits for does not open a window.
    let cover = online::cover_id("7", "https://img.test/1.png");
    assert!(online.picture(&cover).unwrap_err().is::<Challenge>());
    online.open_site("7").unwrap();
    assert_eq!(opened.lock().unwrap()[1..], ["https://a.test"]);

    assert!(online.has_sessions());
    online.forget_sessions().unwrap();
    assert!(!online.has_sessions());
    online.list("7", &List::Popular, 1).unwrap();
    assert_eq!(opened.lock().unwrap().len(), 3, "it has to be passed again");
}

#[test]
fn a_search_among_many_only_opens_the_window_when_told_to() {
    let folder = tempfile::tempdir().unwrap();
    let (opened, online) = strict(folder.path(), &Arc::new(AtomicBool::new(true)));
    let search = |checked, stop: bool| online.search("7", "a", checked, &|| stop);
    assert!(search(false, false).unwrap_err().is::<Challenge>());
    assert!(search(true, true).is_err(), "nobody wants it any more");
    assert!(opened.lock().unwrap().is_empty());
    assert_eq!(search(true, false).unwrap().manga.len(), 1);
    assert_eq!(search(false, false).unwrap().manga.len(), 1);
    assert_eq!(opened.lock().unwrap().len(), 1);
}

#[test]
fn a_check_that_is_not_passed_is_not_asked_for_over_and_over() {
    let folder = tempfile::tempdir().unwrap();
    let pass = Arc::new(AtomicBool::new(false));
    let (opened, online) = strict(folder.path(), &pass);
    let error = online.list("7", &List::Popular, 1).unwrap_err();
    assert!(error.to_string().contains("a.test still asks"), "{error}");
    assert_eq!(opened.lock().unwrap().len(), 1);

    // Trying again opens it again.
    pass.store(true, Ordering::Relaxed);
    let chapter = json!({"url": "/c/1", "name": "Chapter 1"});
    let series = Series {
        source: "7".into(),
        site: "Site".into(),
        manga: Manga(json!({"url": "/m/1"})),
        chapters: vec![serde_json::from_value(chapter).unwrap()],
    };
    let book = online.open(&series, 0).unwrap();
    assert_eq!(opened.lock().unwrap().len(), 2);

    // The site of the pictures is refused by the user, once for all pages.
    pass.store(false, Ordering::Relaxed);
    for page in 0..3 {
        let error = book.picture(page).err().unwrap();
        assert!(format!("{error:#}").contains("img.test"), "{error:#}");
    }
    assert_eq!(opened.lock().unwrap()[2..], ["https://img.test/1.png"]);

    online.close();
    let error = online.open_site("7").unwrap_err();
    assert_eq!(error.to_string(), "Cancelled");
}

/// Notes what it is asked, and when its hidden browser is closed.
#[derive(Default)]
struct Noting {
    said: Mutex<Vec<String>>,
}

impl Answers for Noting {
    fn call(&self, what: &str, _: Value, _: &dyn Fn() -> bool) -> Result<Value> {
        self.said.lock().unwrap().push(what.into());
        Ok(json!(true))
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stop_browser(&self) {
        self.said.lock().unwrap().push("stop_browser".into());
    }
}

#[test]
fn forgetting_sessions_closes_the_hidden_browser_first() {
    let folder = tempfile::tempdir().unwrap();
    let noting = Arc::new(Noting::default());
    let runner: Arc<dyn Answers> = noting.clone();
    let online = Online::with(folder.path().into(), move |_| Ok(runner.clone()));
    online.forget_sessions().unwrap();
    assert_eq!(
        *noting.said.lock().unwrap(),
        ["stop_browser", "forgetSessions"]
    );
}
