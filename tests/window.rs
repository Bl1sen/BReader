//! The real window, drawn without opening one. Screenshots go to `target/tmp/screens`.

mod backup;

use breader::{
    about::About,
    book::Direction,
    home::Home,
    online::{
        Answers, Online,
        browser::{Challenge, Session},
        catalogue::Reply,
    },
    store::{Layout, Looked, Settings, Store},
    ui::{App, Button, Program},
    update::Updater,
};
use eframe::egui::{Key, Modifiers, PointerButton, Vec2, accesskit::Role, pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// Several windows at once can crash the graphics driver.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn window(folder: &Path, open: Option<PathBuf>, size: Vec2) -> Harness<'static, App> {
    let database = folder.join("reader.db");
    Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            App::with(
                cc,
                &database,
                open,
                offline(database.with_file_name("online")),
            )
        })
}

/// Without the real internet, whatever is asked.
fn offline(folder: PathBuf) -> Online {
    Online::with(folder, |_| anyhow::bail!("offline"))
        .asking(Box::new(|_| anyhow::bail!("offline")))
}

fn until<S>(window: &mut Harness<'_, S>, what: &str, done: impl Fn(&Harness<'_, S>) -> bool) {
    let start = Instant::now();
    loop {
        window.step();
        if done(window) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn until_page(window: &mut Harness<'_, App>, page: usize) {
    until(window, &format!("page {page}"), |w| {
        w.state().reading() == Some((page, true))
    });
    // The slide of a turning page, and the highlight in the bar.
    window.run_steps(8);
}

fn picture<S>(window: &mut Harness<'_, S>, name: &str) -> image::RgbaImage {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("screens");
    std::fs::create_dir_all(&folder).unwrap();
    let image = window.render().unwrap();
    image.save(folder.join(format!("{name}.png"))).unwrap();
    image
}

/// Pages in plain colours, so that a pixel tells which page is where.
fn shade(page: usize) -> [u8; 3] {
    [40 + page as u8 * 20, 0, 200]
}

fn book(folder: &Path, name: &str, sizes: &[(u32, u32)]) -> PathBuf {
    let book = folder.join(name);
    std::fs::create_dir(&book).unwrap();
    for (page, &(w, h)) in sizes.iter().enumerate() {
        image::RgbImage::from_pixel(w, h, image::Rgb(shade(page)))
            .save(book.join(format!("{page}.png")))
            .unwrap();
    }
    book
}

fn page_at(image: &image::RgbaImage, x: u32, y: u32) -> Option<usize> {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    (g < 3 && b.abs_diff(200) < 3).then(|| (usize::from(r) - 38) / 20)
}

fn click(window: &mut Harness<'_, App>, x: f32, y: f32) {
    for pressed in [true, false] {
        window.event(eframe::egui::Event::PointerMoved(pos2(x, y)));
        window.event(eframe::egui::Event::PointerButton {
            pos: pos2(x, y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        window.step();
    }
}

const PAGE: (u32, u32) = (500, 710);
const SIZE: Vec2 = vec2(1200.0, 800.0);

#[test]
fn a_manga_is_read_from_right_to_left_in_pairs() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let sizes = [PAGE, PAGE, PAGE, (1000, 710), PAGE, PAGE];
    let path = book(folder.path(), "Volume 1", &sizes);
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 0);
    let image = picture(&mut window, "cover");
    assert_eq!(page_at(&image, 600, 400), Some(0));
    assert_eq!(page_at(&image, 200, 400), None);

    window.key_press(Key::ArrowLeft);
    until_page(&mut window, 1);
    let image = picture(&mut window, "pair");
    assert_eq!(
        page_at(&image, 800, 400),
        Some(1),
        "first page on the right"
    );
    assert_eq!(page_at(&image, 400, 400), Some(2));

    // Shifting puts page 1 alone, and page 2 as well, before the wide page.
    window.key_press(Key::O);
    until(&mut window, "a single page", |w| {
        w.state().reading() == Some((1, true))
    });
    window.run_steps(8);
    assert_eq!(page_at(&picture(&mut window, "shifted"), 600, 400), Some(1));
    window.key_press(Key::O);
    window.run_steps(8);

    // A click on the left goes on, like the key.
    click(&mut window, 100.0, 400.0);
    until_page(&mut window, 3);
    let image = picture(&mut window, "wide");
    assert_eq!(page_at(&image, 300, 400), Some(3));
    assert_eq!(page_at(&image, 900, 400), Some(3));

    window.key_press(Key::ArrowRight);
    until_page(&mut window, 1);
}

#[test]
fn the_place_is_remembered_and_the_next_volume_follows() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let shelf = folder.path().join("shelf");
    std::fs::create_dir(&shelf).unwrap();
    let first = book(&shelf, "Volume 1", &[PAGE; 5]);
    book(&shelf, "Volume 2", &[PAGE; 3]);
    {
        let mut window = window(folder.path(), Some(first.clone()), SIZE);
        until_page(&mut window, 0);
        window.key_press(Key::Space);
        until_page(&mut window, 1);
        window.key_press(Key::Escape);
        window.run_steps(3);
        assert_eq!(window.state().reading(), None);
        picture(&mut window, "start");
        window.get_by_label("Volume 1").click();
        until_page(&mut window, 1);
        window.key_press(Key::Escape);
        window.run_steps(3);
    }
    let mut window = window(folder.path(), Some(first), SIZE);
    until_page(&mut window, 1);
    window.key_press(Key::End);
    until_page(&mut window, 3);
    // The first page of the next volume has been made by now, and is there at once.
    settle(&mut window);
    window.key_press(Key::Space);
    window.run_steps(2);
    assert_eq!(window.state().reading(), Some((0, true)));
    assert_eq!(window.state().title(), Some("Volume 2"));
    // Back is the last page again, and on from there the first.
    window.key_press(Key::ArrowRight);
    until_page(&mut window, 3);
    assert_eq!(window.state().title(), Some("Volume 1"));
    window.key_press(Key::ArrowLeft);
    until_page(&mut window, 0);
    assert_eq!(window.state().title(), Some("Volume 2"));
    window.key_press(Key::End);
    until_page(&mut window, 1);
    // Nothing comes after the last one.
    window.key_press(Key::Space);
    window.run_steps(4);
    picture(&mut window, "end");
    assert!(window.query_by_label("Read the next one").is_none());
    assert!(window.query_by_label("Close chapter").is_some());
}

#[test]
fn the_next_volume_can_wait_for_a_click() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let shelf = folder.path().join("shelf");
    std::fs::create_dir(&shelf).unwrap();
    let first = book(&shelf, "Volume 1", &[PAGE; 5]);
    book(&shelf, "Volume 2", &[PAGE; 3]);
    let mut window = window(folder.path(), Some(first), SIZE);
    until_page(&mut window, 0);
    window.key_press(Key::D);
    window.run_steps(4);
    picture(&mut window, "options");
    window
        .get_by_role_and_label(Role::Switch, "Continue to the next chapter")
        .click();
    window.run_steps(4);
    window.key_press(Key::End);
    until_page(&mut window, 3);
    window.key_press(Key::Space);
    window.run_steps(4);
    assert_eq!(window.state().reading(), Some((3, true)));
    window.get_by_label("Read the next one").click();
    until_page(&mut window, 0);
}

/// Until what comes next has been made as well.
fn settle(window: &mut Harness<'_, App>) {
    for _ in 0..20 {
        window.step();
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn scroll(window: &mut Harness<'_, App>, lines: f32) {
    window.event(eframe::egui::Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Line,
        delta: vec2(0.0, -lines),
        phase: eframe::egui::TouchPhase::Move,
        source: eframe::egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    window.run_steps(6);
}

#[test]
fn a_webtoon_scrolls_on_into_the_next_chapter() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let shelf = folder.path().join("shelf");
    std::fs::create_dir(&shelf).unwrap();
    let first = book(&shelf, "Chapter 1", &[(400, 3000); 2]);
    book(&shelf, "Chapter 2", &[(400, 3000); 3]);
    book(&shelf, "Chapter 3", &[(400, 600), (400, 1500), (400, 1500)]);
    let mut window = window(folder.path(), Some(first), SIZE);
    until_page(&mut window, 0);
    window.hover_at(pos2(600.0, 400.0));
    window.key_press(Key::H);
    window.run_steps(4);

    // The next chapter goes on right below this one, without a stop.
    window.key_press(Key::End);
    until_page(&mut window, 1);
    settle(&mut window);
    scroll(&mut window, 10.0);
    settle(&mut window);
    let image = picture(&mut window, "strip join");
    assert_eq!(window.state().title(), Some("Chapter 1"));
    assert_eq!(page_at(&image, 600, 395), Some(1));
    assert_eq!(page_at(&image, 600, 405), Some(0));
    assert_eq!(page_at(&image, 600, 795), Some(0));
    scroll(&mut window, 11.0);
    until_page(&mut window, 0);
    assert_eq!(window.state().title(), Some("Chapter 2"));
    assert!(
        window.query_by_label("Auto-scroll").is_none(),
        "the controls stay hidden"
    );
    // And back up the same way.
    scroll(&mut window, -11.0);
    until_page(&mut window, 1);
    assert_eq!(window.state().title(), Some("Chapter 1"));
    assert_eq!(picture(&mut window, "strip back"), image);
    // All of it in one go.
    scroll(&mut window, 30.0);
    until_page(&mut window, 0);
    assert_eq!(window.state().title(), Some("Chapter 2"));

    // Auto-scroll goes on by itself, and is still on in the next chapter.
    window.key_press(Key::End);
    until_page(&mut window, 2);
    window.key_press(Key::S);
    until(&mut window, "the next chapter", |w| {
        w.state().title() == Some("Chapter 3")
    });
    until(&mut window, "its second page", |w| {
        w.state().reading().is_some_and(|(page, _)| page == 1)
    });
}

#[test]
fn a_webtoon_opens_as_a_strip_and_stops_at_its_end() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = book(
        folder.path(),
        "Toon",
        &[(400, 3000), (400, 6000), (400, 1500)],
    );
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 0);
    let image = picture(&mut window, "strip");
    assert_eq!(page_at(&image, 600, 100), Some(0));
    assert_eq!(page_at(&image, 600, 700), Some(0));
    assert!(window.query_by_label("Auto-scroll").is_some());
    window.key_press(Key::End);
    window.run_steps(10);
    until_page(&mut window, 2);
    let image = picture(&mut window, "strip end");
    assert_eq!(page_at(&image, 600, 700), Some(2));
    window.key_press(Key::Space);
    window.run_steps(4);
    assert!(window.query_by_label("Close chapter").is_some());
}

#[test]
fn borders_are_cropped_and_the_magnifier_enlarges() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("Bordered");
    std::fs::create_dir(&path).unwrap();
    // White paper around a coloured block that has the shape of a wide window.
    let mut page = image::RgbImage::from_pixel(1000, 1400, image::Rgb([255; 3]));
    for (x, y, pixel) in page.enumerate_pixels_mut() {
        if (150..850).contains(&x) && (250..1150).contains(&y) {
            *pixel = image::Rgb(shade(1));
        }
    }
    page.save(path.join("1.png")).unwrap();
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 0);
    // The page is 632 points high, so the block ends at 197 + 24 from the top.
    assert_eq!(page_at(&picture(&mut window, "uncropped"), 600, 110), None);
    window.key_press(Key::C);
    window.run_steps(2);
    until_page(&mut window, 0);
    assert_eq!(page_at(&picture(&mut window, "cropped"), 600, 110), Some(1));

    window.key_press(Key::C);
    until_page(&mut window, 0);
    window.key_press(Key::Z);
    window.hover_at(pos2(600.0, 400.0));
    window.run_steps(3);
    until_page(&mut window, 0);
    picture(&mut window, "magnifier");
}

#[test]
fn every_control_can_be_reached_in_a_small_window() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = book(
        folder.path(),
        "A book with a rather long title that does not fit",
        &[PAGE; 4],
    );
    let mut window = window(folder.path(), Some(path), vec2(720.0, 520.0));
    until_page(&mut window, 0);
    window.key_press(Key::D);
    window.run_steps(6);
    picture(&mut window, "small");
    let mut places = Vec::new();
    for name in [
        "Close",
        "Shift page pairs",
        "Single",
        "Double",
        "Webtoon",
        "Settings",
        "Display options",
        "Full screen",
        "Next page",
        "Previous page",
    ] {
        let role = match name {
            "Single" | "Double" | "Webtoon" => Role::RadioButton,
            _ => Role::Button,
        };
        let rect = window.get_by_role_and_label(role, name).rect();
        assert!(
            rect.left() >= 0.0 && rect.right() <= 720.0,
            "{name}: {rect}"
        );
        assert!(
            rect.top() >= 0.0 && rect.bottom() <= 520.0,
            "{name}: {rect}"
        );
        for (other, place) in &places {
            assert!(
                !rect.shrink(1.0).intersects(*place),
                "{name} lies over {other}"
            );
        }
        places.push((name, rect));
    }
    window.key_press(Key::K);
    window.run_steps(3);
    picture(&mut window, "shortcuts small");
    window.key_press(Key::Escape);
    window.run_steps(3);
    window
        .get_by_role_and_label(Role::RadioButton, "Webtoon")
        .click();
    window.run_steps(3);
    assert!(window.query_by_label("Auto-scroll").is_some());
}

#[test]
fn a_damaged_page_is_explained_and_the_others_still_open() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = book(folder.path(), "Damaged", &[PAGE; 4]);
    std::fs::write(path.join("1.png"), b"not a picture").unwrap();
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 0);
    window.key_press(Key::Space);
    until_page(&mut window, 1);
    let image = picture(&mut window, "damaged");
    assert_eq!(page_at(&image, 400, 400), Some(2));
}

fn until_covers(window: &mut Harness<'_, App>, series: &str) {
    until(window, "covers", |w| {
        !w.state().is_busy() && w.query_by_label(series).is_some()
    });
    // Until those on screen are drawn, and the colours have settled.
    for _ in 0..20 {
        window.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_library_shows_series_and_goes_on_reading() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Manga");
    for (series, volumes) in [("Akira", 3), ("Berserk", 1), ("Chobits", 2)] {
        let place = root.join(series);
        std::fs::create_dir_all(&place).unwrap();
        for n in 1..=volumes {
            book(&place, &format!("Volume {n}"), &[PAGE; 4]);
        }
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(2);
    picture(&mut window, "empty library");
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    picture(&mut window, "library");

    window.get_by_label("Akira").click();
    window.run_steps(4);
    picture(&mut window, "series");
    window.get_by_label("Start reading").click();
    until_page(&mut window, 0);
    window.key_press(Key::Space);
    until_page(&mut window, 1);
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert!(window.query_by_label("Continue volume 1, page 2").is_some());

    // Marking the first volume as read leads on to the second.
    window.get_by_label("Volume 1").click_secondary();
    window.run_steps(3);
    window.get_by_label("Mark as read").click();
    window.run_steps(3);
    assert!(window.query_by_label("Continue with volume 2").is_some());
    window.key_press(Key::Escape);
    window.run_steps(3);
    window.get_by_label("Continue Akira").click();
    until_page(&mut window, 0);
    window.key_press(Key::End);
    until_page(&mut window, 3);
    // The next volume is known from the library.
    window.key_press(Key::Space);
    until_page(&mut window, 0);
    window.key_press(Key::Escape);
    window.run_steps(3);

    // Searching.
    window.get_by_role(Role::TextInput).focus();
    window.run_steps(2);
    window.get_by_role(Role::TextInput).type_text("CHO");
    window.run_steps(4);
    assert!(window.query_by_label("Chobits").is_some());
    assert!(window.query_by_label("Berserk").is_none());
    window.key_press(Key::Escape);
    window.run_steps(4);
    assert!(window.query_by_label("Berserk").is_some());

    // A folder leaves the library, and its files stay.
    drop(window);
    assert!(root.join("Akira/Volume 1/0.png").exists());
}

#[test]
fn reading_time_is_recorded() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = book(folder.path(), "Timed", &[PAGE; 6]);
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 0);
    window.key_press(Key::Space);
    until_page(&mut window, 1);
    // Shorter sittings do not count.
    std::thread::sleep(Duration::from_millis(5200));
    window.key_press(Key::Space);
    until_page(&mut window, 3);
    window.key_press(Key::Escape);
    window.run_steps(3);
    let (seconds, pages): (i64, i64) = rusqlite::Connection::open(folder.path().join("reader.db"))
        .unwrap()
        .query_row("SELECT seconds, pages FROM sittings", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert!((5..30).contains(&seconds), "{seconds}");
    assert_eq!(pages, 3);
}

#[test]
fn the_library_fits_a_small_window() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Manga");
    let place = root.join("A series with a rather long title that does not fit");
    std::fs::create_dir_all(&place).unwrap();
    book(&place, "Volume 1", &[PAGE; 2]);
    let mut window = window(folder.path(), None, vec2(720.0, 520.0));
    window.state_mut().add_folder(&root);
    until_covers(
        &mut window,
        "A series with a rather long title that does not fit",
    );
    picture(&mut window, "library small");
    assert!(window.query_by_label("Menu").is_none());
    for name in [
        "Open a file",
        "Last read",
        "Library",
        "Updates",
        "History",
        "Browse",
        "More",
    ] {
        let rect = window.get_by_label(name).rect();
        assert!(
            rect.left() >= 0.0 && rect.right() <= 720.0 && rect.bottom() <= 520.0,
            "{name}: {rect}"
        );
    }
    more(&mut window, "Settings");
    assert!(window.query_by_label("Look").is_some());
    picture(&mut window, "settings from the bar");
    window.key_press(Key::Escape);
    window.run_steps(4);
    window
        .get_by_label("A series with a rather long title that does not fit")
        .click();
    window.run_steps(4);
    picture(&mut window, "series small");
}

/// Looks at a real library: `SAMPLE=folder cargo test --test window shelf -- --ignored`.
#[test]
#[ignore = "needs a library"]
fn shelf_sample() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = PathBuf::from(std::env::var("SAMPLE").unwrap());
    let mut window = window(folder.path(), None, vec2(1280.0, 1300.0));
    window.state_mut().add_folder(&root);
    for (series, turns) in [
        ("Kaiju Postal Service", 1),
        ("Rooftop Weather", 2),
        ("Last Train to Hoshimi", 2),
    ] {
        until_covers(&mut window, series);
        window.get_by_label(series).click();
        window.run_steps(5);
        window.get_by_label("Start reading").click();
        until(&mut window, "a page", |w| {
            matches!(w.state().reading(), Some((_, true)))
        });
        for _ in 0..turns {
            window.key_press(Key::Space);
            window.run_steps(10);
        }
        window.key_press(Key::Escape);
        window.run_steps(5);
        if turns == 2 && series.starts_with("Last") {
            for _ in 0..20 {
                window.step();
                std::thread::sleep(Duration::from_millis(20));
            }
            picture(&mut window, "sample series");
        }
        window.key_press(Key::Escape);
        window.run_steps(5);
    }
    for _ in 0..30 {
        window.step();
        std::thread::sleep(Duration::from_millis(30));
    }
    picture(&mut window, "sample library");
}

/// Looks at panels: `SAMPLE=book.cbz cargo test --test window guided_sample -- --ignored`.
#[test]
#[ignore = "needs a book"]
fn guided_sample() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = PathBuf::from(std::env::var("SAMPLE").unwrap());
    let mut window = window(folder.path(), Some(path), vec2(1440.0, 900.0));
    until_page(&mut window, 0);
    window.key_press(Key::P);
    for n in 0..16 {
        window.run_steps(30);
        until(&mut window, "a panel", |w| {
            matches!(w.state().reading(), Some((_, true)))
        });
        picture(&mut window, &format!("guided {n:02}"));
        window.key_press(Key::Space);
    }
}

/// Looks at real pages: `SAMPLE=book.cbz cargo test --test window sample -- --ignored`.
#[test]
#[ignore = "needs a book"]
fn sample() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = PathBuf::from(std::env::var("SAMPLE").unwrap());
    let mut window = window(folder.path(), Some(path), vec2(1440.0, 900.0));
    until(&mut window, "the cover", |w| {
        matches!(w.state().reading(), Some((_, true)))
    });
    window.run_steps(20);
    picture(&mut window, "sample 1");
    for turn in 2..5 {
        window.key_press(Key::Space);
        window.run_steps(20);
        until(&mut window, "a page", |w| {
            matches!(w.state().reading(), Some((_, true)))
        });
        picture(&mut window, &format!("sample {turn}"));
    }
    window.key_press(Key::D);
    window.key_press(Key::Z);
    window.hover_at(pos2(500.0, 400.0));
    window.run_steps(20);
    until(&mut window, "a page", |w| {
        matches!(w.state().reading(), Some((_, true)))
    });
    window.run_steps(20);
    picture(&mut window, "sample options");
    window.key_press(Key::Z);
    window.hover_at(pos2(600.0, 852.0));
    window.run_steps(20);
    std::thread::sleep(Duration::from_millis(500));
    window.run_steps(3);
    picture(&mut window, "sample preview");
}

fn press(window: &mut Harness<'_, App>, modifiers: Modifiers, key: Key) {
    window.key_press_modifiers(modifiers, key);
    window.run_steps(4);
}

/// A library of three series with one or two short volumes.
fn small_library(folder: &Path) -> PathBuf {
    let root = folder.join("Manga");
    for (series, volumes) in [("Akira", 2), ("Berserk", 1), ("Chobits", 1)] {
        let place = root.join(series);
        std::fs::create_dir_all(&place).unwrap();
        for n in 1..=volumes {
            book(&place, &format!("Volume {n}"), &[PAGE; 4]);
        }
    }
    root
}

#[test]
fn books_open_in_tabs_and_windows() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");

    window.get_by_label("Akira").click();
    window.run_steps(4);
    window.get_by_label("Start reading").click();
    until_page(&mut window, 0);
    window.key_press(Key::Space);
    until_page(&mut window, 1);

    // Back to the library while the book stays open, and a second one behind it.
    press(&mut window, Modifiers::COMMAND, Key::T);
    assert_eq!(window.state().reading(), None);
    press(&mut window, Modifiers::NONE, Key::Escape);
    window.get_by_label("Berserk").click_secondary();
    window.run_steps(3);
    window.get_by_label("Open in a new tab").click();
    until(&mut window, "a second tab", |w| {
        w.state().open_books() == [2]
    });
    assert_eq!(window.state().reading(), None);
    window.run_steps(4);
    picture(&mut window, "tabs in the library");

    press(&mut window, Modifiers::COMMAND, Key::Tab);
    until_page(&mut window, 1);
    picture(&mut window, "tabs in a book");
    press(&mut window, Modifiers::COMMAND, Key::Tab);
    until_page(&mut window, 0);

    // The tab moves to a window of its own.
    window
        .get_by_role_and_label(Role::Tab, "Berserk, volume 1")
        .click_secondary();
    window.run_steps(3);
    window.get_by_label("Move to a new window").click();
    until(&mut window, "a second window", |w| {
        w.state().open_books() == [1, 1]
    });
    until_page(&mut window, 1);
    window.run_steps(4);
    picture(&mut window, "windows");

    press(&mut window, Modifiers::COMMAND, Key::W);
    assert_eq!(window.state().open_books(), [0, 1]);
    // What was read there is known at once.
    until(&mut window, "progress", |w| {
        w.query_by_label("Continue Akira").is_some()
    });
}

#[test]
fn an_open_book_is_not_opened_twice() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    for _ in 0..2 {
        window.get_by_label("Chobits").click();
        window.run_steps(4);
        let read = window
            .query_by_label("Start reading")
            .or_else(|| window.query_by_label("Continue on page 2"));
        read.unwrap().click();
        until(&mut window, "the book", |w| {
            matches!(w.state().reading(), Some((_, true)))
        });
        if window.state().reading() == Some((0, true)) {
            window.key_press(Key::Space);
        }
        until_page(&mut window, 1);
        assert_eq!(window.state().open_books(), [1]);
        press(&mut window, Modifiers::COMMAND, Key::T);
        press(&mut window, Modifiers::NONE, Key::Escape);
    }
}

#[test]
fn a_shortcut_can_be_changed() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = book(folder.path(), "Volume 1", &[PAGE; 6]);
    {
        let mut window = window(folder.path(), Some(path.clone()), SIZE);
        until_page(&mut window, 0);
        press(&mut window, Modifiers::NONE, Key::K);
        picture(&mut window, "shortcuts");
        window.get_by_label("Read on, keyboard").click();
        window.run_steps(3);
        picture(&mut window, "shortcut waits");
        // This key usually hides the controls.
        press(&mut window, Modifiers::NONE, Key::H);
        window.get_by_label("Go back, controller").scroll_to_me();
        window.run_steps(10);
        window.get_by_label("Go back, controller").click();
        window.run_steps(3);
        window.state().press(Button::RightStick);
        window.run_steps(3);
        press(&mut window, Modifiers::NONE, Key::Escape);
        window.key_press(Key::Space);
        window.run_steps(4);
        assert_eq!(window.state().reading(), Some((0, true)));
        window.key_press(Key::H);
        until_page(&mut window, 1);
        window.key_press(Key::Escape);
        window.run_steps(3);
    }
    // It is kept.
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 1);
    window.key_press(Key::H);
    until_page(&mut window, 3);
    window.state().press(Button::RightStick);
    window.run_steps(4);
    assert_eq!(window.state().reading(), None);
}

#[test]
fn a_controller_is_enough() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let press = |window: &mut Harness<'_, App>, buttons: &[Button]| {
        for &button in buttons {
            window.state().press(button);
            window.run_steps(4);
        }
    };
    // From the first series to the second, and into its only volume.
    press(&mut window, &[Button::Down, Button::Right]);
    picture(&mut window, "controller");
    press(&mut window, &[Button::A]);
    assert!(window.query_by_label("Start reading").is_some());
    press(&mut window, &[Button::Down]);
    picture(&mut window, "controller series");
    press(&mut window, &[Button::A]);
    until_page(&mut window, 0);
    press(&mut window, &[Button::Left]);
    until_page(&mut window, 1);
    press(&mut window, &[Button::X]);
    until_page(&mut window, 0);
    press(&mut window, &[Button::B]);
    assert_eq!(window.state().reading(), None);
    press(&mut window, &[Button::B]);
    assert!(window.query_by_label("Akira").is_some());
}

#[test]
fn a_series_gets_stars() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window.get_by_label("Akira").click();
    window.run_steps(4);
    assert!(window.query_by_label("Not rated").is_some());
    picture(&mut window, "stars none");
    let shown = |w: &Harness<'_, App>, words: &str| w.query_by_label(words).is_some();
    let rate = |window: &mut Harness<'_, App>, button: &str, words: &str| {
        window.get_by_label(button).click();
        until(window, words, |w| shown(w, words));
    };
    rate(&mut window, "Rate 3.5 stars", "3.5 stars");
    picture(&mut window, "stars some");
    rate(&mut window, "Rate 0 stars", "0 stars");
    assert!(!shown(&window, "Not rated"));
    picture(&mut window, "stars zero");
    rate(&mut window, "Remove rating", "Not rated");
    rate(&mut window, "Rate 4.5 stars", "4.5 stars");

    // On the cover as well, and from there by a right-click.
    press(&mut window, Modifiers::NONE, Key::Escape);
    window.get_by_label("Chobits").click_secondary();
    window.run_steps(4);
    window.get_by_label_contains("Rating").click();
    window.run_steps(6);
    picture(&mut window, "stars menu");
    window.get_by_label("0 stars").click();
    window.run_steps(6);
    press(&mut window, Modifiers::NONE, Key::Escape);
    window.run_steps(4);
    window.hover_at(pos2(1100.0, 780.0));
    window.run_steps(4);
    picture(&mut window, "stars library");

    // Still there after a restart.
    drop(window);
    let mut window = self::window(folder.path(), None, SIZE);
    until_covers(&mut window, "Chobits");
    window.get_by_label("Chobits").click();
    window.run_steps(4);
    assert!(window.query_by_label("0 stars").is_some());
    press(&mut window, Modifiers::NONE, Key::Escape);
    window.get_by_label("Akira").click();
    window.run_steps(4);
    assert!(window.query_by_label("4.5 stars").is_some());
}

#[test]
fn stats_show_what_was_read() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    more(&mut window, "Reading stats");
    window.run_steps(4);
    assert!(window.query_by_label("Nothing to show yet").is_some());
    press(&mut window, Modifiers::NONE, Key::Escape);

    let store = rusqlite::Connection::open(folder.path().join("reader.db")).unwrap();
    let ids: Vec<String> = store
        .prepare("SELECT id FROM volumes ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    for ago in 0..45_i64 {
        if ago % 6 == 4 {
            continue;
        }
        store
            .execute(
                "INSERT INTO sittings(started_at, id, seconds, pages) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    now - ago * 86_400_000,
                    ids[(ago * ago) as usize % ids.len()],
                    400 + ago * 977 % 4000,
                    20 + ago * 31 % 90
                ],
            )
            .unwrap();
    }
    more(&mut window, "Reading stats");
    window.run_steps(6);
    picture(&mut window, "stats");
    window.hover_at(pos2(700.0, 500.0));
    window.run_steps(10);
    std::thread::sleep(Duration::from_millis(600));
    window.run_steps(4);
    picture(&mut window, "stats hover");
    window.get_by_label("12 months").click();
    window.run_steps(4);
    picture(&mut window, "stats months");
    store
        .execute(
            "INSERT INTO sittings(started_at, id, seconds, pages) VALUES (?1, ?2, 9000, 80)",
            rusqlite::params![now - 800 * 86_400_000, ids[0]],
        )
        .unwrap();
    press(&mut window, Modifiers::NONE, Key::Escape);
    more(&mut window, "Reading stats");
    window.run_steps(6);
    window.get_by_label("All time").click();
    window.run_steps(4);
    picture(&mut window, "stats all time");
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert!(window.query_by_label("Akira").is_some());
}

/// Two panels above one, each in the colour of its number in Japanese reading order.
fn panelled(folder: &Path, name: &str, pages: usize) -> PathBuf {
    let book = folder.join(name);
    std::fs::create_dir(&book).unwrap();
    for page in 0..pages {
        let mut image = image::RgbImage::from_pixel(800, 1140, image::Rgb([255; 3]));
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            let panel = match (x, y) {
                (410..760, 40..500) => 0,
                (40..398, 40..500) => 1,
                (40..760, 512..1100) => 2,
                _ => continue,
            };
            *pixel = image::Rgb(shade(panel));
        }
        image.save(book.join(format!("{page}.png"))).unwrap();
    }
    book
}

#[test]
fn panels_are_read_one_after_another() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = panelled(folder.path(), "Panels", 3);
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 0);
    let at = |window: &mut Harness<'_, App>, page: usize, panel: (usize, usize), name: &str| {
        until(window, name, |w| {
            w.state().panel() == Some(panel) && w.state().reading() == Some((page, true))
        });
        window.run_steps(14);
        until(window, name, |w| w.state().reading() == Some((page, true)));
        picture(window, name)
    };
    window.key_press(Key::P);
    // The middle of the window shows the panel being read.
    let image = at(&mut window, 0, (0, 3), "panel 1");
    assert_eq!(page_at(&image, 600, 400), Some(0));
    window.key_press(Key::ArrowLeft);
    let image = at(&mut window, 0, (1, 3), "panel 2");
    assert_eq!(page_at(&image, 600, 400), Some(1));
    window.key_press(Key::Space);
    let image = at(&mut window, 0, (2, 3), "panel 3");
    assert_eq!(page_at(&image, 600, 400), Some(2));

    // On to a pair of pages, whose right one is read first, and back again.
    window.key_press(Key::Space);
    let image = at(&mut window, 1, (0, 6), "panel of a pair");
    assert_eq!(page_at(&image, 600, 400), Some(0));
    window.state().press(Button::Right);
    let image = at(&mut window, 0, (2, 3), "panel before");
    assert_eq!(page_at(&image, 600, 400), Some(2));

    window.key_press(Key::P);
    until_page(&mut window, 0);
    let image = picture(&mut window, "whole page again");
    assert_eq!(page_at(&image, 600, 550), Some(2));
    assert_eq!(page_at(&image, 700, 250), Some(0));

    window.key_press(Key::End);
    until_page(&mut window, 1);
}

/// A site with some manga, whose covers and pages are plain colours.
struct Site(PathBuf);

impl Answers for Site {
    fn call(
        &self,
        what: &str,
        with: serde_json::Value,
        _: &dyn Fn() -> bool,
    ) -> anyhow::Result<serde_json::Value> {
        use serde_json::json;
        let manga = |n: usize| {
            json!({"url": format!("/manga/{n}"), "title": format!("Manga {n}"), "status": 1,
                   "author": "Somebody", "genre": "Adventure, Comedy",
                   "description": "Two friends look for a book that nobody has read to its end.",
                   "thumbnailUrl": format!("https://a.test/{n}.jpg")})
        };
        Ok(match what {
            "load" => json!([{"id": "7", "name": "Some Site", "lang": "en"}]),
            "popular" => json!({"mangas": (0..12).map(manga).collect::<Vec<_>>()}),
            "search" if !with["filters"].is_null() => {
                std::fs::write(self.0.join("searched.json"), with["filters"].to_string())?;
                json!({"mangas": [manga(7)]})
            }
            "search" => json!({"mangas": [manga(5)]}),
            "filters" => json!([
                {"name": "Status", "type": "select", "values": ["Any", "Ongoing"], "state": 0},
                {"name": "Genres", "type": "group", "filters": [
                    {"name": "Comedy", "type": "tristate", "state": 0},
                ]},
                {"name": "Sort", "type": "sort", "values": ["Name", "Views"],
                 "state": {"index": 0, "ascending": true}},
            ]),
            "update" => {
                let chapter = |n: usize| {
                    json!({"url": format!("/c/{n}"), "name": format!("Chapter {n}"),
                           "chapterNumber": n, "scanlator": "Some Group"})
                };
                let mut all = vec![chapter(3), chapter(2), chapter(1)];
                if with["manga"]["url"] == "/manga/5" {
                    let mut other = chapter(2);
                    (other["url"], other["scanlator"]) = ("/other".into(), "Other Group".into());
                    all.insert(1, other);
                }
                json!({"manga": with["manga"], "chapters": all})
            }
            "pages" => json!([{"index": 0}, {"index": 1}, {"index": 2}]),
            "settings" => json!([
                {"key": "a", "title": "Data saver", "type": "switch", "value": true,
                 "summary": "Smaller pictures"},
                {"key": "b", "title": "Address", "type": "text", "value": "https://a.test"},
                {"key": "c", "title": "Quality", "type": "list", "value": "1",
                 "entries": ["Low", "High"], "values": ["0", "1"]},
            ]),
            "download" => {
                let (page, size) = match with["page"]["index"].as_u64() {
                    Some(page) => (page as usize, PAGE),
                    None => {
                        let link = with["url"].as_str().unwrap_or_default();
                        let number: String = link.chars().filter(char::is_ascii_digit).collect();
                        (number.parse::<usize>()? % 10, (210, 300))
                    }
                };
                let file = tempfile::Builder::new()
                    .suffix(".png")
                    .tempfile_in(&self.0)?;
                let (_, file) = file.keep()?;
                // A cover ends in a green stripe, to see that it is shown whole.
                let stripe = if size == PAGE {
                    size.1
                } else {
                    size.1 * 9 / 10
                };
                image::RgbImage::from_fn(size.0, size.1, |_, y| {
                    image::Rgb(if y < stripe { shade(page) } else { [0, 255, 0] })
                })
                .save(&file)?;
                json!(file)
            }
            _ => anyhow::bail!("{what}?"),
        })
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[test]
fn a_chapter_is_read_from_an_online_source() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Some Site", "version": "1.6.2", "code": 1, "key": "ab",
        "icon": "", "adult": false, "sources": [{"id": "7", "name": "Some Site", "lang": "en"}],
    }]});
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    // Known already, so that nobody is asked. This cover is not there, so the source's is shown.
    let looked = Looked {
        title: "Manga 1".into(),
        about: Some(About {
            cover: "https://127.0.0.1:1/cover.jpg".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let key = breader::online::series_id("7", "/manga/1");
    let mut store = Store::open(&database).unwrap();
    store.save_looked(&key, &looked).unwrap();
    drop(store);
    let place = folder.path().to_owned();
    let mut window = Harness::builder()
        // Tall enough that the whole cover is above the bar along the bottom.
        .with_size(vec2(1200.0, 1000.0))
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let files = place.clone();
            let online = Online::with(place, move |_| Ok(std::sync::Arc::new(Site(files.clone()))))
                .asking(Box::new(|_| anyhow::bail!("offline")));
            App::with(cc, &database, None, online)
        });
    window.run_steps(3);
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    };
    press(&mut window, "Online");
    picture(&mut window, "online-sources");
    press(&mut window, "Settings for Some Site");
    until(&mut window, "settings", |w| {
        w.query_by_role_and_label(Role::Switch, "Data saver")
            .is_some()
    });
    picture(&mut window, "online-settings");
    press(&mut window, "Sources");
    press(&mut window, "Stores and extensions");
    picture(&mut window, "online-stores");
    press(&mut window, "Sources");
    press(&mut window, "Some Site");
    until(&mut window, "covers", |w| {
        w.query_by_role_and_label(Role::Button, "Manga 7").is_some()
    });
    window.run_steps(20);
    std::thread::sleep(Duration::from_millis(500));
    window.run_steps(4);
    picture(&mut window, "online-browse");
    press(&mut window, "Manga 1");
    press(&mut window, "Add to library");
    window.run_steps(4);
    picture(&mut window, "online-series");
    press(&mut window, "Rate 4.5 stars");
    until(&mut window, "the rating", |w| {
        w.query_by_label("4.5 stars").is_some()
    });
    picture(&mut window, "stars online");
    press(&mut window, "Use the cover from Some Site");
    press(&mut window, "Use the cover from AniList");

    press(&mut window, "Chapter 2");
    until_page(&mut window, 0);
    let image = picture(&mut window, "online-reading");
    assert_eq!(page_at(&image, 600, 450), Some(0));
    window.key_press(Key::End);
    until(&mut window, "the last page", |w| {
        w.state()
            .reading()
            .is_some_and(|(page, shown)| page > 0 && shown)
    });
    window.key_press(Key::Space);
    until_page(&mut window, 0);
    window.key_press(Key::End);
    until(&mut window, "the last page", |w| {
        w.state()
            .reading()
            .is_some_and(|(page, shown)| page > 0 && shown)
    });
    window.key_press(Key::Space);
    window.run_steps(4);
    picture(&mut window, "online-end");
    assert!(
        window
            .query_by_label_contains("That was the newest chapter")
            .is_some()
    );
    window.key_press(Key::Escape);
    window.key_press(Key::Home);
    until_page(&mut window, 0);
    window.key_press(Key::Escape);
    window.run_steps(10);

    // It is in the library now, and goes on from there.
    press(&mut window, "Some Site");
    press(&mut window, "Sources");
    press(&mut window, "Library");
    // How much of the cover is its green end. Its title is below the cover.
    let end = |window: &mut Harness<'_, App>| {
        let image = picture(window, "online-library");
        let tile = window.get_by_role_and_label(Role::Button, "Manga 1").rect();
        let green = |y: f32| {
            let [r, g, b, _] = image.get_pixel(tile.center().x as u32, y as u32).0;
            g > 200 && r < 60 && b < 60
        };
        let rows = (tile.top() as u32..tile.bottom() as u32).filter(|y| green(*y as f32));
        rows.count() as f32 / (tile.width() / 0.7)
    };
    // The AniList cover fails first, which takes Windows about two seconds for a closed port.
    let start = Instant::now();
    while !(0.07..0.13).contains(&end(&mut window)) && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
        window.run_steps(2);
    }
    // The same cover is there twice, in two shapes, and both stay as they are.
    for _ in 0..6 {
        std::thread::sleep(Duration::from_millis(50));
        window.run_steps(1);
        let share = end(&mut window);
        assert!(
            (0.07..0.13).contains(&share),
            "{share} of the cover is its end"
        );
    }
    press(&mut window, "Continue Manga 1");
    until_page(&mut window, 0);
}

/// A search that finds nothing in the library offers to look in the online sources.
#[test]
fn an_empty_search_offers_the_sources() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Some Site", "version": "1.6.2", "code": 1, "key": "ab",
        "icon": "", "adult": false, "sources": [{"id": "7", "name": "Some Site", "lang": "en"}],
    }]});
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    let store = Store::open(&database).unwrap();
    let mut settings = store.settings().unwrap();
    settings.pinned.insert("7".into());
    store.save_settings(&settings).unwrap();
    drop(store);
    let place = folder.path().to_owned();
    let db = database.clone();
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let files = place.clone();
            let online = Online::with(place, move |_| Ok(std::sync::Arc::new(Site(files.clone()))))
                .asking(Box::new(|_| anyhow::bail!("offline")));
            App::with(cc, &db, None, online)
        });
    window.run_steps(3);
    let root = folder.path().join("Manga");
    std::fs::create_dir_all(root.join("Akira")).unwrap();
    book(&root.join("Akira"), "Volume 1", &[PAGE; 4]);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Akira");
    let search = |window: &mut Harness<'_, App>, text: &str| {
        window.get_by_role(Role::TextInput).focus();
        window.run_steps(2);
        window.get_by_role(Role::TextInput).type_text(text);
        window.run_steps(4);
    };
    // Only filters: there is nothing a site could look for.
    search(&mut window, "is:finished");
    assert!(
        window
            .query_by_label_contains("Search your sources")
            .is_none()
    );
    window.key_press(Key::Escape);
    window.run_steps(4);

    // Only near misses: the offer is there too.
    search(&mut window, "Akiro");
    until(&mut window, "the offer beside near misses", |w| {
        w.query_by_label("Search your sources for “Akiro”?")
            .is_some()
    });
    assert!(window.query_by_label("Akira").is_some());
    window.key_press(Key::Escape);
    window.run_steps(4);

    search(&mut window, "Manga genre:action");
    until(&mut window, "the offer", |w| {
        w.query_by_label("Search your sources for “Manga”?")
            .is_some()
    });
    picture(&mut window, "search sources offer");
    assert!(
        window
            .query_by_role_and_label(Role::Button, "All sources")
            .is_some()
    );
    window
        .get_by_role_and_label(Role::Button, "Pinned sources")
        .click();
    window.run_steps(4);
    // The search in many sources shows what the site found.
    until(&mut window, "what the site found", |w| {
        w.query_by_label("Manga 5").is_some()
    });
    picture(&mut window, "search sources found");
    window.run_steps(4);
    drop(window);
    let settings = Store::open(&database).unwrap().settings().unwrap();
    assert!(settings.only_pinned);
}

/// An installed extension says which store it came from, known by the key it was signed with.
#[test]
fn an_installed_extension_names_its_store() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let extension = |name: &str, package: &str, key: &str| {
        serde_json::json!({
            "package": package, "name": name, "version": "1.6.2", "code": 1, "key": key,
            "icon": "", "adult": false, "sources": [{"id": package, "name": name, "lang": "en"}],
        })
    };
    let list = serde_json::json!({
        "stores": [
            {"link": "https://127.0.0.1:1/other.json", "name": "Other Store", "key": "cd"},
            {"link": "https://127.0.0.1:1/good.json", "name": "Good Store", "key": "ab"},
        ],
        "installed": [extension("Some Site", "a.b", "ab"), extension("Lost Site", "c.d", "zz")],
    });
    std::fs::create_dir_all(folder.path().join("online")).unwrap();
    std::fs::write(folder.path().join("online/online.json"), list.to_string()).unwrap();
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    };
    press(&mut window, "Online");
    press(&mut window, "Stores and extensions");
    let said = |window: &Harness<'_, App>, name: &str| {
        let by = egui_kittest::kittest::By::new()
            .role(Role::ListItem)
            .label(name);
        let node = window.query_all(by).next();
        node.and_then(|n| n.accesskit_node().description())
    };
    window.run_steps(10);
    picture(&mut window, "extension stores named");
    until(&mut window, "the extensions", |w| {
        said(w, "Lost Site").is_some()
    });
    picture(&mut window, "extension stores named");
    assert_eq!(
        said(&window, "Some Site").as_deref(),
        Some("English, version 1.6.2, from Good Store")
    );
    assert_eq!(
        said(&window, "Lost Site").as_deref(),
        Some("English, version 1.6.2, from a store you removed")
    );
}

/// The same site, which puts up one more chapter each time the user asks what is new, and then
/// shows none at all.
struct Growing(Site, AtomicUsize);

impl Answers for Growing {
    fn call(
        &self,
        what: &str,
        with: serde_json::Value,
        stop: &dyn Fn() -> bool,
    ) -> anyhow::Result<serde_json::Value> {
        let fresh = with["fresh"] == true;
        let mut answer = self.0.call(what, with, stop)?;
        if what == "update" {
            let asked =
                self.1.fetch_add(usize::from(fresh), Ordering::Relaxed) + usize::from(fresh);
            let chapters = answer["chapters"].as_array_mut().unwrap();
            match asked {
                0 => {}
                1 | 2 => chapters.insert(
                    0,
                    serde_json::json!({"url": "/c/4", "name": "Chapter 4", "chapterNumber": 4, "scanlator": "Some Group"}),
                ),
                _ => chapters.clear(),
            }
        }
        Ok(answer)
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[test]
fn new_chapters_are_looked_for_with_a_button() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Some Site", "version": "1.6.2", "code": 1, "key": "ab",
        "icon": "", "adult": false, "sources": [{"id": "7", "name": "Some Site", "lang": "en"}],
    }]});
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    let (place, stored) = (folder.path().to_owned(), database.clone());
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let files = place.clone();
            let online = Online::with(place, move |_| {
                let site = Growing(Site(files.clone()), AtomicUsize::new(0));
                Ok(std::sync::Arc::new(site))
            })
            .asking(Box::new(|_| anyhow::bail!("offline")));
            App::with(cc, &database, None, online)
        });
    window.run_steps(3);
    let has =
        |w: &Harness<'_, App>, name: &str| w.query_by_role_and_label(Role::Button, name).is_some();
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| has(w, name));
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    };
    let check = "Check for new chapters";
    for name in ["Online", "Some Site", "Manga 1", "Add to library"] {
        press(&mut window, name);
    }
    until(&mut window, "the button", |w| has(w, check));
    assert!(has(&window, "Chapter 3") && !has(&window, "Chapter 4"));

    press(&mut window, check);
    until(&mut window, "the new chapter", |w| has(w, "Chapter 4"));
    picture(&mut window, "new chapters");
    let saved = Store::open(&stored).unwrap().online().unwrap();
    assert_eq!(saved[0].0.chapters.len(), 4);

    press(&mut window, check);
    until(&mut window, "the same again", |w| has(w, check));
    window.run_steps(4);
    picture(&mut window, "no new chapters");
    assert!(has(&window, "Chapter 4"));

    // A site that is broken does not empty the list.
    press(&mut window, check);
    until(&mut window, "the problem", |w| {
        w.query_by_label_contains("sent no chapters").is_some()
    });
    assert!(has(&window, "Chapter 4") && has(&window, "Try again") && !has(&window, check));
}

#[test]
fn chapters_are_downloaded_and_chosen_by_translator() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Some Site", "version": "1.6.2", "code": 1, "key": "ab",
        "icon": "", "adult": false, "sources": [{"id": "7", "name": "Some Site", "lang": "en"}],
    }]});
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    // Another profile than the first one is open.
    let stored = {
        let database = database.clone();
        move || Store::open(&database).unwrap().settings().unwrap()
    };
    let mut settings = stored();
    let second = settings.add_profile("Second");
    settings.open_profile(second);
    let store = Store::open(&database).unwrap();
    store.save_settings(&settings).unwrap();
    drop(store);
    let place = folder.path().to_owned();
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let files = place.clone();
            let online = Online::with(place, move |_| Ok(std::sync::Arc::new(Site(files.clone()))))
                .asking(Box::new(|_| anyhow::bail!("offline")));
            App::with(cc, &database, None, online)
        });
    window.run_steps(3);
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    };
    for name in ["Browse", "Some Site", "Manga 5", "All translators"] {
        press(&mut window, name);
    }
    window.get_by_label("Other Group (1)").click();
    window.run_steps(4);
    picture(&mut window, "translators");
    window.key_press(Key::Escape);
    until(&mut window, "one chapter", |w| {
        w.query_by_role_and_label(Role::Button, "Chapter 2")
            .is_some()
            && w.query_by_role_and_label(Role::Button, "Chapter 3")
                .is_none()
    });
    press(&mut window, "Download Chapter 2");
    until(&mut window, "the file", |w| {
        let label = "Chapter 2 is downloaded";
        w.query_by_role_and_label(Role::Button, label).is_some()
    });
    let series = folder.path().join("Some Site/Manga 5");
    assert!(series.join("Chapter2 [Other Group].cbz").is_file());
    let homes = stored().homes.series.into_values().next().unwrap();
    assert!(homes.contains(&second) && homes.len() == 1, "{homes:?}");

    press(&mut window, "Other Group");
    window.get_by_label("All translators").click();
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(4);
    press(&mut window, "Download");
    press(&mut window, "All chapters (2)");
    until(&mut window, "the files", |w| {
        let all = ["Chapter 1 is downloaded", "Chapter 3 is downloaded"];
        all.iter()
            .all(|name| w.query_by_role_and_label(Role::Button, name).is_some())
    });
    picture(&mut window, "downloads");
    assert!(series.join("Chapter1.cbz").is_file() && series.join("Chapter3.cbz").is_file());

    // The file is read, without its site.
    std::fs::write(folder.path().join("online.json"), "{}").unwrap();
    press(&mut window, "Chapter 3");
    until_page(&mut window, 0);
    assert_eq!(window.state().title(), Some("Manga 5, chapter 3"));
    window.key_press(Key::Escape);
    window.run_steps(6);

    press(&mut window, "Chapter 3 is downloaded");
    press(&mut window, "Delete the file");
    until(&mut window, "no file", |w| {
        w.query_by_role_and_label(Role::Button, "Download Chapter 3")
            .is_some()
    });
    assert!(!series.join("Chapter3.cbz").exists() && series.join("Chapter1.cbz").is_file());
}

#[test]
fn books_are_chosen_by_translator() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let series = folder.path().join("Manga/Akira");
    std::fs::create_dir_all(&series).unwrap();
    for name in ["Chapter 1 [Ash]", "Chapter 1 [Birch]", "Chapter 2 [Birch]"] {
        book(&series, name, &[PAGE; 2]);
    }
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&folder.path().join("Manga"));
    until_covers(&mut window, "Akira");
    window.get_by_role_and_label(Role::Button, "Akira").click();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::Button, "All translators")
        .click();
    window.run_steps(4);
    window.get_by_label("Ash (1)").click();
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(6);
    picture(&mut window, "translators-local");
    let has = |name: &str| window.query_by_role_and_label(Role::Button, name).is_some();
    assert!(has("Chapter 1") && !has("Chapter 2"));
}

/// The same site, once the user has passed its check.
struct Strict(Site, AtomicBool);

impl Answers for Strict {
    fn call(
        &self,
        what: &str,
        with: serde_json::Value,
        stop: &dyn Fn() -> bool,
    ) -> anyhow::Result<serde_json::Value> {
        match what {
            "session" => self.1.store(true, Ordering::Relaxed),
            "load" => return self.0.call(what, with, stop),
            _ if self.1.load(Ordering::Relaxed) => return self.0.call(what, with, stop),
            _ => anyhow::bail!(Challenge {
                url: "https://some-site.test/list".into(),
                again: false
            }),
        }
        Ok(serde_json::json!(true))
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[test]
fn a_source_goes_on_once_its_check_is_passed() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Some Site", "version": "1.6.2", "code": 1, "key": "ab",
        "icon": "", "adult": false, "sources": [{"id": "7", "name": "Some Site", "lang": "en"}],
    }]});
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    let place = folder.path().to_owned();
    let (close, closed) = std::sync::mpsc::channel::<()>();
    let closed = std::sync::Mutex::new(closed);
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let site = Strict(Site(place.clone()), AtomicBool::new(false));
            let site = std::sync::Arc::new(site);
            let online = Online::with(place, move |_| Ok(site.clone()))
                .asking(Box::new(|_| anyhow::bail!("offline")))
                .browsing(move |_, _| {
                    closed.lock().unwrap().recv()?;
                    Ok(Session {
                        agent: String::new(),
                        cookies: Vec::new(),
                    })
                });
            App::with(cc, &database, None, online)
        });
    window.run_steps(3);
    for name in ["Online", "Some Site"] {
        until(&mut window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    }
    std::thread::sleep(Duration::from_millis(300));
    window.run_steps(4);
    picture(&mut window, "online-check");
    assert!(
        window
            .query_by_role_and_label(Role::Button, "Manga 7")
            .is_none()
    );
    close.send(()).unwrap();
    until(&mut window, "covers", |w| {
        w.query_by_role_and_label(Role::Button, "Manga 7").is_some()
    });
    std::thread::sleep(Duration::from_millis(500));
    window.run_steps(20);
    picture(&mut window, "online-checked");
}

/// Many sites: one finds nothing, one fails, two are behind the same check, and one is slow.
struct Many {
    site: Site,
    passed: AtomicBool,
    /// The slow one and the pages wait for this.
    go: std::sync::Arc<AtomicBool>,
    asked: std::sync::Arc<Mutex<Vec<String>>>,
}

const MANY: [&str; 7] = [
    "Plain",
    "Other",
    "Empty",
    "Broken",
    "Guarded",
    "Guarded 2",
    "Slow",
];

impl Many {
    fn wait(&self, stop: &dyn Fn() -> bool) -> anyhow::Result<()> {
        while !self.go.load(Ordering::Relaxed) {
            anyhow::ensure!(!stop(), "Cancelled");
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

impl Answers for Many {
    fn call(
        &self,
        what: &str,
        with: serde_json::Value,
        stop: &dyn Fn() -> bool,
    ) -> anyhow::Result<serde_json::Value> {
        use serde_json::json;
        let source = with["source"].as_str().unwrap_or_default().to_owned();
        match what {
            "load" => {
                let jar = with["jar"].as_str().unwrap();
                let name = MANY.iter().find(|n| jar.ends_with(&format!("{n}-1.jar")));
                let name = name.unwrap();
                return Ok(json!([{"id": name, "name": name, "lang": "en"}]));
            }
            "session" => {
                self.passed.store(true, Ordering::Relaxed);
                return Ok(json!(true));
            }
            "search" => self.asked.lock().unwrap().push(source.clone()),
            _ => return self.site.call(what, with, stop),
        }
        match &source[..] {
            "Empty" => return Ok(json!({"mangas": []})),
            "Broken" => anyhow::bail!("The source says: We are closed"),
            "Slow" => self.wait(stop)?,
            "Guarded" | "Guarded 2" if !self.passed.load(Ordering::Relaxed) => {
                anyhow::bail!(Challenge {
                    url: "https://guarded.test/list".into(),
                    again: false
                })
            }
            _ => {}
        }
        let count = if source == "Plain" { 12 } else { 2 };
        let mut found = self.site.call("popular", with, stop)?;
        found["mangas"].as_array_mut().unwrap().truncate(count);
        Ok(found)
    }

    fn follow(
        &self,
        what: &str,
        with: serde_json::Value,
        stop: &dyn Fn() -> bool,
        told: &dyn Fn(u8),
    ) -> anyhow::Result<serde_json::Value> {
        told(45);
        self.wait(stop)?;
        self.call(what, with, stop)
    }

    fn is_running(&self) -> bool {
        true
    }
}

#[test]
fn many_sources_are_searched_at_once() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let installed = MANY.map(|name| {
        serde_json::json!({
            "package": name, "name": name, "version": "1", "code": 1, "key": "ab", "icon": "",
            "adult": false, "sources": [{"id": name, "name": name, "lang": "en"}],
        })
    });
    let list = serde_json::json!({ "installed": installed });
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    let place = folder.path().to_owned();
    let go = std::sync::Arc::new(AtomicBool::new(false));
    let asked = std::sync::Arc::new(Mutex::new(Vec::new()));
    let opened = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let many = std::sync::Arc::new(Many {
        site: Site(place.clone()),
        passed: AtomicBool::new(false),
        go: go.clone(),
        asked: asked.clone(),
    });
    let windows = opened.clone();
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let online = Online::with(place, move |_| Ok(many.clone()))
                .asking(Box::new(|_| anyhow::bail!("offline")))
                .browsing(move |_, _| {
                    windows.fetch_add(1, Ordering::Relaxed);
                    Ok(Session {
                        agent: String::new(),
                        cookies: Vec::new(),
                    })
                });
            App::with(cc, &database, None, online)
        });
    let press = |window: &mut Harness<'_, App>, role: Role, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(role, name).is_some()
        });
        window.get_by_role_and_label(role, name).click();
        window.run_steps(4);
    };
    let search = |window: &mut Harness<'_, App>, words: &str| {
        window.key_press_modifiers(Modifiers::COMMAND, Key::F);
        window.run_steps(2);
        window.event(eframe::egui::Event::Text(words.into()));
        window.run_steps(2);
        window.key_press(Key::Enter);
        window.run_steps(2);
    };
    let says = |window: &mut Harness<'_, App>, text: &str| {
        until(window, text, |w| w.query_by_label_contains(text).is_some());
    };
    window.run_steps(3);
    press(&mut window, Role::Button, "Online");
    press(&mut window, Role::Button, "Pin Other");
    picture(&mut window, "online-pinned");

    // The slow one is the last. The sites with a check do not open a window by themselves.
    search(&mut window, "manga");
    says(&mut window, "85%, 6 of 7 sources");
    says(&mut window, "Waiting for Slow");
    says(&mut window, "Nothing found in Empty");
    assert_eq!(opened.load(Ordering::Relaxed), 0);
    assert_eq!(asked.lock().unwrap().len(), MANY.len());
    std::thread::sleep(Duration::from_millis(500));
    window.run_steps(10);
    picture(&mut window, "online-everywhere");

    // Once one check is passed, the other source of the same site goes on by itself.
    let checks = |w: &Harness<'_, App>| w.query_all_by_label("Complete check").count();
    assert_eq!(checks(&window), 2);
    window
        .query_all_by_label("Complete check")
        .next()
        .unwrap()
        // It is further down than the window reaches.
        .click_accesskit();
    until(&mut window, "both", |w| checks(w) == 0);
    says(&mut window, "85%, 6 of 7 sources");
    assert_eq!(opened.load(Ordering::Relaxed), 1);

    // Only the pinned one, which has been asked already.
    let before = asked.lock().unwrap().len();
    press(&mut window, Role::RadioButton, "Pinned sources");
    says(&mut window, "Searched 1 source for “manga”");
    picture(&mut window, "online-everywhere-pinned");
    assert_eq!(asked.lock().unwrap().len(), before);
    search(&mut window, " again");
    says(&mut window, "Searched 1 source for “manga again”");
    assert_eq!(asked.lock().unwrap()[before..], ["Other"]);

    // What was found opens, and shows how far its pages are.
    press(&mut window, Role::Button, "Manga 1");
    press(&mut window, Role::Button, "Chapter 2");
    until(&mut window, "the chapter", |w| {
        w.state().reading().is_some()
    });
    std::thread::sleep(Duration::from_millis(1200));
    window.run_steps(10);
    picture(&mut window, "online-loading");
    go.store(true, Ordering::Relaxed);
    until_page(&mut window, 0);
    window.key_press(Key::Escape);
    window.run_steps(10);

    // Everything of one source, which starts with what is known.
    press(&mut window, Role::Button, "Search");
    press(&mut window, Role::RadioButton, "All sources");
    says(&mut window, "Searched 7 sources for “manga again”");
    press(&mut window, Role::Button, "Show all");
    until(&mut window, "all of it", |w| {
        w.query_by_role_and_label(Role::Button, "Manga 11")
            .is_some()
    });
    says(&mut window, "Search");
}

/// A catalogue that knows two series.
fn catalogue(question: &serde_json::Value) -> anyhow::Result<Reply> {
    use serde_json::json;
    let media = |id: u32, title: &str, genres: &[&str], volumes: u32| {
        json!({"id": id, "title": {"english": title, "romaji": format!("{title} no Hon")},
               "genres": genres, "status": "FINISHED", "format": "MANGA", "volumes": volumes,
               "averageScore": 84, "startDate": {"year": 2003},
               "tags": [{"name": "Ocean", "rank": 90}],
               "siteUrl": format!("https://anilist.co/manga/{id}"),
               "description": "A girl finds a boat that nobody owns, and a map that shows only \
                   water.<br><br>".repeat(8),
               "staff": {"edges": [
                   {"role": "Story & Art", "node": {"name": {"full": "Some Author"}}}]}})
    };
    let blue = media(1, "Blue Sea", &["Adventure", "Drama"], 5);
    let red = media(2, "Red Hill", &["Comedy"], 1);
    let title = question["variables"]["search"].as_str().unwrap_or_default();
    let found = match title {
        "Blue Sea" => json!([blue]),
        "Red Hill" => json!([red]),
        "Sea" => json!([red, blue]),
        _ => json!([]),
    };
    Ok(Reply {
        status: 200,
        wait: None,
        text: json!({"data": {"Page": {"media": found}}}).to_string(),
    })
}

#[test]
fn series_are_described_sorted_into_categories_and_checked() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Manga");
    for (series, volumes) in [
        (
            "Blue Sea",
            &["Volume 1", "volume2.1", "volume2.2", "Volume 4"][..],
        ),
        ("Red Hill", &["Volume 1", "Volume 1 (new)"]),
        ("Notes", &["Volume 1"]),
    ] {
        let place = root.join(series);
        std::fs::create_dir_all(&place).unwrap();
        for (n, volume) in volumes.iter().enumerate() {
            let path = book(&place, volume, &vec![PAGE; 3 + n]);
            // No two of the same size, or they would count as copies.
            let text = "x".repeat(10 * usize::from(series.as_bytes()[0]) + n);
            std::fs::write(path.join("about.txt"), text).unwrap();
        }
    }
    let info = "<ComicInfo><Series>Notes</Series><Writer>A Friend</Writer>\
                <Genre>Drama</Genre><Summary>Only for friends.</Summary></ComicInfo>";
    std::fs::write(root.join("Notes/Volume 1/ComicInfo.xml"), info).unwrap();
    let database = folder.path().join("reader.db");
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let online = offline(database.with_file_name("online")).asking(Box::new(catalogue));
            App::with(cc, &database, None, online)
        });
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Red Hill");
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(6);
    };
    let here = |window: &Harness<'_, App>, name: &str| {
        window.query_by_role_and_label(Role::Button, name).is_some()
    };

    // Found by itself.
    press(&mut window, "Blue Sea");
    until(&mut window, "details", |w| {
        w.query_by_role_and_label(Role::Button, "Adventure")
            .is_some()
    });
    window.run_steps(4);
    picture(&mut window, "details");
    press(&mut window, "Read more");
    picture(&mut window, "details-long");
    press(&mut window, "Read less");

    // A genre leads to everything like it, also what only its own file knows about.
    press(&mut window, "Drama");
    assert!(here(&window, "Notes") && here(&window, "Blue Sea"));
    assert!(!here(&window, "Red Hill"));
    picture(&mut window, "search");
    press(&mut window, "Save as category");
    picture(&mut window, "category");
    press(&mut window, "Save category");
    assert!(here(&window, "Drama"), "the category is on the shelves");
    assert!(here(&window, "Notes") && !here(&window, "Red Hill"));
    picture(&mut window, "category-shelf");

    // By hand.
    press(&mut window, "All series");
    window
        .get_by_role_and_label(Role::Button, "Red Hill")
        .click_secondary();
    window.run_steps(4);
    from_menu(&mut window, "Categories");
    window.run_steps(6);
    picture(&mut window, "category-menu");
    window
        .get_by_role_and_label(Role::CheckBox, "Drama")
        .click();
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(4);
    press(&mut window, "Categories");
    press(&mut window, "Drama");
    assert!(here(&window, "Red Hill"));

    more(&mut window, "Missing and duplicates");
    picture(&mut window, "finder");
    assert!(
        window
            .query_by_label_contains("Exactly the same size")
            .is_none()
    );
    assert!(window.query_by_label_contains("There twice (1)").is_some());
    assert!(window.query_by_label_contains("Missing (1)").is_some());

    // Put away, and back.
    let first = |window: &mut Harness<'_, App>, name: &str| {
        let all = window.get_all_by_role_and_label(Role::Button, name);
        all.into_iter().next().unwrap().click();
        window.run_steps(4);
    };
    let listed =
        |window: &Harness<'_, App>, name: &str| window.query_by_label_contains(name).is_some();
    first(&mut window, "Hide");
    first(&mut window, "Hide");
    assert!(listed(&window, "Missing (0)") && listed(&window, "There twice (0)"));
    press(&mut window, "Show hidden (2)");
    picture(&mut window, "finder-hidden");
    first(&mut window, "Show again");
    first(&mut window, "Show again");
    assert!(listed(&window, "Missing (1)") && listed(&window, "There twice (1)"));
    assert!(!listed(&window, "hidden ("));
    // Gone from the page altogether.
    first(&mut window, "Ignore");
    assert!(listed(&window, "Missing (0)") && listed(&window, "There twice (1)"));
    assert!(!listed(&window, "hidden ("));
    assert!(!here(&window, "Blue Sea"));
    more(&mut window, "Settings");
    let tab = window.get_by_role_and_label(Role::Tab, "Library");
    tab.click();
    window.run_steps(6);
    picture(&mut window, "settings-ignored");
    press(&mut window, "List again");
    window.key_press(Key::Escape);
    window.run_steps(6);
    assert!(listed(&window, "Missing (1)"));
    press(&mut window, "Blue Sea");

    // The wrong one is replaced.
    press(&mut window, "Wrong details?");
    until(&mut window, "an answer", |w| {
        w.query_by_role_and_label(Role::Button, "Blue Sea")
            .is_some()
    });
    picture(&mut window, "matcher");
    press(&mut window, "Use no details");
    until(&mut window, "no details", |w| {
        w.query_by_role_and_label(Role::Button, "Find details")
            .is_some()
    });
    window.run_steps(4);
    assert!(!here(&window, "Adventure"));
    picture(&mut window, "details-none");
}

#[test]
fn the_first_start_asks_for_a_folder_and_moves_everything_there() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let manga = folder.path().join("My manga");
    std::fs::create_dir_all(manga.join("Series")).unwrap();
    book(&manga.join("Series"), "Volume 1", &[PAGE; 3]);
    let old = folder.path().join("old");
    {
        let mut store = Store::open(&old.join("manga-reader.db")).unwrap();
        store.add_folder(&manga).unwrap();
        // No titles are sent anywhere by a test.
        let settings = Settings {
            look_up: false,
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
    }
    let home = Home::new(old.clone(), folder.path().join("Suggested"));
    let start = || {
        let home = home.clone();
        Harness::builder()
            .with_size(SIZE)
            .with_step_dt(0.05)
            .allow_missing_glyphs()
            .wgpu()
            .build_eframe(move |cc| Program::new(cc, home, None))
    };
    let press = |window: &mut Harness<'_, Program>, name: &str| {
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(2);
    };
    let until_library = |window: &mut Harness<'_, Program>| {
        until(window, "the library", |w| {
            w.state().app().is_some_and(|a| !a.is_busy())
                && w.query_by_role_and_label(Role::Button, "More").is_some()
        });
    };

    let mut window = start();
    window.run_steps(3);
    assert!(window.state().app().is_none());
    picture(&mut window, "first-start");
    let chosen = folder.path().join("Chosen");
    std::fs::create_dir(&chosen).unwrap();
    window.state_mut().pick(&chosen);
    window.run_steps(2);
    press(&mut window, "Use this folder");
    until_library(&mut window);
    assert!(chosen.join("manga-reader.db").is_file());
    assert!(!old.join("manga-reader.db").exists());
    picture(&mut window, "save-folder");

    // Later, from the library, while it is in use.
    more(&mut window, "Settings");
    window.get_by_role_and_label(Role::Tab, "Library").click();
    window.run_steps(2);
    // Lower down than the window reaches.
    window
        .get_by_role_and_label(Role::Button, "Change save folder")
        .scroll_to_me();
    // Until it has stopped moving.
    window.run_steps(20);
    press(&mut window, "Change save folder");
    until(&mut window, "the question", |w| {
        w.query_by_role_and_label(Role::Button, "Go back").is_some()
    });
    picture(&mut window, "change-folder");
    press(&mut window, "Go back");
    until_library(&mut window);
    more(&mut window, "Settings");
    window.get_by_role_and_label(Role::Tab, "Library").click();
    window.run_steps(2);
    press(&mut window, "Change save folder");
    window.run_steps(2);
    let other = folder.path().join("Other");
    std::fs::create_dir(&other).unwrap();
    window.state_mut().pick(&other);
    window.run_steps(2);
    press(&mut window, "Use this folder");
    until_library(&mut window);
    assert!(other.join("manga-reader.db").is_file());
    assert!(!chosen.join("manga-reader.db").exists());
    drop(window);

    // It is not asked again, unless the folder is not there.
    let mut window = start();
    until_library(&mut window);
    drop(window);
    let away = folder.path().join("Away");
    let start_time = Instant::now();
    while std::fs::rename(&other, &away).is_err() {
        // Windows waits until the last thread has closed its files.
        assert!(start_time.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut window = start();
    window.run_steps(3);
    assert!(window.state().app().is_none());
    picture(&mut window, "folder-missing");
    std::fs::rename(&away, &other).unwrap();
    press(&mut window, "Try again");
    until_library(&mut window);
}

#[test]
fn everything_is_set_on_the_settings_page() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let stored = || {
        let store = Store::open(&folder.path().join("reader.db")).unwrap();
        store.settings().unwrap()
    };
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(2);
    // From the start page, where no library is yet.
    window
        .get_by_role_and_label(Role::Button, "Settings")
        .click();
    window.run_steps(4);
    picture(&mut window, "settings reading");
    window
        .get_by_role_and_label(Role::RadioButton, "Left to right")
        .click();
    window
        .get_by_role_and_label(Role::RadioButton, "One page")
        .click();
    window
        .get_by_role_and_label(Role::Switch, "Crop borders")
        .click();
    window
        .get_by_role_and_label(Role::Switch, "Continue to the next chapter")
        .click();
    window.run_steps(4);
    let now = stored();
    assert!(!now.carry_on);
    assert_eq!(now.direction, Direction::LeftToRight);
    assert_eq!(now.layout, Layout::Single);
    assert!(now.crop);

    // A section for everything else.
    window.get_by_role_and_label(Role::Tab, "Look").click();
    window.run_steps(4);
    picture(&mut window, "settings look");
    window
        .get_by_role_and_label(Role::Switch, "Colours from covers")
        .click();
    window.run_steps(4);
    assert!(stored().follow);
    window
        .get_by_role_and_label(Role::Button, "Reset look")
        .click();
    window.run_steps(4);
    assert!(!stored().follow);
    assert!(stored().crop, "only the look is reset");

    // A slider moves with the arrow keys.
    window.get_by_role_and_label(Role::Slider, "Warmth").focus();
    window.run_steps(3);
    press(&mut window, Modifiers::NONE, Key::ArrowRight);
    press(&mut window, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(stored().warmth, 8.0);

    window.get_by_role_and_label(Role::Tab, "Online").click();
    window.run_steps(4);
    assert!(window.query_by_label("Forget site sessions").is_none());
    std::fs::create_dir_all(folder.path().join("online/browser")).unwrap();
    window.run_steps(4);
    assert!(window.query_by_label("Forget site sessions").is_some());
    picture(&mut window, "settings online");
    window
        .get_by_role_and_label(Role::Button, "English")
        .click();
    window.run_steps(4);
    picture(&mut window, "settings language");
    window.get_by_label("Japanese").click();
    window.run_steps(4);
    assert_eq!(stored().language, "ja");
    press(&mut window, Modifiers::NONE, Key::Escape);
    if window.query_by_label("Close settings").is_some() {
        press(&mut window, Modifiers::NONE, Key::Escape);
    }
    assert!(window.query_by_label("Close settings").is_none());

    // Folders can be taken out of the library here.
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    picture(&mut window, "settings button");
    press(&mut window, Modifiers::COMMAND, Key::Comma);
    window.get_by_role_and_label(Role::Tab, "Library").click();
    window.run_steps(4);
    picture(&mut window, "settings library");

    // Tab stays on the card.
    for _ in 0..30 {
        window.key_press(Key::Tab);
        window.run_steps(2);
        let card = window.get_by_role_and_label(Role::Tab, "Reading").rect();
        let on = window.query_all(egui_kittest::kittest::By::new().predicate(|n| n.is_focused()));
        for node in on {
            assert!(node.rect().left() >= card.left() - 1.0, "{node:?}");
        }
    }
    window.get_by_label_contains("Remove ").click();
    window.run_steps(6);
    assert!(window.query_by_label_contains("Remove ").is_none());
    assert!(root.join("Akira/Volume 1/0.png").exists());
    press(&mut window, Modifiers::NONE, Key::Escape);
    window.run_steps(4);
    assert!(window.query_by_label("Add a manga folder").is_some());
}

#[test]
fn settings_open_over_a_book_and_with_a_controller() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let path = book(folder.path(), "Volume 1", &[PAGE; 6]);
    let mut window = window(folder.path(), Some(path), SIZE);
    until_page(&mut window, 0);
    window.key_press(Key::Space);
    until_page(&mut window, 1);
    window
        .get_by_role_and_label(Role::Button, "Settings")
        .click();
    window.run_steps(4);
    picture(&mut window, "settings over a book");
    // The book does not move under it.
    press(&mut window, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(window.state().reading().unwrap().0, 1);
    window
        .get_by_role_and_label(Role::RadioButton, "One page")
        .click();
    window.run_steps(4);
    press(&mut window, Modifiers::NONE, Key::Escape);
    until_page(&mut window, 1);
    window.key_press(Key::ArrowLeft);
    until_page(&mut window, 2);

    // K goes straight to the shortcuts, and closes them again.
    press(&mut window, Modifiers::NONE, Key::K);
    assert!(window.query_by_label("Read on, keyboard").is_some());
    press(&mut window, Modifiers::NONE, Key::K);
    assert!(window.query_by_label("Close settings").is_none());

    // From the sections to another one, and out again.
    press(&mut window, Modifiers::COMMAND, Key::Comma);
    for button in [Button::Up, Button::Up, Button::A] {
        window.state().press(button);
        window.run_steps(4);
    }
    picture(&mut window, "settings controller");
    assert!(window.query_by_label("Read on, keyboard").is_none());
    window.state().press(Button::B);
    window.run_steps(4);
    assert!(window.query_by_label("Close settings").is_none());
    until_page(&mut window, 2);

    // To the stores, while the book stays open.
    press(&mut window, Modifiers::COMMAND, Key::Comma);
    window.get_by_role_and_label(Role::Tab, "Online").click();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::Button, "Stores and extensions")
        .click();
    window.run_steps(4);
    assert_eq!(window.state().reading(), None);
    assert_eq!(window.state().open_books(), [1]);
    picture(&mut window, "settings stores");
}

/// A release as GitHub would hand it out.
fn release(build: u64) -> (serde_json::Value, Vec<u8>) {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for name in ["BReader.exe", "runner/lib/new.jar"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(name.as_bytes()).unwrap();
    }
    let zip = zip.finish().unwrap().into_inner();
    let sum: String = Sha256::digest(&zip)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let version = format!("0.1.{build}");
    let note = serde_json::json!({
        "build": build, "version": version, "file": "BReader.zip", "sha256": sum,
    });
    (note, zip)
}

#[test]
fn a_new_version_is_fetched_by_itself() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join("app");
    std::fs::create_dir(&program).unwrap();
    let (note, zip) = release(8);
    let updater = Updater::new(
        7,
        program.clone(),
        "a/b".into(),
        Box::new(move |address| {
            let bytes = match address {
                "https://github.com/a/b/releases/latest/download/latest.json" => {
                    note.to_string().into_bytes()
                }
                "https://github.com/a/b/releases/download/v0.1.8/BReader.zip" => zip.clone(),
                _ => anyhow::bail!("unexpected: {address}"),
            };
            let size = bytes.len() as u64;
            Ok((Box::new(std::io::Cursor::new(bytes)), Some(size)))
        }),
    );
    let mut updater = Some(updater);
    let database = folder.path().join("reader.db");
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let online = offline(database.with_file_name("online"));
            App::with(cc, &database, None, online).updating(updater.take().unwrap())
        });
    press(&mut window, Modifiers::COMMAND, Key::Comma);
    window.get_by_role_and_label(Role::Tab, "Updates").click();
    until(&mut window, "the new version", |w| {
        w.query_by_label("Restart now").is_some()
    });
    window.run_steps(4);
    picture(&mut window, "settings updates");
    assert!(program.join("breader-update/ready.json").exists());
    window
        .get_by_role_and_label(Role::Switch, "Update by itself")
        .click();
    window.run_steps(4);
    let store = Store::open(&folder.path().join("reader.db")).unwrap();
    assert!(!store.settings().unwrap().auto_update);
}

#[test]
fn settings_fit_a_small_window() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let mut window = window(folder.path(), None, vec2(720.0, 520.0));
    window.run_steps(2);
    window
        .get_by_role_and_label(Role::Button, "Settings")
        .click();
    for section in [
        "Reading",
        "Look",
        "Library",
        "Profiles",
        "Online",
        "Updates",
        "Shortcuts",
    ] {
        window.run_steps(4);
        let tab = window.get_by_role_and_label(Role::RadioButton, section);
        assert!(tab.rect().left() >= 0.0 && tab.rect().right() <= 720.0);
        tab.click();
        window.run_steps(6);
        picture(&mut window, &format!("settings small {section}"));
    }
}

#[test]
fn a_setting_is_found_by_a_word() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    more(&mut window, "Settings");
    window.run_steps(4);
    let here = |window: &Harness<'_, App>, role: Role, name: &str| {
        window.query_by_role_and_label(role, name).is_some()
    };
    let write = |window: &mut Harness<'_, App>, text: &str| {
        press(window, Modifiers::COMMAND, Key::F);
        window.event(eframe::egui::Event::Text(text.into()));
        window.run_steps(6);
    };
    // Letters that are shortcuts elsewhere are only written.
    write(&mut window, "warm");
    assert!(here(&window, Role::Link, "Warmth, Look"));
    assert!(!here(&window, Role::Switch, "Crop borders"));
    press(&mut window, Modifiers::NONE, Key::Enter);
    window.run_steps(8);
    assert!(here(&window, Role::Slider, "Warmth"));
    picture(&mut window, "settings found");

    // With the mouse, to one that has to be scrolled to.
    write(&mut window, "key");
    picture(&mut window, "settings search");
    window
        .get_by_role_and_label(Role::Button, "Clear search")
        .click();
    window.run_steps(4);
    write(&mut window, "other screen");
    window
        .get_by_role_and_label(Role::Link, "Move to the other screen, Shortcuts")
        .click();
    window.run_steps(20);
    let row = window.get_by_label("Move to the other screen, keyboard");
    assert!(row.rect().bottom() < SIZE.y - 100.0, "{}", row.rect());
    picture(&mut window, "settings found shortcut");

    write(&mut window, "qqqq");
    assert!(window.query_by_label_contains("No setting fits").is_some());
    picture(&mut window, "settings search nothing");
    // The first time, Esc only ends the search.
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert!(window.query_by_label_contains("No setting fits").is_none());
    assert!(here(&window, Role::Button, "Close settings"));
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert!(!here(&window, Role::Button, "Close settings"));

    // With the arrow keys from the field to what was found.
    press(&mut window, Modifiers::COMMAND, Key::Comma);
    write(&mut window, "crop");
    press(&mut window, Modifiers::NONE, Key::ArrowDown);
    press(&mut window, Modifiers::NONE, Key::ArrowDown);
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert!(here(&window, Role::Button, "Crop borders, keyboard"));
}

#[test]
fn a_dropdown_closes_with_escape_and_when_left() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let open = |window: &Harness<'_, App>| window.query_by_label("New category").is_some();
    window
        .get_by_role_and_label(Role::Button, "Categories")
        .click();
    window.run_steps(4);
    assert!(open(&window));
    window.key_press(Key::Escape);
    window.run_steps(4);
    assert!(!open(&window), "Esc closes it");

    // Left by the keyboard, it is not open again on coming back.
    window
        .get_by_role_and_label(Role::Button, "Categories")
        .click();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::Button, "Updates")
        .focus();
    window.run_steps(2);
    window.key_press(Key::Enter);
    window.run_steps(6);
    assert!(window.query_by_label("Categories").is_none());
    window
        .get_by_role_and_label(Role::Button, "Library")
        .click();
    window.run_steps(6);
    assert!(!open(&window), "it stayed closed");
}

#[test]
fn a_long_category_name_leaves_room_for_the_tabs() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    {
        let store = Store::open(&folder.path().join("reader.db")).unwrap();
        let mut settings = Settings::default();
        settings.categories.push(breader::store::Category {
            name: "Everything I mean to read some day, sooner or later".into(),
            rule: "Berserk".into(),
            ..Default::default()
        });
        store.save_settings(&settings).unwrap();
    }
    let mut window = window(folder.path(), None, vec2(720.0, 520.0));
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window
        .get_by_role_and_label(Role::Button, "Categories")
        .click();
    window.run_steps(4);
    window.get_by_label_contains("Everything I mean").click();
    window.run_steps(6);
    picture(&mut window, "long category");
    // The dropdown, not the heading of the same name.
    let button = window
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Everything"))
        })
        .unwrap()
        .rect();
    assert!(button.width() < 220.0, "{} wide", button.width());
}

#[test]
fn back_leaves_a_series() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window.get_by_role_and_label(Role::Button, "Akira").click();
    window.run_steps(6);
    // The bar along the bottom has the only "Library".
    assert_eq!(window.query_all_by_label("Library").count(), 1);
    window.get_by_role_and_label(Role::Button, "Back").click();
    window.run_steps(6);
    assert!(
        window
            .query_by_role_and_label(Role::Button, "Chobits")
            .is_some()
    );

    // A page of the bar needs no way back.
    window
        .get_by_role_and_label(Role::Button, "Updates")
        .click();
    window.run_steps(6);
    assert!(window.query_by_label("Back").is_none());
}

#[test]
fn shelves_are_tabs() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let here = |window: &Harness<'_, App>, name: &str| {
        window.query_by_role_and_label(Role::Button, name).is_some()
    };
    let tab = |window: &mut Harness<'_, App>, name: &str| {
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(6);
    };
    assert!(here(&window, "All series") && here(&window, "Unread"));
    assert!(!here(&window, "Plan to read"));

    // Berserk, read to its end.
    window
        .get_by_role_and_label(Role::Button, "Berserk")
        .click_secondary();
    window.run_steps(4);
    window.get_by_label("Mark as read").click();
    window.run_steps(6);
    tab(&mut window, "Finished");
    until(&mut window, "the finished one", |w| {
        w.query_by_role_and_label(Role::Button, "Akira").is_none()
    });
    assert!(here(&window, "Berserk") && !here(&window, "Chobits"));
    picture(&mut window, "tabs");
    tab(&mut window, "All series");
    assert!(here(&window, "Akira") && here(&window, "Berserk") && here(&window, "Chobits"));

    // A status has its tab once a series has it.
    window
        .get_by_role_and_label(Role::Button, "Akira")
        .click_secondary();
    window.run_steps(4);
    from_menu(&mut window, "Status");
    window.get_by_label("Plan to read").click();
    window.run_steps(6);
    until(&mut window, "its tab", |w| {
        w.query_by_role_and_label(Role::Button, "Plan to read")
            .is_some()
    });
    tab(&mut window, "Plan to read");
    assert!(here(&window, "Akira") && !here(&window, "Berserk"));
}

#[test]
fn categories_and_folders_are_dropdowns() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    {
        let store = Store::open(&folder.path().join("reader.db")).unwrap();
        let mut settings = Settings::default();
        settings.categories.push(breader::store::Category {
            name: "Shelf".into(),
            rule: "Berserk".into(),
            ..Default::default()
        });
        store.save_settings(&settings).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let here = |window: &Harness<'_, App>, name: &str| {
        window.query_by_role_and_label(Role::Button, name).is_some()
    };
    let click = |window: &mut Harness<'_, App>, name: &str| {
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(6);
    };
    click(&mut window, "Categories");
    assert!(here(&window, "New category"));
    picture(&mut window, "categories menu");
    click(&mut window, "Shelf");
    assert!(here(&window, "Berserk") && !here(&window, "Akira"));
    // The dropdown says which is open.
    assert!(!here(&window, "Categories") && here(&window, "Shelf"));
    click(&mut window, "Shelf");
    // Its line in the dropdown, under the button.
    window
        .get_all_by_role_and_label(Role::Button, "Shelf")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap()
        .click_secondary();
    window.run_steps(4);
    assert!(window.query_by_label("Change or delete").is_some());
    window.key_press(Key::Escape);
    window.run_steps(4);

    click(&mut window, "All series");
    click(&mut window, "Folders");
    assert!(here(&window, "Add a folder") && here(&window, "Look for new chapters"));
    // The folder, by the end of its path, with how many series it has.
    let row = window
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.ends_with("Manga"))
        })
        .and_then(|n| n.accesskit_node().description());
    assert_eq!(row.as_deref(), Some("3"));
    picture(&mut window, "folders menu");
}

#[test]
fn profiles_have_their_own_manga_and_categories() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let other = folder.path().join("Other");
    std::fs::create_dir_all(other.join("Dorohedoro")).unwrap();
    book(&other.join("Dorohedoro"), "Volume 1", &[PAGE; 4]);
    let stored = || {
        let store = Store::open(&folder.path().join("reader.db")).unwrap();
        store.settings().unwrap()
    };
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let press = |window: &mut Harness<'_, App>, name: &str| {
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(6);
    };
    let here = |window: &Harness<'_, App>, name: &str| {
        window.query_by_role_and_label(Role::Button, name).is_some()
    };
    let switch = |window: &mut Harness<'_, App>, from: &str, to: &str| {
        press(window, "More");
        press(window, &format!("Profile {from}"));
        window.get_by_role_and_label(Role::RadioButton, to).click();
        window.run_steps(6);
    };
    // Something to go on with, which the other profile must not show.
    press(&mut window, "Berserk");
    press(&mut window, "Start reading");
    until_page(&mut window, 0);
    window.key_press(Key::Space);
    until_page(&mut window, 1);
    window.key_press(Key::Escape);
    window.run_steps(3);
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert!(here(&window, "Continue Berserk"));

    // A new profile, from the More menu.
    press(&mut window, "More");
    press(&mut window, "Profile Main");
    picture(&mut window, "profile menu");
    press(&mut window, "New or change");
    picture(&mut window, "profile settings one");
    let fields: Vec<_> = window.get_all_by_role(Role::TextInput).collect();
    fields.last().unwrap().focus();
    drop(fields);
    window.run_steps(2);
    let fields: Vec<_> = window.get_all_by_role(Role::TextInput).collect();
    fields.last().unwrap().type_text("Second");
    drop(fields);
    window.run_steps(4);
    press(&mut window, "Add profile");
    assert_eq!(stored().profiles.len(), 2);
    picture(&mut window, "profile settings");
    press(&mut window, "Close settings");

    // One series is in both.
    window
        .get_by_role_and_label(Role::Button, "Akira")
        .click_secondary();
    window.run_steps(4);
    window.get_by_label_contains("Profiles").click();
    window.run_steps(6);
    picture(&mut window, "profile series menu");
    window
        .get_by_role_and_label(Role::CheckBox, "Second")
        .click();
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(4);

    switch(&mut window, "Main", "Second");
    assert!(here(&window, "Akira"));
    for name in ["Berserk", "Chobits", "Continue Berserk"] {
        assert!(!here(&window, name), "{name} is only in the first one");
    }
    // A folder goes into the profile that is open.
    window.state_mut().add_folder(&other);
    until_covers(&mut window, "Dorohedoro");
    picture(&mut window, "profile second");
    press(&mut window, "Categories");
    press(&mut window, "New category");
    let name = |w: &Harness<'_, App>| w.get_all_by_role(Role::TextInput).next().unwrap().rect();
    let at = name(&window).center();
    click(&mut window, at.x, at.y);
    window.run_steps(2);
    window.event(eframe::egui::Event::Text("Mine".into()));
    window.run_steps(4);
    press(&mut window, "Save category");
    assert!(here(&window, "Mine"));

    switch(&mut window, "Second", "Main");
    assert!(here(&window, "Berserk") && here(&window, "Akira"));
    assert!(here(&window, "Continue Berserk"));
    assert!(!here(&window, "Dorohedoro") && !here(&window, "Mine"));

    // A folder around both takes their place, and the series stay where they were.
    window.state_mut().add_folder(folder.path());
    until_covers(&mut window, "Chobits");
    assert!(here(&window, "Berserk") && !here(&window, "Dorohedoro"));

    // Deleting asks again, and loses no manga.
    press(&mut window, "More");
    press(&mut window, "Profile Main");
    press(&mut window, "New or change");
    press(&mut window, "Delete Second");
    assert_eq!(stored().profiles.len(), 2);
    press(&mut window, "Really delete Second");
    assert_eq!(stored().profiles.len(), 1);
    press(&mut window, "Close settings");
    assert!(here(&window, "Dorohedoro"));
}

#[test]
fn a_backup_replaces_the_library_and_can_be_undone() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let file = folder.path().join("app.mihon.tachibk");
    std::fs::write(&file, backup::sample()).unwrap();
    // One of its two sources is installed.
    let online = folder.path().join("online");
    std::fs::create_dir(&online).unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Site", "version": "1", "code": 1, "key": "ab", "icon": "",
        "adult": false, "sources": [{"id": "7", "name": "Site", "lang": "en"}],
    }]});
    std::fs::write(online.join("online.json"), list.to_string()).unwrap();
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let wait = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.run_steps(4);
    };
    let press = |window: &mut Harness<'_, App>, name: &str| {
        wait(window, name);
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    };
    let stored = || Store::open(&folder.path().join("reader.db")).unwrap();

    let ctx = window.ctx.clone();
    window.state_mut().import_backup(&file, &ctx);
    wait(&mut window, "Combine with my library");
    assert!(window.query_by_label("Missing sources").is_some());
    picture(&mut window, "import");
    window
        .get_by_role_and_label(Role::RadioButton, "Replace")
        .click();
    window.run_steps(4);
    press(&mut window, "Replace my library");
    picture(&mut window, "import sure");
    assert_eq!(stored().folders().unwrap().len(), 1, "nothing happened yet");
    press(&mut window, "Yes, replace my library");
    wait(&mut window, "Done");
    picture(&mut window, "import done");
    assert!(stored().folders().unwrap().is_empty());
    assert!(root.join("Akira/Volume 1/0.png").exists());
    let names = |settings: Settings| -> Vec<String> {
        settings.categories.into_iter().map(|c| c.name).collect()
    };
    assert_eq!(names(stored().settings().unwrap()), ["Best", "Later"]);

    // What is missing can be seen later too.
    press(&mut window, "Show in Online sources");
    assert!(window.query_by_label("Missing sources").is_some());
    wait(&mut window, "Find");
    picture(&mut window, "missing sources");
    press(&mut window, "Library");
    wait(&mut window, "Blue Sea");
    picture(&mut window, "imported");

    press_keys(&mut window);
    window.get_by_role_and_label(Role::Tab, "Library").click();
    window.run_steps(4);
    picture(&mut window, "import copies");
    window
        .get_by_role_and_label(Role::Button, "Go back")
        .scroll_to_me();
    window.run_steps(10);
    picture(&mut window, "import copies");
    press(&mut window, "Go back");
    press(&mut window, "Yes, go back");
    press(&mut window, "Done");
    assert_eq!(stored().folders().unwrap().len(), 1);
    assert!(names(stored().settings().unwrap()).is_empty());
    press_keys(&mut window);
    until_covers(&mut window, "Chobits");
    assert!(
        window
            .query_by_role_and_label(Role::Button, "Blue Sea")
            .is_none()
    );
}

#[test]
fn a_backup_goes_into_the_open_profile() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let file = folder.path().join("app.mihon.tachibk");
    std::fs::write(&file, backup::sample()).unwrap();
    let stored = || Store::open(&folder.path().join("reader.db")).unwrap();
    {
        let mut store = stored();
        store.add_folder(&root).unwrap();
        let mut settings = Settings::default();
        settings.add_profile("Second");
        settings.open_profile(2);
        store.save_settings(&settings).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(4);
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.run_steps(4);
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    };
    for replace in [false, true] {
        let ctx = window.ctx.clone();
        window.state_mut().import_backup(&file, &ctx);
        until(&mut window, "the backup", |w| {
            w.query_by_role_and_label(Role::Button, "Combine with my library")
                .is_some()
        });
        window.run_steps(4);
        if replace {
            window
                .get_by_role_and_label(Role::RadioButton, "Replace")
                .click();
            window.run_steps(4);
            press(&mut window, "Replace my library");
            picture(&mut window, "import into profile");
            press(&mut window, "Yes, replace my library");
        } else {
            press(&mut window, "Combine with my library");
        }
        press(&mut window, "Done");
        let store = stored();
        let (mut settings, all) = (store.settings().unwrap(), store.online().unwrap());
        assert_eq!(
            store.folders().unwrap().len(),
            1,
            "the other profile has it"
        );
        assert_eq!(all.len(), 2);
        for (series, _) in &all {
            assert!(settings.has_series(&series.id(), 0));
        }
        assert_eq!(settings.categories.len(), 2);
        settings.open_profile(1);
        for (series, _) in &all {
            assert!(!settings.has_series(&series.id(), 0));
        }
        assert!(settings.categories.is_empty());
        assert!(settings.has_folder(1));
    }
}

#[test]
fn a_backup_becomes_a_new_profile() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let file = folder.path().join("app.mihon.tachibk");
    std::fs::write(&file, backup::sample()).unwrap();
    let stored = || Store::open(&folder.path().join("reader.db")).unwrap();
    let mine = breader::store::Category {
        name: "Best".into(),
        ..Default::default()
    };
    {
        let mut store = stored();
        store.add_folder(&root).unwrap();
        let mut settings = Settings::default();
        settings.categories.push(mine.clone());
        store.save_settings(&settings).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(4);
    let press = |window: &mut Harness<'_, App>, role: Role, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(role, name).is_some()
        });
        window.run_steps(4);
        window.get_by_role_and_label(role, name).click();
        window.run_steps(4);
    };
    // The second one gets the same series, and shares them with the first.
    for (id, name) in [(2, "Mihon"), (3, "Mihon 2")] {
        let ctx = window.ctx.clone();
        window.state_mut().import_backup(&file, &ctx);
        press(&mut window, Role::RadioButton, "New profile");
        picture(&mut window, &format!("import as profile {id}"));
        press(&mut window, Role::Button, "Import as a new profile");
        until(&mut window, "the end", |w| {
            w.query_by_role_and_label(Role::Button, "Done").is_some()
        });
        window.run_steps(4);
        picture(&mut window, &format!("imported as profile {id}"));
        press(&mut window, Role::Button, "Done");

        let store = stored();
        let (mut settings, all) = (store.settings().unwrap(), store.online().unwrap());
        assert_eq!(settings.profiles.len(), id as usize);
        assert_eq!((settings.profile, settings.profile_title()), (id, name));
        assert!(!settings.has_folder(1));
        assert_eq!(all.len(), 2);
        assert_eq!(settings.categories.len(), 2);
        for open in 2..=id {
            settings.open_profile(open);
            for (series, _) in &all {
                assert!(settings.has_series(&series.id(), 0));
            }
        }
        settings.open_profile(1);
        assert!(settings.has_folder(1));
        assert_eq!(settings.categories, std::slice::from_ref(&mine));
        for (series, _) in &all {
            assert!(!settings.has_series(&series.id(), 0));
        }
    }
}

#[test]
fn a_backup_that_fails_leaves_no_profile() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("app.mihon.tachibk");
    std::fs::write(&file, backup::sample()).unwrap();
    // No copy can be saved here.
    std::fs::write(folder.path().join("library-copies"), "").unwrap();
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(4);
    let ctx = window.ctx.clone();
    window.state_mut().import_backup(&file, &ctx);
    for (role, name) in [
        (Role::RadioButton, "New profile"),
        (Role::Button, "Import as a new profile"),
        (Role::Button, "Close"),
    ] {
        until(&mut window, name, |w| {
            w.query_by_role_and_label(role, name).is_some()
        });
        window.run_steps(4);
        window.get_by_role_and_label(role, name).click();
        window.run_steps(4);
    }
    let store = Store::open(&folder.path().join("reader.db")).unwrap();
    let settings = store.settings().unwrap();
    assert_eq!((settings.profiles.len(), settings.profile), (1, 1));
    assert!(store.online().unwrap().is_empty());
}

/// Opens or closes the settings.
fn press_keys(window: &mut Harness<'_, App>) {
    press(window, Modifiers::COMMAND, Key::Comma);
    window.run_steps(4);
}

/// Clicks with a key held down.
fn click_with(window: &mut Harness<'_, App>, name: &str, modifiers: Modifiers) {
    let button = window.get_by_role_and_label(Role::Button, name);
    button.click_modifiers(modifiers);
    window.run_steps(4);
}

#[test]
fn several_series_are_changed_at_once() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let database = folder.path().join("reader.db");
    {
        let store = Store::open(&database).unwrap();
        let mut settings = Settings::default();
        settings.add_profile("Second");
        settings.categories.push(breader::store::Category {
            name: "Favourites".into(),
            ..Default::default()
        });
        store.save_settings(&settings).unwrap();
    }
    let stored = || Store::open(&database).unwrap().settings().unwrap();
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let press = |window: &mut Harness<'_, App>, role: Role, name: &str| {
        window.get_by_role_and_label(role, name).click();
        window.run_steps(6);
    };
    let sees = |window: &Harness<'_, App>, words: &str| window.query_by_label(words).is_some();

    window.get_by_role_and_label(Role::Button, "Akira").hover();
    window.run_steps(4);
    picture(&mut window, "select hover");
    press(&mut window, Role::CheckBox, "Select Akira");
    assert!(sees(&window, "1 selected"));
    // Now a click selects, and opens nothing.
    press(&mut window, Role::Button, "Berserk");
    assert!(sees(&window, "2 selected"));
    picture(&mut window, "select series");
    press(&mut window, Role::Button, "Berserk");
    assert!(sees(&window, "1 selected"));
    click_with(&mut window, "Chobits", Modifiers::SHIFT);
    assert!(
        sees(&window, "3 selected"),
        "from Berserk to Chobits, and still Akira"
    );
    press(&mut window, Role::Button, "Clear selection");
    assert!(!sees(&window, "Mark as read"));

    click_with(&mut window, "Akira", Modifiers::COMMAND);
    click_with(&mut window, "Berserk", Modifiers::SHIFT);
    assert!(sees(&window, "2 selected"));
    // The one in the bar for what is selected, not the dropdown over the covers.
    window
        .get_all_by_role_and_label(Role::Button, "Categories")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap()
        .click();
    window.run_steps(6);
    picture(&mut window, "select categories");
    press(&mut window, Role::CheckBox, "Favourites");
    window.key_press(Key::Escape);
    window.run_steps(4);
    let picked = &stored().categories[0].picked;
    assert_eq!(picked.len(), 2, "{picked:?}");
    assert!(sees(&window, "2 selected"), "only the menu was closed");

    // The same from a right-click on one of them.
    window
        .get_by_role_and_label(Role::Button, "Akira")
        .click_secondary();
    window.run_steps(4);
    picture(&mut window, "select context");
    from_menu(&mut window, "Rating");
    picture(&mut window, "select menu");
    window.get_by_label("4 stars").click();
    window.run_steps(6);
    let rated = Store::open(&database).unwrap().ratings().unwrap();
    assert_eq!(rated.len(), 2);
    assert!(!sees(&window, "2 selected"));

    window.hover_at(pos2(1100.0, 780.0));
    select_all(&mut window);
    assert!(sees(&window, "3 selected"));
    press(&mut window, Role::Button, "Mark as read");
    until(&mut window, "all to be read", |w| {
        w.query_all_by_label("3 selected").next().is_none()
    });
    press(&mut window, Role::Button, "Finished");
    for name in ["Akira", "Berserk", "Chobits"] {
        assert!(sees(&window, name), "{name} is read");
    }

    // What a search hides stays selected, and the bar says so.
    select_all(&mut window);
    window.key_press_modifiers(Modifiers::COMMAND, Key::F);
    window.run_steps(3);
    window.event(eframe::egui::Event::Text("akira".into()));
    window.run_steps(4);
    assert!(sees(&window, "3 selected, 2 not shown"));
    picture(&mut window, "select search");
    window.key_press(Key::Escape);
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(4);

    // What does not fit into the bar is in a menu.
    window.set_size(vec2(720.0, 620.0));
    window.run_steps(4);
    select_all(&mut window);
    press(&mut window, Role::Button, "More");
    from_menu(&mut window, "Profiles");
    picture(&mut window, "select more");
    press(&mut window, Role::CheckBox, "Second");
    let homes = stored().homes.series;
    assert!(homes.len() == 3 && homes.values().all(|h| h.len() == 2));
}

/// Opens a menu inside another one. The bar below and the page have buttons of the same name.
/// Picks `name` from the More menu of the bar along the bottom.
fn more<S>(window: &mut Harness<'_, S>, name: &str) {
    window.get_by_role_and_label(Role::Button, "More").click();
    window.run_steps(4);
    window.get_by_label(name).click();
    window.run_steps(6);
}

#[test]
fn the_bottom_bar_reaches_every_page() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, vec2(1200.0, 800.0));
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Akira");
    picture(&mut window, "bottom bar");
    let go = |window: &mut Harness<'_, App>, name: &str| {
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(6);
    };
    go(&mut window, "Updates");
    assert!(
        window
            .query_by_label_contains("No new chapters yet")
            .is_some()
    );
    go(&mut window, "History");
    assert!(window.query_by_label("Nothing read yet.").is_some());
    go(&mut window, "Browse");
    assert!(window.query_by_label("Stores and extensions").is_some());
    go(&mut window, "Library");
    assert!(window.query_by_label("Akira").is_some());
    window.get_by_role_and_label(Role::Button, "More").click();
    window.run_steps(4);
    picture(&mut window, "more menu");
    window.key_press(Key::Escape);
    window.run_steps(4);
    more(&mut window, "Downloads");
    assert!(window.query_by_label("Nothing is downloading.").is_some());
    more(&mut window, "Reading stats");
    assert!(window.query_by_label("Nothing to show yet").is_some());
    more(&mut window, "Missing and duplicates");
    assert!(window.query_by_label("Akira").is_none());
    more(&mut window, "Settings");
    assert!(window.query_by_label("Look").is_some());
}

fn from_menu(window: &mut Harness<'_, App>, name: &str) {
    let all: Vec<_> = window.get_all_by_label_contains(name).collect();
    // The line of a menu is lower than a button is high.
    let line = all.iter().find(|one| one.rect().height() < 30.0);
    line.unwrap().click();
    drop(all);
    window.run_steps(6);
}

#[test]
fn the_library_can_be_shown_in_random_order() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let database = folder.path().join("reader.db");
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window
        .get_by_role_and_label(Role::Button, "Last read")
        .click();
    window.run_steps(4);
    from_menu(&mut window, "Random");
    window.key_press(Key::Escape);
    window.run_steps(4);
    let sorted = Store::open(&database).unwrap().settings().unwrap().sort;
    assert_eq!(sorted, breader::store::Sort::Random);
    let names = |window: &Harness<'_, App>| {
        let mut all: Vec<_> = ["Akira", "Berserk", "Chobits"]
            .into_iter()
            .map(|name| {
                (
                    window
                        .get_by_role_and_label(Role::Button, name)
                        .rect()
                        .left(),
                    name,
                )
            })
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all.into_iter().map(|(_, name)| name).collect::<Vec<_>>()
    };
    let before = names(&window);
    window.get_by_role_and_label(Role::Button, "Random").click();
    window.run_steps(4);
    picture(&mut window, "random sort menu");
    from_menu(&mut window, "Shuffle again");
    window.key_press(Key::Escape);
    window.run_steps(4);
    let after = names(&window);
    let mut same = after.clone();
    same.sort_unstable();
    assert_eq!(
        same,
        ["Akira", "Berserk", "Chobits"],
        "{before:?} {after:?}"
    );
}

/// Chapters waiting or failed in every series are on one page, where they can be given up.
#[test]
fn the_downloads_page_shows_every_series() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    {
        let mut store = Store::open(&database).unwrap();
        // From a site that is not installed, so it fails.
        let series = breader::online::Series {
            source: "9".into(),
            site: "Gone Site".into(),
            manga: breader::online::Manga(
                serde_json::json!({"url": "/m/1", "title": "Lost Manga"}),
            ),
            chapters: vec![
                serde_json::from_value(serde_json::json!({"url": "/c/4", "name": "Chapter 4"}))
                    .unwrap(),
            ],
        };
        store.save_online(&series).unwrap();
        let ids: Vec<String> = series
            .chapters
            .iter()
            .map(|c| series.chapter_id(c))
            .collect();
        store.want(&series.id(), &ids).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(4);
    };
    let failed = |w: &Harness<'_, App>| {
        let by = egui_kittest::kittest::By::new()
            .role(Role::ListItem)
            .label("Chapter 4");
        let said = w
            .query_all(by)
            .next()
            .and_then(|n| n.accesskit_node().description());
        said.is_some_and(|said| said.starts_with("Didn't download: "))
    };
    more(&mut window, "Downloads");
    until(&mut window, "the failure", |w| failed(w));
    picture(&mut window, "downloads page");
    assert!(window.query_by_label("Lost Manga").is_some());
    assert!(window.query_by_label("Chapter 4").is_some());
    press(&mut window, "Retry all");
    until(&mut window, "the failure again", |w| failed(w));
    press(&mut window, "Cancel all");
    until(&mut window, "an empty queue", |w| {
        w.query_by_label("Nothing is downloading.").is_some()
    });
    press(&mut window, "Library");
    // Still there, to look in later.
    assert!(
        window
            .query_by_role_and_label(Role::Button, "More")
            .is_some()
    );
    let left = Store::open(&database).unwrap().wanted().unwrap();
    assert!(left.is_empty(), "{left:?}");
}

/// A status you give a series puts it on a shelf of its own, from a right-click or its page.
#[test]
fn a_series_gets_a_status_and_a_note() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let database = folder.path().join("reader.db");
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let count = |window: &Harness<'_, App>, shelf: &str| {
        let by = egui_kittest::kittest::By::new()
            .role(Role::Button)
            .label(shelf);
        let said = window
            .query_all(by)
            .next()
            .and_then(|n| n.accesskit_node().description());
        said.unwrap_or_default()
    };
    assert_eq!(count(&window, "Unread"), "3");
    assert!(
        window
            .query_by_role_and_label(Role::Button, "Dropped")
            .is_none()
    );
    window
        .get_by_role_and_label(Role::Button, "Akira")
        .click_secondary();
    window.run_steps(4);
    from_menu(&mut window, "Status");
    picture(&mut window, "status menu");
    window.get_by_label("Dropped").click();
    window.run_steps(6);
    until(&mut window, "the shelf", |w| {
        w.query_by_role_and_label(Role::Button, "Dropped").is_some()
    });
    assert_eq!(count(&window, "Dropped"), "1");
    assert_eq!(count(&window, "Unread"), "2");

    // On its page, where a note is written as well.
    window.get_by_role_and_label(Role::Button, "Akira").click();
    window.run_steps(6);
    // Not the shelf of the same name.
    let all: Vec<_> = window
        .get_all_by_role_and_label(Role::Button, "Dropped")
        .collect();
    all.iter()
        .find(|b| b.rect().left() > 300.0)
        .unwrap()
        .click();
    drop(all);
    window.run_steps(4);
    from_menu(&mut window, "On hold");
    window.get_by_label("Note").click();
    window.run_steps(2);
    window.event(eframe::egui::Event::Text("Wait for the anime".into()));
    window.run_steps(6);
    picture(&mut window, "status page");
    window.key_press(Key::Escape);
    window.run_steps(6);
    drop(window);
    let marks = Store::open(&database).unwrap().marks().unwrap();
    let (status, note) = marks.values().next().unwrap();
    assert_eq!(*status, Some(breader::store::Status::OnHold));
    assert_eq!(note, "Wait for the anime");
}

/// Covers say how many chapters are unread, unless that is turned off.
#[test]
fn covers_count_unread_chapters() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let said = |window: &Harness<'_, App>| {
        let by = egui_kittest::kittest::By::new()
            .role(Role::Button)
            .label("Akira");
        let node = window.query_all(by).next();
        node.and_then(|n| n.accesskit_node().description())
    };
    assert_eq!(said(&window).as_deref(), Some("2 unread"));
    picture(&mut window, "badges");
    more(&mut window, "Settings");
    window.run_steps(6);
    window.get_by_role_and_label(Role::Tab, "Library").click();
    window.run_steps(6);
    let toggle = window.get_by_label("Unread count on covers");
    toggle.scroll_to_me();
    toggle.click();
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(6);
    assert_eq!(said(&window), None);
}

/// What was opened is listed by day, and can be taken out of the list.
#[test]
fn the_history_lists_what_was_read() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    {
        let store = Store::open(&database).unwrap();
        let progress = breader::store::Progress {
            title: "Old Book, Chapter 3".into(),
            page: 4,
            pages: 20,
            ..Default::default()
        };
        store.save_progress(r"D:\Manga\old.cbz", &progress).unwrap();
    }
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    window.run_steps(3);
    until(&mut window, "the sidebar", |w| {
        w.query_by_role_and_label(Role::Button, "History").is_some()
    });
    window
        .get_by_role_and_label(Role::Button, "History")
        .click();
    window.run_steps(6);
    picture(&mut window, "history");
    assert!(window.query_by_label("Today").is_some());
    let by = egui_kittest::kittest::By::new()
        .role(Role::ListItem)
        .label("Old Book, Chapter 3");
    let said = window
        .query_all(by)
        .next()
        .and_then(|n| n.accesskit_node().description());
    assert!(said.is_some_and(|s| s.starts_with("Page 5 of 20")));
    window
        .get_by_role_and_label(Role::Button, "Remove Old Book, Chapter 3 from the history")
        .click();
    window.run_steps(6);
    until(&mut window, "an empty history", |w| {
        w.query_by_label("Nothing read yet.").is_some()
    });
}

/// The page of a series says how long the rest takes, at your own pace.
#[test]
fn a_series_says_how_long_the_rest_takes() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    {
        let store = Store::open(&database).unwrap();
        // 10 seconds a page.
        let sitting = breader::store::Sitting {
            started_at: 1,
            time: std::time::Duration::from_secs(1200),
            pages: 120,
        };
        store.save_sitting("elsewhere", &sitting).unwrap();
    }
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window.get_by_role_and_label(Role::Button, "Akira").click();
    window.run_steps(6);
    // 8 pages.
    until(&mut window, "the estimate", |w| {
        w.query_by_label_contains("about 1 min left").is_some()
    });
}

/// A chapter is bookmarked from a right-click, with a note or without.
#[test]
fn a_chapter_is_bookmarked_with_a_note() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window.get_by_role_and_label(Role::Button, "Akira").click();
    window.run_steps(6);
    let said = |window: &Harness<'_, App>| {
        let by = egui_kittest::kittest::By::new()
            .role(Role::Button)
            .label("Volume 1");
        let node = window.query_all(by).next();
        node.and_then(|n| n.accesskit_node().description())
    };
    let marks = || Store::open(&database).unwrap().bookmarks().unwrap();
    let right_click = |window: &mut Harness<'_, App>| {
        window
            .get_by_role_and_label(Role::Button, "Volume 1")
            .click_secondary();
        window.run_steps(4);
    };
    right_click(&mut window);
    from_menu(&mut window, "Bookmark");
    assert_eq!(marks().values().collect::<Vec<_>>(), [""]);
    assert_eq!(said(&window).as_deref(), Some("Bookmarked"));

    right_click(&mut window);
    window.get_by_label("Edit note").click();
    window.run_steps(4);
    window.get_by_label("Bookmark note").click();
    window.run_steps(2);
    window.event(eframe::egui::Event::Text("Good part".into()));
    window.run_steps(4);
    picture(&mut window, "bookmark note");
    window.key_press(Key::Escape);
    window.run_steps(6);
    assert_eq!(marks().values().collect::<Vec<_>>(), ["Good part"]);
    assert_eq!(said(&window).as_deref(), Some("Bookmarked: Good part"));

    right_click(&mut window);
    from_menu(&mut window, "Remove bookmark");
    assert!(marks().is_empty());
    assert_eq!(said(&window), None);
}

/// Chapters of a series can be filtered, and each number shown once.
#[test]
fn chapters_are_filtered_and_shown_once_each() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    {
        let mut store = Store::open(&database).unwrap();
        let chapter = |url: &str, name: &str, n: f64, by: &str| {
            serde_json::from_value(serde_json::json!(
                {"url": url, "name": name, "chapterNumber": n, "scanlator": by}
            ))
            .unwrap()
        };
        let series = breader::online::Series {
            source: "9".into(),
            site: "Gone Site".into(),
            manga: breader::online::Manga(
                serde_json::json!({"url": "/m/1", "title": "Twice Told"}),
            ),
            chapters: vec![
                chapter("/a/2", "Chapter 2", 2.0, "A"),
                chapter("/b/1", "Chapter 1", 1.0, "B"),
                chapter("/a/1", "Chapter 1", 1.0, "A"),
            ],
        };
        store.save_online(&series).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    until(&mut window, "the series", |w| {
        w.query_by_role_and_label(Role::Button, "Twice Told")
            .is_some()
    });
    window
        .get_by_role_and_label(Role::Button, "Twice Told")
        .click();
    window.run_steps(6);
    let shows = |window: &mut Harness<'_, App>, words: &str| {
        until(window, words, |w| w.query_by_label(words).is_some());
    };
    shows(&mut window, "2 of 3 chapters");
    window
        .get_by_role_and_label(Role::Button, "All translators")
        .click();
    window.run_steps(4);
    window.get_by_label("One chapter per number").click();
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(4);
    shows(&mut window, "3 chapters");

    window
        .get_by_role_and_label(Role::Button, "All chapters")
        .click();
    window.run_steps(4);
    window.get_by_label("Downloaded").click();
    window.run_steps(4);
    shows(&mut window, "0 of 3 chapters");
    picture(&mut window, "chapter filter");
    // Another series starts with all of them again.
    window
        .get_by_role_and_label(Role::Button, "Library")
        .click();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::Button, "Twice Told")
        .click();
    window.run_steps(6);
    shows(&mut window, "3 chapters");
}

/// With the setting on, a downloaded chapter read to its end is deleted once it is left, unless
/// bookmarked, and what was read before the setting was on stays.
#[test]
fn read_downloads_are_deleted_when_chosen() {
    use std::io::Write;
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    let files = [1, 2, 3].map(|n| folder.path().join(format!("downloads/s/{n}.cbz")));
    let chapter = |url: &str, name: &str| -> breader::online::Chapter {
        serde_json::from_value(serde_json::json!({"url": url, "name": name})).unwrap()
    };
    let series = breader::online::Series {
        source: "9".into(),
        site: "Gone Site".into(),
        manga: breader::online::Manga(serde_json::json!({"url": "/m/1", "title": "Done"})),
        chapters: vec![
            chapter("/c/3", "Chapter 3"),
            chapter("/c/2", "Chapter 2"),
            chapter("/c/1", "Chapter 1"),
        ],
    };
    let id = |n: usize| series.chapter_id(&series.chapters[3 - n]);
    {
        let mut store = Store::open(&database).unwrap();
        store.save_online(&series).unwrap();
        std::fs::create_dir_all(files[0].parent().unwrap()).unwrap();
        for n in 1..=3 {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&files[n - 1]).unwrap());
            for page in 0..2 {
                zip.start_file(
                    format!("{page}.png"),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
                let mut png = std::io::Cursor::new(Vec::new());
                image::RgbImage::from_pixel(40, 60, image::Rgb(shade(page)))
                    .write_to(&mut png, image::ImageFormat::Png)
                    .unwrap();
                zip.write_all(png.get_ref()).unwrap();
            }
            zip.finish().unwrap();
            let path = format!("downloads/s/{n}.cbz");
            store.save_download(&series.id(), &id(n), &path).unwrap();
        }
        // Read before the setting was on.
        let read = breader::store::Progress {
            finished: true,
            ..Default::default()
        };
        store.save_progress(&id(3), &read).unwrap();
        store.bookmark(&id(2), Some("")).unwrap();
        let settings = Settings {
            look_up: false,
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    more(&mut window, "Settings");
    window.run_steps(6);
    window.get_by_role_and_label(Role::Tab, "Online").click();
    window.run_steps(6);
    let toggle = window.get_by_label("Delete chapters once read");
    toggle.scroll_to_me();
    toggle.click();
    window.run_steps(4);
    window.key_press(Key::Escape);
    window.run_steps(6);
    // The one read before stays, as does the bookmarked one when read.
    until(&mut window, "the series", |w| {
        w.query_by_role_and_label(Role::Button, "Done").is_some()
    });
    window.get_by_role_and_label(Role::Button, "Done").click();
    window.run_steps(6);
    for n in [1, 2] {
        window
            .get_by_role_and_label(Role::Button, &format!("Chapter {n}"))
            .click();
        until_page(&mut window, 0);
        window.key_press(Key::End);
        until_page(&mut window, 1);
        window.run_steps(4);
        assert!(files[n - 1].exists(), "still open");
        window.key_press(Key::Escape);
        window.run_steps(6);
    }
    until(&mut window, "the read chapter to go", |_| {
        !files[0].exists()
    });
    assert!(files[1].exists(), "bookmarked, so kept");
    assert!(files[2].exists(), "read before the setting was on");
    let left = Store::open(&database).unwrap().downloads().unwrap();
    assert_eq!(left.len(), 2);
}

/// Display options kept for a series are its own, and others keep the usual ones.
#[test]
fn reader_settings_are_kept_for_a_series() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    let read = |window: &mut Harness<'_, App>, series: &str| {
        window.get_by_role_and_label(Role::Button, series).click();
        window.run_steps(6);
        window
            .get_by_role_and_label(Role::Button, "Volume 1")
            .click();
        until_page(window, 0);
        window.key_press(Key::D);
        window.run_steps(6);
    };
    let paper = |window: &Harness<'_, App>| {
        let on = window
            .get_by_role_and_label(Role::RadioButton, "Paper")
            .accesskit_node()
            .toggled();
        on == Some(eframe::egui::accesskit::Toggled::True)
    };
    let leave = |window: &mut Harness<'_, App>| {
        for _ in 0..2 {
            window.key_press(Key::Escape);
            window.run_steps(6);
        }
    };
    read(&mut window, "Akira");
    window
        .get_by_role_and_label(Role::Button, "Keep for this series")
        .click();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::RadioButton, "Paper")
        .scroll_to_me();
    window.run_steps(20);
    window
        .get_by_role_and_label(Role::RadioButton, "Paper")
        .click();
    window.run_steps(4);
    picture(&mut window, "kept display options");
    assert!(window.query_by_label("Kept for this series").is_some());
    leave(&mut window);
    let settings = Store::open(&database).unwrap().settings().unwrap();
    assert_eq!(settings.looks.len(), 1);
    let kept = settings.looks.values().next().unwrap();
    assert_eq!(kept.behind, breader::store::Behind::Paper);
    assert_ne!(settings.behind, breader::store::Behind::Paper);
    // The page of the series says so.
    window.get_by_role_and_label(Role::Button, "Akira").click();
    window.run_steps(6);
    let told = "Display options are kept for this series";
    assert!(window.query_by_label(told).is_some());
    window
        .get_by_role_and_label(Role::Button, "Library")
        .click();
    window.run_steps(6);

    read(&mut window, "Berserk");
    assert!(!paper(&window));
    assert!(window.query_by_label("Kept for this series").is_none());
    leave(&mut window);
    read(&mut window, "Akira");
    assert!(paper(&window));
    // Let go of, it reads as the others do.
    window
        .get_by_role_and_label(Role::Button, "Stop keeping")
        .scroll_to_me();
    window.run_steps(20);
    window
        .get_by_role_and_label(Role::Button, "Stop keeping")
        .click();
    window.run_steps(4);
    leave(&mut window);
    let settings = Store::open(&database).unwrap().settings().unwrap();
    assert!(settings.looks.is_empty());
}

/// How pages turn is chosen with the display options.
#[test]
fn the_page_turn_is_chosen() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window
        .get_by_role_and_label(Role::Button, "Berserk")
        .click();
    window.run_steps(6);
    window
        .get_by_role_and_label(Role::Button, "Volume 1")
        .click();
    until_page(&mut window, 0);
    window.key_press(Key::D);
    window.run_steps(6);
    let fade = window.get_by_role_and_label(Role::RadioButton, "Fade");
    fade.scroll_to_me();
    window.run_steps(40);
    window
        .get_by_role_and_label(Role::RadioButton, "Fade")
        .hover();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::RadioButton, "Fade")
        .click();
    window.run_steps(4);
    picture(&mut window, "page turn");
    window.key_press(Key::D);
    window.run_steps(4);
    // Turned, the next pages fade in.
    window.key_press(Key::Space);
    window.run_steps(2);
    until_page(&mut window, 1);
    for _ in 0..2 {
        window.key_press(Key::Escape);
        window.run_steps(6);
    }
    let settings = Store::open(&database).unwrap().settings().unwrap();
    assert_eq!(settings.turn, breader::store::Turn::Fade);
}

/// The queue can be paused, which is remembered, and its series dragged into another order.
#[test]
fn the_queue_is_paused_and_put_in_order() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    {
        let mut store = Store::open(&database).unwrap();
        for (url, title, count) in [("/m/1", "First Manga", 2), ("/m/2", "Second Manga", 1)] {
            let chapters = (1..=count)
                .map(|n| {
                    let chapter = serde_json::json!({"url": format!("{url}/{n}"), "name": format!("Chapter {n}")});
                    serde_json::from_value(chapter).unwrap()
                })
                .collect();
            // From a site that is not installed, so it fails once it is tried.
            let series = breader::online::Series {
                source: "9".into(),
                site: "Gone Site".into(),
                manga: breader::online::Manga(serde_json::json!({"url": url, "title": title})),
                chapters,
            };
            store.save_online(&series).unwrap();
            let ids: Vec<String> = series
                .chapters
                .iter()
                .map(|c| series.chapter_id(c))
                .collect();
            store.want(&series.id(), &ids).unwrap();
        }
        let settings = Settings {
            look_up: false,
            downloads_paused: true,
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    until(&mut window, "the bar", |w| {
        w.query_by_role_and_label(Role::Button, "More").is_some()
    });
    more(&mut window, "Downloads");
    until(&mut window, "the queue", |w| {
        w.query_by_label("Second Manga").is_some()
    });
    assert!(
        window
            .query_by_role_and_label(Role::Button, "Resume")
            .is_some()
    );
    let top = |w: &Harness<'_, App>, name: &str| w.get_by_label(name).rect().top();
    assert!(top(&window, "First Manga") < top(&window, "Second Manga"));

    // Dragged onto the first, the second goes first.
    let handle = window
        .get_by_role_and_label(Role::Button, "Move Second Manga")
        .rect()
        .center();
    let target = window.get_by_label("First Manga").rect().center();
    window.drag_at(handle);
    window.run_steps(2);
    window.hover_at(target);
    window.run_steps(2);
    window.drop_at(target);
    window.run_steps(6);
    picture(&mut window, "queue moved");
    assert!(top(&window, "Second Manga") < top(&window, "First Manga"));

    window.get_by_role_and_label(Role::Button, "Resume").click();
    window.run_steps(4);
    until(&mut window, "the queue to go on", |w| {
        w.query_by_role_and_label(Role::Button, "Pause").is_some()
    });
    let settings = Store::open(&database).unwrap().settings().unwrap();
    assert!(!settings.downloads_paused);
}

/// Downloading on a metered network, and how fast, are chosen in the settings.
#[test]
fn download_limits_are_set() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    window
        .get_by_role_and_label(Role::Button, "Settings")
        .click();
    window.run_steps(6);
    window.get_by_role_and_label(Role::Tab, "Online").click();
    window.run_steps(6);
    let toggle = window.get_by_label("Download only on unmetered networks");
    toggle.scroll_to_me();
    window.run_steps(20);
    window
        .get_by_label("Download only on unmetered networks")
        .click();
    window.run_steps(4);
    let cap = window.get_by_role_and_label(Role::RadioButton, "1 MB/s");
    cap.scroll_to_me();
    window.run_steps(20);
    window
        .get_by_role_and_label(Role::RadioButton, "1 MB/s")
        .click();
    window.run_steps(4);
    picture(&mut window, "download limits");
    window.key_press(Key::Escape);
    window.run_steps(6);
    let settings = Store::open(&database).unwrap().settings().unwrap();
    assert!(settings.unmetered_only);
    assert_eq!(settings.speed_cap, 1024);
}

/// New chapters are looked for on a schedule, chosen in the settings, and a time missed while
/// the app was shut counts once it starts.
#[test]
fn new_chapters_are_looked_for_on_schedule() {
    use breader::schedule::Schedule;
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    {
        let store = Store::open(&database).unwrap();
        let settings = Settings {
            look_up: false,
            chapter_schedule: Schedule::Every(12),
            last_looked: 1,
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    until(&mut window, "looking at the start", |_| {
        let settings = Store::open(&database).unwrap().settings().unwrap();
        settings.last_looked > 1
    });

    window
        .get_by_role_and_label(Role::Button, "Settings")
        .click();
    window.run_steps(6);
    window.get_by_role_and_label(Role::Tab, "Library").click();
    window.run_steps(6);
    let daily = window.get_by_role_and_label(Role::RadioButton, "At a set time");
    daily.scroll_to_me();
    window.run_steps(20);
    window
        .get_by_role_and_label(Role::RadioButton, "At a set time")
        .click();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::TextInput, "Time of day")
        .click();
    window.run_steps(2);
    select_all(&mut window);
    window.event(eframe::egui::Event::Text("08:30".into()));
    window.run_steps(4);
    picture(&mut window, "update schedule");
    window.key_press(Key::Escape);
    window.run_steps(6);
    let settings = Store::open(&database).unwrap().settings().unwrap();
    assert_eq!(settings.chapter_schedule, Schedule::Daily(8 * 60 + 30));
}

/// Chapters that came after the first ones of their series are listed by day.
#[test]
fn updates_are_listed_by_day() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    {
        let mut store = Store::open(&database).unwrap();
        let chapters = (1..=3)
            .map(|n| {
                let chapter =
                    serde_json::json!({"url": format!("/m/{n}"), "name": format!("Chapter {n}")});
                serde_json::from_value(chapter).unwrap()
            })
            .collect();
        let series = breader::online::Series {
            source: "9".into(),
            site: "Gone Site".into(),
            manga: breader::online::Manga(serde_json::json!({"url": "/m", "title": "Some Manga"})),
            chapters,
        };
        store.save_online(&series).unwrap();
        let settings = Settings {
            look_up: false,
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
        // The first two came ten days ago, the last a minute ago.
        let db = rusqlite::Connection::open(&database).unwrap();
        db.execute(
            "UPDATE chapters SET added_at = unixepoch() - 864000 WHERE place < 2",
            [],
        )
        .unwrap();
        db.execute(
            "UPDATE chapters SET added_at = unixepoch() - 60 WHERE place = 2",
            [],
        )
        .unwrap();
    }
    let mut window = window(folder.path(), None, SIZE);
    window.run_steps(3);
    until(&mut window, "the sidebar", |w| {
        w.query_by_role_and_label(Role::Button, "Updates").is_some()
    });
    let count = window
        .get_by_role_and_label(Role::Button, "Updates")
        .accesskit_node()
        .description();
    assert_eq!(count.as_deref(), Some("1"));
    window
        .get_by_role_and_label(Role::Button, "Updates")
        .click();
    window.run_steps(6);
    picture(&mut window, "updates");
    assert!(window.query_by_label("Today").is_some());
    let row = window.get_by_role_and_label(Role::Button, "Some Manga");
    let under = row.accesskit_node().description();
    assert_eq!(under.as_deref(), Some("Chapter 3, New"));
    assert!(window.query_by_label_contains("Chapter 1").is_none());
}

/// A category can ask for new chapters of its series to be downloaded.
#[test]
fn a_category_downloads_new_chapters() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("reader.db");
    let root = small_library(folder.path());
    let mut window = window(folder.path(), None, SIZE);
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Chobits");
    window
        .get_by_role_and_label(Role::Button, "Categories")
        .click();
    window.run_steps(4);
    window
        .get_by_role_and_label(Role::Button, "New category")
        .click();
    window.run_steps(6);
    let field = window
        .get_all_by_role(Role::TextInput)
        .next()
        .unwrap()
        .rect()
        .center();
    click(&mut window, field.x, field.y);
    window.run_steps(2);
    window.event(eframe::egui::Event::Text("Following".into()));
    window.run_steps(2);
    window
        .get_by_role_and_label(Role::Button, "Download new chapters by themselves")
        .click();
    window.run_steps(4);
    picture(&mut window, "category downloads");
    window
        .get_by_role_and_label(Role::Button, "Save category")
        .click();
    window.run_steps(6);
    let settings = Store::open(&database).unwrap().settings().unwrap();
    let category = &settings.categories[0];
    assert_eq!(category.name, "Following");
    assert!(category.auto_download);
}

/// A source's own filters narrow what it finds.
#[test]
fn a_source_is_searched_with_its_filters() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Some Site", "version": "1.6.2", "code": 1, "key": "ab",
        "icon": "", "adult": false, "sources": [{"id": "7", "name": "Some Site", "lang": "en"}],
    }]});
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    let place = folder.path().to_owned();
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let files = place.clone();
            let online = Online::with(place, move |_| Ok(std::sync::Arc::new(Site(files.clone()))))
                .asking(Box::new(|_| anyhow::bail!("offline")));
            App::with(cc, &database, None, online)
        });
    window.run_steps(3);
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(6);
    };
    for name in ["Online", "Some Site", "Filters", "Comedy"] {
        press(&mut window, name);
    }
    picture(&mut window, "source filters");
    press(&mut window, "Search with these filters");
    until(&mut window, "what the filters found", |w| {
        w.query_by_role_and_label(Role::Button, "Manga 7").is_some()
    });
    let sent: serde_json::Value =
        serde_json::from_slice(&std::fs::read(folder.path().join("searched.json")).unwrap())
            .unwrap();
    assert_eq!(sent[1]["filters"][0]["state"], 1);
    assert_eq!(sent[0]["state"], 0);
}

/// Sources with the same series under other titles, with a chapter more than A.
struct Two;

impl Answers for Two {
    fn call(
        &self,
        what: &str,
        with: serde_json::Value,
        _: &dyn Fn() -> bool,
    ) -> anyhow::Result<serde_json::Value> {
        use serde_json::json;
        let source = with["source"].as_str().unwrap_or_default().to_owned();
        Ok(match what {
            "load" => {
                let jar = with["jar"].as_str().unwrap();
                let name = ["A", "B", "C", "D"]
                    .into_iter()
                    .find(|n| jar.ends_with(&format!("{n}-1.jar")))
                    .unwrap();
                json!([{"id": name, "name": name, "lang": "en"}])
            }
            "search" => {
                let title = match &source[..] {
                    "B" => "Some Manga (B)",
                    "D" => "Some Manga 2",
                    _ => "Some Manga",
                };
                json!({"mangas": [{"url": format!("/{source}/m"), "title": title}]})
            }
            "update" => {
                let count = if source == "A" { 3 } else { 4 };
                let chapter = |n: usize| {
                    json!({"url": format!("/{source}/c/{n}"), "name": format!("Chapter {n}"),
                           "chapterNumber": n})
                };
                json!({"manga": with["manga"], "chapters": (1..=count).map(chapter).collect::<Vec<_>>()})
            }
            _ => json!([]),
        })
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn two_sources(folder: &Path) -> (breader::online::Series, Harness<'static, App>) {
    let installed = ["A", "B", "C", "D"].map(|name| {
        serde_json::json!({
            "package": name, "name": name, "version": "1", "code": 1, "key": "ab", "icon": "",
            "adult": false, "sources": [{"id": name, "name": name, "lang": "en"}],
        })
    });
    let list = serde_json::json!({ "installed": installed });
    std::fs::write(folder.join("online.json"), list.to_string()).unwrap();
    let database = folder.join("reader.db");
    let chapters = (1..=3)
        .map(|n| {
            let chapter = serde_json::json!({"url": format!("/A/c/{n}"), "name": format!("Chapter {n}"), "chapterNumber": n});
            serde_json::from_value(chapter).unwrap()
        })
        .collect();
    let old = breader::online::Series {
        source: "A".into(),
        site: "A".into(),
        manga: breader::online::Manga(serde_json::json!({"url": "/A/m", "title": "Some Manga"})),
        chapters,
    };
    {
        let mut store = Store::open(&database).unwrap();
        store.save_online(&old).unwrap();
        let read = breader::store::Progress {
            finished: true,
            ..Default::default()
        };
        store
            .save_progress(&old.chapter_id(&old.chapters[1]), &read)
            .unwrap();
        store.set_note(&old.id(), "keep this").unwrap();
        let mut shelf = breader::store::Category {
            name: "Shelf".into(),
            ..Default::default()
        };
        shelf.picked.insert(old.id());
        let settings = Settings {
            look_up: false,
            categories: vec![shelf],
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
    }
    let place = folder.to_owned();
    let window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let online = Online::with(place, |_| Ok(std::sync::Arc::new(Two)))
                .asking(Box::new(|_| anyhow::bail!("offline")));
            App::with(cc, &database, None, online)
        });
    (old, window)
}

/// After a move, what the new source has of the series is in the library, with what was read.
fn moved(database: &Path, old: &breader::online::Series, source: &str) {
    let store = Store::open(database).unwrap();
    assert!(
        store.online_series(&old.id()).unwrap().is_none(),
        "the old one is gone"
    );
    let new = breader::online::Series {
        source: source.into(),
        manga: breader::online::Manga(serde_json::json!({"url": format!("/{source}/m")})),
        ..old.clone()
    };
    let new = store
        .online_series(&new.id())
        .unwrap()
        .expect("the new one is there");
    assert_eq!(new.chapters.len(), 4);
    let progress = store.online_progress().unwrap();
    let id = |n: usize| {
        let url = format!("/{source}/c/{n}");
        let chapter = new.chapters.iter().find(|c| c.url() == url).unwrap();
        new.chapter_id(chapter)
    };
    assert!(progress[&id(2)].0.finished, "chapter 2 is still read");
    assert!(!progress.contains_key(&id(3)));
    assert_eq!(
        store.marks().unwrap()[&new.id().to_lowercase()].1,
        "keep this"
    );
    let picked = &store.settings().unwrap().categories[0].picked;
    assert!(
        picked.contains(&new.id()) && !picked.contains(&old.id()),
        "{picked:?}"
    );
}

#[test]
fn a_series_is_moved_to_another_source() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let (old, mut window) = two_sources(folder.path());
    window.run_steps(3);
    let press = |window: &mut Harness<'_, App>, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(Role::Button, name).is_some()
        });
        window.get_by_role_and_label(Role::Button, name).click();
        window.run_steps(6);
    };
    press(&mut window, "Some Manga");
    press(&mut window, "Move to another source");
    picture(&mut window, "move series");
    press(&mut window, "Some Manga (B)");
    let database = folder.path().join("reader.db");
    until(&mut window, "the move", |_| {
        let store = Store::open(&database).unwrap();
        store.online_series(&old.id()).unwrap().is_none()
    });
    moved(&database, &old, "B");
}

#[test]
fn several_series_are_moved_to_a_source() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let (old, mut window) = two_sources(folder.path());
    window.run_steps(3);
    let move_to = |window: &mut Harness<'_, App>, source: &str| {
        until(window, "the series", |w| {
            w.query_by_role_and_label(Role::Button, "Some Manga")
                .is_some()
        });
        window
            .get_by_role_and_label(Role::CheckBox, "Select Some Manga")
            .click();
        window.run_steps(4);
        // With room enough, it is in the bar itself.
        if window.query_by_label("Move to a source").is_none() {
            window.get_by_role_and_label(Role::Button, "More").click();
            window.run_steps(4);
        }
        window.get_by_label("Move to a source").click();
        window.run_steps(4);
        picture(window, "move several");
        window.get_by_label(source).click();
        window.run_steps(4);
    };
    let database = folder.path().join("reader.db");
    // D has it only under another title: that is no reason to swap it.
    move_to(&mut window, "D");
    // The fake answers at once; what is said is only painted.
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(50));
        window.run_steps(1);
    }
    picture(&mut window, "move nothing");
    let store = Store::open(&database).unwrap();
    assert!(store.online_series(&old.id()).unwrap().is_some());
    drop(store);
    move_to(&mut window, "C");
    until(&mut window, "the move", |_| {
        let store = Store::open(&database).unwrap();
        store.online_series(&old.id()).unwrap().is_none()
    });
    moved(&database, &old, "C");
}

/// Selects everything.
fn select_all(window: &mut Harness<'_, App>) {
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.run_steps(4);
}

#[test]
fn several_chapters_are_read_and_downloaded_at_once() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let list = serde_json::json!({"installed": [{
        "package": "a.b", "name": "Some Site", "version": "1.6.2", "code": 1, "key": "ab",
        "icon": "", "adult": false, "sources": [{"id": "7", "name": "Some Site", "lang": "en"}],
    }]});
    std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
    let database = folder.path().join("reader.db");
    let place = folder.path().to_owned();
    let mut window = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(move |cc| {
            let files = place.clone();
            let online = Online::with(place, move |_| Ok(std::sync::Arc::new(Site(files.clone()))))
                .asking(Box::new(|_| anyhow::bail!("offline")));
            App::with(cc, &database, None, online)
        });
    window.run_steps(3);
    let press = |window: &mut Harness<'_, App>, role: Role, name: &str| {
        until(window, name, |w| {
            w.query_by_role_and_label(role, name).is_some()
        });
        window.get_by_role_and_label(role, name).click();
        window.run_steps(6);
    };
    for name in ["Online", "Some Site", "Manga 1", "Add to library"] {
        press(&mut window, Role::Button, name);
    }
    press(&mut window, Role::CheckBox, "Select Chapter 3");
    click_with(&mut window, "Chapter 1", Modifiers::SHIFT);
    assert!(window.query_by_label("3 selected").is_some());
    press(&mut window, Role::Button, "Chapter 1");
    assert!(window.query_by_label("2 selected").is_some());
    picture(&mut window, "select chapters");
    let downloads = |w: &Harness<'_, App>| {
        let there = |n: &usize| {
            let name = format!("Chapter {n} is downloaded");
            w.query_by_role_and_label(Role::Button, &name).is_some()
        };
        (1..=3).filter(there).count()
    };
    let bar = window.get_by_label("2 selected").rect().center().y;
    let in_bar = |w: &mut Harness<'_, App>, name: &str| {
        // The button for the whole series has the same name.
        let all: Vec<_> = w.get_all_by_role_and_label(Role::Button, name).collect();
        let one = all
            .iter()
            .find(|b| (b.rect().center().y - bar).abs() < 20.0);
        one.unwrap().click();
        drop(all);
        w.run_steps(6);
    };
    in_bar(&mut window, "Download");
    until(&mut window, "two files", |w| downloads(w) == 2);

    select_all(&mut window);
    in_bar(&mut window, "Mark as read");
    until(&mut window, "all to be read", |w| {
        w.query_all_by_label("3 selected").next().is_none()
    });
    select_all(&mut window);
    in_bar(&mut window, "Delete downloads");
    picture(&mut window, "select delete");
    press(&mut window, Role::Button, "Delete 2 downloads");
    until(&mut window, "no files", |w| downloads(w) == 0);

    // Esc forgets what is selected before it goes back.
    select_all(&mut window);
    window.key_press(Key::Escape);
    window.run_steps(4);
    assert!(window.query_by_label("3 selected").is_none());
    press(&mut window, Role::Button, "Some Site");
    press(&mut window, Role::Button, "Sources");
    press(&mut window, Role::Button, "Library");
    press(&mut window, Role::CheckBox, "Select Manga 1");
    press(&mut window, Role::Button, "Remove");
    picture(&mut window, "select remove");
    press(
        &mut window,
        Role::Button,
        "Remove 1 online series from the library",
    );
    until(&mut window, "an empty library", |w| {
        w.query_by_label("Manga 1").is_none()
    });
}

#[test]
fn several_volumes_are_marked_in_a_small_window() {
    let _one = one_at_a_time();
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Manga");
    std::fs::create_dir_all(root.join("Akira")).unwrap();
    for n in 1..=5 {
        book(&root.join("Akira"), &format!("Volume {n}"), &[PAGE; 2]);
    }
    let mut window = window(folder.path(), None, vec2(720.0, 620.0));
    window.state_mut().add_folder(&root);
    until_covers(&mut window, "Akira");
    window.get_by_role_and_label(Role::Button, "Akira").click();
    window.run_steps(6);
    select_all(&mut window);
    window.run_steps(4);
    assert!(window.query_by_label("5 selected").is_some());
    picture(&mut window, "select small");
    window
        .get_by_role_and_label(Role::Button, "Mark as read")
        .click();
    until(&mut window, "all to be read", |w| {
        w.query_by_label("5 of 5 read, 10 pages in all").is_some()
    });
}
