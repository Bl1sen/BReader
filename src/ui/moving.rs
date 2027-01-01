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

/// What of `found` is most likely the series of this title: one of the same title, or else the
/// first.
pub fn best<'a>(title: &str, found: &'a [Manga]) -> Option<&'a Manga> {
    let same = |m: &&Manga| m.title().trim().eq_ignore_ascii_case(title.trim());
    found.iter().find(same).or_else(|| found.first())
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
                                anyhow::bail!("{name} has nothing of that name");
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
                match found {
                    Ok(new) if new.id() == old.id() => {
                        Moved::Failed(title, "It is there already".into())
                    }
                    Ok(new) => Moved::Done(old, new),
                    Err(error) => Moved::Failed(title, format!("{error:#}")),
                }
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

    #[test]
    fn the_same_title_is_taken_first() {
        let manga = |title: &str| Manga(json!({"url": format!("/{title}"), "title": title}));
        let found = [manga("Blue Sea 2"), manga("blue sea"), manga("Other")];
        assert_eq!(best("Blue Sea", &found).unwrap().title(), "blue sea");
        assert_eq!(best("Red", &found).unwrap().title(), "Blue Sea 2");
        assert!(best("Red", &[]).is_none());
    }
}
