//! Decodes and scales pages on other threads, always for what is on screen now.

use crate::{
    book::Book,
    crop::{self, Area},
    panels,
    picture::{Picture, Scaling},
};
use anyhow::Result;
use eframe::egui::ColorImage;
use std::{
    collections::HashSet,
    ops::Range,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
};

/// Decoded pages kept in memory, so that zooming and resizing are quick.
const KEPT: usize = 512 << 20;

/// Rows in one piece.
pub const PIECE: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Job {
    /// Learn the page's border and panels.
    Look(usize),
    /// Scale it to exactly this many pixels.
    Draw(usize, Shape),
    /// Make the blurred background from it.
    Backdrop(usize),
}

impl Job {
    pub fn page(self) -> usize {
        match self {
            Job::Look(page) | Job::Draw(page, _) | Job::Backdrop(page) => page,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shape {
    /// Of the whole page.
    pub width: usize,
    pub height: usize,
    /// Pages reach the graphics card in pieces from top to bottom, because cards refuse very tall
    /// pictures, and so that only what is on screen has to be made.
    pub piece: usize,
    pub crop: bool,
    pub scaling: Scaling,
}

impl Shape {
    pub fn rows(self) -> Range<usize> {
        let start = self.piece * PIECE;
        start..(start + PIECE).min(self.height)
    }
}

pub struct Looked {
    pub size: (u32, u32),
    pub content: Area,
    pub panels: Vec<Area>,
}

pub enum News {
    /// `None` if the page cannot be read; decoding it will say why.
    Size(usize, Option<(u32, u32)>),
    AllSizes,
    Looked(usize, Looked),
    Drawn(usize, Shape, ColorImage),
    /// The background, and the colour that goes with it.
    Backdrop(ColorImage, Option<[u8; 3]>),
    Failed(usize, String),
}

struct Decoded {
    picture: Picture,
    content: Area,
}

#[derive(Default)]
struct Work {
    queue: Vec<Job>,
    /// Pages being worked on, so that two threads never decode the same one.
    busy: HashSet<usize>,
    /// Jobs taken whose result the window has not collected yet.
    taken: HashSet<Job>,
    /// Used last at the end.
    decoded: Vec<(usize, Arc<Decoded>)>,
}

struct Shared {
    book: Arc<Book>,
    work: Mutex<Work>,
    changed: Condvar,
    stop: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

pub struct Loader {
    shared: Arc<Shared>,
    news: Receiver<(Option<Job>, News)>,
    asked: Vec<Job>,
    threads: Vec<JoinHandle<()>>,
}

impl Loader {
    /// `wake` is called after each piece of news.
    pub fn new(book: Arc<Book>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            book,
            work: Mutex::default(),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
            wake: Box::new(wake),
        });
        let (send, news) = channel();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let mut threads: Vec<_> = (0..(cores / 2).clamp(2, 6))
            .map(|_| {
                let (shared, send) = (shared.clone(), send.clone());
                std::thread::spawn(move || shared.draw_pages(&send))
            })
            .collect();
        let sizes = shared.clone();
        threads.push(std::thread::spawn(move || sizes.measure_pages(&send)));
        Self {
            shared,
            news,
            asked: Vec::new(),
            threads,
        }
    }

    /// Replaces everything asked for before, most urgent first.
    pub fn want(&mut self, jobs: Vec<Job>) {
        if jobs == self.asked {
            return;
        }
        let mut work = self.shared.work();
        work.queue = jobs
            .iter()
            .filter(|job| !work.taken.contains(job))
            .copied()
            .collect();
        drop(work);
        self.shared.changed.notify_all();
        self.asked = jobs;
    }

    /// Lets go of the decoded pages while the book is out of sight.
    pub fn rest(&mut self) {
        self.want(Vec::new());
        self.shared.work().decoded.clear();
    }

    pub fn news(&mut self) -> Option<News> {
        let (job, news) = self.news.try_recv().ok()?;
        if let Some(job) = job {
            self.shared.work().taken.remove(&job);
            // It may be wanted again later, once its picture has been dropped.
            self.asked.retain(|&asked| asked != job);
        }
        Some(news)
    }

    /// Waits until nothing uses the book any more, so its temporary files are gone.
    pub fn finish(mut self) {
        let threads = std::mem::take(&mut self.threads);
        drop(self);
        for thread in threads {
            let _ = thread.join();
        }
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.book.cancel();
        // Without the lock, a thread about to sleep would miss this.
        drop(self.shared.work());
        self.shared.changed.notify_all();
    }
}

impl Shared {
    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn measure_pages(&self, send: &Sender<(Option<Job>, News)>) {
        for page in 0..self.book.len() {
            let size = self.book.size(page).ok().filter(|s| s.0 > 0 && s.1 > 0);
            if self.stopped() || send.send((None, News::Size(page, size))).is_err() {
                return;
            }
            (self.wake)();
        }
        let _ = send.send((None, News::AllSizes));
        (self.wake)();
    }

    fn draw_pages(&self, send: &Sender<(Option<Job>, News)>) {
        while let Some(job) = self.next() {
            let result = crate::no_panic(|| self.run(job));
            let news = result.unwrap_or_else(|e| News::Failed(job.page(), format!("{e:#}")));
            self.work().busy.remove(&job.page());
            self.changed.notify_all();
            if send.send((Some(job), news)).is_err() {
                return;
            }
            (self.wake)();
        }
    }

    fn next(&self) -> Option<Job> {
        let mut work = self.work();
        loop {
            if self.stopped() {
                return None;
            }
            let free = work
                .queue
                .iter()
                .position(|job| !work.busy.contains(&job.page()));
            if let Some(place) = free {
                let job = work.queue.remove(place);
                work.busy.insert(job.page());
                work.taken.insert(job);
                return Some(job);
            }
            work = self.changed.wait(work).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn run(&self, job: Job) -> Result<News> {
        let page = self.decoded(job.page())?;
        let picture = &page.picture;
        Ok(match job {
            Job::Look(number) => News::Looked(
                number,
                Looked {
                    size: (picture.width, picture.height),
                    content: page.content,
                    panels: panels::find(picture),
                },
            ),
            Job::Draw(number, shape) => {
                let area = if shape.crop {
                    page.content
                } else {
                    Area::all(picture)
                };
                let size = (shape.width, shape.height);
                let piece = picture.scaled(area, size, shape.rows(), shape.scaling)?;
                News::Drawn(number, shape, piece)
            }
            Job::Backdrop(_) => News::Backdrop(picture.backdrop()?, picture.accent()),
        })
    }

    fn decoded(&self, page: usize) -> Result<Arc<Decoded>> {
        let mut work = self.work();
        if let Some(place) = work.decoded.iter().position(|(p, _)| *p == page) {
            let found = work.decoded.remove(place);
            work.decoded.push(found.clone());
            return Ok(found.1);
        }
        drop(work);
        let picture = self.book.picture(page)?;
        let content = crop::content(&picture);
        let decoded = Arc::new(Decoded { picture, content });
        let mut work = self.work();
        work.decoded.push((page, decoded.clone()));
        let size = |all: &[(usize, Arc<Decoded>)]| -> usize {
            all.iter().map(|(_, d)| d.picture.bytes.len()).sum()
        };
        while work.decoded.len() > 1 && size(&work.decoded) > KEPT {
            work.decoded.remove(0);
        }
        Ok(decoded)
    }
}
