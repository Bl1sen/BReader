use super::{
    Files,
    names::{is_picture, natural},
};
use anyhow::{Context, Result};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// Chapters inside volumes inside a series; deeper than that is not one book.
const DEEPEST: usize = 3;

pub struct Folder {
    files: Vec<PathBuf>,
}

impl Folder {
    pub fn open(path: &Path) -> Result<Self> {
        Self::collect(path, DEEPEST)
    }

    /// Only the pictures directly inside, for when one of them was opened.
    pub fn open_flat(path: &Path) -> Result<Self> {
        Self::collect(path, 0)
    }

    fn collect(path: &Path, depth: usize) -> Result<Self> {
        let mut files = Vec::new();
        gather(path, depth, &mut files)
            .with_context(|| format!("{} could not be read", path.display()))?;
        files.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
        Ok(Self { files })
    }

    pub fn position(&self, path: &Path) -> Option<usize> {
        self.files
            .iter()
            .position(|f| f.file_name() == path.file_name())
    }
}

fn gather(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                // One locked folder should not hide the others.
                let _ = gather(&path, depth - 1, found);
            }
        } else if is_picture(&entry.file_name().to_string_lossy()) {
            found.push(path);
        }
    }
    Ok(())
}

/// Folders with pictures directly inside, which count as books next to each other.
pub fn picture_folders(parent: &Path) -> Vec<PathBuf> {
    let has_picture = |folder: &Path| {
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| is_picture(&e.file_name().to_string_lossy()))
    };
    std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && has_picture(p))
        .collect()
}

impl Files for Folder {
    fn count(&self) -> usize {
        self.files.len()
    }

    fn read(&self, page: usize) -> Result<Vec<u8>> {
        let path = &self.files[page];
        std::fs::read(path).with_context(|| format!("{} could not be read", path.display()))
    }

    fn read_start(&self, page: usize) -> Result<Vec<u8>> {
        let mut start = Vec::new();
        File::open(&self.files[page])?
            .take(64 << 10)
            .read_to_end(&mut start)?;
        Ok(start)
    }
}
