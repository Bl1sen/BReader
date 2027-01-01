//! Manga from the internet. The app itself knows no site: extension stores are added by their
//! links, their extensions are installed from there, and `runner` runs them.

pub mod catalogue;
mod chapter;
mod names;
pub mod runner;
pub mod shop;

use anyhow::{Context, Result, bail};
pub use names::{
    chapter_id, choices, cover_id, either, icon_id, is_online, is_picture, series_id, series_of,
};
use runner::Runner;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shop::{Extension, Shop};
use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const LARGEST_JAR: u64 = 64 << 20;
const LARGEST_ICON: u64 = 4 << 20;
const LIST_FILE: &str = "online.json";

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
        self.0["chapterNumber"].as_f64().filter(|n| *n >= 0.0)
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

    /// The chapter to read after this one. Another translation of the same chapter is not.
    pub fn next(&self, place: usize) -> Option<usize> {
        let number = self.chapters.get(place)?.number();
        (place + 1..self.chapters.len())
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
}

impl Answers for Runner {
    fn call(&self, what: &str, with: Value, stop: &dyn Fn() -> bool) -> Result<Value> {
        Runner::call(self, what, with, stop)
    }

    fn is_running(&self) -> bool {
        Runner::is_running(self)
    }
}

type Start = Box<dyn Fn(&Path) -> Result<Arc<dyn Answers>> + Send + Sync>;

/// Started with the first question, as many people never ask one.
#[derive(Default)]
struct Running {
    runner: Option<Arc<dyn Answers>>,
    /// The extensions it has loaded, by package.
    loaded: HashSet<String>,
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
            Ok(Arc::new(Runner::start(&program, data)?))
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
        };
        online.sweep();
        online
    }

    /// For tests, which have a catalogue of their own.
    pub fn asking(mut self, ask: catalogue::Ask) -> Self {
        self.ask = ask;
        self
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
            load(&*runner, &file, key).inspect(|_| {
                running.loaded.insert(extension.package.clone());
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

    /// Asks a source something, after loading its extension if that has not been done.
    fn ask(
        &self,
        source: &str,
        what: &str,
        mut with: Value,
        stop: &dyn Fn() -> bool,
    ) -> Result<Value> {
        let state = self.state();
        let has = |i: &&Installed| i.sources.iter().any(|s| s.id == source);
        let installed = state.installed.iter().find(has).context(
            "The extension for this source is not installed. You find it under Online sources",
        )?;
        let runner = {
            let mut running = lock(&self.running);
            let runner = self.runner(&mut running)?;
            if !running.loaded.contains(&installed.package) {
                let file = self.jar(&installed.package, installed.code);
                load(&*runner, &file, &installed.key)
                    .with_context(|| format!("{} could not be started", installed.name))?;
                running.loaded.insert(installed.package.clone());
            }
            runner
        };
        with["source"] = source.into();
        runner.call(what, with, stop)
    }

    pub fn list(&self, source: &str, list: &List, page: usize) -> Result<Found> {
        let (what, with) = match list {
            List::Popular => ("popular", json!({"page": page})),
            List::Latest => ("latest", json!({"page": page})),
            List::Search(query) => ("search", json!({"page": page, "query": query})),
        };
        let mut answer = self.ask(source, what, with, &|| false)?;
        let manga: Vec<Manga> = serde_json::from_value(answer["mangas"].take())?;
        Ok(Found {
            manga: manga.into_iter().filter(|m| !m.url().is_empty()).collect(),
            more: answer["hasNextPage"].as_bool().unwrap_or(false),
        })
    }

    /// Asks the source for the details and chapters as they are now.
    pub fn update(&self, series: &Series) -> Result<Series> {
        let with = json!({"manga": series.manga, "chapters": series.chapters});
        let mut answer = self.ask(&series.source, "update", with, &|| false)?;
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
        let answer = self.ask(source, "settings", json!({}), &|| false)?;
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
            return self.fetch(&source, json!({"url": link}), &|| false);
        }
        let link = names::icon_of(id).context("This is not an online picture")?;
        self.download(&link, LARGEST_ICON)
    }

    /// Loads a file the way the source wants it.
    fn fetch(&self, source: &str, with: Value, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
        let answer = self.ask(source, "download", with, stop)?;
        let file = Path::new(answer.as_str().context("The source sent no file")?);
        let bytes = std::fs::read(file)?;
        let _ = std::fs::remove_file(file);
        Ok(bytes)
    }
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

/// Never leaves half a file behind.
fn write_whole(file: &Path, bytes: &[u8]) -> Result<()> {
    let folder = file.parent().context("A file needs a folder")?;
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(bytes)?;
    new.persist(file)?;
    Ok(())
}
