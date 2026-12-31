//! An Xbox controller. It reports nothing by itself, so a thread keeps asking for its state.

use eframe::egui::{Context, Vec2};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

const ASK_EVERY: Duration = Duration::from_millis(8);
/// Looking for a controller that is not there is slow.
const SEARCH_EVERY: Duration = Duration::from_secs(2);
/// A held direction repeats like a held key.
pub const REPEAT_AFTER: Duration = Duration::from_millis(380);
pub const REPEAT_EVERY: Duration = Duration::from_millis(110);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    LeftStick,
    RightStick,
    View,
    Menu,
}

/// With the names printed on the controller or used by Xbox.
const NAMES: [(Button, &str); 16] = [
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::A, "A"),
    (Button::B, "B"),
    (Button::X, "X"),
    (Button::Y, "Y"),
    (Button::LeftShoulder, "LB"),
    (Button::RightShoulder, "RB"),
    (Button::LeftTrigger, "LT"),
    (Button::RightTrigger, "RT"),
    (Button::LeftStick, "Left stick"),
    (Button::RightStick, "Right stick"),
    (Button::View, "View"),
    (Button::Menu, "Menu"),
];

impl Button {
    pub fn name(self) -> &'static str {
        NAMES[self as usize].1
    }

    pub fn from_name(name: &str) -> Option<Self> {
        NAMES.iter().find(|n| n.1 == name).map(|n| n.0)
    }

    fn repeats(self) -> bool {
        matches!(self, Self::Up | Self::Down | Self::Left | Self::Right)
    }
}

/// What is held down, as reported at one moment.
#[derive(Clone, Copy, Default)]
struct State {
    held: [bool; NAMES.len()],
    /// From -1 to 1, with down and right as positive.
    left: Vec2,
    right: Vec2,
}

/// Turns held buttons into presses.
#[derive(Default)]
struct Presses {
    since: [Option<(Instant, Option<Instant>)>; NAMES.len()],
}

impl Presses {
    fn update(&mut self, held: &[bool; NAMES.len()], now: Instant) -> Vec<Button> {
        let mut new = Vec::new();
        for (place, (button, _)) in NAMES.iter().enumerate() {
            let since = &mut self.since[place];
            if !held[place] {
                *since = None;
                continue;
            }
            match since {
                None => *since = Some((now, None)),
                Some((start, last)) if button.repeats() => {
                    let due = last.map_or(*start + REPEAT_AFTER, |last| last + REPEAT_EVERY);
                    if now < due {
                        continue;
                    }
                    *last = Some(now);
                }
                Some(_) => continue,
            }
            new.push(*button);
        }
        new
    }
}

/// A stick at rest is never quite in its middle.
#[cfg(any(windows, test))]
fn steady(x: f32, y: f32) -> Vec2 {
    const REST: f32 = 0.24;
    let stick = Vec2::new(x, y);
    let length = stick.length();
    if length <= REST {
        return Vec2::ZERO;
    }
    stick / length * ((length - REST) / (1.0 - REST)).min(1.0)
}

#[derive(Default)]
struct Shared {
    sticks: Mutex<(Vec2, Vec2)>,
    /// One of the app's windows is in front. Otherwise the controller belongs to a game.
    awake: AtomicBool,
    stop: AtomicBool,
}

pub struct Pad {
    shared: Arc<Shared>,
    presses: Receiver<Button>,
    /// Kept for tests, which press buttons without a controller.
    press: SyncSender<Button>,
}

impl Pad {
    pub fn new(ctx: &Context) -> Self {
        let shared = Arc::new(Shared::default());
        // Short, so that old presses do not pile up.
        let (press, presses) = sync_channel(16);
        let (theirs, send, ctx) = (shared.clone(), press.clone(), ctx.clone());
        std::thread::spawn(move || watch(&theirs, &send, &ctx));
        Self {
            shared,
            presses,
            press,
        }
    }

    pub fn press(&self, button: Button) {
        let _ = self.press.try_send(button);
    }

    pub fn wake(&self, awake: bool) {
        self.shared.awake.store(awake, Ordering::Relaxed);
    }

    pub fn presses(&self) -> Vec<Button> {
        self.presses.try_iter().collect()
    }

    /// Left and right stick.
    pub fn sticks(&self) -> (Vec2, Vec2) {
        *self.shared.sticks.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

fn watch(shared: &Shared, send: &SyncSender<Button>, ctx: &Context) {
    let mut presses = Presses::default();
    let mut number = None;
    while !shared.stop.load(Ordering::Relaxed) {
        let state = match number {
            Some(n) => ask(n),
            None => (0..4).find_map(|n| {
                let state = ask(n)?;
                number = Some(n);
                Some(state)
            }),
        };
        let Some(state) = state else {
            number = None;
            *shared.sticks.lock().unwrap_or_else(|e| e.into_inner()) = Default::default();
            std::thread::sleep(SEARCH_EVERY);
            continue;
        };
        let awake = shared.awake.load(Ordering::Relaxed);
        // Counted also while asleep, so a button held on the way back is not a new press.
        let new = presses.update(&state.held, Instant::now());
        let sticks = if awake {
            (state.left, state.right)
        } else {
            Default::default()
        };
        let before = std::mem::replace(
            &mut *shared.sticks.lock().unwrap_or_else(|e| e.into_inner()),
            sticks,
        );
        if awake {
            for &button in &new {
                let _ = send.try_send(button);
            }
        }
        if awake && !new.is_empty() || before != sticks {
            ctx.request_repaint();
        }
        std::thread::sleep(ASK_EVERY);
    }
}

#[cfg(windows)]
fn ask(number: u32) -> Option<State> {
    use windows_sys::Win32::UI::Input::XboxController as xbox;
    let mut state = xbox::XINPUT_STATE::default();
    // SAFETY: `state` is a valid place for the answer, and lives until the call returns.
    if unsafe { xbox::XInputGetState(number, &mut state) } != 0 {
        return None;
    }
    let pad = state.Gamepad;
    let on = |flag| pad.wButtons & flag != 0;
    // About half way down.
    let pulled = |trigger: u8| trigger > 110;
    let stick = |x: i16, y: i16| steady(f32::from(x) / 32_767.0, -f32::from(y) / 32_767.0);
    Some(State {
        held: [
            on(xbox::XINPUT_GAMEPAD_DPAD_UP),
            on(xbox::XINPUT_GAMEPAD_DPAD_DOWN),
            on(xbox::XINPUT_GAMEPAD_DPAD_LEFT),
            on(xbox::XINPUT_GAMEPAD_DPAD_RIGHT),
            on(xbox::XINPUT_GAMEPAD_A),
            on(xbox::XINPUT_GAMEPAD_B),
            on(xbox::XINPUT_GAMEPAD_X),
            on(xbox::XINPUT_GAMEPAD_Y),
            on(xbox::XINPUT_GAMEPAD_LEFT_SHOULDER),
            on(xbox::XINPUT_GAMEPAD_RIGHT_SHOULDER),
            pulled(pad.bLeftTrigger),
            pulled(pad.bRightTrigger),
            on(xbox::XINPUT_GAMEPAD_LEFT_THUMB),
            on(xbox::XINPUT_GAMEPAD_RIGHT_THUMB),
            on(xbox::XINPUT_GAMEPAD_BACK),
            on(xbox::XINPUT_GAMEPAD_START),
        ],
        left: stick(pad.sThumbLX, pad.sThumbLY),
        right: stick(pad.sThumbRX, pad.sThumbRY),
    })
}

/// The app is made for Windows. Elsewhere it runs without a controller.
#[cfg(not(windows))]
fn ask(_: u32) -> Option<State> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_directions_repeat_and_other_buttons_do_not() {
        for (place, (button, _)) in NAMES.iter().enumerate() {
            assert_eq!(*button as usize, place);
        }
        let mut presses = Presses::default();
        let mut held = [false; NAMES.len()];
        held[Button::Down as usize] = true;
        held[Button::A as usize] = true;
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        assert_eq!(presses.update(&held, after(0)), [Button::Down, Button::A]);
        assert_eq!(presses.update(&held, after(100)), []);
        assert_eq!(presses.update(&held, after(400)), [Button::Down]);
        assert_eq!(presses.update(&held, after(450)), []);
        assert_eq!(presses.update(&held, after(520)), [Button::Down]);
        presses.update(&[false; NAMES.len()], after(530));
        assert_eq!(presses.update(&held, after(540)).len(), 2);
    }

    #[test]
    fn a_stick_at_rest_does_nothing() {
        assert_eq!(steady(0.15, -0.1), Vec2::ZERO);
        assert!((steady(0.0, 1.0).y - 1.0).abs() < 0.001);
        assert!(steady(0.9, 0.9).length() <= 1.001);
    }
}
