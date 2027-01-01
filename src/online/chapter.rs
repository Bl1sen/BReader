//! A chapter as a book. Its pages are loaded once, in order or as they are wanted.

use super::{Chapter, Online, Series, browser::Challenge, take_file};
use crate::book::{Book, Files};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};
use tempfile::TempDir;

/// Sites often fail once and work right after.
const TRIES: usize = 3;

struct Pages {
    online: Arc<Online>,
    source: String,
    pages: Vec<Value>,
    folder: TempDir,
    /// Whether a page has been loaded. Locked while it is, so nobody loads it twice.
    loaded: Vec<Mutex<bool>>,
    /// How far each page is, in percent.
    percent: Vec<AtomicU8>,
    stop: Arc<AtomicBool>,
    /// The user closed the check of the site without passing it, so the other pages do not ask.
    refused: AtomicBool,
}

impl Online {
    /// Opens the chapter at `place`.
    pub fn open(self: &Arc<Self>, series: &Series, place: usize) -> Result<Book> {
        let pages = self.files(series, place, true, Arc::default())?;
        let chapter = &series.chapters[place];
        Ok(Book::new(
            series.chapter_id(chapter),
            chapter_title(series, chapter),
            Box::new(pages),
        ))
    }

    /// The pages of the chapter at `place`. If nobody is `waiting` for them, a site that wants to
    /// check its visitor does not open the browser window.
    pub(crate) fn files(
        self: &Arc<Self>,
        series: &Series,
        place: usize,
        waiting: bool,
        stop: Arc<AtomicBool>,
    ) -> Result<impl Files + use<>> {
        let chapter = series.chapters.get(place);
        let chapter = chapter.context("This chapter is not there any more")?;
        let (with, stopped) = (json!({"chapter": chapter}), || stop.load(Ordering::Relaxed));
        let answer = match waiting {
            true => self.ask_checked(&series.source, "pages", with, &stopped)?,
            false => self.ask(&series.source, "pages", with, &stopped)?,
        };
        let pages: Vec<Value> = serde_json::from_value(answer)?;
        if pages.is_empty() {
            bail!("The source has no pages for this chapter");
        }
        let loaded = pages.iter().map(|_| Mutex::new(false)).collect();
        let percent = pages.iter().map(|_| AtomicU8::new(0)).collect();
        Ok(Pages {
            online: self.clone(),
            source: series.source.clone(),
            pages,
            folder: crate::book::temporary_folder()?,
            loaded,
            percent,
            stop,
            refused: AtomicBool::new(!waiting),
        })
    }
}

/// What the window is called while this chapter is read.
pub fn chapter_title(series: &Series, chapter: &Chapter) -> String {
    format!("{}, {}", series.manga.title(), chapter.name())
}

impl Pages {
    fn file(&self, page: usize) -> PathBuf {
        self.folder.path().join(page.to_string())
    }
}

impl Files for Pages {
    fn count(&self) -> usize {
        self.pages.len()
    }

    fn read(&self, page: usize) -> Result<Vec<u8>> {
        let mut loaded = self.loaded[page].lock().unwrap_or_else(|e| e.into_inner());
        if *loaded {
            return Ok(std::fs::read(self.file(page))?);
        }
        let stop = || self.stop.load(Ordering::Relaxed);
        let mut tries = 0;
        let bytes = loop {
            if stop() {
                bail!("Cancelled");
            }
            tries += 1;
            let with = json!({"page": self.pages[page]});
            let (online, source) = (&self.online, &self.source);
            let checked = !self.refused.load(Ordering::Relaxed);
            // It is there only once it has been stored, so 100 is kept for that.
            let told = |percent: u8| self.percent[page].store(percent.min(99), Ordering::Relaxed);
            told(0);
            let file = online.load_picture(source, with, checked, &stop, &told);
            match file.and_then(|file| take_file(&file)) {
                Ok(bytes) => break bytes,
                Err(error) if error.is::<Challenge>() => {
                    self.refused.store(true, Ordering::Relaxed);
                    return Err(error);
                }
                Err(error) if tries == TRIES => return Err(error),
                Err(_) => {}
            }
        };
        std::fs::write(self.file(page), &bytes)?;
        *loaded = true;
        self.percent[page].store(100, Ordering::Relaxed);
        Ok(bytes)
    }

    fn loaded(&self, page: usize) -> Option<u8> {
        Some(self.percent.get(page)?.load(Ordering::Relaxed))
    }

    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
