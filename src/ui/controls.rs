//! What can be done with a key, a mouse button or a controller button, and which one does it.

use super::pad::Button;
use crate::store::Settings;
use eframe::egui::{InputState, Key, Modifiers, PointerButton};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Left,
    Right,
    Up,
    Down,
    Next,
    Previous,
    First,
    Last,
    Shift,
    Layout,
    Crop,
    Lens,
    Guide,
    Scroll,
    Panel,
    Hide,
    Full,
    Help,
    Options,
    Back,
    NewTab,
    CloseTab,
    NextTab,
    NewWindow,
    OtherScreen,
}

use Action::*;

/// One action with its name in the settings, its description, and what usually does it.
pub struct Row {
    pub action: Action,
    pub name: &'static str,
    pub label: &'static str,
    usual: [&'static str; 3],
}

const fn row(
    action: Action,
    name: &'static str,
    label: &'static str,
    usual: [&'static str; 3],
) -> Row {
    Row {
        action,
        name,
        label,
        usual,
    }
}

pub const ALL: [Row; 25] = [
    row(Left, "left", "Go left", ["Left", "", "Left"]),
    row(Right, "right", "Go right", ["Right", "", "Right"]),
    row(Up, "up", "Scroll up", ["Up", "", "Up"]),
    row(Down, "down", "Scroll down", ["Down", "", "Down"]),
    row(Next, "next", "Read on", ["Space", "Forward", "A"]),
    row(
        Previous,
        "previous",
        "Read back",
        ["Backspace", "Back", "X"],
    ),
    row(First, "first", "First page", ["Home", "", ""]),
    row(Last, "last", "Last page", ["End", "", ""]),
    row(Shift, "shift", "Shift page pairs", ["O", "", "LT"]),
    row(Layout, "layout", "Change layout", ["L", "", "LB"]),
    row(Crop, "crop", "Crop borders", ["C", "", ""]),
    row(Lens, "lens", "Magnifier", ["Z", "Middle", "Y"]),
    row(Guide, "guide", "Panel by panel", ["P", "", "RB"]),
    row(Scroll, "scroll", "Auto-scroll", ["S", "", "Left stick"]),
    row(Panel, "panel", "Display options", ["D", "", "Menu"]),
    row(Hide, "hide", "Hide controls", ["H", "", "Right stick"]),
    row(Full, "full", "Full screen", ["F", "", ""]),
    row(Help, "help", "Show shortcuts", ["K", "", "View"]),
    row(Options, "settings", "Settings", ["Ctrl+Comma", "", ""]),
    row(Back, "back", "Go back", ["Escape", "", "B"]),
    row(NewTab, "new tab", "New tab", ["Ctrl+T", "", ""]),
    row(CloseTab, "close tab", "Close tab", ["Ctrl+W", "", ""]),
    row(NextTab, "next tab", "Next tab", ["Ctrl+Tab", "", "RT"]),
    row(NewWindow, "new window", "New window", ["Ctrl+N", "", ""]),
    row(
        OtherScreen,
        "other screen",
        "Move to the other screen",
        ["M", "", ""],
    ),
];

impl Action {
    /// About the window and not the book, so it also works in the library.
    pub fn is_general(self) -> bool {
        matches!(
            self,
            Full | Help | Options | Back | NewTab | CloseTab | NextTab | NewWindow | OtherScreen
        )
    }
}

/// The three kinds of buttons, in the order of the columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Key,
    Mouse,
    Pad,
}

pub const KINDS: [(Kind, &str); 3] = [
    (Kind::Key, "Keyboard"),
    (Kind::Mouse, "Mouse"),
    (Kind::Pad, "Controller"),
];

const MOUSE: [(PointerButton, &str); 4] = [
    (PointerButton::Secondary, "Right"),
    (PointerButton::Middle, "Middle"),
    (PointerButton::Extra1, "Back"),
    (PointerButton::Extra2, "Forward"),
];

fn chosen(settings: &Settings, kind: Kind) -> &BTreeMap<String, String> {
    match kind {
        Kind::Key => &settings.keys,
        Kind::Mouse => &settings.mouse,
        Kind::Pad => &settings.pad,
    }
}

fn is_known(kind: Kind, input: &str) -> bool {
    input.is_empty()
        || match kind {
            Kind::Key => parse(input).is_some(),
            Kind::Mouse => MOUSE.iter().any(|m| m.1 == input),
            Kind::Pad => Button::from_name(input).is_some(),
        }
}

/// The button for an action, or nothing if it has none.
pub fn input(settings: &Settings, action: Action, kind: Kind) -> &str {
    let row = &ALL[ALL
        .iter()
        .position(|r| r.action == action)
        .unwrap_or_default()];
    chosen(settings, kind)
        .get(row.name)
        .map(String::as_str)
        .filter(|name| is_known(kind, name))
        .unwrap_or(row.usual[kind as usize])
}

/// Gives a button to an action. Returns the action that had it before and has none now.
pub fn assign(settings: &mut Settings, row: &Row, kind: Kind, new: &str) -> Option<&'static str> {
    let before = ALL.iter().find(|other| {
        !new.is_empty() && other.action != row.action && input(settings, other.action, kind) == new
    });
    let map = match kind {
        Kind::Key => &mut settings.keys,
        Kind::Mouse => &mut settings.mouse,
        Kind::Pad => &mut settings.pad,
    };
    let mut set = |row: &Row, new: &str| {
        if row.usual[kind as usize] == new {
            map.remove(row.name);
        } else {
            map.insert(row.name.into(), new.into());
        }
    };
    set(row, new);
    if let Some(before) = before {
        set(before, "");
    }
    before.map(|row| row.label)
}

fn parse(text: &str) -> Option<(Modifiers, Key)> {
    let mut modifiers = Modifiers::NONE;
    let mut rest = text;
    // A plus sign can be the key itself.
    while let Some((before, after)) = rest
        .split_once('+')
        .filter(|(b, a)| !b.is_empty() && !a.is_empty())
    {
        match before {
            "Ctrl" => modifiers |= Modifiers::COMMAND,
            "Shift" => modifiers |= Modifiers::SHIFT,
            "Alt" => modifiers |= Modifiers::ALT,
            _ => return None,
        }
        rest = after;
    }
    Some((modifiers, Key::from_name(rest)?))
}

/// The other way round, for a key that was pressed.
pub fn key_text(modifiers: Modifiers, key: Key) -> String {
    let mut text = String::new();
    for (on, name) in [
        (modifiers.command || modifiers.ctrl, "Ctrl+"),
        (modifiers.shift, "Shift+"),
        (modifiers.alt, "Alt+"),
    ] {
        if on {
            text += name;
        }
    }
    text + key.name()
}

pub fn mouse_text(button: PointerButton) -> Option<&'static str> {
    MOUSE.iter().find(|m| m.0 == button).map(|m| m.1)
}

/// "Magnifier (Z)", for tooltips.
pub fn hint(settings: &Settings, action: Action, label: &str) -> String {
    match input(settings, action, Kind::Key) {
        "" => label.to_owned(),
        key => format!("{label} ({})", shown(key)),
    }
}

/// How a button is written for people.
pub fn shown(input: &str) -> String {
    input.replace("Escape", "Esc").replace("Comma", ",")
}

/// The actions whose keys were pressed. Uses the keys up, so nothing else reacts to them.
/// While `typing`, keys that write something are left alone.
pub fn pressed(
    input_state: &mut InputState,
    settings: &Settings,
    typing: bool,
    wanted: impl Fn(Action) -> bool,
) -> Vec<Action> {
    let mut keys: Vec<_> = ALL
        .iter()
        .filter(|row| wanted(row.action))
        .filter_map(|row| Some((row.action, parse(input(settings, row.action, Kind::Key))?)))
        .filter(|(_, (modifiers, key))| {
            !typing || modifiers.command || modifiers.alt || *key == Key::Escape
        })
        .collect();
    // Ctrl+Shift+T before Ctrl+T, because the shorter one would match both.
    keys.sort_by_key(|(_, (m, _))| {
        std::cmp::Reverse([m.command, m.shift, m.alt].iter().filter(|on| **on).count())
    });
    keys.into_iter()
        .filter(|(_, (modifiers, key))| input_state.consume_key(*modifiers, *key))
        .map(|(action, _)| action)
        .collect()
}

pub fn of_mouse(settings: &Settings, button: PointerButton) -> Option<Action> {
    let name = mouse_text(button)?;
    ALL.iter()
        .map(|row| row.action)
        .find(|&action| input(settings, action, Kind::Mouse) == name)
}

pub fn of_pad(settings: &Settings, button: Button) -> Option<Action> {
    ALL.iter()
        .map(|row| row.action)
        .find(|&action| input(settings, action, Kind::Pad) == button.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_buttons_are_known_and_used_once() {
        for (i, a) in ALL.iter().enumerate() {
            for (kind, _) in KINDS {
                let usual = a.usual[kind as usize];
                assert!(is_known(kind, usual), "{usual}");
                let same = |b: &Row| b.usual[kind as usize] == usual && !usual.is_empty();
                assert!(!ALL[i + 1..].iter().any(same), "{usual} is used twice");
            }
            assert!(ALL[i + 1..].iter().all(|b| a.name != b.name));
        }
    }

    #[test]
    fn a_button_moves_from_one_action_to_another() {
        let mut settings = Settings::default();
        let lens = ALL.iter().find(|r| r.action == Lens).unwrap();
        assert_eq!(assign(&mut settings, lens, Kind::Key, "Ctrl+Shift+M"), None);
        assert_eq!(input(&settings, Lens, Kind::Key), "Ctrl+Shift+M");
        assert_eq!(
            assign(&mut settings, lens, Kind::Key, "C"),
            Some("Crop borders")
        );
        assert_eq!(input(&settings, Lens, Kind::Key), "C");
        assert_eq!(input(&settings, Crop, Kind::Key), "");
        // Back to the usual one, which leaves nothing behind.
        assign(&mut settings, lens, Kind::Key, "Z");
        assert!(!settings.keys.contains_key("lens"));
        settings.keys.insert("full".into(), "not a key".into());
        assert_eq!(input(&settings, Full, Kind::Key), "F");
    }

    #[test]
    fn keys_are_written_and_read() {
        for (modifiers, key) in [
            (Modifiers::NONE, Key::A),
            (Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab),
            (Modifiers::ALT, Key::Plus),
            (Modifiers::NONE, Key::Plus),
        ] {
            let text = key_text(modifiers, key);
            assert_eq!(parse(&text), Some((modifiers, key)), "{text}");
        }
    }
}
