//! Where the monitors are, which egui does not tell.

use eframe::egui::{Pos2, Rect, Vec2, vec2};

/// The usable part of every monitor, in real pixels, from left to right.
#[cfg(windows)]
pub fn all() -> Vec<Rect> {
    use windows_sys::{
        Win32::{
            Foundation::{LPARAM, RECT},
            Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        },
        core::BOOL,
    };
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `list` is the vector below, which outlives the call that brings us here, and
        // nothing else uses it meanwhile. `info` says its own size, as required.
        unsafe {
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let list = &mut *(list as *mut Vec<Rect>);
                let work = info.rcWork;
                list.push(Rect::from_min_max(
                    Pos2::new(work.left as f32, work.top as f32),
                    Pos2::new(work.right as f32, work.bottom as f32),
                ));
            }
        }
        1
    }
    let mut list: Vec<Rect> = Vec::new();
    // SAFETY: `each` has the expected form, and is only called before this returns.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            &raw mut list as LPARAM,
        );
    }
    list.sort_by(|a, b| a.left().total_cmp(&b.left()));
    list
}

#[cfg(not(windows))]
pub fn all() -> Vec<Rect> {
    Vec::new()
}

/// The monitor after the one that `window` is mostly on. `None` if there is only one.
pub fn other(screens: &[Rect], window: Rect) -> Option<Rect> {
    if screens.len() < 2 {
        return None;
    }
    let shared = |screen: &Rect| {
        let both = screen.intersect(window);
        both.width().max(0.0) * both.height().max(0.0)
    };
    let here = (0..screens.len()).max_by(|&a, &b| {
        shared(&screens[a])
            .total_cmp(&shared(&screens[b]))
            .then(b.cmp(&a))
    })?;
    Some(screens[(here + 1) % screens.len()])
}

/// Where a window of this size goes on a monitor: in the middle, with its title bar in reach.
pub fn placed(screen: Rect, size: Vec2) -> Pos2 {
    let size = size.min(screen.size());
    screen.min + ((screen.size() - size) / 2.0).max(vec2(0.0, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn a_window_goes_to_the_next_screen_and_back() {
        let left = Rect::from_min_size(pos2(-1920.0, 0.0), vec2(1920.0, 1080.0));
        let main = Rect::from_min_size(pos2(0.0, 0.0), vec2(2560.0, 1400.0));
        let window = Rect::from_min_size(pos2(-100.0, 50.0), vec2(1000.0, 800.0));
        assert_eq!(other(&[left, main], window), Some(left));
        let there = Rect::from_min_size(placed(left, window.size()), window.size());
        assert!(left.contains_rect(there));
        assert_eq!(other(&[left, main], there), Some(main));
        assert_eq!(other(&[main], window), None);
        assert_eq!(placed(left, vec2(4000.0, 400.0)).x, -1920.0);
    }
}
