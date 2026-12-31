use super::{
    Files, LARGEST_PAGE,
    names::{is_picture, natural},
};
use anyhow::{Context, Result, bail};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::Mutex,
};
use zip::ZipArchive;

type Archive = ZipArchive<BufReader<File>>;

pub struct Zipped {
    path: PathBuf,
    /// Archives not in use right now. Each reading thread takes its own.
    idle: Mutex<Vec<Archive>>,
    names: Vec<String>,
    /// Places in the archive, in reading order.
    pages: Vec<usize>,
}

fn open_archive(path: &Path) -> Result<Archive> {
    let file =
        File::open(path).with_context(|| format!("{} could not be opened", path.display()))?;
    ZipArchive::new(BufReader::new(file))
        .context("This file is damaged or was not copied completely")
}

impl Zipped {
    pub fn open(path: &Path) -> Result<Self> {
        let archive = open_archive(path)?;
        let names = (0..archive.len())
            .map(|i| match archive.name_for_index(i) {
                Some(Ok(name)) => name.into_owned(),
                _ => String::new(),
            })
            .collect();
        Ok(Self {
            path: path.to_owned(),
            idle: Mutex::new(vec![archive]),
            names,
            pages: Vec::new(),
        })
    }

    pub fn is_epub(&self) -> bool {
        self.find("META-INF/container.xml").is_some()
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }

    pub fn comic_info(&self) -> Option<String> {
        let place = self
            .names
            .iter()
            .position(|n| n.rsplit('/').next() == Some("ComicInfo.xml"))?;
        self.text(place).ok()
    }

    pub fn text(&self, place: usize) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(place, 16 << 20)?).into_owned())
    }

    pub fn into_comic(mut self) -> Self {
        let mut pages: Vec<usize> = (0..self.names.len())
            .filter(|&i| is_picture(&self.names[i]))
            .collect();
        pages.sort_by(|&a, &b| natural(&self.names[a], &self.names[b]));
        self.pages = pages;
        self
    }

    pub fn with_pages(mut self, pages: Vec<usize>) -> Self {
        self.pages = pages;
        self
    }

    /// Up to `most` bytes of one file.
    fn bytes(&self, place: usize, most: u64) -> Result<Vec<u8>> {
        let idle = self.idle.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let mut archive = match idle {
            Some(archive) => archive,
            None => open_archive(&self.path)?,
        };
        let mut bytes = Vec::new();
        let result = match archive.by_index(place) {
            Ok(file) if file.encrypted() => bail!("This file is protected by a password"),
            Ok(file) => file.take(most).read_to_end(&mut bytes).map(drop),
            Err(zip::result::ZipError::UnsupportedArchive(why)) if why.contains("assword") => {
                bail!("This file is protected by a password")
            }
            Err(error) => Err(error.into()),
        };
        self.idle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(archive);
        result.context("This page is damaged inside the file")?;
        Ok(bytes)
    }
}

impl Files for Zipped {
    fn count(&self) -> usize {
        self.pages.len()
    }

    fn read(&self, page: usize) -> Result<Vec<u8>> {
        self.bytes(self.pages[page], LARGEST_PAGE)
    }

    fn read_start(&self, page: usize) -> Result<Vec<u8>> {
        self.bytes(self.pages[page], 64 << 10)
    }
}
