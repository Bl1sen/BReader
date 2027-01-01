//! The small browser window in which a site checks its visitor. The user passes the check there,
//! and the app goes on with the session that the site gave them. Nothing here answers a check.
//!
//! The window is this same program, started a second time: it needs a main thread of its own, and
//! a web page is better kept apart from the library.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fmt,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{RecvTimeoutError, channel},
    time::Duration,
};

/// The first argument of the program when it is to be the window.
pub const FLAG: &str = "--check";
/// The first argument of the program when it is to be the hidden browser of extensions.
pub const WEBVIEWS_FLAG: &str = "--webviews";
const STAY: &str = "stay";

/// What to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    pub url: String,
    /// Where the browser keeps what it knows, such as sessions.
    pub folder: PathBuf,
    /// Whether the window waits to be closed, instead of closing once a check is passed.
    pub stay: bool,
}

/// What the site knows the visitor by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub agent: String,
    /// As in the `Set-Cookie` lines of a site.
    pub cookies: Vec<String>,
}

/// What the window says at its end, as one line of JSON.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Said {
    Session(Session),
    Problem(String),
}

/// A site wants to check the browser of its visitor first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    pub url: String,
    /// The window has been open for it already.
    pub again: bool,
}

impl std::error::Error for Challenge {}

impl fmt::Display for Challenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let site = match host(&self.url) {
            "" => "This site",
            host => host,
        };
        match self.again {
            false => write!(f, "{site} wants to check your browser first"),
            true => write!(
                f,
                "{site} still asks for its check. Try again and complete it in the window. Some \
                 sites turn this app away even then"
            ),
        }
    }
}

/// The name of the site in an address.
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let rest = rest.rsplit('@').next().unwrap_or_default();
    match rest.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => rest,
    }
}

impl Visit {
    /// From the arguments of the program, if it is to be the window.
    pub fn from_args(mut args: impl Iterator<Item = OsString>) -> Option<Self> {
        if args.next()? != FLAG {
            return None;
        }
        Some(Self {
            url: args.next()?.into_string().ok()?,
            folder: args.next()?.into(),
            stay: args.next().is_some_and(|a| a == STAY),
        })
    }

    /// Opens the window and waits until it is closed, or until `stop`.
    pub fn open(&self, program: &Path, stop: &dyn Fn() -> bool) -> Result<Session> {
        const FAILED: &str = "The browser window could not be opened";
        let mut command = Command::new(program);
        command.arg(FLAG).arg(&self.url).arg(&self.folder);
        if self.stay {
            command.arg(STAY);
        }
        let mut window = command
            // The window closes when this end does, so it never outlives the app.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context(FAILED)?;
        let mut output = window.stdout.take().context(FAILED)?;
        let (send, said) = channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = output.read_to_string(&mut text);
            let _ = send.send(text);
        });
        let text = loop {
            match said.recv_timeout(Duration::from_millis(100)) {
                Ok(text) => break text,
                Err(RecvTimeoutError::Disconnected) => break String::new(),
                Err(RecvTimeoutError::Timeout) if stop() => {
                    let _ = window.kill();
                    let _ = window.wait();
                    bail!("Cancelled");
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let _ = window.wait();
        match serde_json::from_str(text.trim()) {
            Ok(Said::Session(session)) => Ok(session),
            Ok(Said::Problem(problem)) => Err(anyhow!(problem)),
            Err(_) => bail!("The browser window closed unexpectedly"),
        }
    }
}

/// A cookie the way the browser lists it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// In seconds since 1970.
    expires: f64,
    http_only: bool,
    secure: bool,
    /// It ends with the browser.
    session: bool,
    pub partition_key: Option<serde_json::Value>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Cookie {
    /// The one that Cloudflare gives whoever passed its check.
    pub fn is_pass(&self) -> bool {
        self.name == "cf_clearance"
    }

    /// Whether it is sent to this site.
    pub fn is_for(&self, host: &str) -> bool {
        let domain = self.domain.trim_start_matches('.');
        host.strip_suffix(domain)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    }

    /// `now` is in seconds since 1970.
    pub fn line(&self, now: f64) -> String {
        let mut line = format!("{}={}; Path={}", self.name, self.value, self.path);
        // Without the dot, it is only for the site itself.
        if self.domain.starts_with('.') {
            line += &format!("; Domain={}", self.domain);
        }
        if !self.session {
            line += &format!("; Max-Age={}", (self.expires - now).max(0.0) as u64);
        }
        if self.secure {
            line += "; Secure";
        }
        if self.http_only {
            line += "; HttpOnly";
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sites_are_named() {
        assert_eq!(host("https://me:1@www.a.test:8080/b?c#d"), "www.a.test");
        assert_eq!(host("https://a.test?x=/"), "a.test");
        assert_eq!(host("nonsense"), "");
    }

    #[test]
    fn arguments_come_back() {
        let args = |all: &[&str]| Visit::from_args(all.iter().map(OsString::from));
        let visit = args(&[FLAG, "https://a.test", "folder"]).unwrap();
        assert_eq!((visit.url.as_str(), visit.stay), ("https://a.test", false));
        assert!(
            args(&[FLAG, "https://a.test", "folder", STAY])
                .unwrap()
                .stay
        );
        assert_eq!(args(&["book.cbz"]), None);
        assert_eq!(args(&[]), None);
    }

    #[test]
    fn cookies_are_written_as_a_site_would() {
        let cookie = |v| serde_json::from_value::<Cookie>(v).unwrap();
        let pass = cookie(json!({
            "name": "cf_clearance", "value": "a=b", "domain": ".a.test", "path": "/",
            "expires": 1100.5, "httpOnly": true, "secure": true, "session": false,
            "partitionKey": {"topLevelSite": "https://a.test"}, "size": 3,
        }));
        assert!(pass.is_pass());
        assert!(pass.is_for("a.test") && pass.is_for("www.a.test"));
        assert!(!pass.is_for("ba.test") && !pass.is_for("test"));
        assert_eq!(
            pass.line(1000.0),
            "cf_clearance=a=b; Path=/; Domain=.a.test; Max-Age=100; Secure; HttpOnly"
        );
        let own = cookie(json!({
            "name": "n", "value": "", "domain": "a.test", "path": "/x", "expires": -1, "session": true,
        }));
        assert_eq!(own.line(1000.0), "n=; Path=/x");
    }
}
