//! Manga from the internet. The app itself knows no site: extension stores are added by their
//! links, their extensions are installed from there, and `runner` runs them.

mod bridge;
pub mod browser;
pub mod catalogue;
mod chapter;
#[cfg(windows)]
mod devtools;
pub mod filters;
pub mod migrate;
mod names;
pub mod runner;
pub mod shop;
#[cfg(windows)]
mod webviews;
#[cfg(windows)]
mod window;

use crate::home::write_whole;
use anyhow::{Context, Result, bail};
use browser::{Challenge, Session, Visit, host};
pub use chapter::chapter_title;
pub use names::{
    chapter_id, choices, cover_id, either, icon_id, is_online, is_picture, series_id, series_of,
};
use runner::Runner;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shop::{Extension, Shop};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const LARGEST_JAR: u64 = 64 << 20;
const LARGEST_ICON: u64 = 4 << 20;
const LIST_FILE: &str = "online.json";
/// What the browser window keeps, such as the sessions of sites.
const BROWSER: &str = "browser";
/// Different sites that may want a check for one question, such as one for its pictures.
const CHECKS: usize = 3;

/// A store that was added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub link: String,
    pub name: String,
    /// Kept from when it was added. Extensions signed by anyone else are refused.
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub lang: String,
    #[serde(rename = "supportsLatest", default)]
    pub latest: bool,
    /// The address of the site, if there is one.
    #[serde(rename = "baseUrl", default, skip_serializing_if = "String::is_empty")]
    pub base: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub package: String,
    pub name: String,
    pub version: String,
    pub code: u64,
    pub key: String,
    pub icon: String,
    pub adult: bool,
    pub sources: Vec<Source>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub stores: Vec<Store>,
    pub installed: Vec<Installed>,
    /// What each store offers, in the same order.
    #[serde(skip)]
    pub offers: Vec<Arc<Vec<Extension>>>,
}

impl State {
    pub fn source(&self, id: &str) -> Option<&Source> {
        let mut all = self.installed.iter().flat_map(|i| &i.sources);
        all.find(|s| s.id == id)
    }

    /// The newer version of an installed extension in the store it came from, if there is one.
    pub fn update(&self, installed: &Installed) -> Option<(&Extension, &str)> {
        let mut stores = self.stores.iter().zip(&self.offers);
        stores.find_map(|(store, offers)| {
            let same = |e: &&Extension| {
                e.package == installed.package && e.code > installed.code && e.jar.is_some()
            };
            let new = offers.iter().find(same)?;
            (store.key == installed.key).then_some((new, store.key.as_str()))
        })
    }
}

/// A manga as its source describes it. The source gets it back with later questions, so it is
/// kept whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Manga(pub Value);

impl Manga {
    fn text(&self, name: &str) -> &str {
        self.0[name].as_str().unwrap_or_default().trim()
    }

    pub fn url(&self) -> &str {
        self.0["url"].as_str().unwrap_or_default()
    }

    pub fn title(&self) -> &str {
        match self.text("title") {
            "" => "No title",
            title => title,
        }
    }

    pub fn cover(&self) -> &str {
        self.text("thumbnailUrl")
    }

    pub fn description(&self) -> &str {
        self.text("description")
    }

    pub fn genres(&self) -> &str {
        self.text("genre")
    }

    /// Author and artist, once if they are the same.
    pub fn makers(&self) -> String {
        match (self.text("author"), self.text("artist")) {
            (one, two) if one == two || two.is_empty() => one.to_owned(),
            ("", two) => two.to_owned(),
            (one, two) => format!("{one}, {two}"),
        }
    }

    pub fn status(&self) -> &'static str {
        match self.0["status"].as_u64() {
            Some(1) => "Ongoing",
            Some(2) => "Completed",
            Some(3) => "Licensed",
            Some(4) => "Publishing finished",
            Some(5) => "Cancelled",
            Some(6) => "On hiatus",
            _ => "",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Chapter(pub Value);

impl Chapter {
    pub fn url(&self) -> &str {
        self.0["url"].as_str().unwrap_or_default()
    }

    pub fn number(&self) -> Option<f64> {
        let own = self.0["chapterNumber"].as_f64().filter(|n| *n >= 0.0);
        // Most sources leave it to the app to read it from the name.
        own.or_else(|| crate::shelf::chapter_number(self.0["name"].as_str()?))
    }

    pub fn name(&self) -> String {
        match (
            self.0["name"].as_str().unwrap_or_default().trim(),
            self.number(),
        ) {
            ("", Some(number)) => format!("Chapter {number}"),
            ("", None) => "Chapter".to_owned(),
            (name, _) => name.to_owned(),
        }
    }

    /// Who translated it.
    pub fn group(&self) -> &str {
        self.0["scanlator"].as_str().unwrap_or_default().trim()
    }
}

/// A manga from a source, with its chapters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Series {
    /// The source's id and name.
    pub source: String,
    pub site: String,
    pub manga: Manga,
    /// In reading order.
    #[serde(skip)]
    pub chapters: Vec<Chapter>,
}

impl Series {
    pub fn id(&self) -> String {
        series_id(&self.source, self.manga.url())
    }

    pub fn cover_id(&self) -> String {
        cover_id(&self.source, self.manga.cover())
    }

    pub fn chapter_id(&self, chapter: &Chapter) -> String {
        chapter_id(&self.id(), chapter.url())
    }

    /// Puts old chapters back that the source does not have any more, if they are to be `kept`.
    pub fn keep(&mut self, old: &[Chapter], kept: impl Fn(&str) -> bool) {
        let mut after = 0;
        for chapter in old {
            let same = |c: &Chapter| c.url() == chapter.url();
            if let Some(at) = self.chapters.iter().position(same) {
                after = at + 1;
            } else if kept(&self.chapter_id(chapter)) {
                self.chapters.insert(after, chapter.clone());
                after += 1;
            }
        }
    }

    /// The chapter to read after this one. Another translation of the same chapter is not.
    /// Only those that are `shown` count.
    pub fn next(&self, place: usize, shown: impl Fn(&Chapter) -> bool) -> Option<usize> {
        let number = self.chapters.get(place)?.number();
        (place + 1..self.chapters.len())
            .filter(|&at| shown(&self.chapters[at]))
            .find(|&at| number.is_none() || self.chapters[at].number() != number)
    }
}

/// One page of a list on a site.
#[derive(Debug, Default)]
pub struct Found {
    pub manga: Vec<Manga>,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum List {
    Popular,
    Latest,
    Search(String),
    /// A search with the source's own filters, as chosen.
    Filtered(String, Vec<filters::Filter>),
}

/// Why a source is asked for the chapters of a series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Its page was opened. An answer from a few minutes ago is good enough.
    Opened,
    /// The user wants to know what is new, so the site itself has to answer.
    Wanted,
    /// Nobody is there to pass a check.
    Background,
}

/// Something in an extension that can be set, such as the address of a server.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub key: String,
    pub title: String,
    pub summary: String,
    pub enabled: bool,
    #[serde(rename = "type")]
    pub kind: String,
    pub value: Value,
    /// The choices as shown, and what each is called in the extension.
    pub entries: Vec<String>,
    pub values: Vec<String>,
}

impl Default for Setting {
    fn default() -> Self {
        Self {
            key: String::new(),
            title: String::new(),
            summary: String::new(),
            enabled: true,
            kind: String::new(),
            value: Value::Null,
            entries: Vec::new(),
            values: Vec::new(),
        }
    }
}

/// Answers the questions of a source. Tests put something else in the runner's place.
pub trait Answers: Send + Sync {
    fn call(&self, what: &str, with: Value, stop: &dyn Fn() -> bool) -> Result<Value>;
    fn is_running(&self) -> bool;

    /// Like `call`, and says how far a download is, in percent, if that is known.
    fn follow(
        &self,
        what: &str,
        with: Value,
        stop: &dyn Fn() -> bool,
        _told: &dyn Fn(u8),
    ) -> Result<Value> {
        self.call(what, with, stop)
    }

    /// Closes the hidden browser of the extensions, if it runs.
    fn stop_browser(&self) {}
}

impl Answers for Runner {
    fn call(&self, what: &str, with: Value, stop: &dyn Fn() -> bool) -> Result<Value> {
        Runner::call(self, what, with, stop)
    }

    fn is_running(&self) -> bool {
        Runner::is_running(self)
    }

    fn stop_browser(&self) {
        Runner::stop_browser(self)
    }

    fn follow(
        &self,
        what: &str,
        with: Value,
        stop: &dyn Fn() -> bool,
        told: &dyn Fn(u8),
    ) -> Result<Value> {
        Runner::follow(self, what, with, stop, told)
    }
}

/// Opens the browser window and waits for it.
type Browse = Box<dyn Fn(&Visit, &dyn Fn() -> bool) -> Result<Session> + Send + Sync>;
type Start = Box<dyn Fn(&Path) -> Result<Arc<dyn Answers>> + Send + Sync>;

/// Started with the first question, as many people never ask one.
#[derive(Default)]
struct Running {
    runner: Option<Arc<dyn Answers>>,
    /// The extensions it has loaded, by package, with their sources as they are now.
    loaded: HashMap<String, Vec<Source>>,
}

/// Everything here may take long, except `state`, so it is not for the window's own thread.
pub struct Online {
    folder: PathBuf,
    start: Start,
    state: Mutex<Arc<State>>,
    running: Mutex<Running>,
    agent: ureq::Agent,
    /// Asks the catalogue, not before the time beside it.
    ask: catalogue::Ask,
    next_question: Mutex<Instant>,
    browse: Browse,
    /// Held while the window is open, so there is never a second one.
    /// Says when it was last closed, by the name of the site.
    window: Mutex<HashMap<String, Instant>>,
    /// The site it is open for.
    checking: Mutex<Option<String>>,
    /// How often it has been closed.
    checks: AtomicUsize,
    /// Called when the window opens.
    wake: Box<dyn Fn() + Send + Sync>,
    closed: AtomicBool,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

impl Online {
    pub fn new(folder: PathBuf) -> Self {
        Self::with(folder, |data| {
            let program = runner::folder().context(
                "The \"runner\" folder is missing. It belongs next to the app, where the \
                 download has it",
            )?;
            // `data` is the runner's own folder, beside the browser's.
            let browser = bridge::open_browser(
                std::env::current_exe()?,
                data.parent().unwrap_or(data).join(BROWSER),
                data.join("webviews.log"),
            );
            Ok(Arc::new(Runner::start(&program, data, browser)?))
        })
    }

    pub fn with(
        folder: PathBuf,
        start: impl Fn(&Path) -> Result<Arc<dyn Answers>> + Send + Sync + 'static,
    ) -> Self {
        let state: State = std::fs::read(folder.join(LIST_FILE))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .tls_config(tls)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .new_agent();
        let online = Self {
            folder,
            start: Box::new(start),
            state: Mutex::new(Arc::new(state)),
            running: Mutex::default(),
            ask: catalogue::usual(agent.clone()),
            next_question: Mutex::new(Instant::now()),
            agent,
            browse: Box::new(|visit, stop| visit.open(&std::env::current_exe()?, stop)),
            window: Mutex::default(),
            checking: Mutex::default(),
            checks: AtomicUsize::new(0),
            wake: Box::new(|| {}),
            closed: AtomicBool::new(false),
        };
        online.sweep();
        online
    }

    /// For tests, which have a catalogue of their own.
    pub fn asking(mut self, ask: catalogue::Ask) -> Self {
        self.ask = ask;
        self
    }

    /// For tests, which have nobody to pass a check.
    pub fn browsing(
        mut self,
        browse: impl Fn(&Visit, &dyn Fn() -> bool) -> Result<Session> + Send + Sync + 'static,
    ) -> Self {
        self.browse = Box::new(browse);
        self
    }

    /// `wake` is called when the browser window opens, and is followed by an answer once it closed.
    pub fn waking(mut self, wake: impl Fn() + Send + Sync + 'static) -> Self {
        self.wake = Box::new(wake);
        self
    }

    /// The site whose check is waiting for the user in the browser window.
    pub fn checking(&self) -> Option<String> {
        lock(&self.checking).clone()
    }

    /// Changes whenever something that a site refused may work now.
    pub fn checks(&self) -> usize {
        self.checks.load(Ordering::Relaxed)
    }

    /// Closes the browser window for good, as the app ends.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    pub fn state(&self) -> Arc<State> {
        lock(&self.state).clone()
    }

    fn change(&self, change: impl FnOnce(&mut State)) -> Result<()> {
        let mut state = lock(&self.state);
        let new = Arc::make_mut(&mut state);
        change(new);
        std::fs::create_dir_all(&self.folder)?;
        let file = self.folder.join(LIST_FILE);
        write_whole(&file, &serde_json::to_vec_pretty(new)?)
            .context("Your extensions could not be saved")
    }

    fn jars(&self) -> PathBuf {
        self.folder.join("extensions")
    }

    fn jar(&self, package: &str, code: u64) -> PathBuf {
        self.jars().join(format!("{package}-{code}.jar"))
    }

    /// Windows cannot delete an extension while it runs, so old ones go at the next start.
    fn sweep(&self) {
        let state = self.state();
        let keep: HashSet<PathBuf> = state
            .installed
            .iter()
            .map(|i| self.jar(&i.package, i.code))
            .collect();
        for file in std::fs::read_dir(self.jars())
            .into_iter()
            .flatten()
            .flatten()
        {
            if !keep.contains(&file.path()) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    fn download(&self, link: &str, largest: u64) -> Result<Vec<u8>> {
        let mut answer = self.agent.get(link).call().map_err(|error| match error {
            ureq::Error::StatusCode(404) => anyhow::anyhow!("There is nothing at {link}"),
            error => anyhow::anyhow!("{link} could not be loaded: {error}"),
        })?;
        let body = answer.body_mut().with_config().limit(largest);
        body.read_to_vec()
            .with_context(|| format!("{link} could not be loaded"))
    }

    fn shop(&self, link: &str) -> Result<Shop> {
        let mut shop = shop::read(&self.download(link, LARGEST_JAR)?)?;
        if let Some(more) = shop.elsewhere.take() {
            shop.extensions = shop::read_elsewhere(&self.download(&more, LARGEST_JAR)?)?;
        }
        Ok(shop)
    }

    /// Adds the store behind a pasted link. Returns its name.
    pub fn add_store(&self, pasted: &str) -> Result<String> {
        let link = shop::address(pasted)?;
        if self.state().stores.iter().any(|s| s.link == link) {
            bail!("This store is in your list already");
        }
        let shop = self.shop(&link)?;
        if shop.extensions.iter().all(|e| e.jar.is_none()) {
            bail!("The extensions in this store only run on Android");
        }
        let store = Store {
            link,
            name: shop.name.clone(),
            key: shop.key,
        };
        self.change(|state| {
            state.offers.resize(state.stores.len(), Arc::default());
            state.stores.push(store);
            state.offers.push(Arc::new(shop.extensions));
        })?;
        Ok(shop.name)
    }

    /// Takes a store out of the list. What was installed from it stays.
    pub fn remove_store(&self, link: &str) -> Result<()> {
        self.change(|state| {
            if let Some(at) = state.stores.iter().position(|s| s.link == link) {
                state.stores.remove(at);
                if at < state.offers.len() {
                    state.offers.remove(at);
                }
            }
        })
    }

    /// Asks every store what it has now. One that fails keeps its old list.
    pub fn refresh(&self) -> Result<()> {
        let mut problems = Vec::new();
        for store in self.state().stores.iter() {
            let shop = self.shop(&store.link).and_then(|shop| {
                if shop.key != store.key {
                    bail!(
                        "It is signed by someone else than when you added it. If you still trust \
                         it, remove it and add it again"
                    );
                }
                Ok(shop)
            });
            match shop {
                Ok(shop) => self.change(|state| {
                    state.offers.resize(state.stores.len(), Arc::default());
                    if let Some(at) = state.stores.iter().position(|s| s.link == store.link) {
                        state.offers[at] = Arc::new(shop.extensions);
                    }
                })?,
                Err(error) => problems.push(format!("{}: {error:#}", store.name)),
            }
        }
        if !problems.is_empty() {
            bail!("{}", problems.join("\n"));
        }
        Ok(())
    }

    /// Downloads an extension and tries it. `key` is that of its store.
    pub fn install(&self, extension: &Extension, key: &str) -> Result<()> {
        let link = extension.jar.as_deref();
        let link = link.context("This extension only runs on Android")?;
        let file = self.jar(&extension.package, extension.code);
        // It may still be there after it was removed, and in use, so that it cannot be replaced.
        if !file.exists() {
            std::fs::create_dir_all(self.jars())?;
            write_whole(&file, &self.download(link, LARGEST_JAR)?)?;
        }
        let sources = {
            let mut running = lock(&self.running);
            let runner = self.runner(&mut running)?;
            load(&*runner, &file, key).inspect(|sources| {
                running
                    .loaded
                    .insert(extension.package.clone(), sources.clone());
            })
        };
        let sources = match sources {
            Ok(sources) => sources,
            Err(error) => {
                let _ = std::fs::remove_file(&file);
                return Err(error);
            }
        };
        let old = self.state();
        let old = old
            .installed
            .iter()
            .find(|i| i.package == extension.package);
        self.change(|state| {
            state.installed.retain(|i| i.package != extension.package);
            state.installed.push(Installed {
                package: extension.package.clone(),
                name: extension.name.clone(),
                version: extension.version.clone(),
                code: extension.code,
                key: key.to_owned(),
                icon: extension.icon.clone(),
                adult: extension.warning == shop::ADULT,
                sources,
            });
            state.installed.sort_by_key(|i| i.name.to_lowercase());
        })?;
        if let Some(old) = old.filter(|old| old.code != extension.code) {
            let _ = std::fs::remove_file(self.jar(&old.package, old.code));
        }
        Ok(())
    }

    pub fn uninstall(&self, package: &str) -> Result<()> {
        let state = self.state();
        self.change(|state| state.installed.retain(|i| i.package != package))?;
        lock(&self.running).loaded.remove(package);
        if let Some(old) = state.installed.iter().find(|i| i.package == package) {
            let _ = std::fs::remove_file(self.jar(package, old.code));
        }
        Ok(())
    }

    /// The runner, started again if it has stopped.
    fn runner(&self, running: &mut Running) -> Result<Arc<dyn Answers>> {
        if let Some(runner) = running.runner.as_ref().filter(|r| r.is_running()) {
            return Ok(runner.clone());
        }
        let runner = (self.start)(&self.folder.join("runner"))?;
        running.loaded.clear();
        running.runner = Some(runner.clone());
        Ok(runner)
    }

    /// The runner with the extension of this source in it, and the source as it is now.
    fn ready(&self, source: &str) -> Result<(Arc<dyn Answers>, Source)> {
        let state = self.state();
        let has = |i: &&Installed| i.sources.iter().any(|s| s.id == source);
        let installed = state.installed.iter().find(has).context(
            "The extension for this source is not installed. You find it under Online sources",
        )?;
        let mut running = lock(&self.running);
        let runner = self.runner(&mut running)?;
        if !running.loaded.contains_key(&installed.package) {
            let file = self.jar(&installed.package, installed.code);
            let sources = load(&*runner, &file, &installed.key)
                .with_context(|| format!("{} could not be started", installed.name))?;
            running.loaded.insert(installed.package.clone(), sources);
        }
        let mut now = running.loaded[&installed.package].iter();
        let now = now.find(|s| s.id == source).cloned();
        Ok((runner, now.context("The extension has lost this source")?))
    }

    /// Asks a source something, after loading its extension if that has not been done.
    fn ask(
        &self,
        source: &str,
        what: &str,
        mut with: Value,
        stop: &dyn Fn() -> bool,
    ) -> Result<Value> {
        let (runner, _) = self.ready(source)?;
        with["source"] = source.into();
        runner.call(what, with, stop)
    }

    /// Like `ask` for a picture, or `ask_checked` with `checked`. Returns the file it is in.
    fn load_picture(
        &self,
        source: &str,
        with: Value,
        checked: bool,
        stop: &dyn Fn() -> bool,
        told: &dyn Fn(u8),
    ) -> Result<Value> {
        let ask = || {
            let (runner, _) = self.ready(source)?;
            let mut with = with.clone();
            with["source"] = source.into();
            runner.follow("download", with, stop, told)
        };
        if checked {
            self.checked(&ask, stop)
        } else {
            ask()
        }
    }

    /// Like `ask`, for what the user is waiting for: if the site wants to check its visitor first,
    /// the user can do that in a window, and then the site is asked again.
    fn ask_checked(
        &self,
        source: &str,
        what: &str,
        with: Value,
        stop: &dyn Fn() -> bool,
    ) -> Result<Value> {
        self.checked(&|| self.ask(source, what, with.clone(), stop), stop)
    }

    fn checked(&self, ask: &dyn Fn() -> Result<Value>, stop: &dyn Fn() -> bool) -> Result<Value> {
        let mut checked = HashSet::new();
        loop {
            let began = Instant::now();
            let error = match ask() {
                Ok(answer) => return Ok(answer),
                Err(error) => error,
            };
            let Some(challenge) = error.downcast_ref::<Challenge>() else {
                return Err(error);
            };
            let url = challenge.url.clone();
            if checked.len() == CHECKS || !checked.insert(host(&url).to_owned()) {
                return Err(Challenge { url, again: true }.into());
            }
            self.visit(&url, false, began, stop)?;
        }
    }

    /// Opens the browser window, and gives the runner what the site left there. Whoever asked the
    /// site before another thread's window was closed does not get one of their own.
    fn visit(&self, url: &str, stay: bool, began: Instant, stop: &dyn Fn() -> bool) -> Result<()> {
        let stop = || stop() || self.closed.load(Ordering::Relaxed);
        let mut closed = loop {
            if stop() {
                bail!("Cancelled");
            }
            match self.window.try_lock() {
                Ok(closed) => break closed,
                Err(TryLockError::Poisoned(closed)) => break closed.into_inner(),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let site = host(url).to_owned();
        if !stay && closed.get(&site).is_some_and(|at| *at >= began) {
            return Ok(());
        }
        // The folder is not moved while the browser writes in it.
        let _using = crate::home::using(&self.folder);
        *lock(&self.checking) = Some(site.clone());
        (self.wake)();
        let visit = Visit {
            url: url.to_owned(),
            folder: self.folder.join(BROWSER),
            stay,
        };
        let session = crate::no_panic(|| (self.browse)(&visit, &stop));
        *lock(&self.checking) = None;
        let taken = session.and_then(|session| {
            let runner = self.runner(&mut lock(&self.running))?;
            let with = json!({"url": url, "agent": session.agent, "cookies": session.cookies});
            runner.call("session", with, &stop)
        });
        closed.insert(site, Instant::now());
        self.checks.fetch_add(1, Ordering::Relaxed);
        taken.map(drop)
    }

    /// Opens the site of a source in the browser window until the user closes it.
    pub fn open_site(&self, source: &str) -> Result<()> {
        let (_, source) = self.ready(source)?;
        if source.base.is_empty() {
            bail!("{} has no site to open", source.name);
        }
        self.visit(&source.base, true, Instant::now(), &|| false)
    }

    pub fn has_sessions(&self) -> bool {
        self.folder.join(BROWSER).is_dir()
    }

    /// Forgets everything that sites know this app by, as if it had never been there.
    pub fn forget_sessions(&self) -> Result<()> {
        let Ok(_closed) = self.window.try_lock() else {
            bail!("Close the browser window first");
        };
        let runner = self.runner(&mut lock(&self.running))?;
        // It keeps its files open.
        runner.stop_browser();
        runner.call("forgetSessions", json!({}), &|| false)?;
        let folder = self.folder.join(BROWSER);
        let start = Instant::now();
        // The browser lets go of its files a moment after its window is closed.
        while let Err(error) = std::fs::remove_dir_all(&folder) {
            if !folder.exists() {
                break;
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(error).context("The browser's own files could not be deleted");
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    pub fn list(&self, source: &str, list: &List, page: usize) -> Result<Found> {
        let (what, with) = match list {
            List::Popular => ("popular", json!({"page": page})),
            List::Latest => ("latest", json!({"page": page})),
            List::Search(query) => ("search", json!({"page": page, "query": query})),
            List::Filtered(query, filters) => (
                "search",
                json!({"page": page, "query": query, "filters": filters}),
            ),
        };
        found(self.ask_checked(source, what, with, &|| false)?)
    }

    /// The filters the source has for its searches.
    pub fn filters(&self, source: &str) -> Result<Vec<filters::Filter>> {
        let json = self.ask_checked(source, "filters", json!({}), &|| false)?;
        Ok(filters::read(&json))
    }

    /// The first page of a search among many. Unless it is `checked`, a site that wants a check is
    /// an error with its `Challenge`, as a window for each of them would be too much.
    pub fn search(
        &self,
        source: &str,
        query: &str,
        checked: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Found> {
        if stop() {
            bail!("Cancelled");
        }
        let with = json!({"page": 1, "query": query});
        found(match checked {
            true => self.ask_checked(source, "search", with, stop)?,
            false => self.ask(source, "search", with, stop)?,
        })
    }

    /// Asks the source for the details and chapters as they are now.
    pub fn update(&self, series: &Series, reason: Reason) -> Result<Series> {
        let fresh = reason == Reason::Wanted;
        let with = json!({"manga": series.manga, "chapters": series.chapters, "fresh": fresh});
        let mut answer = match reason {
            Reason::Background => self.ask(&series.source, "update", with, &|| false)?,
            _ => self.ask_checked(&series.source, "update", with, &|| false)?,
        };
        let mut manga = Manga(answer["manga"].take());
        // Some sources only say these in their lists.
        for name in ["title", "thumbnailUrl"] {
            if manga.text(name).is_empty() {
                manga.0[name] = series.manga.0[name].clone();
            }
        }
        let mut chapters: Vec<Chapter> = serde_json::from_value(answer["chapters"].take())?;
        let mut seen = HashSet::new();
        chapters.retain(|c| !c.url().is_empty() && seen.insert(c.url().to_owned()));
        // Sites show the newest one first.
        chapters.reverse();
        Ok(Series {
            manga,
            chapters,
            ..series.clone()
        })
    }

    pub fn settings(&self, source: &str) -> Result<Vec<Setting>> {
        let answer = self.ask_checked(source, "settings", json!({}), &|| false)?;
        Ok(serde_json::from_value(answer)?)
    }

    pub fn set(&self, source: &str, key: &str, value: &Value) -> Result<()> {
        let with = json!({"key": key, "value": value});
        if self.ask(source, "setSetting", with, &|| false)? == json!(false) {
            bail!("The source does not accept this");
        }
        Ok(())
    }

    /// A picture that `cover_id` or `icon_id` names.
    pub fn picture(&self, id: &str) -> Result<Vec<u8>> {
        if let Some((source, link)) = names::cover_of(id) {
            // Covers load by themselves, so they never open the browser window.
            let file = self.ask(&source, "download", json!({"url": link}), &|| false)?;
            return take_file(&file);
        }
        let link = names::icon_of(id).context("This is not an online picture")?;
        self.download(&link, LARGEST_ICON)
    }
}

/// Makes this program the hidden browser of the extensions, until its input ends.
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn show_webviews(folder: PathBuf) {
    #[cfg(windows)]
    webviews::run(folder);
}

#[cfg_attr(not(windows), allow(unused_variables))]
/// Makes this program the browser window.
pub fn show_browser(visit: Visit) {
    #[cfg(windows)]
    window::run(visit);
    #[cfg(not(windows))]
    println!(
        "{}",
        json!(browser::Said::Problem(
            "Site checks only work on Windows".into()
        ))
    );
}

fn found(mut answer: Value) -> Result<Found> {
    let manga: Vec<Manga> = serde_json::from_value(answer["mangas"].take())?;
    Ok(Found {
        manga: manga.into_iter().filter(|m| !m.url().is_empty()).collect(),
        more: answer["hasNextPage"].as_bool().unwrap_or(false),
    })
}

/// Reads a file that the runner has loaded, and deletes it.
fn take_file(answer: &Value) -> Result<Vec<u8>> {
    let file = Path::new(answer.as_str().context("The source sent no file")?);
    let bytes = std::fs::read(file)?;
    let _ = std::fs::remove_file(file);
    Ok(bytes)
}

fn load(runner: &dyn Answers, file: &Path, key: &str) -> Result<Vec<Source>> {
    let with = json!({"jar": file, "signingKey": key});
    let sources = runner.call("load", with, &|| false)?;
    let sources: Vec<Source> = serde_json::from_value(sources)?;
    if sources.is_empty() {
        bail!("There is no source in this extension");
    }
    Ok(sources)
}
