//! Looks up details about a manga at AniList, by its title. Nothing else is sent there.
//! It allows 30 questions a minute at present, and forbids collecting its data in bulk, so the
//! library asks slowly, and only about what is in it.

use super::{Online, lock};
use crate::{
    about::{About, plain},
    search::likeness,
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const ADDRESS: &str = "https://graphql.anilist.co";
/// Between two questions.
const PAUSE: Duration = Duration::from_millis(2300);
const LARGEST_ANSWER: u64 = 4 << 20;
/// How alike two titles must be to belong together without asking.
const ALIKE: f32 = 0.86;

const FIELDS: &str = "id title { romaji english native } synonyms description(asHtml: false)
    genres tags { name rank isGeneralSpoiler isMediaSpoiler } averageScore status format
    volumes chapters startDate { year } coverImage { extraLarge large } siteUrl
    staff(perPage: 6) { edges { role node { name { full } } } }";

pub enum Question<'a> {
    Title(&'a str),
    Number(u64),
}

pub struct Reply {
    pub status: u16,
    /// Seconds to wait before the next question.
    pub wait: Option<u64>,
    pub text: String,
}

/// Sends a question. Tests put something else here.
pub type Ask = Box<dyn Fn(&Value) -> Result<Reply> + Send + Sync>;

pub(super) fn usual(agent: ureq::Agent) -> Ask {
    Box::new(move |question| {
        let mut answer = agent
            .post(ADDRESS)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(question.to_string())
            .context("AniList could not be reached")?;
        let wait = answer.headers().get("Retry-After");
        let wait = wait.and_then(|w| w.to_str().ok()?.parse().ok());
        let status = answer.status().as_u16();
        let body = answer.body_mut().with_config().limit(LARGEST_ANSWER);
        Ok(Reply {
            status,
            wait,
            text: body
                .read_to_string()
                .context("The answer of AniList did not arrive")?,
        })
    })
}

impl Online {
    /// What fits the question, best first. Waits its turn.
    pub fn look_up(&self, question: &Question<'_>) -> Result<Vec<About>> {
        let mut next = lock(&self.next_question);
        let wait = next.saturating_duration_since(Instant::now());
        if wait > PAUSE {
            bail!("AniList is busy. Try again in a minute");
        }
        std::thread::sleep(wait);
        let body = match question {
            Question::Title(title) => json!({
                "query": format!("query ($search: String!) {{ Page(perPage: 12) {{
                    media(search: $search, type: MANGA) {{ {FIELDS} }} }} }}"),
                "variables": {"search": title},
            }),
            Question::Number(number) => json!({
                "query": format!("query ($id: Int!) {{ Media(id: $id, type: MANGA) {{ {FIELDS} }} }}"),
                "variables": {"id": number},
            }),
        };
        let reply = (self.ask)(&body);
        *next = Instant::now() + PAUSE;
        let reply = reply?;
        match reply.status {
            200 => {}
            404 => return Ok(Vec::new()),
            429 => {
                *next = Instant::now() + Duration::from_secs(reply.wait.unwrap_or(60).min(3600));
                bail!("AniList is busy. Try again in a minute");
            }
            status => bail!("AniList does not work right now (error {status})"),
        }
        let answer: Value =
            serde_json::from_str(&reply.text).context("AniList sent something unexpected")?;
        let data = &answer["data"];
        let mut found: Vec<&Value> = match data["Page"]["media"].as_array() {
            Some(all) => all.iter().collect(),
            None if data["Media"].is_object() => vec![&data["Media"]],
            None => bail!("AniList sent something unexpected"),
        };
        // These are text, and so never what a folder of pictures holds.
        found.retain(|m| m["format"] != "NOVEL");
        // The series rather than its pilot chapter of the same name.
        found.sort_by_key(|m| m["format"] == "ONE_SHOT");
        Ok(found.into_iter().map(about).collect())
    }
}

/// The one that is surely meant, if there is one.
pub fn best<'a>(title: &str, found: &'a [About]) -> Option<&'a About> {
    let like = |about: &About| {
        let names = about.names.iter().map(|name| likeness(title, name));
        names.fold(0.0, f32::max)
    };
    let mut best: Option<(&About, f32)> = None;
    for one in found {
        let like = like(one);
        if like >= ALIKE && best.is_none_or(|(_, old)| like > old) {
            best = Some((one, like));
        }
    }
    best.map(|(about, _)| about)
}

fn about(media: &Value) -> About {
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();
    let number = |value: &Value| value.as_u64().and_then(|n| u32::try_from(n).ok());
    let all = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    let title = &media["title"];
    let titles = [&title["english"], &title["romaji"], &title["native"]];
    for name in titles.into_iter().chain(&all(&media["synonyms"])).map(text) {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    let mut makers: Vec<String> = Vec::new();
    for edge in all(&media["staff"]["edges"]) {
        let role = text(&edge["role"]).to_lowercase();
        let name = text(&edge["node"]["name"]["full"]);
        // Not translators, assistants or letterers.
        let made = ["story", "art", "original creator"].iter().any(|r| {
            let rest = role.strip_prefix(r);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '&']))
        });
        if made && !name.is_empty() && !makers.contains(&name) {
            makers.push(name);
        }
    }
    let tags = all(&media["tags"]);
    let hidden = |t: &Value| t["isGeneralSpoiler"] == true || t["isMediaSpoiler"] == true;
    let tags = tags
        .iter()
        .filter(|t| !hidden(t) && t["rank"].as_u64().unwrap_or(0) >= 60)
        .map(|t| text(&t["name"]));
    let cover = [
        &media["coverImage"]["extraLarge"],
        &media["coverImage"]["large"],
    ];
    About {
        names,
        description: plain(&text(&media["description"])),
        makers,
        genres: all(&media["genres"]).iter().map(text).collect(),
        tags: tags.take(12).collect(),
        year: number(&media["startDate"]["year"]),
        status: match media["status"].as_str() {
            Some("FINISHED") => "Completed",
            Some("RELEASING") => "Ongoing",
            Some("NOT_YET_RELEASED") => "Not out yet",
            Some("CANCELLED") => "Cancelled",
            Some("HIATUS") => "On hiatus",
            _ => "",
        }
        .to_owned(),
        volumes: number(&media["volumes"]),
        chapters: number(&media["chapters"]),
        score: number(&media["averageScore"]),
        translator: String::new(),
        cover: cover
            .into_iter()
            .map(text)
            .find(|c| c.starts_with("https://"))
            .unwrap_or_default(),
        link: Some(text(&media["siteUrl"]))
            .filter(|l| l.starts_with("https://"))
            .unwrap_or_default(),
        number: media["id"].as_u64(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, body: Value) -> Online {
        let folder = std::env::temp_dir().join("manga-reader-no-such-folder");
        Online::with(folder, |_| bail!("no sources")).asking(Box::new(move |_| {
            Ok(Reply {
                status,
                wait: Some(30),
                text: body.to_string(),
            })
        }))
    }

    #[test]
    fn an_answer_is_read() {
        let media = json!({
            "id": 5, "title": {"romaji": "Aoi Umi", "english": null, "native": "青い海"},
            "synonyms": ["Blue Sea"], "description": "A <i>sea</i>.<br>", "genres": ["Drama"],
            "tags": [{"name": "Ocean", "rank": 90}, {"name": "Weak", "rank": 10},
                     {"name": "Secret", "rank": 99, "isMediaSpoiler": true}],
            "averageScore": 81, "status": "FINISHED", "format": "MANGA", "volumes": 7,
            "startDate": {"year": 2003}, "siteUrl": "https://anilist.co/manga/5",
            "coverImage": {"extraLarge": "https://a.test/c.jpg"},
            "staff": {"edges": [
                {"role": "Story & Art", "node": {"name": {"full": "A. Writer"}}},
                {"role": "Translator (French)", "node": {"name": {"full": "B. Other"}}},
                {"role": "Assistant", "node": {"name": {"full": "C. Helper"}}}]},
        });
        let novel = json!({"id": 6, "title": {"romaji": "Aoi Umi"}, "format": "NOVEL"});
        let pilot = json!({"id": 7, "title": {"romaji": "Aoi Umi"}, "format": "ONE_SHOT"});
        let online = answer(
            200,
            json!({"data": {"Page": {"media": [novel, pilot, media]}}}),
        );
        let found = online.look_up(&Question::Title("aoi umi")).unwrap();
        assert_eq!(found.len(), 2);
        let best = best("Blue sea", &found).unwrap();
        assert_eq!(best.number, Some(5));
        assert_eq!(best.names, ["Aoi Umi", "青い海", "Blue Sea"]);
        assert_eq!(best.makers, ["A. Writer"]);
        assert_eq!(best.tags, ["Ocean"]);
        assert_eq!((best.volumes, best.score), (Some(7), Some(81)));
        assert_eq!(best.description, "A sea.");
        assert_eq!(super::best("Aoi Umi", &found).unwrap().number, Some(5));
        assert!(super::best("Red Mountain", &found).is_none());
    }

    #[test]
    fn a_busy_catalogue_is_left_alone() {
        let online = answer(429, json!({}));
        for _ in 0..2 {
            let start = Instant::now();
            let error = online.look_up(&Question::Number(1)).unwrap_err();
            assert!(error.to_string().contains("busy"));
            assert!(start.elapsed() < Duration::from_secs(1));
        }
        assert!(
            answer(404, json!({}))
                .look_up(&Question::Number(1))
                .unwrap()
                .is_empty()
        );
        assert!(
            answer(200, json!({"data": null}))
                .look_up(&Question::Number(1))
                .is_err()
        );
    }
}
