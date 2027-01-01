//! The browser window itself, with the WebView2 that is part of Windows.

use super::browser::{Cookie, Said, Session, Visit, host};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashSet,
    io::Read,
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler,
    Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2Settings2},
    take_pwstr,
};
use windows_core::{HSTRING, Interface, PWSTR};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};
use wry::{
    NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

/// What WebView2 is started with. Every browser on one folder must use the same.
pub(super) const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI";
/// How often to look whether the check is passed.
const LOOK: Duration = Duration::from_millis(400);
/// The page loads again once it is passed, and may leave more cookies then.
const SETTLE: Duration = Duration::from_millis(1500);
pub(super) const MISSING: &str = "Site checks need Microsoft's WebView2, which this PC does not have. You can \
                       get it for free at https://developer.microsoft.com/microsoft-edge/webview2";

/// Shows the window until it is done, and says on the standard output how that went.
pub fn run(visit: Visit) {
    let said = match show(visit) {
        Ok(session) => Said::Session(session),
        Err(error) => Said::Problem(format!("{error:#}")),
    };
    println!("{}", json!(said));
}

fn show(visit: Visit) -> Result<Session> {
    if !is_web(&visit.url) {
        return Err(anyhow!("This is not the address of a site"));
    }
    wry::webview_version().map_err(|_| anyhow!(MISSING))?;
    std::fs::create_dir_all(&visit.folder)?;
    let events = EventLoop::<Gone>::with_user_event().build()?;
    let app = events.create_proxy();
    std::thread::spawn(move || {
        // Nothing is ever written here. It ends when the app does.
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = app.send_event(Gone);
    });
    let mut shown = Shown {
        visit,
        window: None,
        old: None,
        passed: None,
        closing: false,
        cookies: Rc::default(),
        asked: false,
        result: None,
    };
    events.run_app(&mut shown)?;
    shown.result.context("The browser window was closed")?
}

fn is_web(url: &str) -> bool {
    ["https://", "http://"].iter().any(|p| url.starts_with(p))
}

/// The app has ended.
struct Gone;

struct Open {
    // Goes before its window does.
    view: WebView,
    page: ICoreWebView2,
    agent: String,
    _context: WebContext,
    window: Window,
}

struct Shown {
    visit: Visit,
    window: Option<Open>,
    /// What earlier passes said. `None` until the browser has told.
    old: Option<HashSet<String>>,
    /// When a new pass was first seen.
    passed: Option<Instant>,
    closing: bool,
    /// The browser's last answer, until it is looked at.
    cookies: Rc<RefCell<Option<Result<Vec<Cookie>>>>>,
    asked: bool,
    result: Option<Result<Session>>,
}

impl Open {
    fn new(visit: &Visit, events: &ActiveEventLoop) -> Result<Self> {
        let site = host(&visit.url);
        let title = match visit.stay {
            false => format!("{site} - complete the check, then this window closes"),
            true => format!("{site} - close this window when you are done"),
        };
        let window = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(620.0, 760.0))
            .with_min_inner_size(LogicalSize::new(360.0, 420.0));
        let window = events.create_window(window)?;
        let mut context = WebContext::new(Some(visit.folder.clone()));
        let view = WebViewBuilder::new_with_web_context(&mut context)
            // Like the usual ones of wry, but SmartScreen stays on.
            .with_additional_browser_args(BROWSER_ARGS)
            .with_devtools(false)
            .with_navigation_handler(|url| is_web(&url) || url.starts_with("about:"))
            // Advertisements, mostly.
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .build(&window)?;
        // SAFETY: These are calls to the view that was just made, on the thread that made it.
        let (page, agent) = unsafe {
            let page = view.controller().CoreWebView2()?;
            let mut agent = PWSTR::null();
            let settings = page.Settings()?.cast::<ICoreWebView2Settings2>()?;
            settings.UserAgent(&mut agent)?;
            (page, take_pwstr(agent))
        };
        Ok(Self {
            view,
            page,
            agent,
            _context: context,
            window,
        })
    }

    /// Asks the browser itself. `done` is called later, on this thread.
    fn ask(
        &self,
        what: &str,
        with: &Value,
        done: impl FnOnce(Result<Value>) + 'static,
    ) -> Result<()> {
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
            move |result: windows_core::Result<()>, answer: String| {
                let answer = result
                    .map_err(anyhow::Error::from)
                    .and_then(|()| Ok(serde_json::from_str(&answer)?));
                done(answer);
                Ok(())
            },
        ));
        let (what, with) = (HSTRING::from(what), HSTRING::from(with.to_string()));
        // SAFETY: Both texts live until the call returns, and the browser copies them.
        unsafe {
            self.page
                .CallDevToolsProtocolMethod(&what, &with, &handler)?;
        }
        Ok(())
    }
}

impl Shown {
    fn end(&mut self, result: Result<Session>, events: &ActiveEventLoop) {
        self.result = Some(result);
        self.window = None;
        events.exit();
    }

    /// Looks at the cookies again and again. Those that scripts cannot see are among them, and
    /// those that belong to this site only within itself, which WebView2's own list leaves out.
    fn look(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let Some(open) = &self.window else {
            return Ok(());
        };
        let answer = self.cookies.borrow_mut().take();
        if let Some(answer) = answer {
            self.asked = false;
            let cookies = answer.context("The browser did not say which cookies it has")?;
            let site = host(&self.visit.url);
            let passes = || cookies.iter().filter(|c| c.is_pass() && c.is_for(site));
            let Some(old) = &self.old else {
                self.old = Some(passes().map(|c| c.value.clone()).collect());
                if !self.visit.stay {
                    // The site has just turned these down.
                    for pass in passes() {
                        let mut which =
                            json!({"name": pass.name, "domain": pass.domain, "path": pass.path});
                        if let Some(key) = &pass.partition_key {
                            which["partitionKey"] = key.clone();
                        }
                        open.ask("Network.deleteCookies", &which, |_| {})?;
                    }
                }
                open.view.load_url(&self.visit.url)?;
                return Ok(());
            };
            if self.closing || self.passed.is_some_and(|at| at.elapsed() >= SETTLE) {
                let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
                let session = Session {
                    agent: open.agent.clone(),
                    cookies: cookies.iter().map(|c| c.line(now)).collect(),
                };
                self.end(Ok(session), events);
                return Ok(());
            }
            let new = passes().any(|c| !old.contains(&c.value));
            if new && !self.visit.stay && self.passed.is_none() {
                self.passed = Some(Instant::now());
            }
        }
        if !self.asked {
            self.asked = true;
            let to = self.cookies.clone();
            let (what, with) = match self.old {
                // The site is not open yet, and only this names what belongs to it within itself.
                None => ("Network.getAllCookies", json!({})),
                Some(_) => ("Network.getCookies", json!({"urls": [self.visit.url]})),
            };
            open.ask(what, &with, move |answer| {
                let cookies =
                    answer.and_then(|mut a| Ok(serde_json::from_value(a["cookies"].take())?));
                *to.borrow_mut() = Some(cookies);
            })?;
        }
        Ok(())
    }
}

impl ApplicationHandler<Gone> for Shown {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        match Open::new(&self.visit, events) {
            Ok(open) => {
                open.window.focus_window();
                self.window = Some(open);
            }
            Err(error) => {
                let error = error.context("The browser window could not be opened");
                self.end(Err(error), events);
            }
        }
    }

    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        if matches!(
            cause,
            StartCause::Init | StartCause::ResumeTimeReached { .. }
        ) {
            events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + LOOK));
            if let Err(error) = self.look(events) {
                self.end(Err(error), events);
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, _: Gone) {
        events.exit();
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let WindowEvent::CloseRequested = event {
            if self.closing {
                // Once more, so the browser does not answer.
                events.exit();
            }
            // After one more look at the cookies.
            self.closing = true;
            if let Some(open) = &self.window {
                open.window.set_visible(false);
            }
        }
    }
}
