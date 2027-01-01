//! The one folder that holds everything the app saves. The user chooses it at the first start.
//! Only a small note of where it is stays in the user's profile, or the next start, or the next
//! version of the app, could not find it.

use crate::downloads::whole;
use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// Settings, progress, and what is in the library.
pub const DATABASE: &str = "manga-reader.db";
pub const COVERS: &str = "covers.db";
/// The extensions and their settings.
pub const ONLINE: &str = "online";
/// The library as it was before each import.
pub const COPIES: &str = "library-copies";
/// What the browser window keeps, inside of `ONLINE`.
const SESSIONS: &str = "online/browser";
/// The name of the folder itself, and the library while it is being copied.
const NAME: &str = "BReader";
/// What the app was called before. Its folders are still looked in.
const OLD_NAME: &str = "Manga Reader";
const PART: &str = "manga-reader.db.part";
const NOTE: &str = "folder.json";
/// How long to wait for files that are still in use.
const PATIENCE: Duration = Duration::from_secs(5);

/// The folders that threads of the app are working in, or are about to.
static IN_USE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Says that a thread uses what is beside a file, until this is dropped.
pub struct Using(PathBuf);

/// Call this before starting the thread. It may open its files at any time after.
pub fn using(file: &Path) -> Using {
    let folder = file.parent().unwrap_or(file).to_owned();
    in_use().push(folder.clone());
    Using(folder)
}

fn in_use() -> MutexGuard<'static, Vec<PathBuf>> {
    IN_USE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for Using {
    fn drop(&mut self) {
        let mut all = in_use();
        if let Some(at) = all.iter().position(|folder| *folder == self.0) {
            all.swap_remove(at);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Note {
    folder: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Home {
    /// Where everything was before it could be chosen. The note is still there.
    usual: PathBuf,
    /// What is suggested at the first start.
    suggested: PathBuf,
    /// The same two as they were while the app had its old name.
    before: Option<(PathBuf, PathBuf)>,
}

/// What choosing a folder would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Nothing is there yet, here or there.
    Begin,
    /// It is in use already.
    Stay,
    /// Everything moves there from the old folder.
    Move,
    /// A library is there, which is used as it is. `left` says that the old folder has one too.
    Join { left: bool },
}

impl Home {
    pub fn new(usual: PathBuf, suggested: PathBuf) -> Self {
        Self {
            usual,
            suggested,
            before: None,
        }
    }

    /// Also looks where the app kept things under its old name.
    pub fn after(mut self, usual: PathBuf, suggested: PathBuf) -> Self {
        self.before = Some((usual, suggested));
        self
    }

    /// Writes down under the new name where everything is, if only the old name knew it. The old
    /// note stays for older copies of the app. Nothing is moved, and a failure changes nothing.
    pub fn carry_over(&self) {
        if note_in(&self.usual).is_some() {
            return;
        }
        let Some((usual, _)) = &self.before else {
            return;
        };
        let known =
            note_in(usual).or_else(|| usual.join(DATABASE).is_file().then(|| usual.clone()));
        if let Some(folder) = known {
            let _ = self.note(&folder);
        }
    }

    /// The one of the person at this PC.
    pub fn of_user() -> Self {
        let from = |name| std::env::var_os(name).map(PathBuf::from);
        let home = from("USERPROFILE").or_else(|| from("HOME"));
        let base = from("LOCALAPPDATA")
            .or_else(|| from("XDG_DATA_HOME"))
            .or_else(|| home.as_ref().map(|home| home.join(".local/share")))
            .unwrap_or_else(std::env::temp_dir);
        let usual = base.join(NAME);
        let suggested = home
            .as_ref()
            .map_or_else(|| usual.clone(), |home| home.join(NAME));
        let old = base.join(OLD_NAME);
        let old_suggested = home.map_or_else(|| old.clone(), |home| home.join(OLD_NAME));
        Self::new(usual, suggested).after(old, old_suggested)
    }

    /// What was chosen. `None` at the first start.
    pub fn chosen(&self) -> Option<PathBuf> {
        note_in(&self.usual).or_else(|| note_in(&self.before.as_ref()?.0))
    }

    /// Where everything is now, if there is anything.
    pub fn current(&self) -> PathBuf {
        self.chosen()
            .or_else(|| {
                let (old, _) = self.before.as_ref()?;
                old.join(DATABASE).is_file().then(|| old.clone())
            })
            .unwrap_or_else(|| self.usual.clone())
    }

    /// What to offer first.
    pub fn suggestion(&self) -> PathBuf {
        self.chosen().unwrap_or_else(|| {
            if let Some((_, old)) = &self.before
                && old.join(DATABASE).is_file()
            {
                old.clone()
            } else if self.suggested.exists() {
                inside(&self.suggested)
            } else {
                self.suggested.clone()
            }
        })
    }

    pub fn plan(&self, folder: &Path) -> Plan {
        let old = self.current();
        let has = |folder: &Path| folder.join(DATABASE).is_file();
        if has(&old) && same(&old, folder) {
            Plan::Stay
        } else if has(folder) {
            Plan::Join { left: has(&old) }
        } else if has(&old) {
            Plan::Move
        } else {
            Plan::Begin
        }
    }

    /// Makes this the folder, and moves everything there that the old one holds.
    /// If that fails, the old one is as it was and stays in use.
    pub fn choose(&self, folder: &Path) -> Result<()> {
        if !folder.is_absolute() {
            bail!("This is not a whole path");
        }
        let old = self.current();
        fs::create_dir_all(folder)
            .and_then(|()| tempfile::tempfile_in(folder).map(drop))
            .with_context(|| format!("Nothing can be saved in {}", folder.display()))?;
        // Or it would be cleared away together with what it was copied from.
        for (name, whose) in [(ONLINE, "extensions"), (COPIES, "older libraries")] {
            if let (Ok(new), Ok(ours)) = (folder.canonicalize(), old.join(name).canonicalize())
                && new.starts_with(ours)
            {
                bail!("This folder belongs to your {whose}. Choose another one");
            }
        }
        let plan = self.plan(folder);
        let cut_short = folder.join(PART).exists();
        if matches!(plan, Plan::Begin | Plan::Move) {
            if cut_short {
                // Copying was cut short here.
                clear(folder);
            }
            // Something else by these names must not be written over, nor cleared away.
            for name in [COVERS, ONLINE, COPIES] {
                if folder.join(name).exists() && !same(&old, folder) {
                    bail!("There is something else called \"{name}\" in this folder already");
                }
            }
        }
        if plan == Plan::Move {
            settle(&old)?;
            let downloads = downloads(&old)?;
            if cut_short {
                // Those that it had brought already are in the way now.
                let size = |path: PathBuf| fs::metadata(path).ok().map(|about| about.len());
                let mut there = downloads.clone();
                there.retain(|path| size(whole(folder, path)) == size(whole(&old, path)));
                remove(folder, &there);
            }
            fs::write(folder.join(PART), b"")?;
            let mut moved = Vec::new();
            let result = bring(&old, folder, &downloads, &mut moved)
                .and_then(|()| copy(&old, folder))
                .and_then(|()| self.note(folder));
            if let Err(error) = result {
                clear(folder);
                remove(folder, &moved);
                return Err(error);
            }
            clear(&old);
            remove(&old, &downloads);
            // Only goes if nothing else is in it.
            let _ = fs::remove_dir(&old);
        } else {
            self.note(folder)?;
        }
        Ok(())
    }

    fn note(&self, folder: &Path) -> Result<()> {
        let write = || -> Result<()> {
            fs::create_dir_all(&self.usual)?;
            let folder = folder.to_owned();
            write_whole(
                &self.usual.join(NOTE),
                &serde_json::to_vec_pretty(&Note { folder })?,
            )
        };
        write().context("Your choice could not be saved")
    }
}

/// The folder to use when this one was picked. Files are not strewn among what is there already.
pub fn inside(picked: &Path) -> PathBuf {
    let ours = [DATABASE, PART]
        .iter()
        .any(|name| picked.join(name).is_file());
    let empty = fs::read_dir(picked).is_ok_and(|mut all| all.next().is_none());
    if ours || empty {
        picked.to_owned()
    } else if picked.join(OLD_NAME).join(DATABASE).is_file() {
        picked.join(OLD_NAME)
    } else {
        picked.join(NAME)
    }
}

/// Where a note says everything is.
fn note_in(usual: &Path) -> Option<PathBuf> {
    let text = fs::read(usual.join(NOTE)).ok()?;
    Some(serde_json::from_slice::<Note>(&text).ok()?.folder)
}

/// Never leaves half a file behind.
pub fn write_whole(file: &Path, bytes: &[u8]) -> Result<()> {
    let folder = file.parent().context("A file needs a folder")?;
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(bytes)?;
    new.persist(file)?;
    Ok(())
}

fn same(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Brings everything in the databases into their main files, so that these can be copied.
/// SQLite only allows that while nobody else has them open.
fn settle(folder: &Path) -> Result<()> {
    // A thread that has only just started could otherwise open them again while they are moved.
    let start = Instant::now();
    while in_use().iter().any(|used| same(used, folder)) {
        if start.elapsed() > PATIENCE {
            bail!("The app is still busy with your library. Try again in a moment");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    for name in [DATABASE, COVERS] {
        let file = folder.join(name);
        if !file.is_file() {
            continue;
        }
        let once = || -> rusqlite::Result<()> {
            let db = Connection::open(&file)?;
            db.pragma_update_and_check(None, "journal_mode", "DELETE", |_| Ok(()))
        };
        // SQLite does not wait here by itself. The threads of the app end soon after its window.
        let work = || {
            let start = Instant::now();
            loop {
                match once() {
                    Err(_) if start.elapsed() < PATIENCE => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    result => return result,
                }
            }
        };
        work().with_context(|| {
            format!(
                "{} is in use. Close other BReader windows and try again",
                file.display()
            )
        })?;
    }
    Ok(())
}

/// The downloaded chapters in a folder, by their paths from there on.
fn downloads(folder: &Path) -> Result<Vec<String>> {
    let store = crate::store::Store::open(&folder.join(DATABASE))?;
    let mut all: Vec<String> = store.download_paths()?.into_iter().map(|d| d.1).collect();
    // The user may have deleted some.
    all.retain(|path| whole(folder, path).is_file());
    Ok(all)
}

/// Puts downloaded chapters into the new folder too. `done` are those that were not there before.
fn bring(from: &Path, to: &Path, all: &[String], done: &mut Vec<String>) -> Result<()> {
    for path in all {
        let (from, to) = (whole(from, path), whole(to, path));
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)
                .with_context(|| format!("{} could not be created", folder.display()))?;
        }
        if to.exists() {
            bail!("There is another {} already", to.display());
        }
        done.push(path.clone());
        // On the same drive it only gets a second name, which takes no time and no room.
        if fs::hard_link(&from, &to).is_err() {
            copy_file(&from, &to)?;
        }
    }
    Ok(())
}

/// Removes downloaded chapters, and the folders of them that are empty then.
fn remove(folder: &Path, all: &[String]) {
    for path in all {
        let file = whole(folder, path);
        let _ = fs::remove_file(&file);
        for around in file.ancestors().skip(1).take_while(|f| *f != folder) {
            if fs::remove_dir(around).is_err() {
                break;
            }
        }
    }
}

/// The library comes last and gets its name at the end, as its name says that all is there.
fn copy(from: &Path, to: &Path) -> Result<()> {
    for name in [ONLINE, COPIES] {
        if from.join(name).is_dir() {
            copy_folder(&from.join(name), &to.join(name))?;
        }
    }
    if from.join(COVERS).is_file() {
        copy_file(&from.join(COVERS), &to.join(COVERS))?;
    }
    let part = to.join(PART);
    copy_file(&from.join(DATABASE), &part)?;
    let fine: String =
        Connection::open(&part)?.pragma_query_value(None, "quick_check", |r| r.get(0))?;
    if fine != "ok" {
        bail!("Your library could not be copied whole, so it stays where it is");
    }
    fs::rename(&part, to.join(DATABASE))?;
    Ok(())
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).with_context(|| format!("{} could not be created", to.display()))?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.path().ends_with(SESSIONS) {
            // Only costs another check if it is lost, and the browser may still be using it.
            if copy_folder(&entry.path(), &to).is_err() {
                let _ = fs::remove_dir_all(&to);
            }
        } else if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &to)?;
        } else {
            copy_file(&entry.path(), &to)?;
        }
    }
    Ok(())
}

fn copy_file(from: &Path, to: &Path) -> Result<()> {
    let copy = || -> std::io::Result<()> {
        let bytes = fs::copy(from, to)?;
        // On the disk for sure, as the old one is deleted next.
        fs::OpenOptions::new().write(true).open(to)?.sync_all()?;
        if bytes != fs::metadata(from)?.len() {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    };
    copy().with_context(|| format!("{} could not be copied", from.display()))
}

/// Removes what the app put there, and nothing else.
fn clear(folder: &Path) {
    let start = Instant::now();
    // Windows refuses while anything, such as a virus scanner, still looks at one of them.
    while !cleared(folder) && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn cleared(folder: &Path) -> bool {
    let gone = |result: std::io::Result<()>| match result {
        Ok(()) => true,
        Err(error) => error.kind() == ErrorKind::NotFound,
    };
    let mut all = true;
    for name in [ONLINE, COPIES] {
        all &= gone(fs::remove_dir_all(folder.join(name)));
    }
    for name in [DATABASE, PART, COVERS] {
        for end in ["", "-wal", "-shm", "-journal"] {
            all &= gone(fs::remove_file(folder.join(format!("{name}{end}"))));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        covers::Covers,
        store::{Progress, Store},
    };

    fn home(folder: &Path) -> Home {
        Home::new(folder.join("usual"), folder.join("new/BReader"))
    }

    fn fill(folder: &Path, title: &str) -> Store {
        let store = Store::open(&folder.join(DATABASE)).unwrap();
        let progress = Progress {
            title: title.into(),
            page: 7,
            ..Default::default()
        };
        store.save_progress("a.cbz", &progress).unwrap();
        Covers::open(&folder.join(COVERS))
            .unwrap()
            .save("a.cbz", 0, b"picture")
            .unwrap();
        fs::create_dir_all(folder.join("online/extensions")).unwrap();
        fs::write(folder.join("online/extensions/a.jar"), title).unwrap();
        fs::create_dir_all(folder.join(COPIES)).unwrap();
        fs::write(folder.join(COPIES).join("a.db"), title).unwrap();
        store
    }

    fn title(folder: &Path) -> String {
        let store = Store::open(&folder.join(DATABASE)).unwrap();
        store.progress("a.cbz").unwrap().unwrap().title
    }

    #[test]
    fn a_first_folder_is_made_and_remembered() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        assert_eq!(home.chosen(), None);
        let new = home.suggestion();
        assert_eq!(home.plan(&new), Plan::Begin);
        home.choose(&new).unwrap();
        assert!(new.is_dir());
        assert_eq!(home.chosen(), Some(new));
    }

    #[test]
    fn downloads_move_along_and_nothing_else_does() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        let old = all.path().join("usual");
        let store = fill(&old, "mine");
        store
            .save_download("s", "a", "Site/M/Chapter1.cbz")
            .unwrap();
        store
            .save_download("s", "b", "Site/M/Chapter2.cbz")
            .unwrap();
        store
            .save_download("s", "gone", "Site/N/Chapter1.cbz")
            .unwrap();
        drop(store);
        fs::create_dir_all(old.join("Site/M")).unwrap();
        for name in ["Chapter1.cbz", "Chapter2.cbz", "mine.txt"] {
            fs::write(old.join("Site/M").join(name), name).unwrap();
        }
        let new = all.path().join("new");
        // Something else of that name is there.
        fs::create_dir_all(new.join("Site/M")).unwrap();
        fs::write(new.join("Site/M/Chapter2.cbz"), "another one").unwrap();
        let error = home.choose(&new).unwrap_err();
        assert!(format!("{error:#}").contains("Chapter2.cbz"), "{error:#}");
        assert!(old.join("Site/M/Chapter1.cbz").is_file());
        assert!(!new.join("Site/M/Chapter1.cbz").exists());
        let text = fs::read_to_string(new.join("Site/M/Chapter2.cbz")).unwrap();
        assert_eq!(text, "another one");

        fs::remove_file(new.join("Site/M/Chapter2.cbz")).unwrap();
        // As if the PC had been switched off in the middle of it.
        fs::write(new.join(PART), "").unwrap();
        fs::write(new.join("Site/M/Chapter1.cbz"), "Chapter1.cbz").unwrap();
        home.choose(&new).unwrap();
        assert_eq!(title(&new), "mine");
        for name in ["Chapter1.cbz", "Chapter2.cbz"] {
            let text = fs::read_to_string(new.join("Site/M").join(name)).unwrap();
            assert_eq!(text, name);
            assert!(!old.join("Site/M").join(name).exists());
        }
        assert!(old.join("Site/M/mine.txt").is_file());
    }

    #[test]
    fn a_thread_that_starts_late_is_waited_for() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        let old = all.path().join("usual");
        drop(fill(&old, "mine"));
        let file = old.join(DATABASE);
        let using = using(&file);
        let late = std::thread::spawn(move || {
            let _using = using;
            std::thread::sleep(Duration::from_millis(400));
            drop(Store::open(&file).unwrap());
        });
        let new = home.suggestion();
        home.choose(&new).unwrap();
        late.join().unwrap();
        assert!(!old.join(DATABASE).exists(), "it was not opened again");
        assert_eq!(title(&new), "mine");
    }

    #[test]
    fn everything_moves_and_nothing_is_left() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        let old = all.path().join("usual");
        drop(fill(&old, "mine"));
        fs::write(old.join("not ours.txt"), "x").unwrap();
        let new = home.suggestion();
        assert_eq!(home.plan(&new), Plan::Move);
        home.choose(&new).unwrap();
        assert_eq!(title(&new), "mine");
        assert!(
            Covers::open(&new.join(COVERS))
                .unwrap()
                .has("a.cbz")
                .unwrap()
        );
        let jar = fs::read_to_string(new.join("online/extensions/a.jar")).unwrap();
        assert!(new.join(COPIES).join("a.db").is_file() && !old.join(COPIES).exists());
        assert_eq!(jar, "mine");
        let mut left: Vec<_> = fs::read_dir(&old)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, [NOTE, "not ours.txt"]);
        assert!(!new.join(PART).exists());

        // And once more, from there.
        assert_eq!(home.plan(&new), Plan::Stay);
        let third = all.path().join("third");
        home.choose(&third).unwrap();
        assert_eq!(title(&third), "mine");
        assert!(!new.exists());
        assert_eq!(home.chosen(), Some(third));
    }

    #[test]
    fn the_old_folder_can_be_kept() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        let old = all.path().join("usual");
        drop(fill(&old, "mine"));
        assert_eq!(home.plan(&old), Plan::Stay);
        home.choose(&old).unwrap();
        assert_eq!(title(&old), "mine");
        assert_eq!(home.chosen(), Some(old));
    }

    #[test]
    fn a_library_that_is_there_is_used_as_it_is() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        let (old, new) = (all.path().join("usual"), home.suggestion());
        drop(fill(&old, "old"));
        drop(fill(&new, "new"));
        assert_eq!(home.plan(&new), Plan::Join { left: true });
        home.choose(&new).unwrap();
        assert_eq!((title(&old), title(&new)), ("old".into(), "new".into()));
    }

    #[test]
    fn nothing_is_lost_when_moving_fails() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        let (old, new) = (all.path().join("usual"), home.suggestion());
        drop(fill(&old, "mine"));
        fs::create_dir_all(new.join("online")).unwrap();
        fs::write(new.join("online/manga.cbz"), "theirs").unwrap();
        home.choose(&new).unwrap_err();
        home.choose(&old.join("online/extensions")).unwrap_err();
        home.choose(Path::new("somewhere")).unwrap_err();
        assert!(new.join("online/manga.cbz").is_file());

        // A copy that was cut short is done again.
        let cut = all.path().join("cut");
        fs::create_dir_all(cut.join("online")).unwrap();
        fs::write(cut.join(PART), "half").unwrap();
        assert_eq!(title(&old), "mine");
        assert_eq!(home.chosen(), None);
        home.choose(&cut).unwrap();
        assert_eq!(title(&cut), "mine");
    }

    #[test]
    fn a_library_in_use_is_not_moved() {
        let all = tempfile::tempdir().unwrap();
        let home = home(all.path());
        let old = all.path().join("usual");
        let open = fill(&old, "mine");
        let new = home.suggestion();
        let error = home.choose(&new).unwrap_err();
        assert!(format!("{error:#}").contains("in use"), "{error:#}");
        assert!(!new.join(DATABASE).exists());
        assert_eq!(home.chosen(), None);
        assert_eq!(open.progress("a.cbz").unwrap().unwrap().title, "mine");
    }

    #[test]
    fn files_are_not_strewn_among_others() {
        let all = tempfile::tempdir().unwrap();
        assert_eq!(inside(all.path()), all.path());
        fs::write(all.path().join("a.txt"), "x").unwrap();
        assert_eq!(inside(all.path()), all.path().join(NAME));
        fs::write(all.path().join(DATABASE), "x").unwrap();
        assert_eq!(inside(all.path()), all.path());
    }

    /// As it is for someone who used the app while it was still called Manga Reader.
    fn renamed(folder: &Path) -> Home {
        home(folder).after(folder.join("old usual"), folder.join("old suggested"))
    }

    fn note_in(usual: &Path, folder: &Path) {
        fs::create_dir_all(usual).unwrap();
        let note = serde_json::to_vec(&Note {
            folder: folder.to_owned(),
        })
        .unwrap();
        fs::write(usual.join(NOTE), note).unwrap();
    }

    #[test]
    fn the_folder_chosen_under_the_old_name_is_found() {
        let all = tempfile::tempdir().unwrap();
        let mine = all.path().join("mine");
        note_in(&all.path().join("old usual"), &mine);
        let home = renamed(all.path());
        assert_eq!(home.chosen(), Some(mine.clone()));
        assert_eq!(home.current(), mine);
    }

    #[test]
    fn the_old_folder_itself_may_be_the_chosen_one() {
        let all = tempfile::tempdir().unwrap();
        let old = all.path().join("old usual");
        fill(&old, "mine");
        note_in(&old, &old);
        let home = renamed(all.path());
        assert_eq!(home.current(), old);
        assert_eq!(home.plan(&old), Plan::Stay);
    }

    #[test]
    fn a_library_from_before_notes_in_the_old_folder_is_found() {
        let all = tempfile::tempdir().unwrap();
        let old = all.path().join("old usual");
        fill(&old, "mine");
        let home = renamed(all.path());
        assert_eq!(home.chosen(), None);
        assert_eq!(home.current(), old);
        let new = home.suggestion();
        assert_eq!(home.plan(&new), Plan::Move);
    }

    #[test]
    fn a_note_under_the_new_name_wins() {
        let all = tempfile::tempdir().unwrap();
        let (older, newer) = (all.path().join("older"), all.path().join("newer"));
        note_in(&all.path().join("old usual"), &older);
        note_in(&all.path().join("usual"), &newer);
        assert_eq!(renamed(all.path()).current(), newer);
    }

    #[test]
    fn the_old_note_is_carried_over_and_kept() {
        let all = tempfile::tempdir().unwrap();
        let mine = all.path().join("mine");
        note_in(&all.path().join("old usual"), &mine);
        renamed(all.path()).carry_over();
        // Without the old name, only what was carried over is left to find it.
        assert_eq!(home(all.path()).chosen(), Some(mine));
        // Older copies of the app still find it too.
        assert!(all.path().join("old usual").join(NOTE).is_file());
    }

    #[test]
    fn a_library_in_the_old_folder_is_carried_over_where_it_is() {
        let all = tempfile::tempdir().unwrap();
        let old = all.path().join("old usual");
        fill(&old, "mine");
        renamed(all.path()).carry_over();
        assert_eq!(home(all.path()).current(), old);
        assert_eq!(title(&old), "mine");
    }

    #[test]
    fn nothing_is_carried_over_for_someone_new() {
        let all = tempfile::tempdir().unwrap();
        renamed(all.path()).carry_over();
        assert!(!all.path().join("usual").exists());
    }

    #[test]
    fn a_library_by_the_old_name_is_offered() {
        let all = tempfile::tempdir().unwrap();
        let old = all.path().join("old suggested");
        fill(&old, "mine");
        assert_eq!(renamed(all.path()).suggestion(), old);
        // And found in a folder that is picked.
        let picked = all.path().join("picked");
        fill(&picked.join(OLD_NAME), "mine");
        fs::write(picked.join("other file"), "x").unwrap();
        assert_eq!(inside(&picked), picked.join(OLD_NAME));
    }
}
