//! Profiles: each shows its own part of the library, and has its own categories. Reading progress
//! and everything else is the same in all of them.

use crate::store::{Category, Settings};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: u32,
    pub name: String,
    /// Empty while it is open: then they are in the settings themselves.
    categories: Vec<Category>,
}

impl Profile {
    /// The one that everybody has.
    pub fn main() -> Self {
        Self {
            id: 1,
            name: "Main".into(),
            categories: Vec::new(),
        }
    }

    /// Its name, or something to show while it has none.
    pub fn title(&self) -> &str {
        match self.name.trim() {
            "" => "No name",
            name => name,
        }
    }
}

/// Which profiles things are in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Homes {
    /// By the keys of series. One that is not here is where its folder is.
    pub series: BTreeMap<String, BTreeSet<u32>>,
    /// By the numbers of library folders. One that is not here is in the first profile.
    /// One with an empty set is in none, and only some of its series are.
    pub folders: BTreeMap<i64, BTreeSet<u32>>,
}

impl Settings {
    pub fn has_profiles(&self) -> bool {
        self.profiles.len() > 1
    }

    /// The profile for everything that is in no other.
    pub fn first_profile(&self) -> u32 {
        self.profiles.first().map_or(1, |p| p.id)
    }

    /// The name of the open profile.
    pub fn profile_title(&self) -> &str {
        let open = self.profiles.iter().find(|p| p.id == self.profile);
        open.map_or("Main", Profile::title)
    }

    pub fn homes_of_folder(&self, number: i64) -> BTreeSet<u32> {
        let known = self.homes.folders.get(&number);
        known.map_or_else(|| BTreeSet::from([self.first_profile()]), Clone::clone)
    }

    /// `folder` is the one it lies in.
    pub fn homes_of_series(&self, key: &str, folder: i64) -> BTreeSet<u32> {
        match self.homes.series.get(key) {
            Some(homes) => homes.clone(),
            None => self.homes_of_folder(folder),
        }
    }

    /// Whether a folder belongs to the open profile.
    pub fn has_folder(&self, number: i64) -> bool {
        match self.homes.folders.get(&number) {
            Some(homes) => homes.contains(&self.profile),
            None => self.profile == self.first_profile(),
        }
    }

    /// Whether a series is in the open profile.
    pub fn has_series(&self, key: &str, folder: i64) -> bool {
        match self.homes.series.get(key) {
            Some(homes) => homes.contains(&self.profile),
            None => self.has_folder(folder),
        }
    }

    /// Puts a series that is new in the library into the open profile, and no other.
    pub fn put_series(&mut self, key: &str) {
        self.homes.series.remove(key);
        if self.has_profiles() {
            let homes = BTreeSet::from([self.profile]);
            self.homes.series.insert(key.to_owned(), homes);
        }
    }

    /// Puts a series of another profile into the open one too.
    pub fn share_series(&mut self, key: &str, folder: i64) {
        let mut homes = self.homes_of_series(key, folder);
        homes.insert(self.profile);
        self.homes.series.insert(key.to_owned(), homes);
    }

    /// Gives what is kept for a series, by its key, to the one it moved to. Its translators are
    /// forgotten, as those of one source mean nothing at another.
    pub fn move_series(&mut self, old: &str, new: &str) {
        if let Some(homes) = self.homes.series.remove(old) {
            self.homes.series.insert(new.to_owned(), homes);
        }
        let others = self.profiles.iter_mut().flat_map(|p| &mut p.categories);
        for category in self.categories.iter_mut().chain(others) {
            if category.picked.remove(old) {
                category.picked.insert(new.to_owned());
            }
        }
        if let Some(look) = self.looks.remove(old) {
            self.looks.insert(new.to_owned(), look);
        }
        if self.hidden.remove(old) {
            self.hidden.insert(new.to_owned());
        }
        self.translators.remove(old);
    }

    /// Takes a series out of the open profile. Returns whether it is still in another one.
    pub fn take_series(&mut self, key: &str, folder: i64) -> bool {
        let mut homes = self.homes_of_series(key, folder);
        homes.remove(&self.profile);
        let left = !homes.is_empty();
        if left {
            self.homes.series.insert(key.to_owned(), homes);
        } else {
            self.homes.series.remove(key);
        }
        left
    }

    /// Shows another profile.
    pub fn open_profile(&mut self, id: u32) {
        if id == self.profile || self.profiles.iter().all(|p| p.id != id) {
            return;
        }
        let categories = std::mem::take(&mut self.categories);
        if let Some(old) = self.profiles.iter_mut().find(|p| p.id == self.profile) {
            old.categories = categories;
        }
        self.profile = id;
        if let Some(new) = self.profiles.iter_mut().find(|p| p.id == id) {
            self.categories = std::mem::take(&mut new.categories);
        }
    }

    /// How many categories a profile has.
    pub fn categories_in(&self, profile: &Profile) -> usize {
        if profile.id == self.profile {
            self.categories.len()
        } else {
            profile.categories.len()
        }
    }

    /// Makes an empty profile, and returns its id. Ids of deleted ones are nowhere any more, so they
    /// can be used again.
    pub fn add_profile(&mut self, name: &str) -> u32 {
        let all = self.profiles.iter().map(|p| p.id);
        let id = all.max().unwrap_or(0) + 1;
        self.profiles.push(Profile {
            id,
            name: name.trim().to_owned(),
            categories: Vec::new(),
        });
        id
    }

    /// Deletes a profile with its categories. What was only in it goes to the first one that is
    /// left. The last profile stays.
    pub fn remove_profile(&mut self, id: u32) {
        if !self.has_profiles() {
            return;
        }
        let other = self.profiles.iter().map(|p| p.id).find(|p| *p != id);
        if id == self.profile
            && let Some(other) = other
        {
            self.open_profile(other);
        }
        self.profiles.retain(|p| p.id != id);
        let first = self.first_profile();
        let leave = |homes: &mut BTreeSet<u32>| {
            if homes.remove(&id) && homes.is_empty() {
                homes.insert(first);
            }
        };
        self.homes.series.values_mut().for_each(leave);
        self.homes.folders.values_mut().for_each(leave);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_series_keeps_its_settings() {
        let mut settings = Settings::default();
        let mut shelf = named("Shelf");
        shelf.picked.insert("old".into());
        settings.categories.push(shelf.clone());
        settings.profiles.push(Profile {
            id: 2,
            name: "Other".into(),
            categories: vec![shelf],
        });
        settings.homes.series.insert("old".into(), [1, 2].into());
        settings
            .looks
            .insert("old".into(), crate::store::Look::of(&Settings::default()));
        settings.hidden.insert("old".into());
        settings
            .translators
            .insert("old".into(), ["A".into()].into());
        settings.move_series("old", "new");
        assert!(settings.categories[0].picked.contains("new"));
        assert!(!settings.categories[0].picked.contains("old"));
        let other = settings.profiles.iter().find(|p| p.id == 2).unwrap();
        assert!(other.categories[0].picked.contains("new"));
        assert_eq!(settings.homes.series.get("new"), Some(&[1, 2].into()));
        assert!(settings.looks.contains_key("new") && !settings.looks.contains_key("old"));
        assert!(settings.hidden.contains("new"));
        // The translators of one source mean nothing at another.
        assert!(settings.translators.is_empty());
    }

    fn named(name: &str) -> Category {
        Category {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn every_profile_has_its_own_categories() {
        let mut settings = Settings {
            categories: vec![named("a")],
            ..Default::default()
        };
        let second = settings.add_profile(" Second ");
        assert_eq!(settings.categories.len(), 1, "making one does not open it");
        settings.open_profile(second);
        assert_eq!(settings.profile_title(), "Second");
        assert!(settings.categories.is_empty());
        settings.categories.push(named("b"));
        settings.open_profile(99);
        assert_eq!(settings.profile, second);
        settings.open_profile(1);
        assert_eq!(settings.categories, [named("a")]);

        // The same after a restart.
        let text = serde_json::to_string(&settings).unwrap();
        let mut settings: Settings = serde_json::from_str(&text).unwrap();
        settings.open_profile(second);
        assert_eq!(settings.categories, [named("b")]);
    }

    #[test]
    fn a_series_is_where_it_was_put_or_else_where_its_folder_is() {
        let mut settings = Settings::default();
        assert!(settings.has_series("s", 3));
        settings.put_series("s");
        assert!(settings.homes.series.is_empty(), "nothing to remember yet");

        let second = settings.add_profile("Second");
        settings.open_profile(second);
        assert!(!settings.has_series("s", 3));
        settings.homes.folders.insert(3, BTreeSet::from([second]));
        assert!(settings.has_series("s", 3));
        assert!(!settings.has_series("t", 4));
        settings.share_series("t", 4);
        assert_eq!(settings.homes_of_series("t", 4), BTreeSet::from([1, 2]));
        assert!(settings.take_series("t", 4), "the first profile has it");
        assert!(!settings.has_series("t", 4));
        settings.put_series("new");
        assert!(!settings.take_series("new", 0), "nobody else has it");
    }

    #[test]
    fn nothing_is_lost_with_a_profile() {
        let mut settings = Settings::default();
        let second = settings.add_profile("Second");
        settings.open_profile(second);
        settings.put_series("s");
        settings.homes.folders.insert(3, BTreeSet::from([second]));
        settings.remove_profile(second);
        assert_eq!(settings.profile, 1);
        assert!(settings.has_series("s", 0) && settings.has_folder(3));

        // A folder that is in no profile stays so.
        let another = settings.add_profile("Another");
        settings.homes.folders.insert(4, BTreeSet::new());
        settings.remove_profile(another);
        assert!(!settings.has_folder(4));

        // The first one can go too. The last one cannot.
        let third = settings.add_profile("Third");
        settings.remove_profile(1);
        assert_eq!(settings.profile, third);
        assert!(settings.has_series("s", 0) && settings.has_series("other", 9));
        settings.remove_profile(third);
        assert_eq!(settings.profiles.len(), 1);
    }

    #[test]
    fn settings_from_before_profiles_have_one() {
        let text = r#"{"categories":[{"name":"a"}]}"#;
        let settings: Settings = serde_json::from_str(text).unwrap();
        assert_eq!(settings.profiles, [Profile::main()]);
        assert_eq!(settings.categories.len(), 1);
        assert!(settings.has_series("anything", 0));
    }
}
