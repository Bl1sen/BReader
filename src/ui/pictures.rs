//! Covers and pages for the library, read and scaled on other threads.

use crate::{
    book,
    covers::{self, Covers},
    crop::Area,
    online::{self, Online},
    picture::{Picture, Scaling},
};
use anyhow::{Context as _, Result, anyhow, bail};
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureId, TextureOptions};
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
/// Anything narrower, for its height, is a strip of which only the top is shown.
const STRIP: f32 = 0.4;
/// Beside a cover that does not fill its place.
const AROUND: Color32 = Color32::from_rgb(27, 31, 42);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Cover,
    /// The cover in a wide place. One picture is kept for each of these, and the same cover can be
    /// on screen in both shapes.
    Wide,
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
            let using = crate::home::using(&covers);
            std::thread::spawn(move || {
                let _using = using;
                shared.make(&covers, &online, &send, &ctx);
            });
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
    let load = |id: &str| {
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
    let cover = || {
        let (mut odd, mut problem) = (None, None);
        for one in online::choices(id) {
            match load(one) {
                Ok(cover) if is_cover(&cover) => return Ok(cover),
                Ok(cover) => odd = odd.or(Some(cover)),
                Err(error) => problem = problem.or(Some(error)),
            }
        }
        odd.ok_or_else(|| problem.unwrap_or_else(|| anyhow!("There is no cover yet")))
    };
    match *what {
        What::Backdrop => cover()?.backdrop(),
        What::Cover if online::is_picture(id) => from_site(&cover()?, size),
        What::Wide if online::is_picture(id) => whole_in(&cover()?, size),
        What::Cover | What::Wide => fitted(&cover()?, size, 0.5),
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

fn is_cover(picture: &Picture) -> bool {
    covers::is_shape(picture.width as f32 / picture.height as f32)
}

/// A cover as a site has it, which can be a banner or a strip.
fn from_site(picture: &Picture, size: Size) -> Result<ColorImage> {
    let [width, height] = size;
    let place = width as f32 / height as f32;
    let is_strip = (picture.width as f32) < picture.height as f32 * STRIP;
    // Filling a cover's place with a banner would only show a piece of it, much too large.
    if is_cover(picture) || !covers::is_shape(place) || is_strip {
        // Heads and titles are at the top.
        return fitted(picture, size, 0.0);
    }
    let scale = (width as f32 / picture.width as f32).min(height as f32 / picture.height as f32);
    let part = |all: u32, most: usize| ((all as f32 * scale).round() as usize).clamp(1, most);
    let (w, h) = (part(picture.width, width), part(picture.height, height));
    let small = picture.scaled(Area::all(picture), (w, h), 0..h, Scaling::Sharp)?;
    let (left, top) = ((width - w) / 2, (height - h) / 2);
    let mut pixels = vec![AROUND; width * height];
    for (row, line) in small.pixels().chunks_exact(w).enumerate() {
        let start = (top + row) * width + left;
        pixels[start..start + w].copy_from_slice(line);
    }
    Ok(ColorImage::new(size, pixels))
}

/// The whole cover in a place that is wider, on a blurred copy of itself.
fn whole_in(picture: &Picture, size: Size) -> Result<ColorImage> {
    let [width, height] = size;
    let margin = height / 20;
    let most = ((width - margin).max(1), (height - 2 * margin).max(1));
    let scale = (most.0 as f32 / picture.width as f32).min(most.1 as f32 / picture.height as f32);
    let w = ((picture.width as f32 * scale).round() as usize).clamp(1, most.0);
    let h = ((picture.height as f32 * scale).round() as usize).clamp(1, most.1);
    let small = picture.scaled(Area::all(picture), (w, h), 0..h, Scaling::Sharp)?;
    // The words are on the left, if there is room beside them.
    let left = if width > 2 * height {
        width - w - margin
    } else {
        (width - w) / 2
    };
    let mut pixels = stretched(&picture.backdrop()?, size);
    for (row, line) in small.pixels().chunks_exact(w).enumerate() {
        let start = ((height - h) / 2 + row) * width + left;
        pixels[start..start + w].copy_from_slice(line);
    }
    Ok(ColorImage::new(size, pixels))
}

/// Made larger without steps between its pixels.
fn stretched(image: &ColorImage, [width, height]: Size) -> Vec<Color32> {
    let [w, h] = image.resolution();
    // The two pixels to mix for each place, and how much of the second one.
    let between = |at: usize, all: usize, of: usize| {
        let at = (at as f32 + 0.5) * of as f32 / all as f32 - 0.5;
        let at = at.clamp(0.0, (of - 1) as f32);
        (at as usize, (at as usize + 1).min(of - 1), at.fract())
    };
    let columns: Vec<_> = (0..width).map(|x| between(x, width, w)).collect();
    let from = image.pixels();
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let (top, bottom, down) = between(y, height, h);
        pixels.extend(columns.iter().map(|&(left, right, across)| {
            let upper = from[top * w + left].lerp_to_gamma(from[top * w + right], across);
            let lower = from[bottom * w + left].lerp_to_gamma(from[bottom * w + right], across);
            upper.lerp_to_gamma(lower, down)
        }));
    }
    pixels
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::Answers;
    use serde_json::{Value, json};

    /// Its pictures are as large as their addresses say.
    struct Site(PathBuf);

    impl Answers for Site {
        fn call(&self, what: &str, with: Value, _: &dyn Fn() -> bool) -> Result<Value> {
            if what == "load" {
                return Ok(json!([{"id": "7", "name": "Site", "lang": "en"}]));
            }
            let (width, height) = with["url"]
                .as_str()
                .unwrap()
                .split_once('x')
                .context("404")?;
            let (width, height) = (width.parse()?, height.parse()?);
            let file = self.0.join(format!("{width}x{height}.png"));
            // Red at the top, and blue for a wide one.
            image::RgbImage::from_fn(width, height, |_, y| {
                image::Rgb(match y < height / 3 {
                    _ if width > height => [0, 0, 255],
                    true => [255, 0, 0],
                    false => [0, 255, 0],
                })
            })
            .save(&file)?;
            Ok(json!(file))
        }

        fn is_running(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_banner_gives_way_to_a_real_cover() {
        let folder = tempfile::tempdir().unwrap();
        let list = json!({"installed": [{
            "package": "a.b", "name": "Site", "version": "1", "code": 1, "key": "ab", "icon": "",
            "adult": false, "sources": [{"id": "7", "name": "Site", "lang": "en"}],
        }]});
        std::fs::write(folder.path().join("online.json"), list.to_string()).unwrap();
        let place = folder.path().to_owned();
        let online = Online::with(place.clone(), move |_| Ok(Arc::new(Site(place.clone()))));
        let covers = Covers::open(&folder.path().join("covers.db")).unwrap();
        let top = |id: String| {
            let image = picture(&covers, &online, &(id, What::Cover), [70, 100]).unwrap();
            let [r, g, b, _] = image.pixels()[70 * 5 + 35].to_array();
            [r > 200, g > 200, b > 200]
        };
        let one = |link| online::cover_id("7", link);
        let (red, none) = ([true, false, false], [false; 3]);
        let (banner, cover) = (one("400x200"), one("70x100"));
        // The second time, both are kept already.
        for _ in 0..2 {
            assert_eq!(top(online::either(&banner, &cover)), red);
        }
        assert_eq!(top(online::either(&cover, &banner)), red);
        assert_eq!(top(online::either(&one("gone"), &cover)), red);
        assert_eq!(top(online::either(&banner, &one("gone"))), none);
        assert_eq!(top(one("100x600")), red, "the top of a strip is shown");

        // All of the banner is there, with room above and below.
        let key = (banner, What::Cover);
        let image = picture(&covers, &online, &key, [70, 100]).unwrap();
        let blue: Vec<bool> = image.pixels().iter().map(|c| c.b() > 200).collect();
        assert_eq!(blue.iter().filter(|b| **b).count(), 70 * 35);
        assert!(blue[70 * 50] && !blue[0] && !blue[70 * 99]);
    }

    #[test]
    fn a_cover_is_shown_whole() {
        for (w, h) in [
            (70, 100),
            (200, 300),
            (225, 320),
            (400, 600),
            (720, 1024),
            (2000, 3000),
        ] {
            // How far right and down each point is.
            let whole = image::RgbImage::from_fn(w, h, |x, y| {
                image::Rgb([(x * 255 / (w - 1)) as u8, (y * 255 / (h - 1)) as u8, 0])
            });
            let mut png = std::io::Cursor::new(Vec::new());
            whole.write_to(&mut png, image::ImageFormat::Png).unwrap();
            let whole = crate::picture::decode(png.get_ref()).unwrap();
            let kept = crate::picture::decode(&covers::shrunk(&whole).unwrap()).unwrap();
            for picture in [&whole, &kept] {
                for size in [[182, 260], [91, 130], [420, 600]] {
                    let image = from_site(picture, size).unwrap();
                    let (first, last) = (image.pixels()[0], *image.pixels().last().unwrap());
                    let seen = [first.r(), first.g(), last.r(), last.g()];
                    let near = |(seen, all): (u8, u8)| seen.abs_diff(all) < 16;
                    let whole = seen.into_iter().zip([0, 0, 255, 255]).all(near);
                    assert!(whole, "{w} × {h} in {size:?}: {seen:?}");
                }
            }
        }
    }

    #[test]
    fn a_wide_place_shows_the_whole_cover() {
        // Green at the top and at the bottom, and red between them.
        let whole = image::RgbImage::from_fn(140, 200, |_, y| {
            image::Rgb(if (20..180).contains(&y) {
                [255, 0, 0]
            } else {
                [0, 255, 0]
            })
        });
        let mut png = std::io::Cursor::new(Vec::new());
        whole.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let cover = crate::picture::decode(png.get_ref()).unwrap();
        for (size, column) in [
            ([640, 250], 548),
            ([290, 250], 145),
            ([3, 2], 1),
            ([1, 1], 0),
        ] {
            let image = whole_in(&cover, size).unwrap();
            assert_eq!(image.resolution(), size);
            if size[1] > 100 {
                let at = |y: usize| image.pixels()[y * size[0] + column];
                assert!(at(20).g() > 200 && at(125).r() > 200 && at(230).g() > 200);
                assert!(
                    at(125).r() > 200 && image.pixels()[0].g() < 100,
                    "dark beside it"
                );
            }
        }
    }
}
