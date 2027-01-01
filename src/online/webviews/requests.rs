//! Every request a page makes goes to the extension first, as Android's `shouldInterceptRequest`
//! does. The page waits until the extension lets it go ahead or answers it itself.

use super::{scripts::CALL_URL, send};
use anyhow::{Context, Result};
use base64::Engine;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL, ICoreWebView2, ICoreWebView2_22,
        ICoreWebView2Deferral, ICoreWebView2Environment, ICoreWebView2WebResourceRequest,
        ICoreWebView2WebResourceRequestedEventArgs, ICoreWebView2WebResourceResponse,
    },
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_core::{BOOL, HSTRING, Interface, PWSTR};

/// How long a request waits for the extension before it goes ahead by itself.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// A request that waits for the extension.
pub struct Pending {
    /// A call of a JavaScript interface, rather than a request for the extension to see.
    call: bool,
    args: ICoreWebView2WebResourceRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    since: Instant,
}

/// What the requests of one web view share with it.
pub struct Requests {
    id: i64,
    env: ICoreWebView2Environment,
    pending: HashMap<String, Pending>,
    next: u64,
    /// Where the page is going, to tell its own document from the rest.
    pub navigating: Option<String>,
    /// HTML to give at this address, from `loadHtml`.
    pub html: Option<(String, String)>,
    /// Whether pictures load.
    pub images: bool,
}

pub type Shared = Rc<RefCell<Requests>>;

impl Requests {
    pub fn new(id: i64, env: ICoreWebView2Environment) -> Shared {
        Rc::new(RefCell::new(Self {
            id,
            env,
            pending: HashMap::new(),
            next: 1,
            navigating: None,
            html: None,
            images: true,
        }))
    }

    /// The request `key`, with what its answer needs. `None` once its page has gone on, or it
    /// was let go after waiting too long. It is finished apart, as finishing may start the next.
    pub fn take(&mut self, key: &str) -> Option<(Pending, ICoreWebView2Environment)> {
        Some((self.pending.remove(key)?, self.env.clone()))
    }

    /// The requests that waited too long, and whether others still wait.
    pub fn expired(&mut self, now: Instant) -> (Vec<Pending>, bool) {
        let old: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, p)| now.duration_since(p.since) >= PATIENCE)
            .map(|(key, _)| key.clone())
            .collect();
        let old = old
            .iter()
            .filter_map(|key| self.pending.remove(key))
            .collect();
        (old, !self.pending.is_empty())
    }
}

impl Pending {
    /// Does what the extension's `answer` line says: a call gets its `value`, and a request goes
    /// ahead if its `response` is `null`, or gets that response.
    pub fn finish(self, answer: &Value, env: &ICoreWebView2Environment) -> Result<()> {
        if self.call {
            let value = &answer["value"];
            let body = match value.is_null() {
                true => String::new(),
                false => value.to_string(),
            };
            return self.returns(env, &body);
        }
        let response = &answer["response"];
        let given = match response.is_null() {
            true => Ok(()),
            false => made(env, response).and_then(|made| {
                // SAFETY: A call to the request's own arguments, on the thread of its page.
                unsafe { self.args.SetResponse(&made) }.map_err(Into::into)
            }),
        };
        // SAFETY: As above.
        unsafe { self.deferral.Complete()? };
        given
    }

    /// Lets the request go ahead. A call returns nothing.
    pub fn go_on(self, env: &ICoreWebView2Environment) {
        if self.call {
            let _ = self.returns(env, "");
            return;
        }
        // SAFETY: A call to the request's own deferral, on the thread of its page.
        let _ = unsafe { self.deferral.Complete() };
    }

    /// Answers a call with `body`, the JSON of what it returns, or nothing.
    fn returns(self, env: &ICoreWebView2Environment, body: &str) -> Result<()> {
        let head = [
            (
                "Content-Type".to_owned(),
                "application/json; charset=utf-8".to_owned(),
            ),
            ("Access-Control-Allow-Origin".to_owned(), "*".to_owned()),
        ];
        let made = response_of(env, 200, "OK", &head, body.as_bytes());
        // SAFETY: Calls to the request's own arguments, on the thread of its page.
        unsafe {
            if let Ok(made) = made {
                let _ = self.args.SetResponse(&made);
            }
            self.deferral.Complete()?;
        }
        Ok(())
    }
}

/// A response from the extension's answer.
fn made(
    env: &ICoreWebView2Environment,
    response: &Value,
) -> Result<ICoreWebView2WebResourceResponse> {
    let body = base64::engine::general_purpose::STANDARD
        .decode(response["body"].as_str().unwrap_or_default())
        .context("The extension's answer has a broken body")?;
    let headers: Vec<(String, String)> = response["headers"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), value.as_str().unwrap_or_default().to_owned()))
        .collect();
    let status = response["status"].as_i64().unwrap_or(200) as i32;
    let reason = response["reason"].as_str().unwrap_or("OK");
    response_of(env, status, reason, &headers, &body)
}

pub fn response_of(
    env: &ICoreWebView2Environment,
    status: i32,
    reason: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<ICoreWebView2WebResourceResponse> {
    let head: String = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    // SAFETY: The stream copies the body, and the browser copies the texts.
    unsafe {
        let stream = (!body.is_empty())
            .then(|| SHCreateMemStream(Some(body)))
            .flatten();
        let reason = HSTRING::from(reason);
        let head = HSTRING::from(head);
        Ok(env.CreateWebResourceResponse(stream.as_ref(), status, &reason, &head)?)
    }
}

impl Requests {
    /// A request of the page.
    ///
    /// # Safety
    /// On the thread of the page.
    unsafe fn requested(&mut self, args: ICoreWebView2WebResourceRequestedEventArgs) -> Result<()> {
        // SAFETY: As the caller promised.
        unsafe {
            let request = args.Request()?;
            let url = text(|p| request.Uri(p))?;
            let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
            args.ResourceContext(&mut context)?;
            let document = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT;
            if document && self.html.as_ref().is_some_and(|(base, _)| *base == url) {
                let (_, html) = self.html.take().unwrap_or_default();
                let head = [("Content-Type".into(), "text/html; charset=utf-8".into())];
                args.SetResponse(&response_of(&self.env, 200, "OK", &head, html.as_bytes())?)?;
                return Ok(());
            }
            if !self.images && context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
                args.SetResponse(&response_of(&self.env, 204, "No Content", &[], &[])?)?;
                return Ok(());
            }
            if url == CALL_URL {
                let Ok(call) = serde_json::from_slice::<Value>(&content(&request)?) else {
                    return Ok(());
                };
                let key = self.wait(args, true)?;
                send(json!({
                    "wvEvent": "call", "view": self.id, "id": key,
                    "name": call["name"], "method": call["method"], "args": call["args"],
                }));
                return Ok(());
            }
            let method = text(|p| request.Method(p))?;
            let headers = headers(&request)?;
            let main = document && self.navigating.as_deref() == Some(&url);
            let key = self.wait(args, false)?;
            send(json!({
                "wvEvent": "request", "view": self.id, "id": key, "url": url,
                "method": method, "main": main, "headers": headers,
            }));
        }
        Ok(())
    }
}

impl Requests {
    /// Holds the request until the extension answers, under the key it returns.
    ///
    /// # Safety
    /// On the thread of the page.
    unsafe fn wait(
        &mut self,
        args: ICoreWebView2WebResourceRequestedEventArgs,
        call: bool,
    ) -> Result<String> {
        let key = format!("{}-{}", self.id, self.next);
        self.next += 1;
        // SAFETY: As the caller promised.
        let deferral = unsafe { args.GetDeferral()? };
        let since = Instant::now();
        let pending = Pending {
            call,
            args,
            deferral,
            since,
        };
        self.pending.insert(key.clone(), pending);
        Ok(key)
    }

    pub fn env(&self) -> ICoreWebView2Environment {
        self.env.clone()
    }
}

/// What the page sent with the request.
///
/// # Safety
/// On the thread of the request's page.
unsafe fn content(request: &ICoreWebView2WebResourceRequest) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    // SAFETY: As the caller promised. `Read` writes at most as much as the buffer holds.
    unsafe {
        let Ok(stream) = request.Content() else {
            return Ok(all);
        };
        let mut buffer = [0u8; 8192];
        loop {
            let mut read = 0u32;
            let result = stream.Read(
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                Some(&mut read),
            );
            if result.is_err() || read == 0 {
                break;
            }
            all.extend_from_slice(&buffer[..read as usize]);
        }
    }
    Ok(all)
}

/// Sends every request of `page` to the extension.
///
/// # Safety
/// `page` must belong to this thread.
pub unsafe fn listen(page: &ICoreWebView2, shared: &Shared) -> Result<()> {
    let filter = HSTRING::from("*");
    let shared = shared.clone();
    let mut token = 0;
    // SAFETY: As the caller promised.
    unsafe {
        match page.cast::<ICoreWebView2_22>() {
            // Workers and frames too.
            Ok(page) => page.AddWebResourceRequestedFilterWithRequestSourceKinds(
                &filter,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?,
            Err(_) => {
                page.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?
            }
        }
        page.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let Ok(mut requests) = shared.try_borrow_mut() else {
                    // Only while this thread is busy with the same view, which never waits here.
                    return Ok(());
                };
                if let Err(error) = requests.requested(args) {
                    eprintln!(
                        "A request of web view {} went wrong: {error:#}",
                        requests.id
                    );
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// A text that WebView2 gives through a pointer.
fn text(get: impl FnOnce(*mut PWSTR) -> windows_core::Result<()>) -> Result<String> {
    let mut text = PWSTR::null();
    get(&mut text)?;
    Ok(take_pwstr(text))
}

/// The request's headers, by name.
///
/// # Safety
/// On the thread of the request's page.
unsafe fn headers(
    request: &ICoreWebView2WebResourceRequest,
) -> Result<serde_json::Map<String, Value>> {
    let mut all = serde_json::Map::new();
    // SAFETY: As the caller promised.
    unsafe {
        let iterator = request.Headers()?.GetIterator()?;
        let mut has = BOOL::default();
        iterator.HasCurrentHeader(&mut has)?;
        while has.as_bool() {
            let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
            iterator.GetCurrentHeader(&mut name, &mut value)?;
            all.insert(take_pwstr(name), Value::String(take_pwstr(value)));
            iterator.MoveNext(&mut has)?;
        }
    }
    Ok(all)
}
