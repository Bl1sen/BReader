//! What the open profile has of the library: taking all of it out, and bringing it back.

use crate::{
    library::{Library, ONLINE},
    store::{Category, Settings},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Everything that is in the open profile.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mine {
    pub profile: u32,
    /// Its name, or nothing if there is only one.
    pub name: String,
    /// The keys of series, and the folders they are in.
    pub series: Vec<(String, i64)>,
    /// Numbers of library folders.
    pub folders: Vec<i64>,
    pub categories: Vec<Category>,
}

/// What no profile has any more once the open one gives up all it has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gone {
    /// Ids of online series.
    pub series: Vec<String>,
    /// Numbers of library folders.
    pub folders: Vec<i64>,
}

impl Mine {
    /// `library` is the whole one.
    pub fn of(library: &Library, settings: &Settings) -> Self {
        let all = all(library).filter(|(key, folder)| settings.has_series(key, *folder));
        let folders = library.folders.iter().map(|f| f.number);
        Self {
            profile: settings.profile,
            name: match settings.has_profiles() {
                true => settings.profile_title().to_owned(),
                false => String::new(),
            },
            series: all.collect(),
            folders: folders.filter(|n| settings.has_folder(*n)).collect(),
            categories: settings.categories.clone(),
        }
    }

    /// The ids of its online series.
    pub fn online(&self) -> impl Iterator<Item = &String> {
        let online = self.series.iter().filter(|(_, folder)| *folder == ONLINE);
        online.map(|(key, _)| key)
    }

    pub fn gone(&self, library: &Library, settings: &Settings) -> Gone {
        let others = |homes: BTreeSet<u32>| homes.iter().any(|p| *p != self.profile);
        // A folder stays for a single series in it that another profile has too.
        let needed: BTreeSet<i64> = all(library)
            .filter(|(key, folder)| others(settings.homes_of_series(key, *folder)))
            .map(|(_, folder)| folder)
            .collect();
        let online = self.online().cloned();
        let folders = self.folders.iter().copied();
        Gone {
            series: online
                .filter(|key| !others(settings.homes_of_series(key, ONLINE)))
                .collect(),
            folders: folders
                .filter(|n| !needed.contains(n) && !others(settings.homes_of_folder(*n)))
                .collect(),
        }
    }

    /// Takes all of it out of the profile.
    pub fn leave(&self, gone: &Gone, settings: &mut Settings) {
        for (key, folder) in &self.series {
            settings.take_series(key, *folder);
        }
        for number in &self.folders {
            if gone.folders.contains(number) {
                settings.homes.folders.remove(number);
            } else {
                let mut homes = settings.homes_of_folder(*number);
                homes.remove(&self.profile);
                settings.homes.folders.insert(*number, homes);
            }
        }
        settings.categories.clear();
    }

    /// Puts all of it into the open profile. `folders` are those of its folders that are in the
    /// library, and `there` tells of an online series whether another profile has it.
    pub fn back(&self, folders: &[i64], there: impl Fn(&str) -> bool, settings: &mut Settings) {
        for number in folders {
            if settings.has_folder(*number) {
                continue;
            }
            let known = settings.homes.folders.get(number).cloned();
            let mut homes = known.unwrap_or_default();
            homes.insert(settings.profile);
            settings.homes.folders.insert(*number, homes);
        }
        for (key, folder) in &self.series {
            if *folder == ONLINE && !there(key) {
                settings.put_series(key);
            } else if !settings.has_series(key, *folder) {
                settings.share_series(key, *folder);
            }
        }
        settings.categories.clone_from(&self.categories);
    }
}

fn all(library: &Library) -> impl Iterator<Item = (String, i64)> {
    let empty = library.empty.iter().map(|s| (s.id(), ONLINE));
    let shown = library.series.iter().map(|s| (s.key.clone(), s.folder));
    shown.chain(empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Folder, Series};

    /// Two folders with two series each, and two online series.
    fn library() -> Library {
        let series = |key: &str, folder| Series::new(key.into(), key.into(), folder, Vec::new());
        let folder = |number| Folder {
            number,
            path: format!("{number}").into(),
            there: true,
        };
        let mut library = Library::default();
        library.folders = vec![folder(1), folder(2)];
        library.series = vec![
            series("a", 1),
            series("b", 1),
            series("c", 2),
            series("d", 2),
            series("online:x", ONLINE),
            series("online:y", ONLINE),
        ];
        library
    }

    fn keys(library: &Library, settings: &Settings) -> Vec<String> {
        let mine = Mine::of(library, settings);
        mine.series.into_iter().map(|(key, _)| key).collect()
    }

    #[test]
    fn the_only_profile_gives_up_everything() {
        let (library, mut settings) = (library(), Settings::default());
        let before = settings.clone();
        let mine = Mine::of(&library, &settings);
        assert_eq!((mine.series.len(), &mine.folders[..]), (6, &[1, 2][..]));
        let gone = mine.gone(&library, &settings);
        assert_eq!(gone.series, ["online:x", "online:y"]);
        assert_eq!(gone.folders, [1, 2]);
        mine.leave(&gone, &mut settings);
        mine.back(&[1, 2], |_| false, &mut settings);
        assert_eq!(settings, before);
    }

    #[test]
    fn other_profiles_keep_what_they_have() {
        let (library, mut settings) = (library(), Settings::default());
        let second = settings.add_profile("Second");
        settings.open_profile(second);
        settings.share_series("a", 1);
        settings.share_series("online:x", ONLINE);
        let theirs = keys(&library, &settings);
        assert_eq!(theirs, ["a", "online:x"]);
        settings.open_profile(1);
        let before = keys(&library, &settings);

        let mine = Mine::of(&library, &settings);
        let gone = mine.gone(&library, &settings);
        assert_eq!(gone.series, ["online:y"]);
        assert_eq!(gone.folders, [2], "the other profile needs the first one");
        mine.leave(&gone, &mut settings);
        // Those that are gone are not in the library any more.
        let mut left = library;
        left.folders.retain(|f| f.number == 1);
        left.series.retain(|s| s.folder == 1 || s.key == "online:x");
        assert!(keys(&left, &settings).is_empty());
        settings.open_profile(second);
        assert_eq!(keys(&left, &settings), theirs);

        settings.open_profile(1);
        mine.back(&[1, 2], |key| key == "online:x", &mut settings);
        let all = self::library();
        assert_eq!(keys(&all, &settings), before);
        settings.open_profile(second);
        assert_eq!(keys(&all, &settings), theirs);
    }
}
