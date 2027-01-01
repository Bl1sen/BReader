//! What is shown while no book is open and there is no library yet.

use super::{
    controls::{Action, hint},
    icons, theme,
};
use crate::store::{Progress, Settings, Store};
use eframe::egui::{
    self, DroppedFileHandle, Rect, Role, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use std::path::PathBuf;

pub struct Recent {
    path: PathBuf,
    progress: Progress,
}

pub enum Wish {
    Nothing,
    File,
    Folder,
    Library,
    Online,
    Settings,
    Open(PathBuf),
}

pub fn recent(store: &Store) -> Vec<Recent> {
    store
        .recent(24)
        .unwrap_or_default()
        .into_iter()
        .map(|(id, progress)| Recent {
            path: PathBuf::from(id),
            progress,
        })
        .filter(|r| r.path.exists())
        .take(8)
        .collect()
}

pub fn dropped_path(file: &DroppedFileHandle) -> Option<PathBuf> {
    let path = file.path();
    path.is_absolute().then(|| path.to_owned())
}

pub fn show(ui: &mut Ui, recent: &[Recent], settings: &Settings) -> Wish {
    let mut wish = Wish::Nothing;
    let window = ui.max_rect();
    let width = (window.width() - 60.0).min(640.0);
    let rows = recent.len() as f32;
    let height = 210.0 + if rows > 0.0 { 46.0 + rows * 58.0 } else { 0.0 };
    let top = (window.center().y - height / 2.0).max(window.top() + 30.0);
    let area = Rect::from_min_size(
        pos2(window.center().x - width / 2.0, top),
        vec2(width, window.bottom() - top),
    );
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        ui.label(
            egui::RichText::new("Add your manga")
                .font(theme::bold(30.0))
                .color(theme::TEXT),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "Choose the folder that holds your manga, and every series in it appears here with \
                 its cover. Folders of pictures, CBZ, CBR, 7z, PDF and EPUB all work. You can also \
                 open one chapter, or drop it on this window. Your files are never changed.",
            )
            .font(theme::text(15.0))
            .color(theme::SOFT),
        );
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if theme::button(ui, Some(icons::PLUS), "Add a manga folder", true).clicked() {
                wish = Wish::Library;
            }
            if theme::button(ui, Some(icons::FILE), "Open a file", false).clicked() {
                wish = Wish::File;
            }
            if theme::button(ui, Some(icons::FOLDER), "Open a folder", false).clicked() {
                wish = Wish::Folder;
            }
            if theme::button(ui, Some(icons::WORLD), "Online", false)
                .on_hover_text("Online sources")
                .clicked()
            {
                wish = Wish::Online;
            }
        });
        if recent.is_empty() {
            return;
        }
        ui.add_space(26.0);
        ui.label(
            egui::RichText::new("Read last")
                .font(theme::bold(18.0))
                .color(theme::TEXT),
        );
        ui.add_space(4.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            for book in recent {
                if row(ui, book) {
                    wish = Wish::Open(book.path.clone());
                }
            }
        });
    });
    let corner = Rect::from_min_size(
        pos2(window.right() - 68.0, window.top() + 26.0),
        vec2(42.0, 42.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
        let label = hint(settings, Action::Options, "Settings");
        if theme::icon_button(ui, icons::GEAR, &label, None).clicked() {
            wish = Wish::Settings;
        }
    });
    wish
}

fn row(ui: &mut Ui, book: &Recent) -> bool {
    let size = vec2(ui.available_width(), 52.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let progress = &book.progress;
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &progress.title));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 14, theme::white(0.09));
    }
    let place = if progress.finished {
        "Finished".to_owned()
    } else {
        format!("Page {} of {}", progress.page + 1, progress.pages)
    };
    let inside = rect.shrink2(vec2(14.0, 0.0));
    let place = ui
        .painter()
        .layout_no_wrap(place, theme::text(14.0), theme::FAINT);
    let room = inside.width() - place.size().x - 24.0;
    let title = theme::one_line(ui, &progress.title, theme::text(16.0), theme::TEXT, room);
    let middle = rect.center().y - 4.0;
    let at = pos2(inside.left(), middle - title.size().y / 2.0);
    ui.painter().galley(at, title, theme::TEXT);
    let at = pos2(
        inside.right() - place.size().x,
        middle - place.size().y / 2.0,
    );
    ui.painter().galley(at, place, theme::FAINT);
    let mut line = Rect::from_min_size(
        pos2(inside.left(), rect.bottom() - 11.0),
        vec2(inside.width(), 3.0),
    );
    ui.painter().rect_filled(line, 2, theme::white(0.16));
    let share = (progress.page + 1) as f32 / progress.pages.max(1) as f32;
    line.set_width(
        line.width()
            * if progress.finished {
                1.0
            } else {
                share.min(1.0)
            },
    );
    ui.painter().rect_filled(line, 2, theme::accent(ui.ctx()));
    response.clicked()
}
