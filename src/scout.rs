//! Looks up the series of the library one by one, on a thread of its own.

use crate::{
    library::Series,
    online::{
        Online,
        catalogue::{Question, best},
    },
    store::{Looked, Store},
};
use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Afterwards it is looked up again, as it may have gone on.
const OLD: i64 = 30 * 24 * 3600;
/// After a failure. Doubled each time, up to the longest.
const WAIT: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// Of the series.
    pub key: String,
    pub title: String,
    pub old: Option<Looked>,
}

/// What to look up about a series, if it is time to.
pub fn job(series: &Series) -> Option<Job> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let due = series.looked.as_ref().is_none_or(|old| {
        let renamed = !old.chosen && old.title != series.search;
        let wanted = !old.chosen || old.about.is_some();
        let over = old.about.as_ref().is_some_and(|a| a.status == "Completed");
        renamed || wanted && !over && now.as_secs() as i64 - old.at > OLD
    });
    due.then(|| Job {
        key: series.key.clone(),
        title: series.search.clone(),
        old: series.looked.clone(),
    })
}

pub struct Scout {
    jobs: Sender<Vec<Job>>,
}

impl Scout {
    /// `found` is called after each series that something was stored about.
    pub fn new(store: PathBuf, online: Arc<Online>, found: impl Fn() + Send + 'static) -> Self {
        let (jobs, todo) = channel();
        let using = crate::home::using(&store);
        std::thread::spawn(move || {
            let _using = using;
            // Without a store there is nothing to do. The window has said so already.
            if let Ok(store) = Store::open(&store) {
                work(store, &online, &todo, &found);
            }
        });
        Self { jobs }
    }

    /// Replaces everything it had to do. Nothing ends its work.
    pub fn look(&self, jobs: Vec<Job>) {
        let _ = self.jobs.send(jobs);
    }
}

fn work(mut store: Store, online: &Online, asked: &Receiver<Vec<Job>>, found: &dyn Fn()) {
    let mut todo: Vec<Job> = Vec::new();
    let mut wait = Duration::ZERO;
    let mut done: Option<Job> = None;
    loop {
        let news = if todo.is_empty() {
            asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            asked.recv_timeout(wait)
        };
        match news {
            Ok(jobs) => {
                todo = asked.try_iter().last().unwrap_or(jobs);
                // Taken from the end.
                todo.reverse();
                // The list was made before this one was stored.
                todo.retain(|job| done.as_ref() != Some(job));
                // Not sooner after a failure only because the library has changed.
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let Some(job) = todo.pop() else { continue };
        match crate::no_panic(|| one(&mut store, online, &job)) {
            Ok(()) => {
                wait = Duration::ZERO;
                done = Some(job);
                found();
            }
            Err(_) => {
                // Offline, most likely.
                wait = (wait * 2).clamp(WAIT, LONGEST_WAIT);
                todo.push(job);
            }
        }
    }
}

fn one(store: &mut Store, online: &Online, job: &Job) -> Result<()> {
    let old = job.old.clone().unwrap_or_default();
    let number = old.about.as_ref().and_then(|a| a.number);
    let about = match number.filter(|_| old.chosen || old.title == job.title) {
        Some(number) => online.look_up(&Question::Number(number))?.pop(),
        None => {
            let all = online.look_up(&Question::Title(&job.title))?;
            best(&job.title, &all).cloned()
        }
    };
    let looked = Looked {
        title: job.title.clone(),
        // One that is gone there is still right.
        about: about.or(old
            .about
            .filter(|_| number.is_some() && old.title == job.title)),
        ..old
    };
    store.save_looked(&job.key, &looked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::catalogue::Reply;
    use serde_json::json;
    use std::{
        sync::{Mutex, mpsc},
        time::Instant,
    };

    #[test]
    fn series_are_looked_up_and_choices_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let database = folder.path().join("reader.db");
        let mut store = Store::open(&database).unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let titles = asked.clone();
        let online = Online::with(folder.path().into(), |_| anyhow::bail!("none")).asking(
            Box::new(move |question| {
                let title = question["variables"]["search"].as_str().unwrap().to_owned();
                titles.lock().unwrap().push(title);
                let media = json!([{"id": 3, "title": {"english": "Blue Sea"}, "format": "MANGA",
                                    "status": "FINISHED"}]);
                Ok(Reply {
                    status: 200,
                    wait: None,
                    text: json!({"data": {"Page": {"media": media}}}).to_string(),
                })
            }),
        );
        let (send, found) = mpsc::channel();
        let scout = Scout::new(database, Arc::new(online), move || send.send(()).unwrap());
        let mut series = Series::new("K1".into(), "x".into(), 1, Vec::new());
        series.search = "Blue Sea".into();
        let mut other = Series::new("k2".into(), "x".into(), 1, Vec::new());
        other.search = "Something else".into();
        // Chosen while the scout is at work.
        let chosen = Looked {
            title: "Something else".into(),
            chosen: true,
            ..Default::default()
        };
        store.save_looked("k2", &chosen).unwrap();
        let start = Instant::now();
        scout.look(vec![job(&series).unwrap(), job(&other).unwrap()]);
        for _ in 0..2 {
            found.recv_timeout(Duration::from_secs(20)).unwrap();
        }
        assert!(start.elapsed() > Duration::from_secs(2), "slowly");
        assert_eq!(*asked.lock().unwrap(), ["Blue Sea", "Something else"]);
        let mut looked = store.looked().unwrap();
        series.looked = looked.remove("k1");
        other.looked = looked.remove("k2");
        let about = series.looked.as_ref().unwrap().about.as_ref().unwrap();
        assert_eq!(about.number, Some(3));
        assert!(other.looked.as_ref().unwrap().chosen);
        assert_eq!((job(&series), job(&other)), (None, None));
        series.search = "Renamed".into();
        assert!(job(&series).is_some());
    }
}
