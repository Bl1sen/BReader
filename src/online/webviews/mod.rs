//! The hidden browser of the extensions. Extensions make Android web views, and the runner hands
//! them to this program, started a second time with `--webviews`, as one line of JSON each. Here
//! each web view is a WebView2 in a window nobody sees, unless the extension shows it.

mod requests;
mod scripts;
mod view;

use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::HashMap,
    io::{BufRead, Write},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use view::View;
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::WindowId,
};
use wry::WebContext;

/// How long a destroyed view waits for its cookies.
const DYING: Duration = Duration::from_secs(5);

/// What comes to the browser's thread.
enum Msg {
    Line(Value),
    /// The runner has gone.
    End,
}

/// Tells the runner something, as one line.
pub(super) fn send(event: Value) {
    let out = std::io::stdout();
    let mut out = out.lock();
    let _ = writeln!(out, "{event}").and_then(|()| out.flush());
}

/// Runs the browser until its input ends.
pub(super) fn run(folder: PathBuf) {
    let events = match EventLoop::<Msg>::with_user_event().build() {
        Ok(events) => events,
        Err(error) => {
            eprintln!("The hidden browser could not start: {error}");
            return;
        }
    };
    let proxy = events.create_proxy();
    std::thread::spawn(move || {
        let input = std::io::stdin().lock();
        for line in input.split(b'\n') {
            let Ok(line) = line else { break };
            let Ok(line) = serde_json::from_slice(&line) else {
                continue;
            };
            if proxy.send_event(Msg::Line(line)).is_err() {
                return;
            }
        }
        let _ = proxy.send_event(Msg::End);
    });
    let mut browser = Browser {
        views: HashMap::new(),
        dying: Vec::new(),
        windows: HashMap::new(),
        context: WebContext::new(Some(folder)),
        missing: wry::webview_version().is_err(),
    };
    if browser.missing {
        eprintln!("{}", super::window::MISSING);
    }
    if let Err(error) = events.run_app(&mut browser) {
        eprintln!("The hidden browser stopped: {error}");
    }
}

struct Browser {
    // Go before the context they were made in.
    views: HashMap<i64, View>,
    /// Destroyed views, kept until the runner has their last cookies.
    dying: Vec<(View, Rc<Cell<bool>>, Instant)>,
    windows: HashMap<WindowId, i64>,
    context: WebContext,
    /// This PC has no WebView2.
    missing: bool,
}

impl Browser {
    fn line(&mut self, line: Value, events: &ActiveEventLoop) {
        let id = line["view"].as_i64().unwrap_or(-1);
        let op = line["wv"].as_str().unwrap_or_default();
        if op == "create" {
            self.create(id, &line, events);
            return;
        }
        if op == "destroy" {
            if let Some(view) = self.views.remove(&id) {
                self.windows.remove(&view.window());
                let (view, done) = view.close();
                self.dying.push((view, done, Instant::now()));
            }
            return;
        }
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        if let Err(error) = view.handle(op, &line) {
            eprintln!("Web view {id} could not {op}: {error:#}");
        }
    }

    fn create(&mut self, id: i64, line: &Value, events: &ActiveEventLoop) {
        let made = match self.missing {
            true => Err(anyhow::anyhow!("There is no WebView2")),
            false => {
                let width = line["width"].as_f64().unwrap_or(800.0);
                let height = line["height"].as_f64().unwrap_or(600.0);
                View::new(id, width, height, &mut self.context, events)
            }
        };
        match made {
            Ok(view) => {
                self.windows.insert(view.window(), id);
                self.views.insert(id, view);
            }
            Err(error) => {
                eprintln!("Web view {id} could not be made: {error:#}");
                send(json!({"wvEvent": "gone", "view": id, "crashed": true}));
            }
        }
    }
}

impl ApplicationHandler<Msg> for Browser {
    fn resumed(&mut self, _: &ActiveEventLoop) {}

    fn user_event(&mut self, events: &ActiveEventLoop, msg: Msg) {
        match msg {
            Msg::Line(line) => self.line(line, events),
            Msg::End => {
                self.views.clear();
                self.dying.clear();
                events.exit();
            }
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        // Requests that waited too long go ahead, so the loop wakes while any wait.
        let now = Instant::now();
        // Every view, not only up to the first with requests that wait.
        let mut waiting = false;
        for view in self.views.values() {
            waiting |= view.expire(now);
        }
        // A view whose cookies never come goes after a while all the same.
        let dying = |(_, done, since): &(View, Rc<Cell<bool>>, Instant)| {
            !done.get() && now.duration_since(*since) < DYING
        };
        self.dying.retain(dying);
        let waiting = waiting || !self.dying.is_empty();
        events.set_control_flow(match waiting {
            true => ControlFlow::WaitUntil(now + Duration::from_millis(500)),
            false => ControlFlow::Wait,
        });
    }

    fn window_event(&mut self, _: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        if let WindowEvent::CloseRequested = event {
            let id = self.windows.get(&window);
            if let Some(view) = id.and_then(|id| self.views.get_mut(id)) {
                view.closed();
            }
        }
    }
}
