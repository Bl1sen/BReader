#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use breader::{
    home::Home,
    online::{
        self,
        browser::{Visit, WEBVIEWS_FLAG},
    },
    ui, update,
};

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|flag| flag == WEBVIEWS_FLAG) {
        if let Some(folder) = args.next() {
            online::show_webviews(folder.into());
        }
        return Ok(());
    }
    if let Some(visit) = Visit::from_args(std::env::args_os().skip(1)) {
        online::show_browser(visit);
        return Ok(());
    }
    let home = Home::of_user();
    if update::at_start(&home.current()) {
        return Ok(());
    }
    // Only now, as the version that ends up running is the one that knows the new name.
    home.carry_over();
    // Asked now, as the answer may change once the file is moved.
    let exe = std::env::current_exe().ok();
    let first = std::env::args_os().nth(1).map(Into::into);
    let result = eframe::run_native(
        "BReader",
        ui::options(),
        Box::new(|cc| Ok(Box::new(ui::Program::new(cc, home, first)))),
    );
    update::at_end(exe);
    result
}
