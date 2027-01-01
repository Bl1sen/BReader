//! A chapter as a book. Its pages are loaded once, in order or as they are wanted.

use super::{Online, Series};
use crate::book::{Book, Files};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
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
    stop: AtomicBool,
}

impl Online {
    /// Opens the chapter at `place`.
    pub fn open(self: &Arc<Self>, series: &Series, place: usize) -> Result<Book> {
        let chapter = series.chapters.get(place);
        let chapter = chapter.context("This chapter is not there any more")?;
        let answer = self.ask(
            &series.source,
            "pages",
            json!({"chapter": chapter}),
            &|| false,
        )?;
        let pages: Vec<Value> = serde_json::from_value(answer)?;
        if pages.is_empty() {
            bail!("The source has no pages for this chapter");
        }
        let loaded = pages.iter().map(|_| Mutex::new(false)).collect();
        let pages = Pages {
            online: self.clone(),
            source: series.source.clone(),
            pages,
            folder: crate::book::temporary_folder()?,
            loaded,
            stop: AtomicBool::new(false),
        };
        Ok(Book::new(
            series.chapter_id(chapter),
            format!("{}, {}", series.manga.title(), chapter.name()),
            Box::new(pages),
        ))
    }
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
            match self.online.fetch(&self.source, with, &stop) {
                Ok(bytes) => break bytes,
                Err(error) if tries == TRIES => return Err(error),
                Err(_) => {}
            }
        };
        std::fs::write(self.file(page), &bytes)?;
        *loaded = true;
        Ok(bytes)
    }

    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
