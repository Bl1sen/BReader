use super::Pages;
use crate::picture::{Picture, whole};
use anyhow::{Context, Result, anyhow, bail};
use hayro::{
    PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings,
    hayro_syntax::Pdf, render, vello_cpu::color::palette::css::WHITE,
};
use std::path::Path;

/// Pages are drawn this tall, enough for a 4K screen, but never narrower than `NARROWEST`, so that
/// long webtoon pages stay readable.
const DRAWN: f32 = 2200.0;
const NARROWEST: f32 = 1000.0;
/// The renderer counts pixels in 16 bits.
const MOST: f32 = 60_000.0;

pub struct PdfPages {
    pdf: Pdf,
}

impl PdfPages {
    pub fn open(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("{} could not be read", path.display()))?;
        let pdf = Pdf::new(bytes).map_err(|why| {
            let why = format!("{why:?}");
            if why.contains("Decrypt") || why.contains("Password") {
                anyhow!("This PDF is protected by a password")
            } else {
                anyhow!("This PDF is damaged")
            }
        })?;
        Ok(Self { pdf })
    }

    fn scale(&self, page: usize) -> Result<(f32, f32, f32)> {
        let page = self.pdf.pages().get(page).context("no such page")?;
        let (w, h) = page.render_dimensions();
        if !(w >= 1.0 && h >= 1.0) {
            bail!("This page has no size");
        }
        let scale = (DRAWN / h).max(NARROWEST / w).min(MOST / w.max(h));
        Ok((w, h, scale))
    }
}

impl Pages for PdfPages {
    fn count(&self) -> usize {
        self.pdf.pages().len()
    }

    fn picture(&self, page: usize) -> Result<Picture> {
        let (_, _, scale) = self.scale(page)?;
        let page = &self.pdf.pages()[page];
        let drawn = render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        let (w, h) = (drawn.width().into(), drawn.height().into());
        Ok(whole(w, h, drawn.data_as_u8_slice().to_vec()))
    }

    fn size(&self, page: usize) -> Result<(u32, u32)> {
        let (w, h, scale) = self.scale(page)?;
        Ok(((w * scale) as u32, (h * scale) as u32))
    }
}
