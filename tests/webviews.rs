//! The hidden browser of the extensions, driven the way the runner drives it, with sites on this PC.
#![cfg(windows)]

use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_breader");

/// What a site was asked: path, method, headers (names in lower case) and body.
#[derive(Clone, Debug)]
pub struct Asked {
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

/// An answer of the site: the head lines after the status, and the body.
#[derive(Clone)]
pub struct Page {
    pub status: &'static str,
    pub head: Vec<String>,
    pub body: Vec<u8>,
}

pub fn html(body: &str) -> Page {
    Page {
        status: "200 OK",
        head: vec!["Content-Type: text/html; charset=utf-8".into()],
        body: body.as_bytes().to_vec(),
    }
}

/// A site on this PC, with a page for each path, that notes every request.
pub struct Site {
    pub port: u16,
    pub asked: Arc<Mutex<Vec<Asked>>>,
    pub pages: Arc<Mutex<HashMap<String, Page>>>,
}

impl Site {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let pages: Arc<Mutex<HashMap<String, Page>>> = Arc::default();
        let (a, p) = (asked.clone(), pages.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let (a, p) = (a.clone(), p.clone());
                std::thread::spawn(move || {
                    let _ = serve(stream, &a, &p);
                });
            }
        });
        Self { port, asked, pages }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub fn page(&self, path: &str, page: Page) {
        self.pages.lock().unwrap().insert(path.into(), page);
    }

    pub fn was_asked(&self, path: &str) -> Option<Asked> {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .find(|a| a.path == path)
            .cloned()
    }
}

fn serve(
    mut stream: TcpStream,
    asked: &Mutex<Vec<Asked>>,
    pages: &Mutex<HashMap<String, Page>>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut first = String::new();
        if reader.read_line(&mut first)? == 0 || first.trim().is_empty() {
            return Ok(());
        }
        let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let line = line.trim_end();
            let Some((name, value)) = line.split_once(": ") else {
                break;
            };
            headers.insert(name.to_ascii_lowercase(), value.to_owned());
        }
        let length = headers
            .get("content-length")
            .and_then(|l| l.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let body = String::from_utf8_lossy(&body).into_owned();
        asked.lock().unwrap().push(Asked {
            path: path.clone(),
            headers,
            body,
        });
        let page = pages.lock().unwrap().get(&path).cloned().unwrap_or(Page {
            status: "404 Not Found",
            head: vec![],
            body: b"missing".to_vec(),
        });
        let mut head = format!(
            "HTTP/1.1 {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n",
            page.status,
            page.body.len()
        );
        for line in &page.head {
            head += line;
            head += "\r\n";
        }
        head += "\r\n";
        stream.write_all(head.as_bytes())?;
        stream.write_all(&page.body)?;
        stream.flush()?;
    }
}

/// How the stand-in runner answers a `request` or `call` event: with the `answer` line's
/// `response` or `value`, or not at all.
pub type Answerer = Box<dyn Fn(&Value) -> Option<Value>>;

/// The hidden browser, with its events as they come.
pub struct Browser {
    pub child: Child,
    input: Option<ChildStdin>,
    pub events: Receiver<Value>,
    /// Every request and call seen, in order.
    pub seen: Vec<Value>,
    pub answer: Answerer,
    _folder: tempfile::TempDir,
}

impl Browser {
    pub fn start() -> Self {
        let folder = tempfile::tempdir().unwrap();
        Self::start_in(folder)
    }

    pub fn start_in(folder: tempfile::TempDir) -> Self {
        let mut child = Command::new(PROGRAM)
            .arg("--webviews")
            .arg(folder.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = child.stdout.take().unwrap();
        let (send, events) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { return };
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    panic!("not JSON: {line}");
                };
                if send.send(event).is_err() {
                    return;
                }
            }
        });
        Self {
            child,
            input,
            events,
            seen: Vec::new(),
            // Like an extension that lets every request go ahead.
            answer: Box::new(|_| Some(Value::Null)),
            _folder: folder,
        }
    }

    pub fn send(&mut self, line: Value) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{line}").unwrap();
        input.flush().unwrap();
    }

    /// The next event within `left`, after answering it if it asks.
    fn next(&mut self, left: Duration) -> Option<Value> {
        let event = self.events.recv_timeout(left).ok()?;
        if event["wvEvent"] == "request" || event["wvEvent"] == "call" {
            self.seen.push(event.clone());
            if let Some(answer) = (self.answer)(&event) {
                let key = if event["wvEvent"] == "request" {
                    "response"
                } else {
                    "value"
                };
                let line =
                    json!({"wv": "answer", "view": event["view"], "id": event["id"], key: answer});
                self.send(line);
            }
        }
        Some(event)
    }

    /// The first event that `matches`, passing over others.
    pub fn wait(&mut self, matches: impl Fn(&Value) -> bool, secs: u64) -> Value {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut passed = Vec::new();
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.next(left) {
                Some(event) if matches(&event) => return event,
                Some(event) => passed.push(event),
                None => panic!("no such event in {secs} s, only {passed:#?}"),
            }
        }
    }

    /// Whether an event that `matches` comes within `secs`.
    pub fn comes(&mut self, matches: impl Fn(&Value) -> bool, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.next(left) {
                Some(event) if matches(&event) => return true,
                Some(_) => {}
                None => return false,
            }
        }
    }

    /// Answers what comes until `done`, for at most `secs`. Says whether `done` happened.
    pub fn serve_until(&mut self, mut done: impl FnMut() -> bool, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if done() {
                return true;
            }
            self.next(Duration::from_millis(50));
        }
        done()
    }

    /// Makes web view `view` and waits for its first page to finish.
    pub fn open(&mut self, view: i64, url: &str) {
        self.send(json!({"wv": "create", "view": view, "width": 800, "height": 600}));
        self.send(json!({"wv": "load", "view": view, "url": url, "headers": {}}));
        self.wait(|e| is(e, "pageFinished", view), 30);
    }

    /// What a script gives, as JSON text.
    pub fn eval(&mut self, view: i64, script: &str) -> String {
        static NEXT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1000);
        let cb = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.send(json!({"wv": "eval", "view": view, "script": script, "cb": cb}));
        let event = self.wait(|e| e["wvEvent"] == "eval" && e["cb"] == cb, 20);
        event["value"].as_str().unwrap_or_default().to_owned()
    }

    /// Waits until a script gives `want`.
    pub fn eval_until(&mut self, view: i64, script: &str, want: &str, secs: u64) {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let got = self.eval(view, script);
            if got == want {
                return;
            }
            assert!(Instant::now() < end, "{script} gave {got}, not {want}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn close_input(&mut self) {
        self.input = None;
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn is(event: &Value, what: &str, view: i64) -> bool {
    event["wvEvent"] == what && event["view"] == view
}

/// The windows of a program that can be seen.
fn visible_windows(process: u32) -> Vec<isize> {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };
    struct Look {
        process: u32,
        found: Vec<isize>,
    }
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` is the `Look` below, alive for the whole of `EnumWindows`.
        let look = unsafe { &mut *(data as *mut Look) };
        let mut owner = 0;
        // SAFETY: `hwnd` comes from EnumWindows.
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
        // SAFETY: as above.
        if owner == look.process && unsafe { IsWindowVisible(hwnd) } != 0 {
            look.found.push(hwnd as isize);
        }
        1
    }
    let mut look = Look {
        process,
        found: Vec::new(),
    };
    // SAFETY: `each` only reads windows and writes to `look`.
    unsafe { EnumWindows(Some(each), &mut look as *mut Look as LPARAM) };
    look.found
}

/// The class and title of a window, to say which it is.
fn describe(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW};
    let (mut class, mut title) = ([0u16; 256], [0u16; 256]);
    // SAFETY: Both buffers are as long as said.
    let (c, t) = unsafe {
        (
            GetClassNameW(hwnd as _, class.as_mut_ptr(), 256),
            GetWindowTextW(hwnd as _, title.as_mut_ptr(), 256),
        )
    };
    let text = |b: &[u16], n: i32| String::from_utf16_lossy(&b[..n.max(0) as usize]);
    format!("{} \"{}\"", text(&class, c), text(&title, t))
}

/// Windows a person could see. winit's own message window counts as visible, but has no size and
/// lets everything through.
fn seen_windows(process: u32) -> Vec<isize> {
    let winit = |hwnd: &isize| describe(*hwnd).starts_with("Winit Thread Event Target ");
    visible_windows(process)
        .into_iter()
        .filter(|h| !winit(h))
        .collect()
}

fn close_window(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    // SAFETY: Posting a message to a window that may be gone does no harm.
    unsafe { PostMessageW(hwnd as _, WM_CLOSE, 0, 0) };
}

fn wait_for(mut what: impl FnMut() -> bool, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn a_page_loads_hidden() {
    let site = Site::new();
    site.page("/a", html("<title>A</title><p>a"));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/a"), "headers": {}}));
    let started = browser.wait(|e| is(e, "pageStarted", 1), 30);
    assert_eq!(started["url"], site.url("/a"));
    let finished = browser.wait(|e| is(e, "pageFinished", 1), 30);
    assert_eq!(finished["url"], site.url("/a"));
    browser.send(json!({"wv": "eval", "view": 1, "script": "document.title", "cb": 5}));
    let answer = browser.wait(|e| e["wvEvent"] == "eval", 20);
    assert_eq!(
        answer,
        json!({"wvEvent": "eval", "view": 1, "cb": 5, "value": "\"A\""})
    );
    let seen: Vec<String> = seen_windows(browser.child.id())
        .into_iter()
        .map(describe)
        .collect();
    assert_eq!(seen, Vec::<String>::new());
}

#[test]
fn html_loads_with_its_base() {
    let site = Site::new();
    let mut browser = Browser::start();
    let base = site.url("/base");
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    let page = "<title>H</title><script>console.log('hi')</script>";
    browser.send(json!({"wv": "loadHtml", "view": 1, "baseUrl": base, "html": page}));
    let finished = browser.wait(|e| is(e, "pageFinished", 1), 30);
    assert_eq!(finished["url"], base);
    assert_eq!(browser.eval(1, "location.href"), json!(base).to_string());
    assert!(site.was_asked("/base").is_none());
}

#[test]
fn console_messages_are_told() {
    let site = Site::new();
    site.page("/c", html("<script>console.log('hi', 2)</script>"));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/c"), "headers": {}}));
    let said = browser.wait(|e| is(e, "console", 1), 30);
    assert_eq!(said["message"], "hi 2");
    assert_eq!(said["level"], "log");
}

#[test]
fn a_shown_view_is_seen_and_closing_it_says_so() {
    let site = Site::new();
    site.page("/a", html("<title>A</title>"));
    let mut browser = Browser::start();
    browser.open(1, &site.url("/a"));
    let process = browser.child.id();
    browser.send(json!({"wv": "present", "view": 1}));
    assert!(wait_for(|| seen_windows(process).len() == 1, 10));
    close_window(seen_windows(process)[0]);
    browser.wait(|e| is(e, "presentClosed", 1), 10);
    assert!(wait_for(|| seen_windows(process).is_empty(), 10));
    browser.send(json!({"wv": "present", "view": 1}));
    assert!(wait_for(|| seen_windows(process).len() == 1, 10));
    browser.send(json!({"wv": "unpresent", "view": 1}));
    assert!(wait_for(|| seen_windows(process).is_empty(), 10));
    assert!(!browser.comes(|e| is(e, "presentClosed", 1), 1));
}

#[test]
fn views_end_with_the_input() {
    let site = Site::new();
    site.page("/a", html("a"));
    let mut browser = Browser::start();
    browser.open(1, &site.url("/a"));
    browser.close_input();
    assert!(wait_for(|| browser.child.try_wait().unwrap().is_some(), 10));
}

#[test]
fn destroy_ends_a_view() {
    let site = Site::new();
    site.page("/a", html("a"));
    let mut browser = Browser::start();
    browser.open(1, &site.url("/a"));
    browser.open(2, &site.url("/a"));
    browser.send(json!({"wv": "destroy", "view": 1}));
    browser.send(json!({"wv": "eval", "view": 1, "script": "1", "cb": 9}));
    assert!(!browser.comes(|e| e["wvEvent"] == "eval" && e["cb"] == 9, 2));
    assert_eq!(browser.eval(2, "1 + 1"), "2");
}

#[test]
fn a_check_window_and_hidden_views_share_the_folder() {
    let site = Site::new();
    site.page("/a", html("<title>A</title>"));
    let folder = tempfile::tempdir().unwrap();
    /// Closes the window even when the test fails.
    struct Closing(Child);
    impl Drop for Closing {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let check = Command::new(PROGRAM)
        .args(["--check", &site.url("/a")])
        .arg(folder.path())
        .arg("stay")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let check = Closing(check);
    // The window has started its browser before the hidden one starts.
    assert!(wait_for(|| seen_windows(check.0.id()).len() == 1, 20));
    site.page("/b", html("<title>B</title>"));
    let mut browser = Browser::start_in(folder);
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    // A page of its own: two processes that ask for one address at the same moment can leave one
    // waiting in Chromium, which is not what this test is about.
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/b"), "headers": {}}));
    if !browser.comes(|e| is(e, "pageFinished", 1), 30) {
        let asked: Vec<String> = site
            .asked
            .lock()
            .unwrap()
            .iter()
            .map(|a| a.path.clone())
            .collect();
        panic!(
            "no page; the site was asked {asked:?}; seen {:#?}",
            browser.seen
        );
    }
    assert_eq!(browser.eval(1, "document.title"), "\"B\"");
    drop(check);
}

/// A response for the `answer` line.
fn response(status: u16, headers: Value, body: &str) -> Value {
    use base64::Engine;
    let body = base64::engine::general_purpose::STANDARD.encode(body);
    json!({"status": status, "reason": "OK", "headers": headers, "body": body})
}

fn ends(event: &Value, path: &str) -> bool {
    event["url"].as_str().is_some_and(|u| u.ends_with(path))
}

#[test]
fn every_request_is_reported_with_its_headers() {
    let site = Site::new();
    site.page(
        "/p",
        html(
            "<script src=/s.js></script><img src=/i.png>\
              <script>fetch('/f', {headers: {'X-T': '1'}})</script>",
        ),
    );
    let mut browser = Browser::start();
    browser.open(1, &site.url("/p"));
    assert!(browser.serve_until(|| site.was_asked("/f").is_some(), 20));
    let seen = |path: &str| {
        browser
            .seen
            .iter()
            .find(|e| ends(e, path))
            .cloned()
            .unwrap_or_else(|| panic!("{path} not seen"))
    };
    assert_eq!(seen("/p")["main"], true);
    assert_eq!(seen("/p")["method"], "GET");
    for path in ["/s.js", "/i.png", "/f"] {
        assert_eq!(seen(path)["main"], false, "{path}");
    }
    let f = seen("/f");
    let header = f["headers"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-t"));
    assert_eq!(header.map(|(_, v)| v.clone()), Some(json!("1")));
    for path in ["/p", "/s.js", "/i.png"] {
        assert!(site.was_asked(path).is_some(), "{path}");
    }
}

#[test]
fn an_answer_replaces_the_response() {
    let site = Site::new();
    site.page(
        "/p",
        html("<script>fetch('/f').then(r => r.text()).then(t => window.r = t)</script>"),
    );
    let mut browser = Browser::start();
    browser.answer = Box::new(|e| {
        Some(match ends(e, "/f") {
            true => response(200, json!({"Content-Type": "text/plain"}), "swapped"),
            false => Value::Null,
        })
    });
    browser.open(1, &site.url("/p"));
    browser.eval_until(1, "window.r", "\"swapped\"", 20);
    assert!(site.was_asked("/f").is_none());
}

#[test]
fn an_unanswered_request_goes_on_after_20_seconds() {
    let site = Site::new();
    site.page("/p", html("<script>fetch('/slow-check')</script>"));
    let mut browser = Browser::start();
    browser.answer = Box::new(|e| (!ends(e, "/slow-check")).then_some(Value::Null));
    // Not `open`: the script may ask before the page has finished, and waiting for that would
    // pass over the request.
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    browser.wait(|e| e["wvEvent"] == "request" && ends(e, "/slow-check"), 30);
    let asked_at = Instant::now();
    assert!(browser.serve_until(|| site.was_asked("/slow-check").is_some(), 30));
    let waited = asked_at.elapsed().as_secs_f64();
    assert!((19.0..25.0).contains(&waited), "went on after {waited} s");
}

#[test]
fn many_requests_do_not_pile_up() {
    let site = Site::new();
    let pictures: String = (0..200).map(|n| format!("<img src=/img?n={n}>")).collect();
    site.page("/p", html(&pictures));
    let mut browser = Browser::start();
    let start = Instant::now();
    browser.open(1, &site.url("/p"));
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "took {:?}",
        start.elapsed()
    );
    assert_eq!(
        browser
            .seen
            .iter()
            .filter(|e| e["url"].as_str().unwrap().contains("/img?"))
            .count(),
        200
    );
}

#[test]
fn a_late_answer_is_dropped() {
    let site = Site::new();
    site.page("/p", html("<script>fetch('/hang')</script>"));
    site.page("/a", html("a"));
    let mut browser = Browser::start();
    browser.answer = Box::new(|e| (!ends(e, "/hang")).then_some(Value::Null));
    // Not `open`, which could pass over a request made before the page has finished.
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    let hang = browser.wait(|e| e["wvEvent"] == "request" && ends(e, "/hang"), 30);
    browser.open(2, &site.url("/a"));
    browser.send(json!({"wv": "destroy", "view": 1}));
    browser.send(json!({"wv": "answer", "view": 1, "id": hang["id"], "response": null}));
    assert_eq!(browser.eval(2, "1 + 1"), "2");
    assert!(browser.child.try_wait().unwrap().is_none());
}

#[test]
fn images_can_be_blocked() {
    let site = Site::new();
    site.page("/p", html("<img src=/i.png>"));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "settings", "view": 1, "userAgent": "", "images": false}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    browser.wait(|e| is(e, "pageFinished", 1), 30);
    browser.serve_until(|| false, 1);
    assert!(site.was_asked("/i.png").is_none());
    assert!(!browser.seen.iter().any(|e| ends(e, "/i.png")));
}

#[test]
fn an_interface_call_returns_at_once() {
    let site = Site::new();
    site.page(
        "/p",
        html("<script>window.r = bridge.twice('漫画'); window.v = bridge.nothing();</script>"),
    );
    let mut browser = Browser::start();
    browser.answer = Box::new(|e| match (e["wvEvent"].as_str(), e["method"].as_str()) {
        (Some("call"), Some("twice")) => {
            let text = e["args"][0].as_str().unwrap_or_default();
            Some(json!(format!("{text}{text}")))
        }
        (Some("call"), _) => Some(Value::Null),
        _ => Some(Value::Null),
    });
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "addInterface", "view": 1, "name": "bridge"}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    browser.wait(|e| is(e, "pageFinished", 1), 30);
    assert_eq!(browser.eval(1, "window.r"), json!("漫画漫画").to_string());
    assert_eq!(browser.eval(1, "typeof window.v"), "\"undefined\"");
    let call = browser
        .seen
        .iter()
        .find(|e| e["wvEvent"] == "call")
        .unwrap()
        .clone();
    assert_eq!(call["name"], "bridge");
    assert_eq!(call["method"], "twice");
    assert_eq!(call["args"], json!(["漫画"]));
    assert!(call["id"].is_string());
    assert!(
        !browser
            .seen
            .iter()
            .any(|e| e["wvEvent"] == "request" && ends(e, "/call"))
    );
}

#[test]
fn a_start_script_runs_only_on_its_sites() {
    let site = Site::new();
    site.page("/p", html("p"));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    let mine = format!("http://127.0.0.1:{}", site.port);
    for (script, rules) in [
        ("var s = 1;", json!([mine])),
        ("window.t = 1;", json!(["https://other.test"])),
        ("window.u = 1;", json!(["*"])),
        // An origin has its port, so a rule for it does too.
        (
            "window.w = 1;",
            json!([format!("http://*.0.0.1:{}", site.port)]),
        ),
        (
            "window.x = 1;",
            json!([format!("http://*.1.0.0.1:{}", site.port)]),
        ),
    ] {
        browser.send(json!({"wv": "addScript", "view": 1, "script": script, "rules": rules}));
    }
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    browser.wait(|e| is(e, "pageFinished", 1), 30);
    let got = browser.eval(1, "[window.s, window.t, window.u, window.w, window.x]");
    assert_eq!(got, "[1,null,1,1,null]");
}

#[test]
fn a_listener_gets_messages() {
    let site = Site::new();
    site.page("/p", html("<script>chan.postMessage('x')</script>"));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "addListener", "view": 1, "name": "chan"}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    let message = browser.wait(|e| is(e, "message", 1), 30);
    assert_eq!(message["name"], "chan");
    assert_eq!(message["data"], "x");
    assert_eq!(message["origin"], format!("http://127.0.0.1:{}", site.port));
    assert_eq!(message["main"], true);
}

#[test]
fn cookies_from_the_runner_reach_the_site() {
    let site = Site::new();
    site.page("/c", html("c"));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    let load = json!({"wv": "load", "view": 1, "url": site.url("/c"), "headers": {}, "cookies": "a=1; b=2"});
    browser.send(load);
    browser.wait(|e| is(e, "pageFinished", 1), 30);
    let cookies = site
        .was_asked("/c")
        .unwrap()
        .headers
        .get("cookie")
        .cloned()
        .unwrap_or_default();
    let cookies: Vec<&str> = cookies.split("; ").collect();
    assert!(
        cookies.contains(&"a=1") && cookies.contains(&"b=2"),
        "{cookies:?}"
    );
}

#[test]
fn cookies_from_the_site_reach_the_runner() {
    let site = Site::new();
    let mut page = html("set");
    page.head.push("Set-Cookie: k=v; Path=/; HttpOnly".into());
    site.page("/set", page);
    let mut browser = Browser::start();
    browser.open(1, &site.url("/set"));
    let told = browser.wait(|e| is(e, "cookies", 1), 20);
    assert_eq!(told["url"], site.url("/set"));
    let line = told["cookies"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|c| c.as_str().filter(|c| c.starts_with("k=v")));
    let line = line.unwrap_or_else(|| panic!("no k=v in {told}"));
    assert!(
        line.starts_with("k=v; Path=/") && line.contains("HttpOnly"),
        "{line}"
    );
    browser.eval(1, "document.cookie = 'late=1; path=/'");
    browser.send(json!({"wv": "destroy", "view": 1}));
    let last = browser.wait(|e| is(e, "cookies", 1), 20);
    let lines = last["cookies"].as_array().unwrap();
    assert!(
        lines
            .iter()
            .any(|c| c.as_str().unwrap().starts_with("late=1")),
        "{last}"
    );
}

#[test]
fn a_tap_reaches_the_page() {
    let site = Site::new();
    site.page(
        "/t",
        html(
            "<body style='margin:0;height:100vh'>\
              <script>document.onclick = e => window.tap = [e.clientX, e.clientY]</script>",
        ),
    );
    let mut browser = Browser::start();
    browser.open(1, &site.url("/t"));
    browser.send(json!({"wv": "touch", "view": 1, "action": 0, "x": 40, "y": 50}));
    browser.send(json!({"wv": "touch", "view": 1, "action": 1, "x": 40, "y": 50}));
    browser.eval_until(1, "window.tap", "[40,50]", 10);
}

#[test]
fn cookies_from_the_runner_reach_the_whole_site() {
    let site = Site::new();
    site.page("/d/page", html("<script>fetch('/other')</script>"));
    site.page("/other", html("o"));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    let load = json!({"wv": "load", "view": 1, "url": site.url("/d/page"), "headers": {}, "cookies": "a=1"});
    browser.send(load);
    browser.wait(|e| is(e, "pageFinished", 1), 30);
    assert!(browser.serve_until(|| site.was_asked("/other").is_some(), 20));
    let cookies = site
        .was_asked("/other")
        .unwrap()
        .headers
        .get("cookie")
        .cloned();
    assert_eq!(cookies.as_deref(), Some("a=1"));
}

#[test]
fn a_page_cannot_pretend_to_be_another_site() {
    let site = Site::new();
    let fake = "window.ipc.postMessage(JSON.stringify({kind: 'message', name: 'chan', data: 'x', \
                origin: 'https://evil.test', main: false}))";
    site.page("/p", html(&format!("<script>{fake}</script>")));
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "addListener", "view": 1, "name": "chan"}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    let message = browser.wait(|e| is(e, "message", 1), 30);
    assert_eq!(message["origin"], format!("http://127.0.0.1:{}", site.port));
    assert_eq!(message["main"], true);
}

#[test]
fn dialogs_of_hidden_pages_show_nothing() {
    let site = Site::new();
    site.page(
        "/p",
        html("<script>alert(1); window.after = confirm('sure?')</script>"),
    );
    let mut browser = Browser::start();
    browser.send(json!({"wv": "create", "view": 1, "width": 800, "height": 600}));
    browser.send(json!({"wv": "load", "view": 1, "url": site.url("/p"), "headers": {}}));
    browser.serve_until(|| false, 3);
    let process = browser.child.id();
    let seen: Vec<String> = seen_windows(process).into_iter().map(describe).collect();
    assert_eq!(seen, Vec::<String>::new());
    browser.eval_until(1, "window.after", "false", 10);
}
