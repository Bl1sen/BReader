//! Asks for the folder that holds everything the app saves, before anything else is shown.

use super::{App, icons, theme};
use crate::home::{self, DATABASE, Home, Plan};
use anyhow::Result;
use eframe::{
    CreationContext, Frame,
    egui::{self, Context, Margin, Rect, RichText, Ui, UiBuilder, pos2, vec2},
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, channel},
};

/// The question about the folder, or the app.
pub struct Program {
    home: Home,
    first: Option<PathBuf>,
    screen: Screen,
}

enum Screen {
    Ask(Question),
    App(Box<App>),
}

struct Question {
    folder: PathBuf,
    plan: Plan,
    /// The chosen folder is not there, such as when its drive is not connected.
    missing: bool,
    /// The app was open already, and can be gone back to.
    back: bool,
    problem: Option<String>,
    picking: Option<Receiver<Option<PathBuf>>>,
    moving: Option<Receiver<Result<()>>>,
}

enum Wish {
    Nothing,
    Use,
    Pick,
    Again,
    Back,
}

impl Question {
    fn new(home: &Home, back: bool) -> Self {
        let folder = home.suggestion();
        Self {
            plan: home.plan(&folder),
            missing: home.chosen().is_some_and(|folder| !folder.is_dir()),
            folder,
            back,
            problem: None,
            picking: None,
            moving: None,
        }
    }
}

impl Program {
    /// `first` is a book to open at once.
    pub fn new(cc: &CreationContext<'_>, home: Home, first: Option<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx);
        let mut program = Self {
            screen: Screen::Ask(Question::new(&home, false)),
            home,
            first,
        };
        program.begin(&cc.egui_ctx);
        program
    }

    /// Opens the app if its folder is known and there.
    fn begin(&mut self, ctx: &Context) {
        if let Some(folder) = self.home.chosen().filter(|folder| folder.is_dir()) {
            let app = App::new(ctx, &folder.join(DATABASE), self.first.take());
            self.screen = Screen::App(Box::new(app));
        }
    }

    /// For tests.
    pub fn app(&self) -> Option<&App> {
        match &self.screen {
            Screen::App(app) => Some(app),
            Screen::Ask(_) => None,
        }
    }

    /// For tests, which cannot use the folder window.
    pub fn pick(&mut self, picked: &Path) {
        if let Screen::Ask(question) = &mut self.screen {
            question.folder = home::inside(picked);
            question.plan = self.home.plan(&question.folder);
            question.missing = false;
            question.problem = None;
        }
    }

    fn collect(&mut self, ctx: &Context) {
        let Screen::Ask(question) = &mut self.screen else {
            return;
        };
        if let Some(picking) = &question.picking {
            match picking.try_recv() {
                Ok(picked) => {
                    question.picking = None;
                    if let Some(picked) = picked {
                        self.pick(&picked);
                    }
                    return;
                }
                Err(TryRecvError::Disconnected) => question.picking = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(moving) = &question.moving {
            let problem = match moving.try_recv() {
                Ok(Ok(())) => {
                    self.begin(ctx);
                    return;
                }
                Ok(Err(error)) => format!("{error:#}."),
                Err(TryRecvError::Disconnected) => "Something went wrong. Try again.".into(),
                Err(TryRecvError::Empty) => return,
            };
            question.moving = None;
            question.problem = Some(problem);
            // It may be another one than before.
            question.plan = self.home.plan(&question.folder);
        }
    }

    fn grant(&mut self, wish: Wish, ctx: &Context) {
        let Screen::Ask(question) = &mut self.screen else {
            return;
        };
        match wish {
            Wish::Nothing => {}
            Wish::Use => {
                let (send, moving) = channel();
                let (home, folder, ctx) = (self.home.clone(), question.folder.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = send.send(crate::no_panic(|| home.choose(&folder)));
                    ctx.request_repaint();
                });
                question.moving = Some(moving);
                question.problem = None;
            }
            Wish::Pick => {
                let (send, picking) = channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = send.send(rfd::FileDialog::new().pick_folder());
                    ctx.request_repaint();
                });
                question.picking = Some(picking);
            }
            Wish::Again | Wish::Back => self.begin(ctx),
        }
    }
}

impl eframe::App for Program {
    fn ui(&mut self, ui: &mut Ui, frame: &mut Frame) {
        let ctx = ui.ctx().clone();
        self.collect(&ctx);
        match &mut self.screen {
            Screen::App(app) => {
                app.ui(ui, frame);
                if app.leaving {
                    // Everything is closed first, as files in use cannot be moved.
                    app.on_exit();
                    self.screen = Screen::Ask(Question::new(&self.home, true));
                    ctx.request_repaint();
                }
            }
            Screen::Ask(question) => {
                let wish = show(ui, question, &self.home);
                self.grant(wish, &ctx);
            }
        }
    }

    fn on_exit(&mut self) {
        if let Screen::App(app) = &mut self.screen {
            app.on_exit();
        }
    }
}

fn say(ui: &mut Ui, text: &str) {
    let text = RichText::new(text).font(theme::text(15.0));
    ui.label(text.color(theme::SOFT));
}

fn show(ui: &mut Ui, question: &Question, home: &Home) -> Wish {
    let mut wish = Wish::Nothing;
    let window = ui.max_rect();
    ui.painter().rect_filled(window, 0, theme::PAGE);
    let width = (window.width() - 60.0).min(640.0);
    let top = (window.center().y - 170.0).max(window.top() + 30.0);
    let area = Rect::from_min_size(
        pos2(window.center().x - width / 2.0, top),
        vec2(width, window.bottom() - top),
    );
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        let title = if question.missing {
            "Your folder is not there"
        } else {
            "Where should everything be saved?"
        };
        ui.label(
            RichText::new(title)
                .font(theme::bold(30.0))
                .color(theme::TEXT),
        );
        ui.add_space(4.0);
        say(
            ui,
            if question.missing {
                "Everything the app saved is in this folder. If it is on a drive that is not \
                 connected, connect it and try again."
            } else {
                "Your settings, library, reading progress, covers, extensions and downloaded \
                 chapters are all kept in one folder. The manga you have stays where it is."
            },
        );
        ui.add_space(12.0);
        egui::Frame::new()
            .fill(theme::white(0.09))
            .corner_radius(14)
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let path = question.folder.display().to_string();
                let path = RichText::new(path).font(theme::text(16.0));
                ui.add(egui::Label::new(path.color(theme::TEXT)).wrap());
            });
        ui.add_space(6.0);
        let old = home.current();
        let old = old.display();
        let what = match question.plan {
            _ if question.missing => String::new(),
            Plan::Begin => String::new(),
            Plan::Stay => "This is where everything is now.".into(),
            Plan::Move => format!("What you have so far will be moved here from {old}."),
            Plan::Join { left: false } => "The library in this folder will be used.".into(),
            Plan::Join { left: true } => format!(
                "This folder has a library already, which will be used. The one in {old} stays \
                 there and is not added to it."
            ),
        };
        if !what.is_empty() {
            say(ui, &what);
        }
        if let Some(problem) = &question.problem {
            ui.label(
                RichText::new(problem)
                    .font(theme::text(15.0))
                    .color(theme::ACCENT),
            );
        }
        ui.add_space(12.0);
        if question.moving.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                say(ui, "Getting your folder ready. Keep the app open.");
            });
            return;
        }
        ui.add_enabled_ui(question.picking.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if question.missing {
                    if theme::button(ui, Some(icons::AGAIN), "Try again", true).clicked() {
                        wish = Wish::Again;
                    }
                } else if theme::button(ui, Some(icons::CHECK), "Use this folder", true).clicked() {
                    wish = Wish::Use;
                }
                let label = "Choose another folder";
                if theme::button(ui, Some(icons::FOLDER), label, false).clicked() {
                    wish = Wish::Pick;
                }
                if question.back
                    && !question.missing
                    && theme::button(ui, Some(icons::BACK), "Go back", false).clicked()
                {
                    wish = Wish::Back;
                }
            });
        });
    });
    wish
}
