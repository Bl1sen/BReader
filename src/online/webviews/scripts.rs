//! The JavaScript that the hidden browser puts into every page.

/// Tells the browser what the page writes to its console, as Android's WebChromeClient hears it.
pub const CONSOLE: &str = r#"(() => {
  const post = (m) => { try { window.ipc.postMessage(JSON.stringify(m)); } catch (e) {} };
  const text = (x) => {
    if (typeof x === 'string') return x;
    try { const j = JSON.stringify(x); return j === undefined ? String(x) : j; } catch (e) { return String(x); }
  };
  for (const [name, level] of [['log', 'log'], ['info', 'log'], ['debug', 'debug'], ['warn', 'warning'], ['error', 'error']]) {
    const old = console[name];
    console[name] = function (...args) {
      post({ kind: 'console', level, message: args.map(text).join(' '), source: location.href, line: 0 });
      return old.apply(this, args);
    };
  }
})();"#;

/// Where pages call the extension's JavaScript interfaces. The handler of requests answers it.
pub const CALL_URL: &str = "https://yomi.invalid/call";

/// Makes `window[name]` an object whose methods call the extension's object of that name, and
/// return what it returns, at once, as on Android.
pub fn interface(name: &str) -> String {
    let name = serde_json::Value::from(name);
    format!(
        r#"(() => {{
  const name = {name};
  window[name] = new Proxy({{}}, {{
    get(_, method) {{
      if (typeof method !== 'string' || method === 'then' || method === 'toJSON') return undefined;
      return (...args) => {{
        const x = new XMLHttpRequest();
        x.open('POST', '{CALL_URL}', false);
        x.setRequestHeader('Content-Type', 'text/plain');
        x.send(JSON.stringify({{ name, method, args }}));
        return x.responseText === '' ? undefined : JSON.parse(x.responseText);
      }};
    }},
  }});
}})();"#
    )
}

/// Runs `script` only on sites whose origin matches one of `rules`: `*`, an origin, or a
/// wildcard host such as `https://*.example.com`, as Chromium's rules go.
pub fn only_on(script: &str, rules: &[String]) -> String {
    let rules = serde_json::Value::from(rules);
    format!(
        r#"if ((() => {{
  const origin = location.origin;
  return {rules}.some((rule) => {{
    if (rule === '*') return true;
    if (!rule.includes('*.')) return rule.replace(/\/+$/, '') === origin;
    const [scheme, rest] = rule.split('://');
    const host = (rest || '').replace(/^\*\./, '');
    const o = origin.split('://');
    return o.length === 2 && o[0] === scheme && (o[1] === host || o[1].endsWith('.' + host));
  }});
}})()) {{
{script}
}}"#
    )
}

/// Makes `window[name]` an object whose `postMessage` goes to the extension's listener.
pub fn listener(name: &str) -> String {
    let name = serde_json::Value::from(name);
    format!(
        r#"(() => {{
  const name = {name};
  window[name] = {{
    onmessage: null,
    postMessage(data) {{
      window.ipc.postMessage(JSON.stringify({{
        kind: 'message', name, data: String(data), origin: location.origin, main: window === top,
      }}));
    }},
  }};
}})();"#
    )
}
