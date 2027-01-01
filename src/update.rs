//! Keeps the app itself up to date. A new version is downloaded beside the app while it runs, and
//! takes the old one's place at the next start, before anything is opened. What the user saved is
//! never touched, even if it lies in the same folder.
//!
//! Only builds made for a release do this. They know their number and where the next ones are.

use crate::home::write_whole;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// The repository whose releases are the versions of the app, such as "someone/downloads".
const PLACE: Option<&str> = option_env!("MANGA_DOWNLOADS");
/// Each release has a higher one than those before it.
const NUMBER: Option<&str> = option_env!("MANGA_BUILD");

/// How the app and the program for extensions are called in a download. The app keeps the name it
/// had before it was BReader: copies from then look for this file, and take no download without it.
/// Whatever the app is called now, the file takes its place.
pub const APP: &str = "manga-reader.exe";
pub const RUNNER: &str = "runner";
/// Beside the app. Holds what is needed for an update, and nothing of the user. Old copies write
/// here too, so it keeps the old name, as `SIGN` does.
pub const WORKSHOP: &str = "manga-reader-update";
/// Inside of it: the next version, and the note that says it is whole.
pub const NEW: &str = "new";
pub const NOTE: &str = "ready.json";
const OLD: &str = "old-";
const LOCK: &str = "lock";

const AGAIN_AFTER: Duration = Duration::from_secs(6 * 60 * 60);
const LARGEST_NOTE: u64 = 64 << 10;
const LARGEST: u64 = 1 << 30;

/// Tells the next start what came before it.
const SIGN: &str = "MANGA_READER_UPDATE";
const RESTARTED: &str = "restarted";
const UPDATED: &str = "updated";

/// Set once the user wants the app to start again after it has closed.
static RESTART: AtomicBool = AtomicBool::new(false);
/// Why a version that was ready could not be used at this start.
static PROBLEM: OnceLock<String> = OnceLock::new();

/// What `latest.json` of a release says, and `ready.json` once it has been downloaded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub build: u64,
    pub version: String,
    /// The download, as it is called in the release.
    pub file: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Now {
    /// Nobody has looked yet.
    Unknown,
    Looking,
    Newest,
    /// Percent of it is here.
    Getting(String, u8),
    /// It is used from the next start.
    Ready(String),
    Failed(String),
}

/// The version of this build.
pub fn version() -> String {
    let base = env!("CARGO_PKG_VERSION");
    match number() {
        // The last part counts the releases.
        Some(number) => match base.rsplit_once('.') {
            Some((base, _)) => format!("{base}.{number}"),
            None => base.to_owned(),
        },
        None => base.to_owned(),
    }
}

fn number() -> Option<u64> {
    NUMBER?.parse().ok()
}

/// Gets what is at an address, with its size if that is known.
pub type Fetch = Box<dyn Fn(&str) -> Result<(Box<dyn Read>, Option<u64>)> + Send + Sync>;

struct Shared {
    /// The number of this build.
    own: u64,
    /// The folder of the app.
    folder: PathBuf,
    /// The repository.
    place: String,
    fetch: Fetch,
    now: Mutex<Now>,
    /// To be told to the user once.
    news: Mutex<Option<String>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Updater {
    shared: Option<Arc<Shared>>,
    looked: Option<Instant>,
}

impl Updater {
    /// The one of this build. Does nothing if it was not made for a release.
    pub fn of_this_build() -> Self {
        let folder = std::env::current_exe().ok();
        let folder = folder.and_then(|exe| Some(exe.parent()?.to_owned()));
        let (Some(own), Some(place), Some(folder)) = (number(), PLACE, folder) else {
            return Self::off();
        };
        let mut updater = Self::new(own, folder, place.to_owned(), from_the_web());
        if let Some(shared) = &updater.shared {
            if let Some(problem) = PROBLEM.get() {
                *lock(&shared.now) = Now::Failed(problem.clone());
                *lock(&shared.news) = Some(problem.clone());
                // Or looking again would hide it at once.
                updater.looked = Some(Instant::now());
            } else if sign() == UPDATED {
                let text = format!("BReader was updated to version {}.", version());
                *lock(&shared.news) = Some(text);
            }
        }
        updater
    }

    pub fn off() -> Self {
        Self {
            shared: None,
            looked: None,
        }
    }

    pub fn new(own: u64, folder: PathBuf, place: String, fetch: Fetch) -> Self {
        Self {
            shared: Some(Arc::new(Shared {
                own,
                folder,
                place,
                fetch,
                now: Mutex::new(Now::Unknown),
                news: Mutex::default(),
            })),
            looked: None,
        }
    }

    /// `None` if this build does not update itself.
    pub fn now(&self) -> Option<Now> {
        Some(lock(&self.shared.as_ref()?.now).clone())
    }

    /// What the user should know, once.
    pub fn news(&self) -> Option<String> {
        lock(&self.shared.as_ref()?.news).take()
    }

    /// Looks for a new version now and then.
    pub fn keep_looking(&mut self, wake: impl Fn() + Send + 'static) {
        if self.looked.is_none_or(|at| at.elapsed() > AGAIN_AFTER) {
            self.look(wake);
        }
    }

    /// Looks for a new version, and gets it if there is one. `wake` is called at every change.
    pub fn look(&mut self, wake: impl Fn() + Send + 'static) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        self.looked = Some(Instant::now());
        {
            let mut now = lock(&shared.now);
            if matches!(*now, Now::Looking | Now::Getting(..)) {
                return;
            }
            *now = Now::Looking;
        }
        std::thread::spawn(move || {
            let result = crate::no_panic(|| shared.get(&wake));
            *lock(&shared.now) = match result {
                Ok(Some(version)) => {
                    *lock(&shared.news) = Some(format!(
                        "Version {version} is ready. It is used the next time you start the app."
                    ));
                    Now::Ready(version)
                }
                Ok(None) => Now::Newest,
                Err(error) => Now::Failed(format!("{error:#}")),
            };
            wake();
        });
    }
}

impl Shared {
    /// Returns the version that waits for the next start.
    fn get(&self, wake: &dyn Fn()) -> Result<Option<String>> {
        let base = format!("https://github.com/{}/releases", self.place);
        let (answer, _) = (self.fetch)(&format!("{base}/latest/download/latest.json"))?;
        let mut text = Vec::new();
        answer.take(LARGEST_NOTE).read_to_end(&mut text)?;
        let release: Release = serde_json::from_slice(&text)
            .context("What is said about the newest version cannot be read")?;
        if release.build <= self.own {
            return Ok(None);
        }

        let workshop = self.folder.join(WORKSHOP);
        fs::create_dir_all(&workshop).with_context(|| {
            format!(
                "The app may not change its own folder, {}. Move it to another one to get updates",
                self.folder.display()
            )
        })?;
        // Another window of the app may be a program of its own, and at this too.
        let Some(_held) = hold(&workshop)? else {
            bail!("Another BReader is getting the new version already");
        };
        if ready(&workshop).is_some_and(|there| there.build >= release.build) {
            return Ok(Some(release.version));
        }
        clear(&workshop)?;

        let show = |percent| {
            *lock(&self.now) = Now::Getting(release.version.clone(), percent);
            wake();
        };
        show(0);
        let address = format!("{base}/download/v{}/{}", release.version, release.file);
        let (answer, size) = (self.fetch)(&address)?;
        let mut file = tempfile::tempfile_in(&workshop)?;
        let sum = save(answer, &mut file, size, &show)?;
        if !sum.eq_ignore_ascii_case(&release.sha256) {
            bail!("The new version did not arrive whole. Try again later");
        }
        let new = workshop.join(NEW);
        file.rewind()?;
        zip::ZipArchive::new(file)
            .and_then(|mut zip| zip.extract(&new))
            .context("The new version could not be unpacked")?;
        if !new.join(APP).is_file() || !new.join(RUNNER).join("lib").is_dir() {
            bail!("The new version is not complete");
        }
        // Only now, as it says that everything is there.
        write_whole(&workshop.join(NOTE), &serde_json::to_vec_pretty(&release)?)?;
        Ok(Some(release.version))
    }
}

/// Returns the checksum.
fn save(
    from: Box<dyn Read>,
    to: &mut File,
    size: Option<u64>,
    show: &dyn Fn(u8),
) -> Result<String> {
    let mut from = from.take(LARGEST);
    let mut sum = Sha256::new();
    let mut piece = vec![0; 256 << 10];
    let (mut done, mut shown) = (0, 0);
    loop {
        let count = from
            .read(&mut piece)
            .context("The download was interrupted")?;
        if count == 0 {
            break;
        }
        sum.update(&piece[..count]);
        to.write_all(&piece[..count])
            .context("The new version could not be saved")?;
        done += count as u64;
        let percent = size.map_or(0, |size| (done * 100 / size.max(1)).min(100) as u8);
        if percent != shown {
            shown = percent;
            show(percent);
        }
    }
    to.sync_all()?;
    Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn from_the_web() -> Fetch {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        // Slow connections need their time.
        .timeout_recv_body(Some(Duration::from_secs(60 * 60)))
        .build()
        .new_agent();
    Box::new(move |address| {
        let answer = match agent.get(address).call() {
            Err(ureq::Error::StatusCode(404)) => bail!("No version has been published yet"),
            answer => answer.context("GitHub could not be reached")?,
        };
        let body = answer.into_body();
        let size = body.content_length();
        Ok((Box::new(body.into_reader()), size))
    })
}

/// `None` if another program holds it. Let go by dropping the file.
fn hold(workshop: &Path) -> Result<Option<File>> {
    let file = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(workshop.join(LOCK))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

fn ready(workshop: &Path) -> Option<Release> {
    serde_json::from_slice(&fs::read(workshop.join(NOTE)).ok()?).ok()
}

/// Throws away a version that was downloaded. The note goes first, as it says that it is whole.
fn clear(workshop: &Path) -> std::io::Result<()> {
    let fine = |result: std::io::Result<()>| match result {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    fine(fs::remove_file(workshop.join(NOTE)))?;
    fine(fs::remove_dir_all(workshop.join(NEW)))
}

fn sign() -> String {
    std::env::var(SIGN).unwrap_or_default()
}

/// Call this first of all. If a new version waits, it takes the place of this one and is started.
/// Returns whether that happened, and this program is to end.
///
/// `saved_in` is where the user's own things are.
pub fn at_start(saved_in: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(workshop) = exe.parent().map(|folder| folder.join(WORKSHOP)) else {
        return false;
    };
    if !workshop.is_dir() {
        return false;
    }
    let waits = ready(&workshop).filter(|r| number().is_none_or(|own| r.build > own));
    if waits.is_none() || sign() == UPDATED {
        std::thread::spawn(move || tidy(&workshop));
        return false;
    }
    // The program that was just closed may still be about to end.
    let patience = match sign() == RESTARTED {
        true => Duration::from_secs(6),
        false => Duration::from_millis(600),
    };
    let result = put_in_place(&exe, saved_in, patience).and_then(|()| {
        Command::new(&exe)
            .args(std::env::args_os().skip(1))
            .env(SIGN, UPDATED)
            .spawn()
            .context("The new version could not be started")
    });
    match result {
        Ok(_) => true,
        Err(error) => {
            let _ = PROBLEM.set(format!("The new version is not used yet. {error:#}"));
            false
        }
    }
}

/// Removes what an update left, which the program it replaced may have kept in use for a while.
fn tidy(workshop: &Path) {
    for _ in 0..20 {
        let Ok(Some(_held)) = hold(workshop) else {
            return;
        };
        let old = fs::read_dir(workshop).into_iter().flatten().flatten();
        let old = old.filter(|e| e.file_name().to_string_lossy().starts_with(OLD));
        let left = old
            .filter(|e| fs::remove_dir_all(e.path()).is_err())
            .count();
        // It may be one that is older than this program.
        let _ = clear(workshop);
        if left == 0 {
            return;
        }
        drop(_held);
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Puts the version that waits beside `exe` in its place. Either all of it is, or nothing changes.
pub fn put_in_place(exe: &Path, saved_in: &Path, patience: Duration) -> Result<()> {
    let folder = exe.parent().context("The app is in no folder")?;
    let workshop = folder.join(WORKSHOP);
    let Some(_held) = hold(&workshop)? else {
        bail!("Another BReader is busy with it");
    };
    let new = workshop.join(NEW);
    // Part by part, so that whatever else is in these folders stays.
    let mut parts = Vec::new();
    if let Ok(all) = fs::read_dir(new.join(RUNNER)) {
        for part in all {
            let name = part?.file_name();
            parts.push((
                new.join(RUNNER).join(&name),
                folder.join(RUNNER).join(&name),
            ));
        }
    }
    // Last, so that a start after a power cut finds the rest still waiting and goes on.
    if new.join(APP).is_file() {
        parts.push((new.join(APP), exe.to_owned()));
    }
    let real = |path: &Path| fs::canonicalize(path).ok();
    let saved_in = real(saved_in);
    for (_, place) in &parts {
        if let (Some(place), Some(saved_in)) = (real(place), &saved_in)
            && saved_in.starts_with(place)
        {
            bail!("Your save folder is inside of the app's own files. Choose another one first");
        }
    }

    fs::create_dir_all(folder.join(RUNNER))?;
    // Not removed here, as this very program is among it.
    let old = tempfile::Builder::new()
        .prefix(OLD)
        .tempdir_in(&workshop)?
        .keep();
    let start = Instant::now();
    loop {
        match exchange(&parts, &old) {
            Ok(()) => break,
            Err(_) if start.elapsed() < patience => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                let _ = fs::remove_dir(&old);
                return Err(error).context(
                    "The app's files are in use. Close all BReader windows and start it again",
                );
            }
        }
    }
    // What is left of it would do no harm: this program is the new one by now.
    let _ = clear(&workshop);
    Ok(())
}

/// Moves the old parts away and the new ones in, or puts everything back.
fn exchange(parts: &[(PathBuf, PathBuf)], old: &Path) -> std::io::Result<()> {
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut go = |from: &Path, to: &Path| {
        fs::rename(from, to)?;
        moved.push((from.to_owned(), to.to_owned()));
        Ok(())
    };
    let result = parts.iter().enumerate().try_for_each(|(at, (new, place))| {
        if place.try_exists()? {
            go(place, &old.join(at.to_string()))?;
        }
        go(new, place)
    });
    if result.is_err() {
        for (from, to) in moved.iter().rev() {
            let _ = fs::rename(to, from);
        }
    }
    result
}

/// Starts the app again once it has closed. The caller closes it.
pub fn restart_after() {
    RESTART.store(true, Ordering::Relaxed);
}

/// Call this after the window has closed.
pub fn at_end(exe: Option<PathBuf>) {
    if RESTART.load(Ordering::Relaxed)
        && let Some(exe) = exe
    {
        let _ = Command::new(exe).env(SIGN, RESTARTED).spawn();
    }
}
