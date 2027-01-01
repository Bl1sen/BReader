//! Moving series in the library to other sources, in the background.

use crate::online::{Manga, Online, Reason, Series};
use std::sync::{
    Arc,
    mpsc::{Receiver, channel},
};

/// Where series are moved to.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// This one, as it was found.
    Series(Box<Series>),
    /// What this source finds for each title: the source's id and name.
    Source(String, String),
}

/// How the moving of one series went.
pub enum Moved {
    /// The old series, and the new one with its chapters.
    Done(Arc<Series>, Series),
    /// The title of the one that stays, and why.
    Failed(String, String),
}

/// What of `found` has this title. Anything else would be a guess that swaps a series for
/// another with nobody looking.
pub fn best<'a>(title: &str, found: &'a [Manga]) -> Option<&'a Manga> {
    let same = |m: &&Manga| m.title().trim().eq_ignore_ascii_case(title.trim());
    found.iter().find(same)
}

/// Whether `old` can go to what was `found` for it: something with chapters, if it had some.
fn outcome(old: Arc<Series>, found: anyhow::Result<Series>) -> Moved {
    let title = old.manga.title().to_owned();
    match found {
        Ok(new) if new.id() == old.id() => Moved::Failed(title, "it is there already".into()),
        Ok(new) if new.chapters.is_empty() && !old.chapters.is_empty() => {
            Moved::Failed(title, format!("{} has no chapters of it", new.site))
        }
        Ok(new) => Moved::Done(old, new),
        Err(error) => Moved::Failed(title, format!("{error:#}")),
    }
}

/// Finds the new series of each of `old` at `target`, with their chapters, one after another.
pub fn start(
    old: Vec<Arc<Series>>,
    target: Target,
    online: Arc<Online>,
    wake: impl Fn() + Send + 'static,
) -> Receiver<Vec<Moved>> {
    let (send, moved) = channel();
    std::thread::spawn(move || {
        let all = old
            .into_iter()
            .map(|old| {
                let title = old.manga.title().to_owned();
                let found = crate::no_panic(|| {
                    let new = match &target {
                        Target::Series(series) => (**series).clone(),
                        Target::Source(id, name) => {
                            let found = online.search(id, &title, false, &|| false)?;
                            let Some(manga) = best(&title, &found.manga) else {
                                anyhow::bail!(
                                    "{name} has nothing of the same name. Move it on its own"
                                );
                            };
                            Series {
                                source: id.clone(),
                                site: name.clone(),
                                manga: manga.clone(),
                                chapters: Vec::new(),
                            }
                        }
                    };
                    online.update(&new, Reason::Wanted)
                });
                outcome(old, found)
            })
            .collect();
        let _ = send.send(all);
        wake();
    });
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manga(title: &str) -> Manga {
        Manga(json!({"url": format!("/{title}"), "title": title}))
    }

    fn series(source: &str, chapters: usize) -> Series {
        let chapter = |n| serde_json::from_value(json!({"url": format!("/{n}"), "name": "c"}));
        Series {
            source: source.into(),
            site: source.into(),
            manga: manga("Blue Sea"),
            chapters: (0..chapters).map(|n| chapter(n).unwrap()).collect(),
        }
    }

    #[test]
    fn only_the_same_title_is_taken() {
        let found = [manga("Blue Sea 2"), manga(" blue sea "), manga("Other")];
        assert_eq!(best("Blue Sea", &found).unwrap().title(), "blue sea");
        assert!(best("Red", &found).is_none(), "nothing else is a guess");
        assert!(best("Red", &[]).is_none());
    }

    #[test]
    fn a_series_is_moved_only_to_one_with_chapters() {
        let old = Arc::new(series("A", 3));
        let done = |m: &Moved| matches!(m, Moved::Done(..));
        assert!(done(&outcome(old.clone(), Ok(series("B", 4)))));
        assert!(
            !done(&outcome(old.clone(), Ok(series("B", 0)))),
            "none there"
        );
        assert!(
            !done(&outcome(old.clone(), Ok(series("A", 3)))),
            "the same one"
        );
        assert!(!done(&outcome(old, Err(anyhow::anyhow!("offline")))));
        let empty = Arc::new(series("A", 0));
        assert!(done(&outcome(empty, Ok(series("B", 0)))), "nothing is lost");
    }
}
