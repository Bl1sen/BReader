//! RAR and 7z often pack all pages as one stream, so a page cannot be read without those before it.
//! A thread unpacks them once, in order, into a temporary folder, and readers wait for their page.

use super::{
    Files, INFO, LARGEST_PAGE,
    names::{is_picture, natural},
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, SystemTime},
};
use tempfile::TempDir;

const PREFIX: &str = "manga-reader-pages-";
/// An archive may not fill the disk.
const LARGEST_BOOK: u64 = 8 << 30;
const LARGEST_INFO: u64 = 16 << 20;
const PASSWORD: &str = "This file is protected by a password";
const DAMAGED: &str = "This file is damaged or was not copied completely";

#[derive(Clone)]
enum State {
    Waiting,
    Ready,
    Failed(String),
}

struct Shared {
    folder: TempDir,
    pages: HashMap<String, usize>,
    states: Mutex<Vec<State>>,
    changed: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn file(&self, page: usize) -> PathBuf {
        self.folder.path().join(page.to_string())
    }

    fn set(&self, page: usize, state: State) {
        self.states.lock().unwrap_or_else(|e| e.into_inner())[page] = state;
        self.changed.notify_all();
    }

    /// Stores one page. Returns false once nobody wants the pages any more.
    fn keep(&self, name: &str, data: &mut dyn Read, total: &mut u64) -> Result<bool> {
        if let Some(&page) = self.pages.get(name) {
            let mut file = File::create(self.file(page))?;
            let size = std::io::copy(&mut data.take(LARGEST_PAGE + 1), &mut file)?;
            *total += size;
            if *total > LARGEST_BOOK {
                bail!("This file is too large to unpack");
            }
            self.set(
                page,
                if size > LARGEST_PAGE {
                    State::Failed("This page is too large".into())
                } else {
                    State::Ready
                },
            );
        }
        Ok(!self.stop.load(Ordering::Relaxed))
    }
}

pub struct Unpacked {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Unpacked {
    fn start(
        names: Vec<String>,
        unpack: impl FnOnce(&Shared) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        let mut names: Vec<_> = names.into_iter().filter(|n| is_picture(n)).collect();
        names.sort_by(|a, b| natural(a, b));
        names.dedup();
        let shared = Arc::new(Shared {
            folder: temporary_folder()?,
            states: Mutex::new(vec![State::Waiting; names.len()]),
            pages: names.into_iter().enumerate().map(|(i, n)| (n, i)).collect(),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let theirs = shared.clone();
        let worker = std::thread::Builder::new()
            .name("unpack".into())
            .spawn(move || {
                let result = crate::no_panic(|| unpack(&theirs));
                // Whatever is still missing now will never come.
                let why = result
                    .err()
                    .map_or(DAMAGED.into(), |error| error.to_string());
                let mut states = theirs.states.lock().unwrap_or_else(|e| e.into_inner());
                for state in states.iter_mut() {
                    if matches!(state, State::Waiting) {
                        *state = State::Failed(why.clone());
                    }
                }
                theirs.changed.notify_all();
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        Files::cancel(self);
        if let Some(worker) = self.worker.take() {
            // The folder can only be removed once nothing writes to it.
            let _ = worker.join();
        }
    }
}

impl Files for Unpacked {
    fn count(&self) -> usize {
        self.shared.pages.len()
    }

    fn read(&self, page: usize) -> Result<Vec<u8>> {
        let states = self.shared.states.lock().unwrap_or_else(|e| e.into_inner());
        let states = self
            .shared
            .changed
            .wait_while(states, |s| matches!(s[page], State::Waiting))
            .unwrap_or_else(|e| e.into_inner());
        if let State::Failed(why) = &states[page] {
            return Err(anyhow!("{why}"));
        }
        drop(states);
        Ok(std::fs::read(self.shared.file(page))?)
    }

    fn cancel(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

pub fn rar(path: &Path) -> Result<Unpacked> {
    let explain = |error: unrar::error::UnrarError| match error.code {
        unrar::error::Code::MissingPassword | unrar::error::Code::BadPassword => anyhow!(PASSWORD),
        _ => anyhow!(DAMAGED),
    };
    let mut names = Vec::new();
    for entry in unrar::Archive::new(path)
        .open_for_listing()
        .map_err(explain)?
    {
        let entry = entry.map_err(explain)?;
        if entry.is_encrypted() {
            bail!(PASSWORD);
        }
        names.push(entry.filename.to_string_lossy().into_owned());
    }
    let path = path.to_owned();
    Unpacked::start(names, move |shared| {
        let mut total = 0;
        let mut archive = unrar::Archive::new(&path)
            .open_for_processing()
            .map_err(explain)?;
        while let Some(entry) = archive.read_header().map_err(explain)? {
            let name = entry.entry().filename.to_string_lossy().into_owned();
            let wanted =
                shared.pages.contains_key(&name) && entry.entry().unpacked_size <= LARGEST_PAGE;
            if wanted {
                let (bytes, next) = entry.read().map_err(explain)?;
                if !shared.keep(&name, &mut bytes.as_slice(), &mut total)? {
                    break;
                }
                archive = next;
            } else {
                archive = entry.skip().map_err(explain)?;
            }
        }
        Ok(())
    })
}

pub fn seven_zip(path: &Path) -> Result<Unpacked> {
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let explain = |error: Error| match error {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => anyhow!(PASSWORD),
        _ => anyhow!(DAMAGED),
    };
    let mut archive = ArchiveReader::open(path, Password::empty()).map_err(explain)?;
    let names = archive
        .archive()
        .files
        .iter()
        .filter(|f| !f.is_directory)
        .map(|f| f.name.clone())
        .collect();
    Unpacked::start(names, move |shared| {
        let mut total = 0;
        let mut trouble = None;
        archive
            .for_each_entries_with_decision(|entry, data| {
                Ok(match shared.keep(&entry.name, data, &mut total) {
                    Ok(true) => sevenz_rust2::EntryDecision::Continue,
                    Ok(false) => sevenz_rust2::EntryDecision::Stop,
                    Err(error) => {
                        trouble = Some(error);
                        sevenz_rust2::EntryDecision::Stop
                    }
                })
            })
            .map_err(explain)?;
        trouble.map_or(Ok(()), Err)
    })
}

/// The text of ComicInfo.xml, if there is one.
pub fn rar_info(path: &Path) -> Result<Option<String>> {
    let is_info = |name: &Path| name.file_name().is_some_and(|n| n == INFO);
    let mut listed = unrar::Archive::new(path).open_for_listing()?;
    if !listed.any(|e| e.is_ok_and(|e| is_info(&e.filename) && e.unpacked_size < LARGEST_INFO)) {
        return Ok(None);
    }
    let mut archive = unrar::Archive::new(path).open_for_processing()?;
    while let Some(entry) = archive.read_header()? {
        if is_info(&entry.entry().filename) {
            let (bytes, _) = entry.read()?;
            return Ok(Some(String::from_utf8_lossy(&bytes).into_owned()));
        }
        archive = entry.skip()?;
    }
    Ok(None)
}

pub fn seven_zip_info(path: &Path) -> Result<Option<String>> {
    let mut archive = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())?;
    let files = &archive.archive().files;
    let is_info = |name: &str| name.rsplit(['/', '\\']).next() == Some(INFO);
    let found = files
        .iter()
        .find(|f| is_info(&f.name) && f.size < LARGEST_INFO)
        .map(|f| f.name.clone());
    let Some(name) = found else {
        return Ok(None);
    };
    let bytes = archive.read_file(&name)?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// For the pages of one book. `clear_leftovers` finds it if the app is ended by force.
pub fn temporary_folder() -> Result<TempDir> {
    tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir()
        .context("There is no room for temporary files")
}

/// Removes folders left behind when the app was ended by force.
pub fn clear_leftovers() {
    let old = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
    for entry in std::fs::read_dir(std::env::temp_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let ours = entry.file_name().to_string_lossy().starts_with(PREFIX);
        let changed = entry.metadata().and_then(|m| m.modified());
        if ours && changed.is_ok_and(|time| time < old) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}
