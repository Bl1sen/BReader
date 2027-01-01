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
