//! The real browser window, with a site on this PC that checks its visitors.
#![cfg(windows)]

use manga_reader::online::browser::{Session, Visit};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_manga-reader");
/// The script stands for the user, who takes a moment.
const CHECK: &str = "<title>Check</title><body style='font:24px sans-serif;padding:40px'>\
    <h1>Are you human?</h1><p>This is a stand-in for a site's check.</p>\
    <script>setTimeout(() => location = '/passed', 900)</script>";
const SLOW: &str = "<body style='font:24px sans-serif;padding:40px'><h1>Are you human?</h1>\
    <p>This is a stand-in for a site's check.</p><p><input type=checkbox> I am human</p>";

/// Path, cookies and user agent of each request.
type Requests = Arc<Mutex<Vec<(String, String, String)>>>;

fn answer(mut stream: TcpStream, requests: &Requests) -> std::io::Result<()> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    let first = lines.next().unwrap_or_else(|| Ok(String::new()))?;
    let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
    let (mut cookies, mut agent) = (String::new(), String::new());
    for line in lines {
        let line = line?;
        match line.split_once(": ") {
            Some((name, text)) if name.eq_ignore_ascii_case("cookie") => cookies = text.into(),
            Some((name, text)) if name.eq_ignore_ascii_case("user-agent") => agent = text.into(),
            Some(_) => {}
            None => break,
        }
    }
    let count = {
        let mut all = requests.lock().unwrap();
        all.push((path.clone(), cookies.clone(), agent));
        all.len()
    };
    let passed = cookies.contains("cf_clearance=");
    let (head, body) = match &path[..] {
        "/passed" => (
            format!(
                "302 Found\r\nLocation: /\r\nSet-Cookie: cf_clearance=n{count}; Path=/; \
                 Max-Age=600; HttpOnly; Secure; SameSite=None; Partitioned"
            ),
            "",
        ),
        "/" if passed => (
            "200 OK\r\nSet-Cookie: late=1; Path=/".to_owned(),
            "<h1>Manga</h1>",
        ),
        "/" => ("403 Forbidden".to_owned(), CHECK),
        "/slow" => ("403 Forbidden".to_owned(), SLOW),
        _ => ("404 Not Found".to_owned(), ""),
    };
    write!(
        stream,
        "HTTP/1.1 {head}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

fn site() -> (String, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    // Browsers take secure cookies from this name without https.
    let url = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    let requests = Requests::default();
    let seen = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || answer(stream, &seen));
        }
    });
    (url, requests)
}

fn open(url: String, folder: PathBuf) -> Session {
    let start = Instant::now();
    let visit = Visit {
        url,
        folder,
        stay: false,
    };
    let session = visit.open(Path::new(PROGRAM), &|| {
        start.elapsed() > Duration::from_secs(90)
    });
    session.unwrap()
}

fn pass(session: &Session) -> &str {
    let mut all = session.cookies.iter();
    let pass = all.find(|c| c.starts_with("cf_clearance="));
    pass.unwrap_or_else(|| panic!("no pass in {:?}", session.cookies))
}

#[test]
fn a_passed_check_comes_back_as_a_session() {
    let folder = tempfile::tempdir().unwrap();
    let browser = folder.path().join("漫画 é/browser");
    let (url, requests) = site();
    let first = open(url.clone() + "/", browser.clone());
    let pass_line = pass(&first);
    assert!(pass_line.contains("; HttpOnly"), "{pass_line}");
    assert!(pass_line.contains("; Max-Age="), "{pass_line}");
    let late = first.cookies.iter().any(|c| c.starts_with("late=1"));
    assert!(late, "the page after the check counts too");
    let seen = std::mem::take(&mut *requests.lock().unwrap());
    assert!(!first.agent.is_empty());
    assert!(seen.iter().all(|(.., agent)| *agent == first.agent));

    // The site has turned the old pass down by the time it asks again.
    let second = open(url + "/", browser);
    assert_ne!(pass(&first), pass(&second));
    let seen = requests.lock().unwrap();
    assert!(!seen[0].1.contains("cf_clearance"), "{}", seen[0].1);
    assert!(
        seen[0].1.contains("late=1"),
        "the rest is kept: {}",
        seen[0].1
    );
}

#[test]
fn the_window_closes_with_the_app() {
    let folder = tempfile::tempdir().unwrap();
    let (url, requests) = site();
    let visit = Visit {
        url: url + "/slow",
        folder: folder.path().join("browser"),
        stay: false,
    };
    let start = Instant::now();
    let there = || !requests.lock().unwrap().is_empty();
    let shown = Mutex::new(None);
    let stop = || {
        if there() && shown.lock().unwrap().is_none() {
            std::thread::sleep(Duration::from_secs(3));
            picture();
            *shown.lock().unwrap() = Some(());
        }
        there() || start.elapsed() > Duration::from_secs(90)
    };
    let error = visit.open(Path::new(PROGRAM), &stop).unwrap_err();
    assert_eq!(error.to_string(), "Cancelled");
    assert!(there(), "the site was never opened");
}

/// Keeps what is on the screen, for people to look at.
fn picture() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("screens");
    std::fs::create_dir_all(&folder).unwrap();
    let script = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
        $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
        $p = New-Object System.Drawing.Bitmap $b.Width, $b.Height; \
        [System.Drawing.Graphics]::FromImage($p).CopyFromScreen(0, 0, 0, 0, $p.Size); \
        $p.Save($env:PICTURE)";
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .env("PICTURE", folder.join("site-check.png"))
        .status();
}
