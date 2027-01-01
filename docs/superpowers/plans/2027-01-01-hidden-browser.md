# Hidden Browser Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Extensions that make an Android `WebView` (MangaFire first) work as in Mihon: hidden unless shown, every request seen and replaceable, synchronous JavaScript interfaces, one cookie store.

**Architecture:** The app's exe started with `--webviews <folder>` becomes a hidden-browser process (winit + wry + WebView2, one hidden window per web view). `runner.rs` starts it on the runner's first `wv` line and relays lines both ways through a new `Bridge`. The Java runner's existing web view relay is switched on and extended with an `answer` line, request headers and cookies.

**Tech Stack:** Rust 2024, winit 0.30, wry 0.58, webview2-com 0.39, windows-core 0.62, serde_json; Kotlin/Java runner built with Gradle and JDK 17+ (JDK 21 is installed).

**Spec:** `docs/superpowers/specs/2027-01-01-hidden-browser-design.md`

## Global Constraints

- Windows only. On other systems, `--webviews` prints nothing and exits; the bridge reports `gone` for every view.
- Without WebView2, the browser process writes `{"wvEvent":"gone","view":<n>,"crashed":true}` for every `create` and logs the check window's `MISSING` text to stderr.
- The WebView2 user data folder is `<online folder>/browser` (`BROWSER` in `src/online/mod.rs`), the same as the check window, and the browser args must be identical to the check window's: `--disable-features=msWebOOUI,msPdfOOUI`. WebView2 refuses a shared folder with different args.
- Hidden windows: `with_visible(false)`, no decorations, `with_skip_taskbar(true)` (winit `WindowAttributesExtWindows`). Nothing may flash on screen.
- Devtools off, new windows denied, downloads denied, as in `window.rs`.
- A request the runner hasn't answered in **20 s** goes on unchanged.
- The runner keeps its MPL-2.0 notice; every runner change is listed under "What was changed here" in `runner/README.md`.
- Code comments and user-facing text follow the project's plain style (see existing files): short sentences, no jargon in messages.
- Work on a branch `hidden-browser`, not `main`.

## The line protocol

Every line is one JSON object. `view` is the runner's view id. The browser ignores unknown ops and fields.

Runner → app → browser (`"wv"` lines; the first four and `present` exist today unless marked **new**):

| op | fields |
|---|---|
| `create` | `width`, `height` (CSS px) |
| `settings` | `userAgent`, `images` (bool) |
| `load` | `url`, `headers` {name: value}, **new** `cookies` (`"a=1; b=2"` or absent) |
| `loadHtml` | `baseUrl`, `html` |
| `stop`, `destroy`, `present`, `unpresent` | — |
| `resize` | `width`, `height` |
| `eval`, `read` | `script`, optional `cb` (number) |
| `addInterface` | `name` |
| `addScript` | `script`, `rules` [string] |
| `addListener` | `name` |
| `touch` | `action` (Android `MotionEvent` masked action: 0 down, 1 up, 2 move, 3 cancel), `x`, `y` (CSS px) |
| **new** `answer` | `id` (string), and either `response` (`null` or `{status, reason, headers, body}` with body base64) for a request, or `value` (any JSON) for a call |

Browser → app → runner (`"wvEvent"` lines; all exist in `WebViews.onEvent` unless marked **new**):

| wvEvent | fields |
|---|---|
| `eval` | `cb`, `value` (the script result as JSON text) |
| `pageStarted`, `pageFinished` | `url` |
| `console` | `level` (log/debug/warning/error/tip), `message`, `source`, `line` |
| `request` | `id` (string), `url`, `method`, `main` (bool), **new** `headers` {name: value} |
| `call` | **new** `id` (string), `name`, `method`, `args` [JSON] |
| `message` | `name`, `data`, `origin`, `main` |
| `presentClosed` | — |
| `gone` | `crashed` (bool) |
| **new** `cookies` | `url`, `cookies` [Set-Cookie lines, as `Cookie::line` writes them] |

Simplification from the spec: `CookieManager.setCookie` does not send a line. `load` carries the runner's jar cookies for that address, which already include anything `setCookie` added.

## Review Focus

1. A page that fires hundreds of requests (images, ads): every one waits for the runner, so the runner must answer fast and the 20 s fallback must not pile up. Task 3 tests 200 parallel image requests finish in under 10 s with a runner that answers `null`.
2. The runner restarting or the app's folder being moved while the browser runs: the browser must end with its input, and `forget_sessions` must stop it before deleting `browser/`. Task 1 tests that closing the runner's output closes the browser's input; Task 6 tests `forget_sessions` with a live browser.
3. An extension destroying a view while a request or call for it is in flight: the late `answer` must be dropped, not crash. Task 3 tests an `answer` after `destroy`.
4. Non-ASCII in scripts, HTML, URLs and interface arguments (Japanese titles): lines are UTF-8 both ways. Task 4 tests an interface call with `"漫画"` returns it unchanged.
5. The check window open at the same time as hidden views on the same folder: both must start. Task 2 tests a `--check` window and a `--webviews` process sharing one folder.

---

### Task 1: The bridge in the app

**Files:**
- Create: `src/online/bridge.rs`
- Modify: `src/online/runner.rs`, `src/online/mod.rs` (add `mod bridge;`, `Answers::stop_browser`), `src/online/browser.rs` (pub const `WEBVIEWS_FLAG`)
- Test: unit tests in `src/online/bridge.rs` and `src/online/runner.rs`

**Interfaces:**
- Produces:
  - `pub const WEBVIEWS_FLAG: &str = "--webviews";` in `browser.rs`
  - `pub(super) type Open = Box<dyn Fn() -> Result<(Box<dyn Write + Send>, Box<dyn Read + Send>)> + Send + Sync>;`
  - `pub(super) struct Bridge` with `fn new(open: Open, to_runner: Arc<Mutex<Box<dyn Write + Send>>>) -> Self`, `fn to_browser(&self, line: &[u8])`, `fn stop(&self)`
  - `pub(super) fn open_browser(program: PathBuf, folder: PathBuf, log: PathBuf) -> Open`: spawns `program --webviews folder`, stdin/stdout piped, stderr to `log` (`webviews.log`), no console window (`0x0800_0000`), as `Runner::start` does
  - `Runner::start(folder: &Path, data: &Path, browser: Open) -> Result<Self>`; `Runner::over(output, input, browser: Open) -> Self`; `Runner::stop_browser(&self)`
  - `trait Answers { fn stop_browser(&self) {} }` (default does nothing); `impl Answers for Runner` forwards it

- [ ] **Step 1: Branch and commit the spec and plan**

```powershell
git switch -c hidden-browser
git add -- docs/superpowers
git commit -m "Design and plan for a hidden browser for extensions" -- docs/superpowers
```

- [ ] **Step 2: Write the failing tests in `bridge.rs`**

With a fake `Open` built from `std::io::pipe()` pairs, as `runner.rs` tests do:
- `the_browser_starts_with_the_first_line`: `Bridge::new` opens nothing (count calls to `open` == 0); after `to_browser(br#"{"wv":"create","view":1}"#)` the fake browser reads exactly that line, and `open` was called once.
- `events_reach_the_runner`: the fake browser writes `{"wvEvent":"pageFinished","view":1,"url":"u"}\n`; `to_runner` receives that exact line.
- `a_stopped_browser_leaves_no_view_alive`: after `create` for views 1 and 2 and `destroy` for 2, the fake browser closes its output; `to_runner` receives exactly one line, `{"wvEvent":"gone","view":1,"crashed":true}`. The next `create` opens a new browser (`open` called twice).
- `a_browser_that_cannot_start_says_gone`: `open` returns `Err`; `to_browser` of `create` for view 7 writes `{"wvEvent":"gone","view":7,"crashed":true}` to `to_runner`.
- `lines_for_no_browser_are_dropped`: `{"wv":"answer",...}` before any `create` opens nothing.
- `stop_closes_the_browser`: after `stop()` the fake browser's input reads EOF.

- [ ] **Step 3: Run them to see them fail**

Run: `cargo test --lib online::bridge`
Expected: FAIL, `Bridge` not found.

- [ ] **Step 4: Implement `Bridge`**

Lazy start under a `Mutex<Option<Live>>` where `Live` holds the browser's input and the set of live view ids (from `create`/`destroy` ops, parsed with `serde_json`). A reader thread per started browser copies its output lines to `to_runner` and, at EOF, writes `gone` for each still-live view and clears `Live` (only if it is still the same browser: keep a generation counter). Only `create` starts a browser; other lines with no browser are dropped.

- [ ] **Step 5: Write the failing relay test in `runner.rs`**

`web_view_lines_go_to_the_browser_and_back`: a fake runner (pipes) writes `{"wv":"create","view":1,"width":1,"height":1}`; a fake browser `Open` receives it; the fake browser writes `{"wvEvent":"gone","view":1,"crashed":false}`; the fake runner's input receives it. An ordinary `call` still gets its answer meanwhile. Update existing tests to pass a browser `Open` that fails.

- [ ] **Step 6: Run it to see it fail**

Run: `cargo test --lib online::runner`
Expected: FAIL to compile (`over` takes two arguments).

- [ ] **Step 7: Relay in `Runner::over`**

`input` becomes `Arc<Mutex<Box<dyn Write + Send>>>`, shared with the `Bridge`. In the reader thread, a line with a `"wv"` key goes to `bridge.to_browser(&raw_line)` and nothing else happens with it. `Drop for Runner` calls `bridge.stop()`. `Online::new` passes `open_browser(current_exe, self.folder.join(BROWSER), data.join("webviews.log"))`; since `start` only gets `data`, build the `Open` inside the closure from `data.parent().join(BROWSER)` (data is `<folder>/runner`).

- [ ] **Step 8: `forget_sessions` stops the browser first**

In `Online::forget_sessions`, call `runner.stop_browser()` before `forgetSessions`.

- [ ] **Step 9: Run all tests**

Run: `cargo test --lib online`
Expected: PASS.

- [ ] **Step 10: Commit**

```powershell
git add -- src/online
git commit -m "Pass web view lines between the runner and a browser process"
```

### Task 2: The browser process: views, pages, scripts, showing

**Files:**
- Create: `src/online/webviews/mod.rs` (process entry, event loop, dispatch), `src/online/webviews/view.rs` (one web view), `src/online/webviews/scripts.rs` (injected JavaScript text)
- Modify: `src/main.rs`, `src/online/mod.rs` (`#[cfg(windows)] mod webviews;`, `pub fn show_webviews(folder: PathBuf)`)
- Test: `tests/webviews.rs` (new, `#![cfg(windows)]`)

**Interfaces:**
- Consumes: `WEBVIEWS_FLAG`; `Cookie` and `MISSING`-style text from `browser.rs`/`window.rs` (make `MISSING` `pub(super)`).
- Produces:
  - `pub fn show_webviews(folder: PathBuf)` in `online/mod.rs`; `main.rs` calls it when `args[1] == WEBVIEWS_FLAG`, with `args[2]` as the folder, before the `Visit` check.
  - `webviews::run(folder: PathBuf)`: reads stdin lines on a thread, sends each as a winit user event `Line(Value)`, and `Gone` at EOF (exits the loop).
  - `struct View` in `view.rs`, one per `view` id, owning its `Window`, `wry::WebView`, `ICoreWebView2`, and the `WebContext` shared by all views.
  - `fn send(event: Value)`: writes one line to stdout and flushes, under a lock.
  - Test helper in `tests/webviews.rs`: `struct Browser { input, events: Receiver<Value> }` with `fn start(folder) -> Self`, `fn send(&mut self, line: Value)`, `fn wait(&self, pred: impl Fn(&Value) -> bool, secs: u64) -> Value` (panics on timeout), plus a local HTTP server like `tests/browser.rs` that records each request's path and headers and serves pages by path.

- [ ] **Step 1: Write the failing integration tests**

In `tests/webviews.rs`, acting as the runner against `CARGO_BIN_EXE_manga-reader --webviews <tempdir>`:
- `a_page_loads_hidden`: `create` view 1, `load` `http://127.0.0.1:<port>/a`; wait for `pageStarted` then `pageFinished` with that URL. Then `eval` `document.title` with `cb: 5`; wait for `{"wvEvent":"eval","cb":5,"value":"\"A\""}`. Use the Win32 `EnumWindows`/`IsWindowVisible` check (add `Win32_UI_WindowsAndMessaging` to the `windows-sys` features) on the browser process id: no visible window.
- `html_loads_with_its_base`: `loadHtml` with `baseUrl: "http://127.0.0.1:<port>/base"` and `<title>H</title><script>console.log('hi')</script>`; wait for `pageFinished` with the base URL, a `console` event with `message: "hi"` and `level: "log"`, and `eval` of `location.href` gives the base URL. The server never got a request for `/base`.
- `a_shown_view_is_seen_and_closing_it_says_so`: `present` makes a visible window (check as above); closing it through `PostMessageW(hwnd, WM_CLOSE)` yields `presentClosed` for view 1 and the window is hidden again; `unpresent` after a second `present` hides it without `presentClosed`.
- `views_end_with_the_input`: drop the input; the process exits within 5 s.
- `a_check_window_and_hidden_views_share_the_folder` (Review Focus 5): start `--check <url> <folder> stay` and `--webviews <folder>` on one folder; `create`+`load` gets `pageFinished`; kill both.
- `destroy_ends_a_view`: after `destroy`, `eval` with a `cb` for that view gets no answer within 2 s and the process stays alive.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --test webviews`
Expected: FAIL (the process opens the library window or exits without events).

- [ ] **Step 3: Implement the process, `View`, and these ops**

- `create`: hidden window (Global Constraints), `WebViewBuilder::new_with_web_context` with the check window's browser args, `with_bounds` filling the window, initialization scripts from `scripts.rs`: the console wrapper (posts `{kind:"console", level, message, source, line}` through `window.ipc.postMessage`).
- `settings`: `ICoreWebView2Settings2::SetUserAgent`; keep `images` on the `View` for Task 3.
- `load`: `ICoreWebView2_2::NavigateWithWebResourceRequest` when `headers` is non-empty, else `view.load_url`.
- `loadHtml`: `NavigateToString(html)` for now. Task 3 adds serving it at `baseUrl`, so mark `html_loads_with_its_base` `#[ignore]` here.
- `stop` (`ICoreWebView2::Stop`), `resize` (window inner size + `set_bounds`), `destroy` (drop the `View`; later lines for its id are ignored).
- `eval`/`read`: `evaluate_script_with_callback`; when `cb` is present, send `eval` with the result text.
- `NavigationStarting` → `pageStarted` (main frame only), `NavigationCompleted` → `pageFinished` with `ICoreWebView2::Source`, `ProcessFailed` → `gone` with `crashed: true` unless the kind is `RENDER_PROCESS_EXITED` (`crashed: false`).
- `present`: window title = `host(url)`, decorations on, visible, 620×760 logical like the check window; `unpresent` hides. `WindowEvent::CloseRequested` on a shown window: hide and send `presentClosed`.
- No WebView2 (`wry::webview_version()` fails): for each `create`, send `gone` `crashed: true`; write `MISSING` to stderr once.

- [ ] **Step 4: Run the tests**

Run: `cargo test --test webviews`
Expected: PASS (one ignored).

- [ ] **Step 5: Commit**

```powershell
git add -- src tests/webviews.rs Cargo.toml
git commit -m "A hidden browser process for the web views of extensions"
```

### Task 3: Every request goes to the extension

**Files:**
- Modify: `src/online/webviews/view.rs`, `src/online/webviews/mod.rs`
- Test: `tests/webviews.rs`

**Interfaces:**
- Consumes: `View`, `send`, the `Browser` test helper.
- Produces: `View::requested(&self, id: String, deferral, args)` internals; pending requests in a `HashMap<String, Pending>` on the `View`, keyed by id (`"<view>-<counter>"`), completed by an `answer` line or the 20 s timer (checked on each loop wake with `ControlFlow::WaitUntil`).

- [ ] **Step 1: Write the failing tests**

With a test "runner" that answers each `request` line:
- `every_request_is_reported_with_its_headers`: page `/p` loads `/s.js` (script), `/i.png` (img) and `fetch('/f')` with header `X-T: 1`. `request` events arrive for `/p` (`main: true`), `/s.js`, `/i.png`, `/f` (`main: false`, `headers["X-T"] == "1"`). All answered `null`; the server saw all four.
- `an_answer_replaces_the_response`: answer the `/f` request with `{status:200, reason:"OK", headers:{"Content-Type":"text/plain","Access-Control-Allow-Origin":"*"}, body: base64("swapped")}`; `eval` of the page's awaited `fetch('/f').then(r=>r.text())` result (stored in `window.r`, polled) is `"swapped"`; the server never saw `/f`.
- `an_unanswered_request_goes_on_after_20_seconds`: never answer `/slow-check`; the server sees it between 19 and 25 s after the `request` event.
- `many_requests_do_not_pile_up` (Review Focus 1): a page with 200 `<img>` tags; answering `null` at once, `pageFinished` comes within 10 s.
- `a_late_answer_is_dropped` (Review Focus 3): `destroy` the view, then send an `answer` for its pending id; the process stays alive and answers an `eval` for another view.
- `images_can_be_blocked`: `settings` `images: false`, then load a page with `<img src=/i.png>`; the server never sees `/i.png`, and no `request` event is sent for it.
- Un-ignore `html_loads_with_its_base`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --test webviews`
Expected: FAIL.

- [ ] **Step 3: Implement**

`AddWebResourceRequestedFilter("*", COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)` and `add_WebResourceRequested`. In the handler: if it is the stored `loadHtml` base URL for the main frame, answer with the HTML (`text/html; charset=utf-8`) and clear it; if images are blocked and the context is `IMAGE`, answer 204 with no body; otherwise `GetDeferral`, read method, URI and headers (`ICoreWebView2HttpRequestHeaders::GetIterator`), store the deferral and the `ICoreWebView2WebResourceRequestedEventArgs`, send `request`. On `answer` with `response: null` → `Complete()` the deferral; with a response → `ICoreWebView2Environment::CreateWebResourceResponse` (stream via `SHCreateMemStream`; add the needed `windows` features) with status, reason and headers joined as `"Name: value\r\n"`, `SetResponse`, `Complete()`. Main-frame detection: the request's URI equals the navigation URI from the latest `NavigationStarting` of the view.

- [ ] **Step 4: Run the tests**

Run: `cargo test --test webviews`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add -- src/online/webviews tests/webviews.rs Cargo.toml
git commit -m "The extension sees and may answer every request of its web view"
```

### Task 4: JavaScript interfaces, document-start scripts, message listeners

**Files:**
- Modify: `src/online/webviews/view.rs`, `src/online/webviews/scripts.rs`
- Test: `tests/webviews.rs`; unit tests for `scripts.rs` origin wrapping in `src/online/webviews/scripts.rs`

**Interfaces:**
- Consumes: the request handler and pending map from Task 3.
- Produces in `scripts.rs`:
  - `pub fn interface(name: &str) -> String`: defines `window[name]` as a `Proxy` whose any property is a function doing a synchronous `POST` XHR to `https://yomi.invalid/call` with body `JSON.stringify({name, method, args})`, returning `JSON.parse(xhr.responseText)` (`undefined` for an empty body).
  - `pub fn only_on(script: &str, rules: &[String]) -> String`: wraps `script` so it runs only if `location.origin` matches a rule: `*`, an exact origin (trailing `/` ignored), or `scheme://*.host` matching `host` and its subdomains (same rules as `WebViews.originMatches`).
  - `pub fn listener(name: &str) -> String`: defines `window[name] = { postMessage(d) { window.ipc.postMessage(JSON.stringify({kind:"message", name, data:String(d), origin: location.origin, main: window === top})) }, onmessage: null }`.

- [ ] **Step 1: Write the failing tests**

- Unit: `only_on` with rules `["https://*.a.test"]` runs on `https://a.test` and `https://x.a.test`, not on `https://ba.test` (assert by evaluating the produced condition: keep the condition in its own `fn origin_matches(rule, origin) -> bool` mirrored in Rust, unit-tested with the same cases as `WebViews.originMatches`, and have `only_on` embed the rules as JSON).
- `an_interface_call_returns_at_once`: `addInterface` `bridge`, load a page that runs `window.r = bridge.twice("漫画")` (Review Focus 4). A `call` event arrives with `name:"bridge"`, `method:"twice"`, `args:["漫画"]`, and an `id`; answer `{"wv":"answer","view":1,"id":<id>,"value":"漫画漫画"}`; `eval` of `window.r` is `"\"漫画漫画\""`. A `void` method answered `value: null` gives `undefined`. The call's XHR is not reported as a `request`.
- `a_start_script_runs_only_on_its_sites`: `addScript` `window.s = 1` with rules `["http://127.0.0.1:<port>"]` and another with `["https://other.test"]` setting `window.t = 1`; after load, `eval` `[window.s, window.t]` is `"[1,null]"`.
- `a_listener_gets_messages`: `addListener` `chan`; a page calls `chan.postMessage("x")`; a `message` event arrives with `name:"chan"`, `data:"x"`, the page's origin, `main: true`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --test webviews` and `cargo test --lib webviews`
Expected: FAIL.

- [ ] **Step 3: Implement**

`addInterface`, `addScript`, `addListener` each call `ICoreWebView2::AddScriptToExecuteOnDocumentCreated` (a script added after a page loaded applies from the next document, as on Android). In the request handler, `https://yomi.invalid/call` is never reported as a `request`: take the deferral, read the body (`ICoreWebView2WebResourceRequest::Content`), send `call` with a new id, and on `answer` respond `200` with `Content-Type: application/json`, `Access-Control-Allow-Origin: *`, body = `value` as JSON (empty for `null`). wry IPC messages with `kind: "message"` become `message` events; `kind: "console"` stays as Task 2 made it.

- [ ] **Step 4: Run the tests**

Run: `cargo test --test webviews` and `cargo test --lib webviews`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add -- src/online/webviews tests/webviews.rs
git commit -m "JavaScript interfaces, start scripts and message listeners for web views"
```

### Task 5: Cookies both ways, and taps

**Files:**
- Modify: `src/online/webviews/view.rs`, `src/online/window.rs` (move `Open::ask`, the DevTools call helper, to a shared `pub(super) fn devtools(page: &ICoreWebView2, what, with, done)` in `src/online/webviews/mod.rs` or a small shared module, and use it from both)
- Test: `tests/webviews.rs`

**Interfaces:**
- Consumes: `Cookie` and `Cookie::line` from `browser.rs`.
- Produces: `cookies` events; the `load` field `cookies` honoured.

- [ ] **Step 1: Write the failing tests**

- `cookies_from_the_runner_reach_the_site`: `load` `/c` with `cookies: "a=1; b=2"`; the server's request for `/c` had `Cookie` containing `a=1` and `b=2`.
- `cookies_from_the_site_reach_the_runner`: `/set` answers `Set-Cookie: k=v; Path=/; HttpOnly`; after `pageFinished`, a `cookies` event for that URL has a line starting `k=v; Path=/` and containing `HttpOnly`. `destroy` sends one more `cookies` event before the view ends.
- `a_tap_reaches_the_page`: a page with `document.onclick = e => window.tap = [e.clientX, e.clientY]`; `touch` action 0 then 1 at `(40, 50)`; `eval` `window.tap` is `"[40,50]"`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --test webviews`
Expected: FAIL.

- [ ] **Step 3: Implement**

Before navigating for `load` with `cookies`: DevTools `Network.setCookie` for each `name=value` pair with `url` = the load URL, then navigate in the completion callback. After `NavigationCompleted` and before `destroy`: `Network.getCookies` with `urls: [page url]`, parsed as `Vec<Cookie>`, sent as `cookies` with `Cookie::line(now)`. `touch`: DevTools `Input.dispatchTouchEvent` with type `touchStart`/`touchEnd`/`touchMove`/`touchCancel` for actions 0/1/2/3 and one touch point `{x, y}` (`touchEnd`/`touchCancel` take an empty list). If the page doesn't receive a click from touch events, fall back to `Input.dispatchMouseEvent` `mousePressed`/`mouseReleased` with `button: "left"`, `clickCount: 1`.

- [ ] **Step 4: Run all tests**

Run: `cargo test --test webviews` and `cargo test --test browser`
Expected: PASS (the check window's tests still pass after the helper move).

- [ ] **Step 5: Commit**

```powershell
git add -- src/online tests/webviews.rs
git commit -m "Web views share cookies with the extension, and take taps"
```

### Task 6: The runner switches its web view on

**Files:**
- Modify: `runner/src/main/kotlin/yomi/host/WebViews.kt`, `runner/src/main/kotlin/android/webkit/WebView.kt`, `runner/README.md`, `README.md`, `src/online/runner.rs` (the `NEEDS_BROWSER` message)
- Test: `runner/src/test/kotlin/yomi/host/WebViewTest.kt` (new); `tests/online.rs` or a unit test in `src/online/mod.rs` for Review Focus 2

**Interfaces:**
- Consumes: the protocol table.
- Produces: runner `answer` lines, `headers` on `WebResourceRequest`, interface return values, `cookies` events added to the jar, `load` carrying `cookies`.

- [ ] **Step 1: Write the failing Kotlin tests**

In `WebViewTest.kt`, with `Context.setDataDir(temp)`, `Injekt.addSingleton(NetworkHelper(app))` as `SessionTest` does, and `Protocol.out` set to a `PrintStream` over a `ByteArrayOutputStream`:
- `aWebViewCanBeMade`: `WebView(null)` does not throw; the output has a `{"wv":"create",...}` line with its id.
- `requestsAreAnswered`: a `WebViewClient` whose `shouldInterceptRequest` returns a `WebResourceResponse("text/plain","utf-8",ByteArrayInputStream("x".toByteArray()))` for URLs ending `/f` and records `request.requestHeaders`; `WebViews.onEvent` with `{"wvEvent":"request","view":id,"id":"1-1","url":"https://a.test/f","method":"GET","main":false,"headers":{"X-T":"1"}}`; within 2 s the output has `{"wv":"answer","view":id,"id":"1-1","response":{...,"body":"eA=="}}` and the recorded headers had `X-T=1`. Another request for `/g` gets `"response":null`.
- `interfaceCallsReturnTheirValue`: `addJavascriptInterface(obj, "bridge")` where `@JavascriptInterface fun twice(s: String) = s + s`; `onEvent` `call` with `id:"1-2"`, `args:["漫画"]`; output has `answer` with `"value":"漫画漫画"`. A `void` method gives `"value":null`.
- `cookiesFromThePageReachTheJar`: `onEvent` `{"wvEvent":"cookies","view":id,"url":"https://a.test/","cookies":["k=v; Path=/"]}`; `CookieManager.getInstance().getCookie("https://a.test/")` is `"k=v"`.
- `loadCarriesTheJarsCookies`: `CookieManager.setCookie("https://a.test/", "a=1")`, then `loadUrl("https://a.test/x")`; the `load` line has `"cookies":"a=1"`.

- [ ] **Step 2: Run them to see them fail**

Run (in `runner/`): `./gradlew test --tests yomi.host.WebViewTest`
Expected: FAIL with `NEEDS_BROWSER`.

- [ ] **Step 3: Implement in the runner**

- `WebViews.register`: an `AtomicInteger` from 1, `views[id] = view`, return the id.
- `request`: pass `headers` to `getRequestHeaders`; when `id` is present, `send("answer", v.id) { put("id", id); put("response", answer(response)) }` with `answer` returning a `JsonElement` (`JsonNull` for null). Remove the `__yomiIntercepted` script.
- `call`: `callInterface` returns the method's result converted to JSON (String, Number, Boolean; `JsonNull` for `void`/null, `toString()` otherwise); when `id` is present, send `answer` with `value`.
- `cookies`: add each line to `NetworkHelper.cookieJar` for `url`, as `takeSession` does.
- `WebView.loadUrl`: add `cookies` from `CookieManager.getInstance().getCookie(url)` when non-null.
- Update the class comment on `WebView` ("backed by a hidden WebView2 in the app; shouldInterceptRequest is called for every request").

- [ ] **Step 4: Run the runner's tests and build it**

Run (in `runner/`): `./gradlew test installDist`
Expected: BUILD SUCCESSFUL.

- [ ] **Step 5: Write the failing app test for Review Focus 2**

In `src/online/mod.rs` tests (or `tests/online.rs`): an `Answers` fake that records calls, including `stop_browser`; `forget_sessions` calls `stop_browser` before `forgetSessions`.

- [ ] **Step 6: Run it, expect it to pass (Task 1 Step 8 made it so); if it fails, fix `forget_sessions`**

Run: `cargo test --lib online`
Expected: PASS.

- [ ] **Step 7: Words**

- `runner.rs` `why`: `NEEDS_BROWSER` now reads "This source needs Microsoft's WebView2, which this PC does not have" (the runner only throws it if no browser could be made; keep the mapping for old runners).
- `runner/README.md`: replace "There is no web view. An extension that needs one gets the error `NEEDS_BROWSER` at once." with a line saying web views run hidden in the app's WebView2, every request goes to `shouldInterceptRequest`, JavaScript interfaces return values, and cookies are shared with the extensions' client.
- `README.md`: remove "extensions that run a hidden web view do not work, and"; add to the online sources paragraph that sources which need a browser of their own get a hidden one, using the same WebView2 and sessions, and that one shows itself if the source wants you to do something in it. Add `src/online/webviews` to the "How it is put together" table.

- [ ] **Step 8: Run everything**

Run: `cargo test` then (in `runner/`) `./gradlew test`
Expected: PASS.

- [ ] **Step 9: Commit**

```powershell
git add -- runner src README.md
git commit -m "The runner hands its web views to the app's hidden browser"
```

### Task 7: End to end with the real runner

**Files:**
- Test: `tests/webviews.rs`

The runner has no op that makes a web view without an extension, so the joined path is covered by Tasks 2–5 (browser against a stand-in runner) and Task 6 (runner against a stand-in browser), plus this check by hand.

- [ ] **Step 1: Build and run everything**

Run: `cargo build --release`, (in `runner/`) `./gradlew installDist`, then `cargo test`
Expected: PASS.

- [ ] **Step 2: By hand, with MangaFire**

Ask the user to add a store that has the MangaFire extension, install it, search, open a series, and read a chapter. Expected: pages load, no window appears, `runner/webviews.log` has no errors.
