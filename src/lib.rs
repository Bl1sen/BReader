//! A manga and webtoon reader. Only `ui` knows about the window; the rest is tested without one.

pub mod about;
pub mod book;
pub mod covers;
pub mod crop;
pub mod downloads;
pub mod finder;
pub mod home;
pub mod library;
pub mod loader;
pub mod mihon;
pub mod mine;
pub mod network;
pub mod online;
pub mod pairing;
pub mod panels;
pub mod picture;
pub mod profiles;
mod proto;
pub mod schedule;
pub mod scout;
pub mod search;
pub mod shelf;
pub mod store;
pub mod ui;
pub mod update;

use anyhow::Result;

/// Turns a panic into an ordinary error, so one damaged page cannot close the app.
pub fn no_panic<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|crash| {
        let why = crash
            .downcast_ref::<String>()
            .map(String::as_str)
            .or(crash.downcast_ref::<&str>().copied())
            .unwrap_or("unknown reason");
        Err(anyhow::anyhow!("This page could not be read: {why}"))
    })
}
