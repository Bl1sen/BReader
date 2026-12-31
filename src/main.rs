#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use manga_reader::{store, ui};

fn main() -> eframe::Result {
    let first = std::env::args_os().nth(1).map(Into::into);
    eframe::run_native(
        "Manga Reader",
        ui::options(),
        Box::new(|cc| Ok(Box::new(ui::App::new(cc, &store::usual_place(), first)))),
    )
}
