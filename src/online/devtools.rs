//! Asking WebView2's browser itself, through the DevTools protocol, for what its API has not.

use anyhow::Result;
use serde_json::Value;
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows_core::HSTRING;

/// Asks `page`'s browser. `done` is called later, on this thread.
pub fn ask(
    page: &ICoreWebView2,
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
    unsafe { page.CallDevToolsProtocolMethod(&what, &with, &handler)? };
    Ok(())
}
