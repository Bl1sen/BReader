#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use manga_reader::{
    home::Home,
    online::{self, browser::Visit},
    ui,
};

fn main() -> eframe::Result {
    if let Some(visit) = Visit::from_args(std::env::args_os().skip(1)) {
        online::show_browser(visit);
        return Ok(());
    }
    let first = std::env::args_os().nth(1).map(Into::into);
    eframe::run_native(
        "Manga Reader",
        ui::options(),
        Box::new(|cc| Ok(Box::new(ui::Program::new(cc, Home::of_user(), first)))),
    )
}
