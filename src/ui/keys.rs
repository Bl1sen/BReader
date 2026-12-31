//! What the keyboard can do, and which key does it.

use crate::store::Settings;
use eframe::egui::{InputState, Key, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Left,
    Right,
    Up,
    Down,
    Next,
    First,
    Last,
    Shift,
    Layout,
    Crop,
    Lens,
    Scroll,
    Panel,
    Hide,
    Full,
    Help,
    Back,
}

use Action::*;

/// Every action with its name in the settings, its description, and its usual key.
pub const ALL: [(Action, &str, &str, Key); 17] = [
    (Left, "left", "Go left", Key::ArrowLeft),
    (Right, "right", "Go right", Key::ArrowRight),
    (Up, "up", "Scroll up", Key::ArrowUp),
    (Down, "down", "Scroll down", Key::ArrowDown),
    (Next, "next", "Read on", Key::Space),
    (First, "first", "First page", Key::Home),
    (Last, "last", "Last page", Key::End),
    (Shift, "shift", "Shift page pairs", Key::O),
    (Layout, "layout", "Change layout", Key::L),
    (Crop, "crop", "Crop borders", Key::C),
    (Lens, "lens", "Magnifier", Key::Z),
    (Scroll, "scroll", "Auto-scroll", Key::S),
    (Panel, "panel", "Display options", Key::D),
    (Hide, "hide", "Hide controls", Key::H),
    (Full, "full", "Full screen", Key::F),
    (Help, "help", "Show shortcuts", Key::K),
    (Back, "back", "Go back", Key::Escape),
];

pub fn key(settings: &Settings, action: Action) -> Key {
    let (_, name, _, usual) = ALL[ALL.iter().position(|a| a.0 == action).unwrap_or_default()];
    settings
        .keys
        .get(name)
        .and_then(|key| Key::from_name(key))
        .unwrap_or(usual)
}

/// "Magnifier (Z)", for tooltips.
pub fn hint(settings: &Settings, action: Action, label: &str) -> String {
    format!("{label} ({})", key_name(key(settings, action)))
}

pub fn key_name(key: Key) -> &'static str {
    match key {
        Key::Escape => "Esc",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        other => other.name(),
    }
}

/// The actions whose keys were pressed. Uses the keys up, so nothing else reacts to them.
pub fn pressed(input: &mut InputState, settings: &Settings) -> Vec<Action> {
    ALL.iter()
        .filter(|a| input.consume_key(Modifiers::NONE, key(settings, a.0)))
        .map(|a| a.0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_keys_replace_the_usual_ones() {
        let mut settings = Settings::default();
        assert_eq!(key(&settings, Lens), Key::Z);
        settings.keys.insert("lens".into(), "M".into());
        settings.keys.insert("crop".into(), "not a key".into());
        assert_eq!(key(&settings, Lens), Key::M);
        assert_eq!(key(&settings, Crop), Key::C);
    }

    #[test]
    fn no_key_is_used_twice() {
        for (i, a) in ALL.iter().enumerate() {
            assert!(ALL[i + 1..].iter().all(|b| a.3 != b.3 && a.1 != b.1));
        }
    }
}
