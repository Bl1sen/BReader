//! The app replaces itself by a new version, with real files.

use breader::update::{APP, NEW, NOTE, Now, RUNNER, Release, Updater, WORKSHOP, put_in_place};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

fn put(file: PathBuf, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn read(file: PathBuf) -> String {
    fs::read_to_string(file).unwrap()
}

/// An app with a save folder inside, and a version that waits.
fn installed(folder: &Path) -> PathBuf {
    let exe = folder.join(APP);
    put(exe.clone(), "old app");
    put(folder.join("runner/lib/old.jar"), "old");
    put(folder.join("runner/mine.txt"), "mine");
    put(folder.join("manga-reader.db"), "library");
    put(folder.join("online/extensions.json"), "extensions");
    let new = folder.join(WORKSHOP).join(NEW);
    put(new.join(APP), "new app");
    put(new.join(RUNNER).join("lib/new.jar"), "new");
    put(new.join(RUNNER).join("jre/java"), "java");
    note(folder, 2);
    exe
}

fn note(folder: &Path, build: u64) {
    let release = Release {
        build,
        version: format!("0.1.{build}"),
        file: String::new(),
        sha256: String::new(),
    };
    let text = serde_json::to_string(&release).unwrap();
    put(folder.join(WORKSHOP).join(NOTE), &text);
}

fn assert_kept(folder: &Path) {
    assert_eq!(read(folder.join("manga-reader.db")), "library");
    assert_eq!(read(folder.join("online/extensions.json")), "extensions");
    assert_eq!(read(folder.join("runner/mine.txt")), "mine");
}

#[test]
fn only_the_app_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let exe = installed(folder);
    put_in_place(&exe, folder, Duration::ZERO).unwrap();
    assert_eq!(read(exe), "new app");
    assert_eq!(read(folder.join("runner/lib/new.jar")), "new");
    assert!(!folder.join("runner/lib/old.jar").exists());
    assert_eq!(read(folder.join("runner/jre/java")), "java");
    assert_kept(folder);
    assert!(!folder.join(WORKSHOP).join(NOTE).exists());
}

/// Copies from before the new name look for this very file in a download, and never update
/// without it. So every download keeps it, and whatever the app is called now takes its place.
#[test]
fn an_app_by_the_new_name_takes_the_download_of_the_old() {
    assert_eq!(APP, "manga-reader.exe");
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    installed(folder);
    let exe = folder.join("BReader.exe");
    fs::rename(folder.join(APP), &exe).unwrap();
    put_in_place(&exe, folder, Duration::ZERO).unwrap();
    assert_eq!(read(exe), "new app");
    assert!(!folder.join(APP).exists());
    assert_kept(folder);
}

#[test]
fn an_update_cut_short_is_finished_at_the_next_start() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let exe = installed(folder);
    // As if the power went after the first part.
    let new = folder.join(WORKSHOP).join(NEW);
    fs::remove_dir_all(folder.join("runner/lib")).unwrap();
    fs::rename(new.join("runner/lib"), folder.join("runner/lib")).unwrap();
    put_in_place(&exe, folder, Duration::ZERO).unwrap();
    assert_eq!(read(exe), "new app");
    assert_eq!(read(folder.join("runner/lib/new.jar")), "new");
    assert_eq!(read(folder.join("runner/jre/java")), "java");
}

#[test]
fn what_the_user_saved_is_never_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let exe = installed(folder);
    let saved = folder.join("runner/lib/BReader");
    put(saved.join("manga-reader.db"), "library");
    let error = put_in_place(&exe, &saved, Duration::ZERO).unwrap_err();
    assert!(error.to_string().contains("save folder"), "{error:#}");
    assert_eq!(read(saved.join("manga-reader.db")), "library");
    assert_eq!(read(exe), "old app");
}

/// Windows does not let go of a folder while a file in it is open.
#[cfg(windows)]
#[test]
fn everything_is_put_back_if_a_file_is_in_use() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let exe = installed(folder);
    put(folder.join("runner/jre/java"), "old java");
    let used = fs::File::open(folder.join("runner/jre/java")).unwrap();
    let error = put_in_place(&exe, folder, Duration::ZERO).unwrap_err();
    assert!(error.to_string().contains("in use"), "{error:#}");
    assert_eq!(read(exe.clone()), "old app");
    assert_eq!(read(folder.join("runner/lib/old.jar")), "old");
    assert_kept(folder);
    drop(used);
    put_in_place(&exe, folder, Duration::ZERO).unwrap();
    assert_eq!(read(exe), "new app");
}

/// The real program moves itself away while it runs, and starts the one that took its place.
#[test]
fn the_real_app_replaces_itself() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let exe = installed(folder);
    fs::copy(env!("CARGO_BIN_EXE_breader"), &exe).unwrap();
    // Some small program in place of the new version, which would open a window.
    let small = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/whoami.exe")
    } else {
        "/bin/true".into()
    };
    let new = folder.join(WORKSHOP).join(NEW).join(APP);
    fs::remove_file(&new).unwrap();
    fs::copy(&small, &new).unwrap();
    // No release has this number yet, whichever one this is.
    note(folder, u64::MAX);
    let ended = Command::new(&exe)
        .env("LOCALAPPDATA", folder.join("profile"))
        .env("XDG_DATA_HOME", folder.join("profile"))
        .status()
        .unwrap();
    assert!(ended.success());
    assert!(fs::read(&exe).unwrap() == fs::read(&small).unwrap());
    assert_eq!(read(folder.join("runner/lib/new.jar")), "new");
    assert_kept(folder);
}

fn zipped(files: &[&str]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"new").unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// What becomes of a release, for an app with the number 5.
fn look(folder: &Path, build: u64, zip: Vec<u8>, sum: Option<&str>) -> Now {
    let right: String = Sha256::digest(&zip)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let release = Release {
        build,
        version: format!("0.1.{build}"),
        file: "a.zip".into(),
        sha256: sum.unwrap_or(&right).into(),
    };
    let mut updater = Updater::new(
        5,
        folder.to_owned(),
        "a/b".into(),
        Box::new(move |address| {
            let bytes = match address.ends_with("latest.json") {
                true => serde_json::to_vec(&release)?,
                false => zip.clone(),
            };
            Ok((Box::new(Cursor::new(bytes)), None))
        }),
    );
    updater.look(|| {});
    let start = Instant::now();
    loop {
        match updater.now().unwrap() {
            Now::Looking | Now::Getting(..) => {
                assert!(start.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(5));
            }
            now => return now,
        }
    }
}

#[test]
fn only_a_newer_and_whole_version_is_taken() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let good = || zipped(&[APP, "runner/lib/new.jar"]);
    let note = folder.join(WORKSHOP).join(NOTE);
    assert_eq!(look(folder, 5, good(), None), Now::Newest);
    assert_eq!(look(folder, 4, good(), None), Now::Newest);
    assert!(!folder.join(WORKSHOP).exists());

    let broken = look(folder, 6, good(), Some("00"));
    assert!(matches!(broken, Now::Failed(why) if why.contains("whole")));
    let partial = look(folder, 6, zipped(&[APP]), None);
    assert!(matches!(partial, Now::Failed(why) if why.contains("complete")));
    assert!(!note.exists());

    assert_eq!(look(folder, 6, good(), None), Now::Ready("0.1.6".into()));
    assert!(note.exists());
    // A later one takes its place.
    assert_eq!(look(folder, 7, good(), None), Now::Ready("0.1.7".into()));
    assert!(read(note).contains("0.1.7"));
    let exe = folder.join(APP);
    put(exe.clone(), "old");
    put_in_place(&exe, folder, Duration::ZERO).unwrap();
    assert_eq!(read(exe), "new");
}
