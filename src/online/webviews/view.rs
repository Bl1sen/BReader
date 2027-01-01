//! One web view of an extension: a hidden window with a WebView2 in it.

use super::{
    requests::{self, Requests, Shared},
    scripts, send,
};
use crate::online::{
    browser::{Cookie, host},
    devtools,
    window::BROWSER_ARGS,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
        ICoreWebView2, ICoreWebView2_2, ICoreWebView2Environment, ICoreWebView2Environment2,
        ICoreWebView2Settings2,
    },
    NavigationCompletedEventHandler, NavigationStartingEventHandler, ProcessFailedEventHandler,
    take_pwstr,
};
use windows::Win32::System::Com::IStream;
use windows_core::{HSTRING, Interface, PWSTR};
use winit::{
    dpi::LogicalSize,
    event_loop::ActiveEventLoop,
    platform::windows::{WindowAttributesExtWindows, WindowExtWindows},
    window::{Window, WindowId},
};
use wry::{
    NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

pub struct View {
    id: i64,
    // Goes before its window does.
    webview: WebView,
    page: ICoreWebView2,
    window: Window,
    /// Whether the user sees it.
    shown: bool,
    requests: Shared,
}

impl View {
    pub fn new(
        id: i64,
        width: f64,
        height: f64,
        context: &mut WebContext,
        events: &ActiveEventLoop,
    ) -> Result<Self> {
        let attributes = Window::default_attributes()
            .with_title("")
            .with_visible(false)
            .with_decorations(false)
            .with_skip_taskbar(true)
            .with_inner_size(LogicalSize::new(width.max(1.0), height.max(1.0)));
        let window = events.create_window(attributes)?;
        let webview = WebViewBuilder::new_with_web_context(context)
            // The same as the check window's, or WebView2 turns the shared folder down.
            .with_additional_browser_args(BROWSER_ARGS)
            .with_devtools(false)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_initialization_script(scripts::CONSOLE)
            .with_ipc_handler(move |request| {
                from_page(id, &request.uri().to_string(), request.body())
            })
            .build(&window)?;
        let page = webview.webview();
        let requests = Requests::new(id, webview.environment());
        // SAFETY: Calls to the view that was just made, on the thread that made it.
        unsafe {
            // An alert of a page nobody sees must not show a window, or stop the page. Dialogs
            // are answered as Android's are without a WebChromeClient: alerts go on, the rest no.
            page.Settings()?.SetAreDefaultScriptDialogsEnabled(false)?;
            listen(id, &page, &requests)?;
            requests::listen(&page, &requests)?;
        }
        Ok(Self {
            id,
            webview,
            page,
            window,
            shown: false,
            requests,
        })
    }

    pub fn window(&self) -> WindowId {
        self.window.id()
    }

    /// Lets go the requests that waited too long. Says whether any still wait.
    pub fn expire(&self, now: Instant) -> bool {
        let (old, waiting) = self.requests.borrow_mut().expired(now);
        let env = self.requests.borrow().env();
        old.into_iter().for_each(|pending| pending.go_on(&env));
        waiting
    }

    /// Does what a line of the runner says.
    pub fn handle(&mut self, op: &str, line: &Value) -> Result<()> {
        let text = |key: &str| line[key].as_str().unwrap_or_default();
        match op {
            "settings" => {
                if let Some(images) = line["images"].as_bool() {
                    self.requests.borrow_mut().images = images;
                }
                let agent = text("userAgent");
                if !agent.is_empty() {
                    // SAFETY: A call to this view, on its own thread.
                    unsafe {
                        let settings = self.page.Settings()?.cast::<ICoreWebView2Settings2>()?;
                        settings.SetUserAgent(&HSTRING::from(agent))?;
                    }
                }
            }
            "load" => {
                let headers: String = line["headers"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(name, value)| {
                        format!("{name}: {}\r\n", value.as_str().unwrap_or_default())
                    })
                    .collect();
                self.load(text("url"), headers, text("cookies"))?
            }
            "touch" => {
                let (x, y) = (
                    line["x"].as_f64().unwrap_or(0.0),
                    line["y"].as_f64().unwrap_or(0.0),
                );
                let (kind, points) = match line["action"].as_i64() {
                    Some(0) => ("touchStart", json!([{"x": x, "y": y}])),
                    Some(1) => ("touchEnd", json!([])),
                    Some(2) => ("touchMove", json!([{"x": x, "y": y}])),
                    Some(3) => ("touchCancel", json!([])),
                    _ => return Ok(()),
                };
                let touch = json!({"type": kind, "touchPoints": points});
                devtools::ask(&self.page, "Input.dispatchTouchEvent", &touch, |_| {})?
            }
            "loadHtml" => match text("baseUrl") {
                "" | "about:blank" => self.webview.load_html(text("html"))?,
                // Given by the handler of requests, when the page asks for it.
                base => {
                    self.requests.borrow_mut().html = Some((base.into(), text("html").into()));
                    self.webview.load_url(base)?
                }
            },
            "answer" => {
                let taken = self.requests.borrow_mut().take(text("id"));
                if let Some((pending, env)) = taken {
                    pending.finish(line, &env)?;
                }
            }
            // SAFETY: A call to this view, on its own thread.
            "stop" => unsafe { self.page.Stop()? },
            "resize" => {
                let width = line["width"].as_f64().unwrap_or(1.0).max(1.0);
                let height = line["height"].as_f64().unwrap_or(1.0).max(1.0);
                let _ = self
                    .window
                    .request_inner_size(LogicalSize::new(width, height));
            }
            "eval" | "read" => {
                let script = text("script");
                match line["cb"].as_i64() {
                    Some(cb) => {
                        let id = self.id;
                        self.webview.evaluate_script_with_callback(script, move |value| {
                            send(json!({"wvEvent": "eval", "view": id, "cb": cb, "value": value}));
                        })?
                    }
                    None => self.webview.evaluate_script(script)?,
                }
            }
            "addInterface" => self.add_script(&scripts::interface(text("name")))?,
            "addListener" => self.add_script(&scripts::listener(text("name")))?,
            "addScript" => {
                let rules: Vec<String> = line["rules"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|rule| rule.as_str().map(Into::into))
                    .collect();
                self.add_script(&scripts::only_on(text("script"), &rules))?
            }
            "present" => self.show(),
            "unpresent" => self.hide(),
            _ => {}
        }
        Ok(())
    }

    /// Goes to `url`, after giving the site the runner's `cookies` for it, as `a=1; b=2`.
    fn load(&self, url: &str, headers: String, cookies: &str) -> Result<()> {
        let (page, env, to) = (
            self.page.clone(),
            self.requests.borrow().env(),
            url.to_owned(),
        );
        let go = move || {
            // SAFETY: Called on this thread, directly or by the browser's answer.
            if let Err(error) = unsafe { navigate(&page, &env, &to, &headers) } {
                eprintln!("The page could not be opened: {error:#}");
            }
        };
        let given: Vec<Value> = cookies
            .split(';')
            .filter_map(|pair| {
                let (name, value) = pair.trim().split_once('=')?;
                (!name.is_empty()).then(|| json!({"name": name, "value": value, "url": url}))
            })
            .collect();
        if given.is_empty() {
            go();
            return Ok(());
        }
        let with = json!({"cookies": given});
        devtools::ask(&self.page, "Network.setCookies", &with, move |_| go())
    }

    /// Ends the view once the runner has its last cookies, which `done` says.
    pub fn close(self) -> (Self, Rc<Cell<bool>>) {
        let done = Rc::new(Cell::new(false));
        let url = self.webview.url().unwrap_or_default();
        let told = done.clone();
        report_cookies(self.id, &self.page, url, move || told.set(true));
        (self, done)
    }

    /// A script for the start of every document from the next one on, as on Android.
    fn add_script(&self, script: &str) -> Result<()> {
        let done =
            AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        // SAFETY: A call to this view, on its own thread. The browser copies the text.
        unsafe {
            self.page
                .AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &done)?;
        }
        Ok(())
    }

    fn show(&mut self) {
        let url = self.webview.url().unwrap_or_default();
        self.window.set_title(host(&url));
        self.window.set_decorations(true);
        self.window.set_skip_taskbar(false);
        let _ = self
            .window
            .request_inner_size(LogicalSize::new(620.0, 760.0));
        self.window.set_visible(true);
        self.window.focus_window();
        self.shown = true;
    }

    fn hide(&mut self) {
        self.window.set_visible(false);
        self.window.set_decorations(false);
        self.window.set_skip_taskbar(true);
        self.shown = false;
    }

    /// The user closed the window. It is hidden again, and the extension is told, like Back.
    pub fn closed(&mut self) {
        if self.shown {
            self.hide();
            send(json!({"wvEvent": "presentClosed", "view": self.id}));
        }
    }
}

/// Tells the runner what happens to the page.
///
/// # Safety
/// `page` must belong to this thread.
unsafe fn listen(id: i64, page: &ICoreWebView2, requests: &Shared) -> Result<()> {
    let going = requests.clone();
    let mut token = 0;
    // SAFETY: As the caller promised.
    unsafe {
        page.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let url = take_pwstr(uri);
                    if let Ok(mut going) = going.try_borrow_mut() {
                        going.navigating = Some(url.clone());
                    }
                    send(json!({"wvEvent": "pageStarted", "view": id, "url": url}));
                }
                Ok(())
            })),
            &mut token,
        )?;
        page.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |page, _| {
                if let Some(page) = page {
                    let mut uri = PWSTR::null();
                    page.Source(&mut uri)?;
                    let url = take_pwstr(uri);
                    send(json!({"wvEvent": "pageFinished", "view": id, "url": url}));
                    report_cookies(id, &page, url, || {});
                }
                Ok(())
            })),
            &mut token,
        )?;
        page.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(args) = args {
                    args.ProcessFailedKind(&mut kind)?;
                }
                let crashed = kind != COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED;
                send(json!({"wvEvent": "gone", "view": id, "crashed": crashed}));
                Ok(())
            })),
            &mut token,
        )
        .context("The page's crashes cannot be heard")?;
    }
    Ok(())
}

/// The origin of an address, as a page's `location.origin` says it: `null` for one without a site.
fn origin(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) if scheme == "https" || scheme == "http" => {
            let site = rest.split(['/', '?', '#']).next().unwrap_or_default();
            format!("{scheme}://{site}")
        }
        _ => "null".into(),
    }
}

/// Goes to `url`, with `headers` as `Name: value` lines.
///
/// # Safety
/// `page` and `env` must belong to this thread.
unsafe fn navigate(
    page: &ICoreWebView2,
    env: &ICoreWebView2Environment,
    url: &str,
    headers: &str,
) -> Result<()> {
    // SAFETY: As the caller promised. The browser copies the texts.
    unsafe {
        if headers.is_empty() {
            page.Navigate(&HSTRING::from(url))?;
            return Ok(());
        }
        let request = env
            .cast::<ICoreWebView2Environment2>()?
            .CreateWebResourceRequest(
                &HSTRING::from(url),
                &HSTRING::from("GET"),
                None::<&IStream>,
                &HSTRING::from(headers),
            )?;
        page.cast::<ICoreWebView2_2>()?
            .NavigateWithWebResourceRequest(&request)?;
    }
    Ok(())
}

/// Tells the runner the cookies that the browser has for `url`, so that the extension's own
/// requests have them too, as on Android. Then calls `done`.
fn report_cookies(id: i64, page: &ICoreWebView2, url: String, done: impl FnOnce() + 'static) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        done();
        return;
    }
    let with = json!({"urls": [url]});
    let asked = devtools::ask(page, "Network.getCookies", &with, move |answer| {
        let cookies = answer
            .and_then(|mut a| Ok(serde_json::from_value::<Vec<Cookie>>(a["cookies"].take())?));
        if let Ok(cookies) = cookies {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64();
            let lines: Vec<String> = cookies.iter().map(|c| c.line(now)).collect();
            send(json!({"wvEvent": "cookies", "view": id, "url": url, "cookies": lines}));
        }
        done();
    });
    if let Err(error) = asked {
        eprintln!("The cookies of web view {id} could not be read: {error:#}");
    }
}

/// A message that the page posted, through the scripts put into it.
///
/// Only top-level documents can post here, and where from is the browser's word, not the page's.
fn from_page(id: i64, url: &str, body: &str) {
    let Ok(message) = serde_json::from_str::<Value>(body) else {
        return;
    };
    if message["kind"] == "message" {
        send(json!({
            "wvEvent": "message",
            "view": id,
            "name": message["name"],
            "data": message["data"],
            "origin": origin(url),
            "main": true,
        }));
    }
    if message["kind"] == "console" {
        send(json!({
            "wvEvent": "console",
            "view": id,
            "level": message["level"],
            "message": message["message"],
            "source": message["source"],
            "line": message["line"],
        }));
    }
}
