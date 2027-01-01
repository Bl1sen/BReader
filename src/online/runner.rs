//! Talks to the program in `runner/`, which runs the extensions. It is written in Java, as they are.
//! Each request and each answer is one line of JSON.

use super::{
    bridge::{Bridge, Open, Sink},
    browser::Challenge,
};
use anyhow::{Context, Error, Result, anyhow};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
        mpsc::{RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

/// Longer than the runner itself waits for a site.
const PATIENCE: Duration = Duration::from_secs(150);
const STOPPED: &str = "The program that runs the extensions has stopped. Try again";

type Answer = Result<Value>;
/// What arrives for a request: how far it is, in percent, and its answer at the end.
enum News {
    Percent(u8),
    Done(Answer),
}
/// `None` once no more answers will come.
type Waiting = Arc<Mutex<Option<HashMap<u64, Sender<News>>>>>;

pub struct Runner {
    input: Sink,
    /// The hidden browser of the extensions' web views.
    bridge: Arc<Bridge>,
    waiting: Waiting,
    next: AtomicU64,
    child: Option<Mutex<Child>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// Next to the app, or where Gradle puts it while the app is being worked on.
pub fn folder() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok();
    let beside = beside.and_then(|exe| Some(exe.parent()?.join("runner")));
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("runner/build/install/manga-runner");
    beside
        .into_iter()
        .chain([built])
        .find(|folder| folder.join("lib").is_dir())
}

impl Runner {
    pub fn start(folder: &Path, data: &Path, browser: Open) -> Result<Self> {
        std::fs::create_dir_all(data)?;
        let name = if cfg!(windows) { "java.exe" } else { "java" };
        let own = folder.join("jre/bin").join(name);
        let java = if own.is_file() {
            own
        } else {
            std::env::var_os("JAVA_HOME")
                .map(|home| Path::new(&home).join("bin").join(name))
                .filter(|java| java.is_file())
                .unwrap_or_else(|| name.into())
        };
        let mut command = Command::new(java);
        command
            .args([
                "-Djava.awt.headless=true",
                "-Xmx256m",
                "-XX:+UseSerialGC",
                "-XX:TieredStopAtLevel=1",
                "-Xss512k",
                "-cp",
                // Java on Windows cannot read every letter in its arguments, so both folders
                // reach it in other ways.
                "lib/*",
                "yomi.host.MainKt",
            ])
            .current_dir(folder)
            .env("MANGA_RUNNER_DATA", data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(File::create(data.join("runner.log"))?);
        #[cfg(windows)]
        {
            // No black window.
            std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        }
        let mut child = command
            .spawn()
            .context("The program that runs the extensions could not be started")?;
        let output = child.stdout.take().context(STOPPED)?;
        let input = child.stdin.take().context(STOPPED)?;
        let mut runner = Self::over(output, input, browser);
        runner.child = Some(Mutex::new(child));
        Ok(runner)
    }

    fn over(
        output: impl Read + Send + 'static,
        input: impl Write + Send + 'static,
        browser: Open,
    ) -> Self {
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let answers = waiting.clone();
        let input: Sink = Arc::new(Mutex::new(Box::new(input)));
        let bridge = Arc::new(Bridge::new(browser, input.clone()));
        let relay = bridge.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n') {
                let Ok(line) = line else { break };
                let Ok(mut parsed) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                // For the hidden browser, not an answer.
                if parsed.get("wv").is_some() {
                    relay.to_browser(&line);
                    continue;
                }
                let line = &mut parsed;
                if let Some(id) = line["progress"].as_u64() {
                    let percent = line["pct"].as_u64().unwrap_or(0).min(100) as u8;
                    if let Some(to) = lock(&answers).as_ref().and_then(|all| all.get(&id)) {
                        let _ = to.send(News::Percent(percent));
                    }
                    continue;
                }
                let to = line["id"]
                    .as_u64()
                    .and_then(|id| lock(&answers).as_mut()?.remove(&id));
                if let Some(to) = to {
                    let _ = to.send(News::Done(match why(line) {
                        Some(why) => Err(why),
                        None => Ok(line["result"].take()),
                    }));
                }
            }
            // Whoever still waits is told by this.
            *lock(&answers) = None;
            // The runner has gone, and its web views with it.
            relay.stop();
        });
        Self {
            input,
            bridge,
            waiting,
            next: AtomicU64::new(1),
            child: None,
        }
    }

    /// Closes the hidden browser, for example before its folder is deleted.
    pub fn stop_browser(&self) {
        self.bridge.stop();
    }

    pub fn is_running(&self) -> bool {
        lock(&self.waiting).is_some()
    }

    /// Asks and waits for the answer, or until `stop` says that nobody wants it any more.
    pub fn call(&self, what: &str, with: Value, stop: &dyn Fn() -> bool) -> Result<Value> {
        self.ask(what, with, stop, None)
    }

    /// Like `call`, and says how far a download is, in percent, if its site tells.
    pub fn follow(
        &self,
        what: &str,
        with: Value,
        stop: &dyn Fn() -> bool,
        told: &dyn Fn(u8),
    ) -> Result<Value> {
        self.ask(what, with, stop, Some(told))
    }

    fn ask(
        &self,
        what: &str,
        mut with: Value,
        stop: &dyn Fn() -> bool,
        told: Option<&dyn Fn(u8)>,
    ) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        if told.is_some() {
            with["progress"] = id.into();
        }
        with["id"] = id.into();
        with["op"] = what.into();
        let (send, answer) = channel();
        lock(&self.waiting)
            .as_mut()
            .context(STOPPED)?
            .insert(id, send);
        let sent = {
            let mut input = lock(&self.input);
            writeln!(input, "{with}").and_then(|()| input.flush())
        };
        let start = Instant::now();
        let result = loop {
            if sent.is_err() {
                break Err(anyhow!(STOPPED));
            }
            match answer.recv_timeout(Duration::from_millis(100)) {
                Ok(News::Done(answer)) => return answer,
                Ok(News::Percent(percent)) => {
                    if let Some(told) = told {
                        told(percent);
                    }
                    if stop() {
                        break Err(anyhow!("Cancelled"));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break Err(anyhow!(STOPPED)),
                Err(RecvTimeoutError::Timeout) if stop() => break Err(anyhow!("Cancelled")),
                Err(RecvTimeoutError::Timeout) if start.elapsed() > PATIENCE => {
                    break Err(anyhow!("The site did not answer in time"));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        if let Some(waiting) = lock(&self.waiting).as_mut() {
            waiting.remove(&id);
        }
        result
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.bridge.stop();
        if let Some(child) = &self.child {
            let mut child = lock(child);
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// What went wrong, in words for people, if anything did.
fn why(line: &Value) -> Option<Error> {
    if let Some(url) = line.get("challenge") {
        return Some(Error::new(Challenge {
            url: url.as_str().unwrap_or_default().to_owned(),
            again: false,
        }));
    }
    let error = line.get("error")?.as_str().unwrap_or_default();
    let has = |part: &str| error.contains(part);
    let known = if has("NEEDS_BROWSER") {
        // Only runners from before the hidden browser say this.
        "This source needs a browser of its own. Update the app, and keep its \"runner\" folder \
         next to it"
    } else if has("UnknownHostException") || has("ConnectException") {
        "The site could not be reached. Is your internet connection working?"
    } else if has("SocketTimeoutException") || has("InterruptedIOException") {
        "The site did not answer in time"
    } else if has("does not match") && has("SecurityException") {
        "This extension is not signed by its store, so it was not installed"
    } else if has("LinkageError") || has("NoClassDefFound") || has("NoSuchMethod") {
        "This extension needs something from Android that this app does not have"
    } else {
        ""
    };
    if !known.is_empty() {
        return Some(anyhow!(known));
    }
    // "java.lang.Exception: Log in first <- java.io.IOException: null"
    let message = error.split(" <- ").find_map(|part| {
        let message = part.split_once(": ").map_or(part, |p| p.1).trim();
        (!message.is_empty() && message != "null").then_some(message)
    });
    Some(match message {
        Some(message) => anyhow!("The source says: {message}"),
        None => anyhow!("The source failed without saying why"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Answers with `answer` for each request, until the pipe closes.
    fn with(answer: impl Fn(Value) -> Option<Value> + Send + 'static) -> Runner {
        let (requests, input) = std::io::pipe().unwrap();
        let (output, mut answers) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(requests).lines() {
                match answer(serde_json::from_str(&line.unwrap()).unwrap()) {
                    Some(answer) => writeln!(answers, "{answer}").unwrap(),
                    None => return,
                }
            }
        });
        Runner::over(output, input, no_browser())
    }

    fn no_browser() -> Open {
        Box::new(|| Err(anyhow!("no browser in this test")))
    }

    #[test]
    fn answers_reach_whoever_asked() {
        let runner = with(|r| Some(json!({"id": r["id"], "result": [r["op"], r["n"]]})));
        std::thread::scope(|scope| {
            for n in 0..8 {
                let runner = &runner;
                scope.spawn(move || {
                    let answer = runner.call("echo", json!({"n": n}), &|| false).unwrap();
                    assert_eq!(answer, json!(["echo", n]));
                });
            }
        });
    }

    #[test]
    fn downloads_say_how_far_they_are() {
        let (requests, input) = std::io::pipe().unwrap();
        let (output, mut answers) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(requests).lines() {
                let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
                if let Some(token) = request["progress"].as_u64() {
                    // The one for nobody is passed over.
                    for (token, pct) in [(token, 30), (999, 50), (token, 100)] {
                        writeln!(answers, "{}", json!({"progress": token, "pct": pct})).unwrap();
                    }
                }
                let answer = json!({"id": request["id"], "result": request["progress"]});
                writeln!(answers, "{answer}").unwrap();
            }
        });
        let runner = Runner::over(output, input, no_browser());
        let told = Mutex::new(Vec::new());
        let note = |percent| lock(&told).push(percent);
        let answer = runner.follow("download", json!({}), &|| false, &note);
        assert_eq!(answer.unwrap(), json!(1));
        assert_eq!(*lock(&told), [30, 100]);
        let answer = runner.call("download", json!({}), &|| false).unwrap();
        assert_eq!(answer, Value::Null, "nobody wants to know");
    }

    #[test]
    fn web_view_lines_go_to_the_browser_and_back() {
        let (requests, input) = std::io::pipe().unwrap();
        let (output, mut answers) = std::io::pipe().unwrap();
        let (to_browser_end, browser_reads) = channel();
        let browser_reads = Mutex::new(browser_reads);
        let (browser_out_send, browser_out) = channel();
        let browser_out_send = Mutex::new(browser_out_send);
        let open: Open = Box::new(move || {
            let (reads, writes) = std::io::pipe()?;
            let (from, to) = std::io::pipe()?;
            to_browser_end.send(reads).unwrap();
            browser_out_send.lock().unwrap().send(to).unwrap();
            let writes: Box<dyn Write + Send> = Box::new(writes);
            let from: Box<dyn Read + Send> = Box::new(from);
            Ok((writes, from))
        });
        // The runner: says to make a web view, then answers requests, and keeps what it reads.
        let (events_send, events) = channel();
        std::thread::spawn(move || {
            writeln!(
                answers,
                r#"{{"wv":"create","view":1,"width":1,"height":1}}"#
            )
            .unwrap();
            for line in BufReader::new(requests).lines() {
                let line = line.unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                if request.get("wvEvent").is_some() {
                    events_send.send(line).unwrap();
                    continue;
                }
                let answer = json!({"id": request["id"], "result": "fine"});
                writeln!(answers, "{answer}").unwrap();
            }
        });
        let runner = Runner::over(output, input, open);
        let reads = browser_reads
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let mut line = String::new();
        BufReader::new(reads).read_line(&mut line).unwrap();
        assert_eq!(
            line.trim_end(),
            r#"{"wv":"create","view":1,"width":1,"height":1}"#
        );
        let mut to = browser_out.recv_timeout(Duration::from_secs(5)).unwrap();
        writeln!(to, r#"{{"wvEvent":"gone","view":1,"crashed":false}}"#).unwrap();
        let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(event, r#"{"wvEvent":"gone","view":1,"crashed":false}"#);
        assert_eq!(
            runner.call("x", json!({}), &|| false).unwrap(),
            json!("fine")
        );
    }

    #[test]
    fn the_browser_ends_with_its_runner() {
        let (requests, input) = std::io::pipe().unwrap();
        let (output, mut answers) = std::io::pipe().unwrap();
        let (send_reads, browser_reads) = channel();
        let send_reads = Mutex::new(send_reads);
        let open: Open = Box::new(move || {
            let (reads, writes) = std::io::pipe()?;
            let (from, to) = std::io::pipe()?;
            send_reads.lock().unwrap().send((reads, to)).unwrap();
            let writes: Box<dyn Write + Send> = Box::new(writes);
            let from: Box<dyn Read + Send> = Box::new(from);
            Ok((writes, from))
        });
        let runner = Runner::over(output, input, open);
        writeln!(
            answers,
            r#"{{"wv":"create","view":1,"width":1,"height":1}}"#
        )
        .unwrap();
        let (reads, _to) = browser_reads.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut reads = BufReader::new(reads);
        let mut line = String::new();
        reads.read_line(&mut line).unwrap();
        // The runner stops, and the app still holds it.
        drop(answers);
        drop(requests);
        let (ended, end) = channel();
        std::thread::spawn(move || {
            let mut rest = String::new();
            let _ = reads.read_to_string(&mut rest);
            let _ = ended.send(rest);
        });
        let rest = end.recv_timeout(Duration::from_secs(5));
        assert_eq!(rest.as_deref(), Ok(""), "the browser's input is still open");
        drop(runner);
    }

    #[test]
    fn a_stopped_program_leaves_nobody_waiting() {
        let runner = with(|_| None);
        let error = runner.call("x", json!({}), &|| false).unwrap_err();
        assert_eq!(error.to_string(), STOPPED);
        assert!(!runner.is_running());
        assert!(runner.call("x", json!({}), &|| false).is_err());
    }

    #[test]
    fn waiting_can_be_given_up() {
        let runner = with(|_| Some(json!({"id": 999, "result": 1})));
        let error = runner.call("x", json!({}), &|| true).unwrap_err();
        assert_eq!(error.to_string(), "Cancelled");
        assert!(runner.is_running());
    }

    #[test]
    fn the_real_one_starts() {
        let Some(program) = folder() else {
            let needed = std::env::var_os("MANGA_NEEDS_RUNNER").is_some();
            assert!(!needed, "the runner has not been built");
            eprintln!("skipped, because the runner has not been built");
            return;
        };
        // With letters that Java on Windows cannot read in its arguments.
        let data = tempfile::tempdir().unwrap();
        let data = data.path().join("漫画 é");
        let runner = Runner::start(&program, &data, no_browser()).unwrap();
        let error = runner.call("nothing", json!({}), &|| false).unwrap_err();
        assert!(error.to_string().contains("unknown op"), "{error}");
        let with = json!({"jar": data.join("本.jar"), "signingKey": "ab"});
        let error = runner.call("load", with, &|| false).unwrap_err();
        assert!(error.to_string().contains("本.jar"), "{error}");
        let session = json!({
            "url": "https://a.test/b", "agent": "Window", "cookies": ["a=1; Path=/; Max-Age=900"],
        });
        runner.call("session", session, &|| false).unwrap();
        assert!(data.join("files/cookies.txt").exists());
        runner.call("forgetSessions", json!({}), &|| false).unwrap();
        assert!(data.join("runner.log").exists());
    }

    #[test]
    fn errors_are_put_into_words() {
        let say = |error: &str| why(&json!({"error": error})).unwrap().to_string();
        assert!(why(&json!({"result": null})).is_none());
        assert_eq!(
            say("java.io.IOException: null <- java.lang.Exception: Log in first"),
            "The source says: Log in first"
        );
        assert!(say("java.net.UnknownHostException: a.test").contains("internet"));
        assert!(say("java.lang.RuntimeException: null").contains("without saying why"));
        let check = why(&json!({"error": "x", "challenge": "https://a.test/b"})).unwrap();
        let check = check.downcast::<Challenge>().unwrap();
        assert_eq!(check.url, "https://a.test/b");
    }
}
