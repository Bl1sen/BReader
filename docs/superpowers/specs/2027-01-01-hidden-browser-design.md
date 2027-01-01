# Hidden browser for extensions

## Intent

Some Mihon extensions, such as MangaFire, make an Android `WebView` of their own, load the site in it so its JavaScript runs, and read what the page requests (for MangaFire, the signed `ajax/read/...vrf=` address). In this app they fail at once with "This source needs a hidden browser for its own use". The goal: such extensions work as they do in Mihon, without the user doing anything.

"As in Mihon" means Android's `WebView` behaviour:

- It is invisible unless the extension puts it on screen (in a `Dialog`). Then the user sees it, and closing it is Back.
- `WebViewClient.shouldInterceptRequest` sees **every** request the page makes (documents, scripts, XHR, fetch, images), with its headers, and can answer it with its own response.
- `addJavascriptInterface` methods are called synchronously from the page and return values.
- The web view and the extension's HTTP client share one cookie store.
- `evaluateJavascript`, document-start scripts (`addDocumentStartJavaScript`), web message listeners, console messages, page started/finished, render process gone, taps.

## Goals

- Extensions that use a hidden web view work: MangaFire first.
- Extensions that show their web view to the user work too.
- Nothing shows, and nothing extra starts, for extensions that never make a web view.

## Non-goals

- Answering Cloudflare checks by themselves. The check window stays as it is and keeps its rule: nothing here answers a check.
- Any change to how the user's "Open its site" window works.
- Android WebView APIs no extension in the Keiyoushi store is known to use (history, back/forward, downloads, file choosers).

## Anti-goals

- A window flashing up, or a taskbar entry, for hidden web views.
- The library or reader freezing while a page loads or an extension thinks.
- A hung page keeping a request waiting forever: the runner's own timeouts still apply, and a web view dies with its source call.

## Constraints

- Windows only, with the WebView2 that comes with Windows, as the check window does. Without WebView2, the error says so (the check window's `MISSING` text).
- A browser needs a main thread of its own, and eframe owns the app's. The check window solves this by being the same exe started with `--check`.
- The runner (`runner/`) already relays Android's web view as `{"wv": op, "view": n, ...}` lines on its output and reads `{"wvEvent": ...}` lines on its input (`WebViews.kt`, `Main.kt`). Only `WebViews.register` throwing `NEEDS_BROWSER` switches it off. The app's reader in `runner.rs` drops those lines today.
- Changing the runner means rebuilding it with JDK 17+ (`./gradlew test installDist`). JDK 21 is on this PC.
- The runner keeps the MPL-2.0 notice; changes are listed in `runner/README.md`.

## Approaches

1. **A browser process of its own (picked).** The exe started with a new flag, `--webviews`, runs a winit event loop with one hidden window per web view. The app starts it the first time the runner sends a `wv` line, and passes lines between the two. Same shape as the check window, keeps web pages apart from the library, and a crashed page can't take the app down.
2. **A browser thread inside the app.** WebView2 through `webview2-com` on a thread with its own Win32 message loop, with no winit. One process fewer and no relay, but the check window's code can't be shared, and a page crash is in the app's process.
3. **The runner starts the browser itself.** The Java runner would spawn the browser process and talk to it directly. The app would stay untouched, but it puts Windows process handling into Java, and the runner would have to find the exe.

## Design

### Processes and lines

```
app (runner.rs) ──stdin──▶ runner (Java) ──stdout "wv" lines──▶ app ──stdin──▶ browser (--webviews)
                ◀─"wvEvent" lines─────────────────────────────── app ◀──stdout──
```

- `runner.rs`: a line from the runner with a `"wv"` key goes to the browser, which starts on the first one. A line from the browser goes to the runner's input, as it is. The browser's stderr goes to `webviews.log` beside `runner.log`.
- If the browser can't start, or stops, the runner is sent `{"wvEvent":"gone","view":n,"crashed":true}` for each live view, so extensions get `onRenderProcessGone`, as on Android.
- The browser ends when its input closes, so it dies with the app or with a restarted runner.

### The browser (`src/online/webviews.rs`, new)

- One winit event loop. Lines on stdin arrive on a thread and reach the loop as user events.
- `create`: a hidden, undecorated window of the given CSS size, not in the taskbar, with a wry `WebView` built in the same `WebContext` folder as the check window, so site sessions from passed checks count here too.
- `settings`: user agent (`ICoreWebView2Settings2::SetUserAgent`) and whether images load.
- `load` (with headers), `loadHtml` (`NavigateToString`; a base URL other than `about:blank` is served through the request handler below), `stop`, `resize`, `destroy`.
- `eval` and `read`: `ExecuteScript`, with the result sent back as `{"wvEvent":"eval","cb":..,"value":..}` when a `cb` was given. `read` runs like `eval`: WebView2 has no hidden world to run it in.
- `present`: shows the window, with the site's name as its title. `unpresent` hides it again. The user closing a shown window sends `presentClosed` and hides it.
- `touch`: `Input.dispatchTouchEvent` through the DevTools protocol, which the check window already uses.
- Page events: `NavigationStarting` → `pageStarted`, `NavigationCompleted` → `pageFinished`, `ProcessFailed` → `gone`.
- Console: a document-start script wraps `console.*` and sends `console` with level, message, source and line.

### Every request, as `shouldInterceptRequest`

- `AddWebResourceRequestedFilter("*", ALL)` on every view. For each request the browser takes a deferral, gives it an id, and sends `{"wvEvent":"request","view","id","url","method","main","headers"}`.
- The runner calls `shouldInterceptRequest` on its JavaBridge pool, as it does today, and answers with a new line `{"wv":"answer","view","id","response":null|{status,reason,headers,body}}` to the browser (through the app, like every `wv` line). `null` lets the request go on; otherwise the browser completes it with that response.
- This replaces the runner's JavaScript `fetch` hook (`__yomiIntercepted`), which only ever covered fetch.
- If no answer comes in 20 s, the request goes on unchanged, so a stuck extension can't freeze a page.

### JavaScript interfaces, synchronous like Android

- `addInterface` adds a document-start script that defines `window[name]` as a proxy: calling `window.name.method(a, b)` does a synchronous XHR to `https://yomi.invalid/call`, with name, method and arguments in its body.
- The request handler sees that address, sends `{"wvEvent":"call","view","id","name","method","args"}`, and the runner calls the `@JavascriptInterface` method and answers `{"wv":"answer","id",...,"value":...}`. The XHR returns that value, which the proxy converts back (string, number, boolean, or `undefined` for `void`).
- `WebViews.callInterface` in the runner starts returning the method's result.

### Document-start scripts and web message listeners

- `addScript`: `AddScriptToExecuteOnDocumentCreated`, with the script wrapped so it runs only where `location.origin` matches one of its rules (the same rules as `WebViews.originMatches`: `*`, an origin, or `https://*.host`).
- `addListener`: a document-start script defines `window[name]` with `postMessage(data)`, sent through wry's IPC as `message` with the frame's origin and whether it is the main frame, and an `onmessage` the runner's replies call, as today.

### Cookies, one store as in Mihon

- `load` carries the runner's cookies for that address (new `cookies` field, from the OkHttp jar), and the browser sets them in WebView2 before it navigates.
- After each `pageFinished`, and on `destroy`, the browser sends `{"wvEvent":"cookies","url",...,"cookies":[Set-Cookie lines]}` for the page's site (the same `Cookie::line` the check window uses), and the runner adds them to its jar.
- `CookieManager.setCookie` in the runner also sends `{"wv":"cookie","url","value"}` to the browser, so cookies an extension sets before loading reach the page.

### Runner changes

- `WebViews.register` registers the view instead of throwing.
- The answer line for requests and calls, in place of the `__yomiIntercepted` script.
- Request headers passed on to `WebResourceRequest.getRequestHeaders`.
- Cookies in `load`, the `cookies` event, and `CookieManager.setCookie` sending on.
- `runner/README.md`: the "no web view" line becomes a line on the hidden browser. The app's README loses "extensions that run a hidden web view do not work".
- `runner.rs`: `NEEDS_BROWSER` stays as a message for when WebView2 is missing.

### Tests

- `runner.rs`: with the fake runner from its tests, `wv` lines reach a fake browser and its events come back, and a stopped browser gives `gone` for live views.
- `tests/webviews.rs` (Windows, real WebView2, like `tests/browser.rs`): a local HTTP server page. Checks that `load` → `pageStarted`/`pageFinished`; every request is reported with its headers, and an answered one is replaced; `eval` returns a value; a synchronous interface call returns a value; a document-start script runs only on its origin; cookies come back; a hidden view never shows a window.
- Runner (Kotlin): a `WebView` registers, and `shouldInterceptRequest` answers and interface return values are sent as the new answer line.
- By hand: MangaFire from a store the user adds, search and read a chapter.

## Left to the builder

- Exact names of the new lines and fields, if something fits the existing ones better.
- How the browser finds the WebContext folder (passed as an argument, as `Visit.folder` is).
- Splitting `webviews.rs` if it grows large.
