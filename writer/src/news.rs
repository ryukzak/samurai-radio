//! T2a: `intro` and `git-news` -> script.v1 files (contracts/script.v1.schema.json).

use crate::gitlog::{GitEvent, GitKind, Repo};
use crate::lang::{self, DayPart, Lang, Pick};
use crate::llm;
use crate::speak::{self, WORDS_PER_SECOND};
use crate::util::write_atomic;
use anyhow::Result;
use chrono::{DateTime, Duration, Local, SecondsFormat, Timelike, Utc};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Script {
    pub v: u32,
    pub id: String,
    pub kind: String,
    pub priority: u32,
    pub created_at: String,
    pub expires_at: String,
    pub target_seconds: f64,
    pub text: String,
    pub sources: Vec<Source>,
}

/// Where the words came from, for the human summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Claude,
    Template,
}

#[derive(Default)]
pub struct Gen {
    pub offline: bool,
    /// Transcripts that aired lately: shown to claude so it does not repeat their phrasing.
    pub recent: Vec<String>,
    /// Set on SIGTERM/SIGINT: a running claude call is abandoned.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Length of a single news script in seconds (default: 18 breaking, 20 roundup).
    pub target_seconds: Option<f64>,
    /// Team languages: greeted in the intro, and the language of the occasional phrase.
    pub languages: Vec<Lang>,
    /// Chance (0-1) that a news script ends with a phrase in one of `languages`.
    pub phrase_chance: f64,
}

impl Gen {
    /// Claude text, or the template when offline / on any failure (reason goes to stderr).
    /// With a `phrase` pick the text ends with that language's phrase (claude's own when it is
    /// usable, else the vetted one). Claude's text must contain every `required` string verbatim.
    pub(crate) fn text(
        &self,
        prompt: &str,
        target_seconds: f64,
        fallback: String,
        phrase: Option<Pick>,
        required: &[&str],
    ) -> (String, Origin) {
        let vetted = |t: String| match phrase {
            Some(p) => lang::with_phrase(&t, p.phrase),
            None => t,
        };
        if self.offline {
            return (vetted(fallback), Origin::Template);
        }
        let mut prompt = prompt.to_string();
        if let Some(p) = &phrase {
            prompt.push_str(&lang::phrase_request(p));
        }
        let prompt = with_recent(&prompt, &self.recent);
        match llm::ask_claude_cancellable(&prompt, llm::TIMEOUT, self.cancel.as_deref()) {
            Ok(raw) => {
                let (body, said) = lang::split_phrase(&raw);
                match speak::sanitize(&body, target_seconds) {
                    Some(t) if required.iter().all(|r| t.contains(r)) => match phrase {
                        Some(p) => {
                            match said.as_deref().and_then(|x| lang::clean_phrase(p.lang, x)) {
                                Some(own) => (lang::with_phrase(&t, &own), Origin::Claude),
                                None => {
                                    eprintln!(
                                        "  claude's {} phrase unusable ({:?}), using a vetted one",
                                        p.lang.code(),
                                        said.unwrap_or_default()
                                    );
                                    (lang::with_phrase(&t, p.phrase), Origin::Claude)
                                }
                            }
                        }
                        None => (t, Origin::Claude),
                    },
                    Some(_) => {
                        eprintln!("  claude left out the fixed greetings, using the template");
                        (vetted(fallback), Origin::Template)
                    }
                    None => {
                        eprintln!(
                            "  claude reply unusable (empty or too long), using the template"
                        );
                        (vetted(fallback), Origin::Template)
                    }
                }
            }
            Err(e) => {
                eprintln!("  claude failed ({e:#}), using the template");
                (vetted(fallback), Origin::Template)
            }
        }
    }

    /// Whether the script with this id ends with a phrase, and in which language.
    pub fn phrase_for(&self, id: &str) -> Option<Pick> {
        lang::pick(id, &self.languages, self.phrase_chance)
    }
}

/// Append the lately aired transcripts, so the new copy reads fresh.
fn with_recent(prompt: &str, recent: &[String]) -> String {
    if recent.is_empty() {
        return prompt.to_string();
    }
    let mut p = format!(
        "{prompt}\n\nThese bulletins aired just before; do NOT reuse their openings, sign-offs or \
         turns of phrase (vary the greeting, the hook and the hand-back to the music):"
    );
    for r in recent {
        p.push_str(&format!(
            "\n- \"{}\"",
            crate::util::truncate(&crate::util::one_line(r), 400)
        ));
    }
    p
}

pub(crate) fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) fn words_for(seconds: f64) -> usize {
    (seconds * WORDS_PER_SECOND).round() as usize
}

pub fn write_script(dir: &Path, s: &Script) -> Result<PathBuf> {
    let path = dir.join(format!("{}.script.json", s.id));
    let mut json = serde_json::to_string_pretty(s)?;
    json.push('\n');
    write_atomic(&path, json.as_bytes())?;
    Ok(path)
}

pub fn intro(g: &Gen, now: DateTime<Utc>) -> (Script, Origin) {
    intro_at(g, now, DayPart::of_hour(now.with_timezone(&Local).hour()))
}

/// The intro for a given part of the day (greetings follow the local time).
pub fn intro_at(g: &Gen, now: DateTime<Utc>, part: DayPart) -> (Script, Origin) {
    let target = 8.0 + 2.0 * g.languages.len() as f64;
    let greetings: Vec<&str> = g.languages.iter().map(|l| l.greeting(part)).collect();
    let prompt = if greetings.is_empty() {
        format!(
            "Write the opening station ident that starts a Samurai Radio news programme, about {} words \
             (6 to 10 seconds read aloud). Greet the listeners (\"{}\" or similar), say \"this is \
             Samurai Radio\", and promise the latest news from the Samurai workshop, where the station \
             itself is being built. End on a short hook like \"Stay tuned!\".",
            words_for(target),
            part.english()
        )
    } else {
        let names: Vec<&str> = g.languages.iter().map(|l| l.name()).collect();
        format!(
            "Write the opening station ident that starts a Samurai Radio news programme, about {} words \
             ({} seconds read aloud). Open in English (\"{}\" or similar). Then greet the team's {} \
             speakers with exactly these words, copied verbatim and in this order, nothing else in \
             those languages: {}. Then go on in English: say \"this is Samurai Radio\", and promise \
             the latest news from the Samurai workshop, where the station itself is being built. \
             End on a short hook like \"Stay tuned!\".",
            words_for(target),
            target,
            part.english(),
            speak::join_and(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
            greetings
                .iter()
                .map(|g| format!("\"{g}\""))
                .collect::<Vec<_>>()
                .join(" "),
        )
    };
    let (text, origin) = g.text(
        &prompt,
        target,
        lang::intro_template(&g.languages, part),
        None,
        &greetings,
    );
    let s = Script {
        v: 1,
        id: "station-intro".into(),
        kind: "station_id".into(),
        // Opens the programme: airs ahead of the news it introduces.
        priority: 100,
        created_at: ts(now),
        expires_at: ts(now + Duration::days(365)),
        target_seconds: target,
        text,
        sources: vec![Source {
            kind: "station".into(),
            title: "Station ident".into(),
        }],
    };
    (s, origin)
}

/// The prompt facts for one event: speakable names and cleaned subjects only (no SHAs, no paths).
pub fn news_prompt(e: &GitEvent, target: f64, now: DateTime<Utc>) -> String {
    let what = match e.kind {
        GitKind::Merge => format!(
            "{} was merged into the main line ({} commits).",
            speak::speak_subject(e),
            e.count
        ),
        GitKind::Tag => format!("A new release tag was made: {}.", speak::speak_subject(e)),
        GitKind::NewBranch => format!("Work began on a new branch: {}.", speak::speak_subject(e)),
        GitKind::Worktree => format!(
            "A new worktree (a separate workbench) was set up for {}.",
            speak::speak_subject(e)
        ),
        GitKind::Commits => format!(
            "{} new commits landed on {}.",
            e.count,
            speak::speak_subject(e)
        ),
    };
    let hl = speak::highlights(e, 5);
    let changes = if hl.is_empty() {
        String::new()
    } else {
        format!("\nWhat changed (commit subjects):\n- {}", hl.join("\n- "))
    };
    let hours = (now - e.ts).num_hours();
    let when = if hours < 1 {
        "within the last hour".to_string()
    } else if hours < 48 {
        format!("about {hours} hours ago")
    } else {
        format!("{} days ago", hours / 24)
    };
    format!(
        "Write a {kind} radio news bulletin of at most {words} words ({target} seconds read aloud) \
         about this event in the Samurai workshop's code repository (the workshop is where Samurai \
         Radio itself is being built by its players, voice and writer tracks).\n\
         Event, {when}: {what}{changes}\n\
         Open like a 1930s newsreader (\"Flash!\", \"This just in from the Samurai workshop\"), \
         turn one or two of the changes into plain words a listener understands, and close by \
         handing back to the music.",
        kind = if kind_for(e) == "breaking" {
            "breaking"
        } else {
            "short roundup"
        },
        words = words_for(target),
    )
}

pub(crate) fn kind_for(e: &GitEvent) -> &'static str {
    match e.kind {
        GitKind::Merge | GitKind::Tag => "breaking",
        _ => "roundup",
    }
}

pub fn news(g: &Gen, e: &GitEvent, now: DateTime<Utc>) -> (Script, Origin) {
    let breaking = kind_for(e) == "breaking";
    let target = g
        .target_seconds
        .unwrap_or(if breaking { 18.0 } else { 20.0 });
    let (text, origin) = g.text(
        &news_prompt(e, target, now),
        target,
        speak::template_news(e),
        g.phrase_for(&e.id),
        &[],
    );
    let s = Script {
        v: 1,
        id: e.id.clone(),
        kind: kind_for(e).into(),
        priority: e.score.min(100),
        created_at: ts(now),
        expires_at: ts(now + Duration::days(3)),
        target_seconds: target,
        text,
        sources: vec![Source {
            kind: "git".into(),
            title: e.title.clone(),
        }],
    };
    (s, origin)
}

/// Written script path and where its words came from.
pub type Written = (PathBuf, Origin);

/// Read the repo, write up to `max` news scripts. Returns (all events, written paths).
pub fn git_news(
    g: &Gen,
    repo: &Path,
    since: DateTime<Utc>,
    max: usize,
    out_dir: &Path,
    now: DateTime<Utc>,
) -> Result<(Vec<GitEvent>, Vec<Written>)> {
    let r = Repo::open(repo)?;
    let events = r.events(since, now)?;
    let mut written = Vec::new();
    for e in events.iter().take(max) {
        let (s, origin) = news(g, e, now);
        written.push((write_script(out_dir, &s)?, origin));
    }
    Ok((events, written))
}

/// One script for several small events (new branches, worktrees, commit batches): a `roundup`
/// whose id is derived from the member ids, so the same batch always gets the same id.
pub fn roundup(g: &Gen, events: &[GitEvent], now: DateTime<Utc>) -> (Script, Origin) {
    use sha2::{Digest, Sha256};
    if events.len() == 1 {
        return news(g, &events[0], now);
    }
    let base = g.target_seconds.unwrap_or(18.0);
    let subjects = speak::by_subject(events).len();
    let target = (base + 5.0 * (subjects as f64 - 1.0)).min(45.0);
    let mut ids: Vec<&str> = events.iter().map(|e| e.id.as_str()).collect();
    ids.sort();
    let mut h = Sha256::new();
    h.update(ids.join("\0").as_bytes());
    let hex: String = h
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let facts = speak::roundup_facts(events);
    let prompt = format!(
        "Write a short radio news roundup of at most {words} words ({target} seconds read aloud) \
         covering these smaller happenings in the Samurai workshop's code repository (the workshop \
         is where Samurai Radio itself is being built by its player, voice and writer tracks):{facts}\n\
         Open like a 1930s newsreader doing the roundup, give each line one brisk sentence in plain \
         words a listener understands, and close by handing back to the music.",
        words = words_for(target),
    );
    let id = format!("git-roundup-{hex}");
    let (text, origin) = g.text(
        &prompt,
        target,
        speak::template_roundup(events),
        g.phrase_for(&id),
        &[],
    );
    let s = Script {
        v: 1,
        id,
        kind: "roundup".into(),
        priority: events.iter().map(|e| e.score).max().unwrap_or(0).min(100),
        created_at: ts(now),
        expires_at: ts(now + Duration::days(3)),
        target_seconds: target,
        text,
        sources: events
            .iter()
            .map(|e| Source {
                kind: "git".into(),
                title: e.title.clone(),
            })
            .collect(),
    };
    (s, origin)
}
