//! Decoded pages, and scaling them for the screen.

use crate::crop::Area;
use anyhow::{Context, Result, bail};
use eframe::egui::{Color32, ColorImage};
use fast_image_resize as fir;
use image::{DynamicImage, ImageDecoder, ImageReader};
use serde::{Deserialize, Serialize};
use std::{io::Cursor, ops::Range};

/// The most memory one decoded page may use. A small file can claim any size.
const LARGEST: u64 = 600 << 20;
/// Extra rows on each side of a piece, enough for the sharpest filter.
const SPARE: usize = 6;

/// One byte per pixel for grey pages, which most manga pages are, and four for coloured ones.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub grey: bool,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scaling {
    Sharp,
    Smooth,
    Pixels,
}

fn reader(bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if reader.format().is_none() {
        let start = &bytes[..bytes.len().min(32)];
        let known = |mark: &[u8]| start.windows(mark.len()).any(|w| w == mark);
        if known(b"ftypavif") || known(b"ftypavis") {
            bail!("This page is an AVIF picture, which this app cannot show yet");
        }
        if start.starts_with(b"\xff\x0a") || known(b"JXL ") {
            bail!("This page is a JPEG XL picture, which this app cannot show yet");
        }
        bail!("This page is damaged, or not a picture");
    }
    Ok(reader)
}

pub fn size(bytes: &[u8]) -> Result<(u32, u32)> {
    let mut decoder = reader(bytes)?.into_decoder()?;
    let (w, h) = decoder.dimensions();
    let sideways = decoder.orientation().is_ok_and(|o| {
        use image::metadata::Orientation::*;
        matches!(o, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH)
    });
    Ok(if sideways { (h, w) } else { (w, h) })
}

/// What the name of this picture as a file ends with. Fails if it is none.
pub fn ending(bytes: &[u8]) -> Result<&'static str> {
    let start = &bytes[..bytes.len().min(32)];
    let known = |mark: &[u8]| start.windows(mark.len()).any(|w| w == mark);
    // These cannot be shown yet, but other programs can.
    if known(b"ftypavif") || known(b"ftypavis") {
        return Ok("avif");
    }
    if start.starts_with(b"\xff\x0a") || known(b"JXL ") {
        return Ok("jxl");
    }
    let reader = reader(bytes)?;
    let format = reader.format().context("This page is not a picture")?;
    size(bytes)?;
    Ok(format.extensions_str().first().copied().unwrap_or("jpg"))
}

pub fn decode(bytes: &[u8]) -> Result<Picture> {
    let mut decoder = reader(bytes)?
        .into_decoder()
        .context("This page is damaged")?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    if decoder.total_bytes() > LARGEST || pixels.saturating_mul(4) > LARGEST {
        bail!("This page is too large to show ({w} × {h})");
    }
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).context("This page is damaged")?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    let (width, height) = (image.width(), image.height());
    Ok(match image {
        DynamicImage::ImageLuma8(grey) => Picture {
            width,
            height,
            grey: true,
            bytes: grey.into_raw(),
        },
        other => whole(width, height, other.into_rgba8().into_raw()),
    })
}

/// Makes a picture from RGBA. Transparent parts become white paper, and grey pages take less room.
pub fn whole(width: u32, height: u32, mut rgba: Vec<u8>) -> Picture {
    let mut grey = true;
    for p in rgba.as_chunks_mut::<4>().0 {
        if p[3] != 255 {
            let alpha = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
            }
            p[3] = 255;
        }
        // Grey JPEGs saved in colour are off by one or two.
        grey &= p[0].abs_diff(p[1]) <= 3 && p[1].abs_diff(p[2]) <= 3;
    }
    let bytes = if grey {
        rgba.as_chunks::<4>().0.iter().map(|p| p[1]).collect()
    } else {
        rgba
    };
    Picture {
        width,
        height,
        grey,
        bytes,
    }
}

impl Picture {
    pub fn channels(&self) -> usize {
        if self.grey { 1 } else { 4 }
    }

    pub fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let at = (y as usize * self.width as usize + x as usize) * self.channels();
        if self.grey {
            [self.bytes[at]; 3]
        } else {
            [self.bytes[at], self.bytes[at + 1], self.bytes[at + 2]]
        }
    }

    /// Scales part of the page to exactly `width` × `height`, but only makes these rows of it.
    /// Rows made separately fit together without a seam.
    pub fn scaled(
        &self,
        area: Area,
        (width, height): (usize, usize),
        rows: Range<usize>,
        scaling: Scaling,
    ) -> Result<ColorImage> {
        let kind = if self.grey {
            fir::PixelType::U8
        } else {
            fir::PixelType::U8x4
        };
        // Each row depends on its neighbours, so make a few more and drop them again.
        let start = rows.start.saturating_sub(SPARE);
        let end = (rows.end + SPARE).min(height);
        let row = f64::from(area.height) / height as f64;
        let top = f64::from(area.y) + start as f64 * row;
        // Rounding can put the last row a hair below the page, which would be refused.
        let high = ((end - start) as f64 * row).min(f64::from(self.height) - top);
        let from = fir::images::ImageRef::new(self.width, self.height, &self.bytes, kind)?;
        let mut to = fir::images::Image::new(width as u32, (end - start) as u32, kind);
        let options = fir::ResizeOptions::new()
            .crop(area.x.into(), top, area.width.into(), high)
            .use_alpha(false)
            .resize_alg(match scaling {
                Scaling::Sharp => fir::ResizeAlg::Convolution(fir::FilterType::Lanczos3),
                Scaling::Smooth => fir::ResizeAlg::Convolution(fir::FilterType::Bilinear),
                Scaling::Pixels => fir::ResizeAlg::Nearest,
            });
        fir::Resizer::new().resize(&from, &mut to, &options)?;
        let line = width * self.channels();
        let bytes = &to.buffer()[(rows.start - start) * line..(rows.end - start) * line];
        let pixels = if self.grey {
            bytes.iter().map(|&g| Color32::from_gray(g)).collect()
        } else {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| Color32::from_rgb(p[0], p[1], p[2]))
                .collect()
        };
        Ok(ColorImage::new([width, rows.len()], pixels))
    }

    /// The strongest colour of a cover, made light enough to stand out on a dark window. `None` for
    /// covers without one.
    pub fn accent(&self) -> Option<[u8; 3]> {
        const HUES: usize = 24;
        const STEPS: u32 = 64;
        if self.grey {
            return None;
        }
        let mut votes = [(0.0_f32, [0.0_f32; 3]); HUES];
        for i in 0..STEPS * STEPS {
            let x = (i % STEPS) * self.width / STEPS;
            let y = (i / STEPS) * self.height / STEPS;
            let c = self.rgb(x, y).map(|v| f32::from(v) / 255.0);
            let (hue, strength) = hue(c);
            let light = c[0].max(c[1]).max(c[2]);
            // Pale and nearly black areas say little about a cover's colour.
            if strength * light < 0.2 {
                continue;
            }
            let vote = strength * light * light;
            let (sum, colour) = &mut votes[(hue * HUES as f32) as usize % HUES];
            *sum += vote;
            for (all, one) in colour.iter_mut().zip(c) {
                *all += one * vote;
            }
        }
        let (sum, colour) = votes.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        if sum < (STEPS * STEPS) as f32 * 0.01 {
            return None;
        }
        let mut colour = colour.map(|c| c / sum);
        // Mixing in white keeps the hue. 0.36 leaves dark text on it, and it on the window, readable.
        for _ in 0..40 {
            if brightness(colour) >= 0.36 {
                break;
            }
            let most = colour[0].max(colour[1]).max(colour[2]);
            colour = colour.map(|c| {
                let c = c / most;
                c + (1.0 - c) * 0.06
            });
        }
        Some(colour.map(|c| (c * 255.0).round().min(255.0) as u8))
    }

    /// A tiny, dark, blurred copy to put behind everything, as wide as a screen.
    pub fn backdrop(&self) -> Result<ColorImage> {
        const W: usize = 48;
        const H: usize = 30;
        let tall = (self.width as f32 * H as f32 / W as f32) as u32;
        let height = tall.clamp(1, self.height);
        let area = Area {
            x: 0,
            y: (self.height - height) / 3,
            width: self.width,
            height,
        };
        let small = self.scaled(area, (W, H), 0..H, Scaling::Smooth)?;
        let mut pixels: Vec<[f32; 3]> = small
            .pixels()
            .iter()
            .map(|c| [c.r(), c.g(), c.b()].map(f32::from))
            .collect();
        for _ in 0..3 {
            pixels = blurred(&pixels, W, H, 3);
        }
        let pixels = pixels
            .iter()
            .map(|c| {
                let grey = (c[0] + c[1] + c[2]) / 3.0;
                // Stronger colours, then dark enough for white text. The limit is for white pages.
                let [r, g, b] = c.map(|v| ((grey + (v - grey) * 1.8) * 0.3).clamp(6.0, 62.0) as u8);
                Color32::from_rgb(r, g, b)
            })
            .collect();
        Ok(ColorImage::new([W, H], pixels))
    }
}

/// Hue and strength, both from 0 to 1.
fn hue([r, g, b]: [f32; 3]) -> (f32, f32) {
    let most = r.max(g).max(b);
    let range = most - r.min(g).min(b);
    if range <= 0.0 {
        return (0.0, 0.0);
    }
    let sixth = if most == r {
        ((g - b) / range).rem_euclid(6.0)
    } else if most == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    (sixth / 6.0, range / most)
}

/// How bright a colour looks, from 0 to 1, as the contrast rules for the web count it.
pub fn brightness(colour: [f32; 3]) -> f32 {
    let line = colour.map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * line[0] + 0.7152 * line[1] + 0.0722 * line[2]
}

fn blurred(from: &[[f32; 3]], w: usize, h: usize, reach: usize) -> Vec<[f32; 3]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let mut sum = [0.0; 3];
            let mut count = 0.0;
            for v in y.saturating_sub(reach)..=(y + reach).min(h - 1) {
                for u in x.saturating_sub(reach)..=(x + reach).min(w - 1) {
                    let c = from[v * w + u];
                    sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
                    count += 1.0;
                }
            }
            sum.map(|v| v / count)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absurd_sizes_are_refused_before_decoding() {
        // A real PNG whose header is changed to claim a gigantic size.
        let mut file = Vec::new();
        DynamicImage::new_luma8(2, 2)
            .write_to(&mut Cursor::new(&mut file), image::ImageFormat::Png)
            .unwrap();
        file[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        file[20..24].copy_from_slice(&60_000u32.to_be_bytes());
        // The checksum of the header has to match, or it is refused for that instead.
        let sum = crc(&file[12..29]);
        file[29..33].copy_from_slice(&sum.to_be_bytes());
        let error = decode(&file).err().unwrap().to_string();
        assert!(error.contains("too large"), "{error}");
    }

    fn crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |mut sum, &byte| {
            sum ^= u32::from(byte);
            for _ in 0..8 {
                sum = (sum >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(sum & 1)));
            }
            sum
        })
    }

    #[test]
    fn transparent_pages_are_on_white_paper() {
        let page = whole(2, 1, vec![0, 0, 0, 0, 0, 0, 0, 255]);
        assert!(page.grey);
        assert_eq!(page.bytes, [255, 0]);
    }

    #[test]
    fn pieces_fit_together_without_a_seam() {
        let (width, height) = (60, 3000);
        let page = Picture {
            width,
            height,
            grey: true,
            bytes: (0..width * height)
                .map(|i| ((i / width * 7 % 256) ^ (i % width * 3)) as u8)
                .collect(),
        };
        let area = Area::all(&page);
        for size in [(40, 1900), (90, 4500)] {
            for scaling in [Scaling::Sharp, Scaling::Smooth] {
                let rows = |rows| {
                    let piece = page.scaled(area, size, rows, scaling).unwrap();
                    piece.pixels().iter().map(|c| c.r()).collect::<Vec<_>>()
                };
                let whole = rows(0..size.1);
                let joined = [rows(0..700), rows(700..size.1)].concat();
                let worst = whole.iter().zip(&joined).map(|(a, b)| a.abs_diff(*b)).max();
                assert!(worst <= Some(2), "{size:?} {scaling:?}: {worst:?}");
            }
        }
    }

    #[test]
    fn every_size_can_be_scaled() {
        let mut failed = Vec::new();
        for height in (900..1000).step_by(3).chain([1600, 2133, 3035]) {
            let page = Picture {
                width: 2,
                height,
                grey: true,
                bytes: vec![9; 2 * height as usize],
            };
            let below = Area {
                y: 7,
                height: height - 7,
                ..Area::all(&page)
            };
            for to in (600..760).chain([1337, 2160]) {
                for area in [Area::all(&page), below] {
                    for rows in [0..to, 256..to, 512..to] {
                        if let Err(error) = page.scaled(area, (2, to), rows, Scaling::Pixels) {
                            failed.push((height, to, error.to_string()));
                        }
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{} {:?}", failed.len(), failed[0]);
    }

    #[test]
    fn the_accent_is_the_strongest_colour_and_readable() {
        let cover = |colour: [u8; 3], share: usize| Picture {
            width: 100,
            height: 100,
            grey: false,
            bytes: (0..10_000)
                .flat_map(|i| {
                    let [r, g, b] = if i < share * 100 {
                        colour
                    } else {
                        [240, 238, 235]
                    };
                    [r, g, b, 255]
                })
                .collect(),
        };
        let [r, g, b] = cover([20, 30, 140], 40).accent().unwrap();
        assert!(b > r && b > g, "{r} {g} {b}");
        let bright = brightness([r, g, b].map(|c| f32::from(c) / 255.0));
        assert!(bright >= 0.35, "{bright}");
        assert_eq!(cover([20, 30, 140], 0).accent(), None);
    }

    #[test]
    fn the_backdrop_stays_dark_behind_white_pages() {
        let page = Picture {
            width: 100,
            height: 150,
            grey: true,
            bytes: vec![255; 15_000],
        };
        let backdrop = page.backdrop().unwrap();
        assert!(backdrop.pixels().iter().all(|c| c.r() <= 62));
    }
}
