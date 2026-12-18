//! T2a: `intro` and `git-news` -> script.v1 files (contracts/script.v1.schema.json).
//! T3: jingle kinds. Git news is `news` (priority 50), or `breaking` (priority 90) when the
//! event scores at least `breaking_score`; the intro is `routine` / `routine: intro`.

use crate::gitlog::{GitEvent, GitKind, Repo};
use crate::lang::{self, DayPart, Lang, Pick};
use crate::llm;
use crate::speak::{self, WORDS_PER_SECOND};
use crate::util::write_atomic;
use crate::when::{self, Clock};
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
    /// For kind `routine`: intro, closing, station_id, weather, time_check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    /// For kind `retro`: the period it looks back on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covers: Option<Covers>,
    /// T3c: air as soon as it is voiced, even in manual mode (the merge news after a restart).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub air_asap: bool,
    /// W1: who wrote the words, script v1's optional `origin` (`claude` | `template`), set by
    /// [`label`] when the script is written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// T3e: the headline the player rolls along the position line while the jingle airs
    /// (at most [`crate::headline::MAX_CHARS`] characters; never read on air).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Covers {
    pub from: String,
    pub to: String,
    pub label: String,
}

/// Kinds and priorities (contracts/README.md, "Jingle kinds").
pub const KIND_ROUTINE: &str = "routine";
pub const KIND_NEWS: &str = "news";
pub const KIND_BREAKING: &str = "breaking";
pub const KIND_RETRO: &str = "retro";
pub const PRIORITY_BREAKING: u32 = 90;
pub const PRIORITY_NEWS: u32 = 50;
pub const PRIORITY_RETRO: u32 = 30;
pub const PRIORITY_ROUTINE: u32 = 20;
/// The intro opens the programme, so it airs ahead of whatever news is queued.
pub const PRIORITY_INTRO: u32 = 100;
/// Default `breaking_score`: fresh merges into the default branch and release tags.
pub const DEFAULT_BREAKING_SCORE: u32 = 85;

/// Where the words came from, for the human summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Claude,
    Template,
}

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
    /// Git events scoring at least this are `breaking`; the rest are `news`.
    pub breaking_score: u32,
    /// T3c: events younger than this many hours are told relative to the writing time ("twenty
    /// minutes ago"), older ones by the time of day or the day ([`crate::when`]).
    pub relative_hours: f64,
    /// W1: why the last [`Gen::text`] call used the template (`None` after a claude text).
    /// Read it with [`Gen::take_fallback`] right after each script.
    pub fallback: std::sync::Mutex<Option<String>>,
    /// W1: why the words are templates before any call ("offline" for --offline, "disabled" for
    /// `use_claude = false`); `None` = ask claude.
    pub offline_reason: Option<String>,
    /// T3d: who did it, as speakable names (`[writer.people]` applied; `gh` for PR authors only
    /// when online).
    pub people: crate::people::Namer,
    /// T3e: the headline claude wrote with the last [`Gen::text`] words (`None`: template words,
    /// or claude's reply had none). Read it with [`Gen::headline`] right after each text.
    pub title: std::sync::Mutex<Option<String>>,
}

impl Default for Gen {
    fn default() -> Self {
        Gen {
            offline: false,
            recent: vec![],
            cancel: None,
            target_seconds: None,
            languages: vec![],
            phrase_chance: 0.0,
            breaking_score: DEFAULT_BREAKING_SCORE,
            relative_hours: when::DEFAULT_RELATIVE_HOURS,
            fallback: Default::default(),
            offline_reason: None,
            people: Default::default(),
            title: Default::default(),
        }
    }
}

impl Gen {
    /// The writing-time clock for when-words (local time zone).
    pub fn clock(&self, now: DateTime<Utc>) -> Clock {
        Clock::local(now, self.relative_hours)
    }

    /// Claude text, or the template when offline / on any failure (the reason goes to stderr
    /// and to [`Gen::take_fallback`]). With a `phrase` pick the text ends with that language's
    /// phrase (claude's own when it is usable, else the vetted one). Claude's text must contain
    /// every `required` string verbatim. Progress stages: prompt, claude, check.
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
        self.set_title(None);
        let template = |why: String| {
            self.set_title(None);
            crate::progress::stage("check", &format!("template words: {why}"));
            *self.fallback.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
            (vetted(fallback.clone()), Origin::Template)
        };
        if self.offline {
            let why = self
                .offline_reason
                .clone()
                .unwrap_or_else(|| "offline".into());
            return template(why);
        }
        crate::progress::stage(
            "prompt",
            &format!("{} words of prompt", prompt.split_whitespace().count()),
        );
        let mut prompt = prompt.to_string();
        if let Some(p) = &phrase {
            prompt.push_str(&lang::phrase_request(p));
        }
        let prompt = with_recent(&prompt, &self.recent);
        crate::progress::stage(
            "claude",
            &format!("asking claude (timeout {} s)", llm::TIMEOUT.as_secs()),
        );
        let reply = llm::ask_claude_cancellable(&prompt, llm::TIMEOUT, self.cancel.as_deref());
        if self.cancelled() {
            // The caller exits 2 before writing; the template is never used.
            return (fallback, Origin::Template);
        }
        match reply {
            Ok(raw) => {
                crate::progress::stage("check", "checking claude's words");
                let (words, title) = llm::split_reply(&raw);
                let (body, said) = lang::split_phrase(&words);
                if speak::meta_talk(&body) {
                    eprintln!("  claude refused or asked a question, using the template");
                    return template("unusable: claude refused or asked a question".into());
                }
                match speak::sanitize(&body, target_seconds) {
                    Some(t) if required.iter().all(|r| t.contains(r)) => {
                        *self.fallback.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        self.set_title(title.as_deref().and_then(crate::headline::clean));
                        match phrase {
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
                        }
                    }
                    Some(_) => {
                        eprintln!("  claude left out the fixed greetings, using the template");
                        template("unusable: claude left out the fixed greetings".into())
                    }
                    None => {
                        eprintln!(
                            "  claude reply unusable (empty or too long), using the template"
                        );
                        template("unusable: claude's reply was empty or too long".into())
                    }
                }
            }
            Err(e) => {
                eprintln!("  claude failed ({e:#}), using the template");
                template(crate::util::one_line(&format!("{e:#}")))
            }
        }
    }

    fn set_title(&self, t: Option<String>) {
        *self.title.lock().unwrap_or_else(|e| e.into_inner()) = t;
    }

    /// T3e: the script's `title`: claude's headline from the last [`Gen::text`] (cleaned, at
    /// most 60 characters), else `fallback` (the template headline from the facts), cleaned.
    pub fn headline(&self, fallback: &str) -> Option<String> {
        self.title
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .or_else(|| crate::headline::clean(fallback))
    }

    /// Why the last script's words are a template (`None`: claude wrote them). Clears it.
    pub fn take_fallback(&self) -> Option<String> {
        self.fallback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Whether a SIGTERM / SIGINT came in.
    pub fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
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

/// Routine and retro copy must not open like a bulletin: a leading "Flash!" (or "Flash:",
/// "Flash ...") is dropped and the next word capitalised.
pub fn no_flash(text: String) -> String {
    let t = text.trim_start();
    let Some(rest) = t
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("flash"))
        .map(|_| &t[5..])
    else {
        return text;
    };
    if rest.starts_with(|c: char| c.is_alphanumeric()) {
        return text; // "Flashing lights ..." is not the bulletin opener
    }
    let rest = rest.trim_start_matches(|c: char| "!:.,-—".contains(c) || c.is_whitespace());
    if rest.is_empty() {
        return text;
    }
    speak::capital(rest)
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

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Claude => "claude",
            Origin::Template => "template",
        }
    }
}

/// W1: the `sources[]` note that tells any reader where the words came from and, for a
/// template, why (script v1 `origin` says only claude / template; the reason has no field): `{"type":"station","title":"words: claude"}` or
/// `{"type":"station","title":"words: template (claude timed out after 90 s)"}`. It goes last,
/// so the player's title (the first source) is unchanged.
pub const WORDS_NOTE: &str = "words: ";

pub fn words_note(origin: Origin, fallback_reason: Option<&str>) -> String {
    match (origin, fallback_reason) {
        (Origin::Template, Some(r)) => format!("{WORDS_NOTE}template ({r})"),
        (o, _) => format!("{WORDS_NOTE}{}", o.as_str()),
    }
}

/// Set `origin` and add (or replace) the words note of [`words_note`].
pub fn label(s: &mut Script, origin: Origin, fallback_reason: Option<&str>) {
    s.origin = Some(origin.as_str().into());
    s.sources
        .retain(|x| !(x.kind == "station" && x.title.starts_with(WORDS_NOTE)));
    s.sources.push(Source {
        kind: "station".into(),
        title: words_note(origin, fallback_reason),
    });
}

/// Whether a script id is taken: a script in `out_dir`, or a segment / aired file in the spool
/// (`home`, and the `segments/` and `aired/` next to `out_dir`). The voice skips a script whose
/// segment exists, so reusing an id would leave the old audio on air.
pub fn id_taken(id: &str, out_dir: &Path, home: &Path) -> bool {
    let mut places = vec![out_dir.join(format!("{id}.script.json"))];
    let mut roots = vec![home.to_path_buf()];
    if let Some(parent) = out_dir.parent() {
        roots.push(parent.to_path_buf());
    }
    for r in roots {
        places.push(r.join("segments").join(format!("{id}.segment.json")));
        places.push(r.join("aired").join(format!("{id}.aired.json")));
    }
    places.iter().any(|p| p.exists())
}

/// W1: a fresh script id: `base` when it is free, else `base-<4 hex>` (from the clock and the
/// process id; tried until free). Pressing "g" twice gives two files, never an overwrite.
pub fn fresh_id(base: &str, out_dir: &Path, home: &Path) -> String {
    if !id_taken(base, out_dir, home) {
        return base.to_string();
    }
    use sha2::{Digest, Sha256};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for i in 0u32.. {
        let mut h = Sha256::new();
        h.update(format!("{base}\0{nanos}\0{}\0{i}", std::process::id()).as_bytes());
        let hex: String = h
            .finalize()
            .iter()
            .take(2)
            .map(|b| format!("{b:02x}"))
            .collect();
        let id = format!("{base}-{hex}");
        if !id_taken(&id, out_dir, home) {
            return id;
        }
    }
    unreachable!()
}

/// One written script, for the human summary and the `done` JSON line.
#[derive(Debug, Clone, Serialize)]
pub struct Made {
    pub path: PathBuf,
    pub id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    pub origin: &'static str,
    pub fallback_reason: Option<String>,
    pub words: usize,
    pub seconds: f64,
    pub target_seconds: f64,
    /// T3e: the headline (script `title`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// W1: write `s` under a fresh id ([`fresh_id`]) with its words note ([`label`]); never
/// overwrites. Exits 2 instead when a cancel came in.
pub fn write_fresh(
    out_dir: &Path,
    home: &Path,
    mut s: Script,
    origin: Origin,
    fallback_reason: Option<String>,
) -> Result<Made> {
    crate::progress::check_cancel();
    crate::progress::stage("write", &s.id);
    std::fs::create_dir_all(out_dir)?;
    s.id = fresh_id(&s.id, out_dir, home);
    label(&mut s, origin, fallback_reason.as_deref());
    let path = write_script(out_dir, &s)?;
    let words = s.text.split_whitespace().count();
    Ok(Made {
        path,
        id: s.id.clone(),
        kind: s.kind.clone(),
        routine: s.routine.clone(),
        origin: origin.as_str(),
        fallback_reason: if origin == Origin::Template {
            fallback_reason
        } else {
            None
        },
        words,
        seconds: ((words as f64 / WORDS_PER_SECOND) * 10.0).round() / 10.0,
        target_seconds: s.target_seconds,
        title: s.title.clone(),
    })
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
             itself is being built. End on a short hook like \"Stay tuned!\". {}",
            words_for(target),
            part.english(),
            crate::routine::NO_FLASH
        )
    } else {
        let names: Vec<&str> = g.languages.iter().map(|l| l.name()).collect();
        format!(
            "Write the opening station ident that starts a Samurai Radio news programme, about {} words \
             ({} seconds read aloud). Open in English (\"{}\" or similar). Then greet the team's {} \
             speakers with exactly these words, copied verbatim and in this order, nothing else in \
             those languages: {}. Then go on in English: say \"this is Samurai Radio\", and promise \
             the latest news from the Samurai workshop, where the station itself is being built. \
             End on a short hook like \"Stay tuned!\". {}",
            words_for(target),
            target,
            part.english(),
            speak::join_and(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
            greetings
                .iter()
                .map(|g| format!("\"{g}\""))
                .collect::<Vec<_>>()
                .join(" "),
            crate::routine::NO_FLASH,
        )
    };
    let (text, origin) = g.text(
        &prompt,
        target,
        lang::intro_template(&g.languages, part),
        None,
        &greetings,
    );
    let text = no_flash(text);
    let s = Script {
        v: 1,
        id: "station-intro".into(),
        kind: KIND_ROUTINE.into(),
        // Opens the programme: airs ahead of the news it introduces.
        priority: PRIORITY_INTRO,
        created_at: ts(now),
        expires_at: ts(now + Duration::days(365)),
        target_seconds: target,
        text,
        sources: vec![Source {
            kind: "station".into(),
            title: "Station ident".into(),
        }],
        routine: Some("intro".into()),
        covers: None,
        air_asap: false,
        origin: None,
        title: g.headline(match part {
            DayPart::Morning => "Good morning from Samurai Radio",
            DayPart::Afternoon => "Good afternoon from Samurai Radio",
            DayPart::Evening => "Good evening from Samurai Radio",
        }),
    };
    (s, origin)
}

/// The facts of one event for a prompt: what happened, then what changed (speakable names and
/// cleaned subjects only: no SHAs, no paths).
pub fn event_facts(e: &GitEvent) -> String {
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
    if hl.is_empty() {
        what
    } else {
        format!(
            "{what}\nWhat changed (commit subjects):\n- {}",
            hl.join("\n- ")
        )
    }
}

/// The prompt for one event's bulletin; `who`: the people's spoken names (T3d).
pub fn news_prompt(
    e: &GitEvent,
    target: f64,
    clock: &Clock,
    breaking: bool,
    who: &[String],
) -> String {
    let facts = with_people(&event_facts(e), who);
    format!(
        "Write a {kind} radio news bulletin of at most {words} words ({target} seconds read aloud) \
         about this event in the Samurai workshop's code repository (the workshop is where Samurai \
         Radio itself is being built by its players, voice and writer tracks).\n\
         Event: {facts}\n\
         {line}\n\
         {rule}\n\
         Open like a 1930s newsreader (\"Flash!\", \"This just in from the Samurai workshop\"), \
         turn one or two of the changes into plain words a listener understands, and close by \
         handing back to the music.",
        kind = if breaking {
            "breaking"
        } else {
            "short roundup"
        },
        words = words_for(target),
        line = clock.line(e.ts),
        rule = clock.rule(),
    )
}

/// The facts plus the people rule (T3d), when anyone is known.
pub fn with_people(facts: &str, who: &[String]) -> String {
    let rule = crate::people::prompt_rule(who);
    if rule.is_empty() {
        facts.to_string()
    } else {
        format!("{facts}\n{rule}")
    }
}

/// `breaking` when the event scores at least `breaking_score`, else `news`.
pub fn kind_for(e: &GitEvent, breaking_score: u32) -> &'static str {
    if e.score >= breaking_score {
        KIND_BREAKING
    } else {
        KIND_NEWS
    }
}

pub fn priority_of(kind: &str) -> u32 {
    if kind == KIND_BREAKING {
        PRIORITY_BREAKING
    } else {
        PRIORITY_NEWS
    }
}

pub fn news(g: &Gen, e: &GitEvent, now: DateTime<Utc>) -> (Script, Origin) {
    let kind = kind_for(e, g.breaking_score);
    let breaking = kind == KIND_BREAKING;
    let target = g
        .target_seconds
        .unwrap_or(if breaking { 18.0 } else { 20.0 });
    let clock = g.clock(now);
    let who = g.people.names(e);
    let (text, origin) = g.text(
        &news_prompt(e, target, &clock, breaking, &who),
        target,
        speak::template_news(e, &clock.say(e.ts), &who),
        g.phrase_for(&e.id),
        &[],
    );
    let s = Script {
        v: 1,
        id: e.id.clone(),
        kind: kind.into(),
        priority: priority_of(kind),
        created_at: ts(now),
        expires_at: ts(now + Duration::days(3)),
        target_seconds: target,
        text,
        sources: vec![Source {
            kind: "git".into(),
            title: e.title.clone(),
        }],
        routine: None,
        covers: None,
        air_asap: false,
        origin: None,
        title: g.headline(&crate::headline::for_event(e, &who)),
    };
    (s, origin)
}

/// Written script path, where its words came from, and why they are a template.
pub type Written = (PathBuf, Origin, Option<String>);

/// A script made but not written yet, its origin, and why its words are a template.
pub type Generated = (Script, Origin, Option<String>);

/// Read the repo and make up to `max` news scripts (events scoring under `min_score` are left
/// out). Returns (all ranked events, the scripts with origin and fallback reason). Writes
/// nothing: see [`write_fresh`].
pub fn git_news(
    g: &Gen,
    repo: &Path,
    since: DateTime<Utc>,
    max: usize,
    min_score: u32,
    now: DateTime<Utc>,
) -> Result<(Vec<GitEvent>, Vec<Generated>)> {
    let r = Repo::open(repo)?;
    let events = r.events(since, now)?;
    let mut made = Vec::new();
    for e in events.iter().filter(|e| e.score >= min_score).take(max) {
        let (s, origin) = news(g, e, now);
        if g.cancelled() {
            break;
        }
        made.push((s, origin, g.take_fallback()));
    }
    Ok((events, made))
}

/// One script for several small events (new branches, worktrees, commit batches): a `news` roundup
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
    let clock = g.clock(now);
    let facts = speak::roundup_facts(events, &clock, &g.people);
    let crew = g.people.crew(events);
    let crew_rule = crate::people::crew_rule(&crew);
    let prompt = format!(
        "Write a short radio news roundup of at most {words} words ({target} seconds read aloud) \
         covering these smaller happenings in the Samurai workshop's code repository (the workshop \
         is where Samurai Radio itself is being built by its player, voice and writer tracks):{facts}\n\
         {crew_rule}\n\
         {rule}\n\
         Open like a 1930s newsreader doing the roundup, give each line one brisk sentence in plain \
         words a listener understands, and close by handing back to the music.",
        words = words_for(target),
        rule = clock.rule(),
    );
    let id = format!("git-roundup-{hex}");
    let (text, origin) = g.text(
        &prompt,
        target,
        speak::template_roundup(events, &clock, &crew),
        g.phrase_for(&id),
        &[],
    );
    let s = Script {
        v: 1,
        id,
        kind: KIND_NEWS.into(),
        priority: PRIORITY_NEWS,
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
        routine: None,
        covers: None,
        air_asap: false,
        origin: None,
        title: g.headline(&crate::headline::for_roundup(
            "Workshop roundup",
            events,
            &crew,
        )),
    };
    (s, origin)
}

#[cfg(test)]
mod no_flash_tests {
    use super::no_flash;

    #[test]
    fn routine_copy_never_opens_with_flash() {
        assert_eq!(
            no_flash("Flash! ... and a good evening to you.".into()),
            "And a good evening to you."
        );
        assert_eq!(
            no_flash("FLASH: It's three o'clock.".into()),
            "It's three o'clock."
        );
        assert_eq!(
            no_flash("Flashing lights at the workshop.".into()),
            "Flashing lights at the workshop."
        );
        assert_eq!(no_flash("Good evening!".into()), "Good evening!");
    }
}
