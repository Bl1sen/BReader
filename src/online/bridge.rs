//! Passes the web view lines of the runner to the hidden browser, and its events back.
//!
//! The browser is this same program, started with `--webviews`. It starts when the runner makes
//! its first web view, as most extensions never make one.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
};

/// Starts the browser, and gives its input and its output.
pub(super) type Open =
    Box<dyn Fn() -> Result<(Box<dyn Write + Send>, Box<dyn Read + Send>)> + Send + Sync>;
pub(super) type Sink = Arc<Mutex<Box<dyn Write + Send>>>;

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// The browser that is running.
struct Live {
    input: Box<dyn Write + Send>,
    /// Its web views that have not been destroyed.
    views: Arc<Mutex<HashSet<i64>>>,
    /// Tells this browser from the one started after it.
    number: u64,
}

pub(super) struct Bridge {
    open: Open,
    to_runner: Sink,
    live: Arc<Mutex<Option<Live>>>,
    started: Mutex<u64>,
}

impl Bridge {
    pub fn new(open: Open, to_runner: Sink) -> Self {
        Self {
            open,
            to_runner,
            live: Arc::default(),
            started: Mutex::new(0),
        }
    }

    /// A line from the runner with a `"wv"` key.
    pub fn to_browser(&self, line: &[u8]) {
        let Ok(parsed) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let view = parsed["view"].as_i64().unwrap_or(-1);
        let op = parsed["wv"].as_str().unwrap_or_default();
        let mut live = lock(&self.live);
        if live.is_none() {
            // Only a new web view needs a browser. Anything else was for one that has gone.
            if op != "create" {
                return;
            }
            match self.start() {
                Ok(started) => *live = Some(started),
                Err(error) => {
                    eprintln!("The hidden browser could not be started: {error:#}");
                    drop(live);
                    gone(&self.to_runner, [view]);
                    return;
                }
            }
        }
        let Some(browser) = live.as_mut() else {
            return;
        };
        match op {
            "create" => _ = lock(&browser.views).insert(view),
            "destroy" => _ = lock(&browser.views).remove(&view),
            _ => {}
        }
        let sent = browser
            .input
            .write_all(line)
            .and_then(|()| browser.input.write_all(b"\n"))
            .and_then(|()| browser.input.flush());
        if sent.is_err() {
            // Its output ends as well, and the thread that reads it says what has gone.
            *live = None;
        }
    }

    fn start(&self) -> Result<Live> {
        let (input, output) = (self.open)()?;
        let number = {
            let mut started = lock(&self.started);
            *started += 1;
            *started
        };
        let views = Arc::new(Mutex::new(HashSet::new()));
        let (to_runner, live, alive) = (self.to_runner.clone(), self.live.clone(), views.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n') {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    continue;
                }
                let mut to = lock(&to_runner);
                let _ = to
                    .write_all(&line)
                    .and_then(|()| to.write_all(b"\n"))
                    .and_then(|()| to.flush());
            }
            {
                let mut live = lock(&live);
                if live.as_ref().is_some_and(|l| l.number == number) {
                    *live = None;
                }
            }
            let left: Vec<i64> = lock(&alive).drain().collect();
            gone(&to_runner, left);
        });
        Ok(Live {
            input,
            views,
            number,
        })
    }

    /// Closes the browser. It ends when its input does.
    pub fn stop(&self) {
        lock(&self.live).take();
    }
}

/// Tells the runner that these web views are gone, as if their pages had crashed.
fn gone(to_runner: &Sink, views: impl IntoIterator<Item = i64>) {
    let mut to = lock(to_runner);
    for view in views {
        let line = json!({"wvEvent": "gone", "view": view, "crashed": true});
        let _ = writeln!(to, "{line}").and_then(|()| to.flush());
    }
}

/// The real browser: this program, started again.
pub(super) fn open_browser(program: PathBuf, folder: PathBuf, log: PathBuf) -> Open {
    Box::new(move || {
        let mut command = Command::new(&program);
        command
            .arg(super::browser::WEBVIEWS_FLAG)
            .arg(&folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(File::create(&log)?);
        #[cfg(windows)]
        {
            // No black window.
            std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        }
        let mut child = command
            .spawn()
            .context("The hidden browser could not be started")?;
        let input = child
            .stdin
            .take()
            .context("The hidden browser has no input")?;
        let output = child
            .stdout
            .take()
            .context("The hidden browser has no output")?;
        // It ends by itself when its input closes, and is waited for so that it leaves nothing.
        std::thread::spawn(move || child.wait());
        let input: Box<dyn Write + Send> = Box::new(input);
        let output: Box<dyn Read + Send> = Box::new(output);
        Ok((input, output))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, PipeReader, PipeWriter, Read, Write},
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
            mpsc::{Receiver, channel},
        },
        time::Duration,
    };

    /// The browser's end of its pipes: what it reads, and where it writes.
    struct Fake {
        input: BufReader<PipeReader>,
        output: PipeWriter,
    }

    struct Setup {
        bridge: Bridge,
        opened: Arc<AtomicUsize>,
        browsers: Receiver<Fake>,
        runner: Receiver<String>,
    }

    fn setup(fails: bool) -> Setup {
        let opened = Arc::new(AtomicUsize::new(0));
        let (send, browsers) = channel();
        let count = opened.clone();
        let send = Mutex::new(send);
        let open: Open = Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            if fails {
                anyhow::bail!("no browser here");
            }
            let (input, to_browser) = std::io::pipe()?;
            let (from_browser, output) = std::io::pipe()?;
            let fake = Fake {
                input: BufReader::new(input),
                output,
            };
            send.lock().unwrap().send(fake).unwrap();
            let to: Box<dyn Write + Send> = Box::new(to_browser);
            let from: Box<dyn Read + Send> = Box::new(from_browser);
            Ok((to, from))
        });
        let (lines, to_runner) = std::io::pipe().unwrap();
        let (send, runner) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(lines).lines() {
                let Ok(line) = line else { return };
                if send.send(line).is_err() {
                    return;
                }
            }
        });
        let to_runner: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(Box::new(to_runner)));
        Setup {
            bridge: Bridge::new(open, to_runner),
            opened,
            browsers,
            runner,
        }
    }

    const WAIT: Duration = Duration::from_secs(5);

    fn read_line(fake: &mut Fake) -> String {
        let mut line = String::new();
        fake.input.read_line(&mut line).unwrap();
        line.trim_end().to_owned()
    }

    #[test]
    fn the_browser_starts_with_the_first_line() {
        let s = setup(false);
        assert_eq!(s.opened.load(Ordering::SeqCst), 0);
        let create = r#"{"wv":"create","view":1}"#;
        s.bridge.to_browser(create.as_bytes());
        let mut fake = s.browsers.recv_timeout(WAIT).unwrap();
        assert_eq!(read_line(&mut fake), create);
        s.bridge.to_browser(br#"{"wv":"load","view":1,"url":"u"}"#);
        assert_eq!(read_line(&mut fake), r#"{"wv":"load","view":1,"url":"u"}"#);
        assert_eq!(s.opened.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn events_reach_the_runner() {
        let s = setup(false);
        s.bridge.to_browser(br#"{"wv":"create","view":1}"#);
        let mut fake = s.browsers.recv_timeout(WAIT).unwrap();
        let event = r#"{"wvEvent":"pageFinished","view":1,"url":"u"}"#;
        writeln!(fake.output, "{event}").unwrap();
        assert_eq!(s.runner.recv_timeout(WAIT).unwrap(), event);
    }

    #[test]
    fn a_stopped_browser_leaves_no_view_alive() {
        let s = setup(false);
        s.bridge.to_browser(br#"{"wv":"create","view":1}"#);
        s.bridge.to_browser(br#"{"wv":"create","view":2}"#);
        s.bridge.to_browser(br#"{"wv":"destroy","view":2}"#);
        let mut fake = s.browsers.recv_timeout(WAIT).unwrap();
        for _ in 0..3 {
            read_line(&mut fake);
        }
        drop(fake);
        let gone = s.runner.recv_timeout(WAIT).unwrap();
        assert_eq!(gone, r#"{"crashed":true,"view":1,"wvEvent":"gone"}"#);
        assert!(s.runner.recv_timeout(Duration::from_millis(300)).is_err());
        s.bridge.to_browser(br#"{"wv":"create","view":3}"#);
        s.browsers.recv_timeout(WAIT).unwrap();
        assert_eq!(s.opened.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_browser_that_cannot_start_says_gone() {
        let s = setup(true);
        s.bridge.to_browser(br#"{"wv":"create","view":7}"#);
        let gone = s.runner.recv_timeout(WAIT).unwrap();
        assert_eq!(gone, r#"{"crashed":true,"view":7,"wvEvent":"gone"}"#);
    }

    #[test]
    fn lines_for_no_browser_are_dropped() {
        let s = setup(false);
        s.bridge
            .to_browser(br#"{"wv":"answer","view":1,"id":"1-1","response":null}"#);
        assert_eq!(s.opened.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn stop_closes_the_browser() {
        let s = setup(false);
        s.bridge.to_browser(br#"{"wv":"create","view":1}"#);
        let mut fake = s.browsers.recv_timeout(WAIT).unwrap();
        read_line(&mut fake);
        s.bridge.stop();
        let mut rest = String::new();
        fake.input.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "");
    }
}
