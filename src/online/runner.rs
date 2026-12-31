//! Talks to the program in `runner/`, which runs the extensions. It is written in Java, as they are.
//! Each request and each answer is one line of JSON.

use anyhow::{Context, Result, anyhow, bail};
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

type Answer = Result<Value, String>;
/// `None` once no more answers will come.
type Waiting = Arc<Mutex<Option<HashMap<u64, Sender<Answer>>>>>;

pub struct Runner {
    input: Mutex<Box<dyn Write + Send>>,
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
    pub fn start(folder: &Path, data: &Path) -> Result<Self> {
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
        let mut runner = Self::over(output, input);
        runner.child = Some(Mutex::new(child));
        Ok(runner)
    }

    fn over(output: impl Read + Send + 'static, input: impl Write + Send + 'static) -> Self {
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let answers = waiting.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n') {
                let Ok(line) = line else { break };
                let Ok(mut line) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                let to = line["id"]
                    .as_u64()
                    .and_then(|id| lock(&answers).as_mut()?.remove(&id));
                if let Some(to) = to {
                    let _ = to.send(match why(&line) {
                        Some(why) => Err(why),
                        None => Ok(line["result"].take()),
                    });
                }
            }
            // Whoever still waits is told by this.
            *lock(&answers) = None;
        });
        Self {
            input: Mutex::new(Box::new(input)),
            waiting,
            next: AtomicU64::new(1),
            child: None,
        }
    }

    pub fn is_running(&self) -> bool {
        lock(&self.waiting).is_some()
    }

    /// Asks and waits for the answer, or until `stop` says that nobody wants it any more.
    pub fn call(&self, what: &str, mut with: Value, stop: &dyn Fn() -> bool) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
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
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(why)) => bail!("{why}"),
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
        if let Some(child) = &self.child {
            let mut child = lock(child);
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// What went wrong, in words for people, if anything did.
fn why(line: &Value) -> Option<String> {
    if line.get("challenge").is_some() {
        return Some(
            "This site wants to check your browser first, which this app cannot do yet".into(),
        );
    }
    let error = line.get("error")?.as_str().unwrap_or_default();
    let has = |part: &str| error.contains(part);
    let known = if has("NEEDS_BROWSER") {
        "This source only works with a built-in browser, which this app does not have yet"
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
        return Some(known.into());
    }
    // "java.lang.Exception: Log in first <- java.io.IOException: null"
    let message = error.split(" <- ").find_map(|part| {
        let message = part.split_once(": ").map_or(part, |p| p.1).trim();
        (!message.is_empty() && message != "null").then_some(message)
    });
    Some(match message {
        Some(message) => format!("The source says: {message}"),
        None => "The source failed without saying why".into(),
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
        Runner::over(output, input)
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
        let runner = Runner::start(&program, &data).unwrap();
        let error = runner.call("nothing", json!({}), &|| false).unwrap_err();
        assert!(error.to_string().contains("unknown op"), "{error}");
        let with = json!({"jar": data.join("本.jar"), "signingKey": "ab"});
        let error = runner.call("load", with, &|| false).unwrap_err();
        assert!(error.to_string().contains("本.jar"), "{error}");
        assert!(data.join("runner.log").exists());
    }

    #[test]
    fn errors_are_put_into_words() {
        let say = |error: &str| why(&json!({"error": error})).unwrap();
        assert_eq!(why(&json!({"result": null})), None);
        assert_eq!(
            say("java.io.IOException: null <- java.lang.Exception: Log in first"),
            "The source says: Log in first"
        );
        assert!(say("java.net.UnknownHostException: a.test").contains("internet"));
        assert!(say("java.lang.RuntimeException: null").contains("without saying why"));
        assert!(
            why(&json!({"error": "x", "challenge": "https://a.test"}))
                .unwrap()
                .contains("browser")
        );
    }
}
