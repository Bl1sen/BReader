//! Covers and pages for the library, read and scaled on other threads.

use crate::{
    book,
    covers::{self, Covers},
    crop::Area,
    online::{self, Online},
    picture::{Picture, Scaling},
};
use anyhow::{Context as _, Result, bail};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
};

/// Pictures out of sight that are kept, for scrolling back.
const SPARE: usize = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Cover,
    Page(usize),
    /// The blurred background, made from the cover.
    Backdrop,
}

type Key = (String, What);
type Size = [usize; 2];

struct Shown {
    texture: TextureHandle,
    /// As asked for. The picture has exactly this many pixels, except a background.
    size: Size,
    /// The frame it was last on screen.
    seen: u64,
}

#[derive(Default)]
struct Work {
    queue: Vec<(Key, Size)>,
    busy: HashSet<Key>,
}

struct Shared {
    work: Mutex<Work>,
    changed: Condvar,
    stop: AtomicBool,
}

type News = (Key, Size, Option<ColorImage>);

pub struct Pictures {
    shared: Arc<Shared>,
    news: Receiver<News>,
    shown: HashMap<Key, Shown>,
    /// There is no picture, at least not yet.
    missing: HashSet<Key>,
    wants: Vec<(Key, Size)>,
    frame: u64,
}

impl Pictures {
    pub fn new(covers: PathBuf, online: Arc<Online>, ctx: &Context) -> Self {
        let shared = Arc::new(Shared {
            work: Mutex::default(),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let (send, news) = channel();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        for _ in 0..(cores / 2).clamp(2, 4) {
            let (shared, send, ctx) = (shared.clone(), send.clone(), ctx.clone());
            let (covers, online) = (covers.clone(), online.clone());
            std::thread::spawn(move || shared.make(&covers, &online, &send, &ctx));
        }
        Self {
            shared,
            news,
            shown: HashMap::new(),
            missing: HashSet::new(),
            wants: Vec::new(),
            frame: 0,
        }
    }

    /// Call before drawing.
    pub fn begin(&mut self, ctx: &Context) {
        self.frame += 1;
        for (key, size, image) in self.news.try_iter() {
            let Some(image) = image else {
                self.missing.insert(key);
                continue;
            };
            let texture = ctx.load_texture("cover", image, TextureOptions::LINEAR);
            let seen = self.frame;
            self.shown.insert(
                key,
                Shown {
                    texture,
                    size,
                    seen,
                },
            );
        }
    }

    /// Call after drawing.
    pub fn end(&mut self) {
        let mut work = self.shared.work();
        // What is being made now will arrive, unless its size has changed since.
        let wants = std::mem::take(&mut self.wants);
        work.queue = wants
            .into_iter()
            .filter(|(key, _)| !work.busy.contains(key))
            .collect();
        drop(work);
        self.shared.changed.notify_all();
        if self.shown.len() > SPARE {
            let mut old: Vec<u64> = self.shown.values().map(|s| s.seen).collect();
            old.sort_unstable();
            let limit = old[old.len() - SPARE];
            let now = self.frame;
            self.shown.retain(|_, s| s.seen >= limit || s.seen == now);
        }
    }

    /// New covers may have been made, or old ones replaced.
    pub fn look_again(&mut self) {
        self.missing.clear();
    }

    /// The picture, if it is ready. Until one of this size is, an older one stands in for it.
    pub fn get(&mut self, id: &str, what: What, size: Size, ctx: &Context) -> Option<TextureId> {
        let key = (id.to_owned(), what);
        let size = size.map(|n| n.max(1));
        if let Some(shown) = self.shown.get_mut(&key) {
            shown.seen = self.frame;
            // Not at every step while the cover size is being dragged.
            if shown.size != size && !ctx.input(|i| i.pointer.any_down()) {
                self.wants.push((key, size));
            }
            return Some(shown.texture.id());
        }
        if !self.missing.contains(&key) {
            self.wants.push((key, size));
        }
        None
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // Without the lock, a thread about to sleep would miss this.
        drop(self.shared.work());
        self.shared.changed.notify_all();
    }
}

impl Shared {
    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn make(&self, covers: &Path, online: &Online, send: &Sender<News>, ctx: &Context) {
        let covers = Covers::open(covers).ok();
        while let Some((key, size)) = self.next() {
            let image = crate::no_panic(|| {
                let covers = covers.as_ref().context("There is no place for covers")?;
                picture(covers, online, &key, size)
            });
            let result = send.send((key.clone(), size, image.ok()));
            self.work().busy.remove(&key);
            if result.is_err() {
                return;
            }
            ctx.request_repaint();
        }
    }

    fn next(&self) -> Option<(Key, Size)> {
        let mut work = self.work();
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return None;
            }
            if !work.queue.is_empty() {
                let job = work.queue.remove(0);
                work.busy.insert(job.0.clone());
                return Some(job);
            }
            work = self.changed.wait(work).unwrap_or_else(|e| e.into_inner());
        }
    }
}

fn picture(covers: &Covers, online: &Online, (id, what): &Key, size: Size) -> Result<ColorImage> {
    let cover = || {
        if let Some(cover) = covers.get(id, 0)? {
            return Ok(cover);
        }
        if !online::is_picture(id) {
            bail!("There is no cover yet");
        }
        let bytes = online.picture(id)?;
        let whole = crate::picture::decode(&bytes)?;
        covers.save(id, 0, &covers::shrunk(&whole)?)?;
        Ok(whole)
    };
    match *what {
        What::Backdrop => cover()?.backdrop(),
        What::Cover => fitted(&cover()?, size, 0.5),
        What::Page(page) => {
            let small = match covers.get(id, page)? {
                Some(small) => small,
                // Loading it from its site would take too long. The cover is shown instead.
                None if online::is_online(id) => bail!("This page is not here"),
                None => {
                    let book = book::open(Path::new(id))?;
                    let jpeg = covers::page(&book, page.min(book.len() - 1))?;
                    if page > 0 {
                        covers.save(id, page, &jpeg)?;
                    }
                    crate::picture::decode(&jpeg)?
                }
            };
            fitted(&small, size, 0.25)
        }
    }
}

/// Fills all of `size`. `focus` says which part stays when the picture is too high.
fn fitted(picture: &Picture, [width, height]: Size, focus: f32) -> Result<ColorImage> {
    let (w, h) = (picture.width as f32, picture.height as f32);
    let scale = (width as f32 / w).max(height as f32 / h);
    let part = |target: usize, all: u32| ((target as f32 / scale) as u32).clamp(1, all);
    let (part_w, part_h) = (part(width, picture.width), part(height, picture.height));
    let area = Area {
        x: (picture.width - part_w) / 2,
        y: ((picture.height - part_h) as f32 * focus) as u32,
        width: part_w,
        height: part_h,
    };
    picture.scaled(area, (width, height), 0..height, Scaling::Sharp)
}
