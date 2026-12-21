//! T2a: `intro` and `git-news` -> script.v1 files (contracts/script.v1.schema.json).
//! T3: jingle kinds. Git news is `news` (priority 50), or `breaking` (priority 90) when the
//! event scores at least `breaking_score`; the intro is `routine` / `routine: intro`.

use crate::gitlog::{GitEvent, GitKind, Repo};
use crate::lang::{self, DayPart, Lang, Pick};
use crate::llm;
use crate::speak;
use crate::when::{self, Clock};
use anyhow::Result;
use chrono::{DateTime, Duration, Local, Timelike, Utc};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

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

pub(crate) use crate::length::words_for;
/// Where the words came from (script v1 `origin`).
pub use crate::llm::Origin;
pub(crate) use crate::script::ts;
/// The script builder and writer live in [`crate::script`].
pub use crate::script::{
    Covers, Made, Script, Source, WORDS_NOTE, fresh_id, id_taken, label, words_note, write_fresh,
    write_script,
};

/// The words of one [`Gen::text`] call: what to read, who wrote them, their headline, and why
/// they are a template when they are one.
#[derive(Debug, Clone, PartialEq)]
pub struct Words {
    pub text: String,
    pub origin: Origin,
    /// T3e: the model's headline (cleaned, at most 60 characters); `None` for template words or
    /// a reply without one.
    pub title: Option<String>,
    /// W1: why the words are a template (`None`: a model wrote them).
    pub fallback: Option<String>,
}

impl Words {
    /// T3e: the script's `title`: the model's headline, else `fallback` (the template headline
    /// from the facts), cleaned.
    pub fn headline(&self, fallback: &str) -> Option<String> {
        self.title
            .clone()
            .or_else(|| crate::headline::clean(fallback))
    }

    pub fn byline(&self) -> Byline {
        Byline {
            origin: self.origin,
            fallback: self.fallback.clone(),
        }
    }
}

/// Who wrote a script's words and, for a template, why: what a generator returns beside its
/// script (the `origin` field and the words note of [`label`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Byline {
    pub origin: Origin,
    pub fallback: Option<String>,
}

impl PartialEq<Origin> for Byline {
    fn eq(&self, o: &Origin) -> bool {
        self.origin == *o
    }
}

pub struct Gen {
    /// Templates only (with [`Gen::offline_reason`]); else the words come from [`Gen::llms`].
    pub offline: bool,
    /// R3: the models to ask, in order: the next one after an error or an unusable reply, the
    /// template after the last ([`crate::llm::chain`]). Empty = templates.
    pub llms: crate::llm::Chain,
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
    /// W1: why the words are templates before any call ("offline" for --offline,
    /// "use_claude = false"); `None` = "offline".
    pub offline_reason: Option<String>,
    /// T3d: who did it, as speakable names (`[writer.people]` applied; `gh` for PR authors only
    /// when online).
    pub people: crate::people::Namer,
    /// Cast (docs/cast-design.md): the persona and rundown blocks put before every prompt.
    pub preamble: Option<String>,
    /// Cast: this jingle is a duet; [`Gen::text`] asks for lines and keeps them in
    /// [`Gen::lines_out`] (the returned text is the lines joined).
    pub duet: Option<crate::duet::Duet>,
    /// The lines of the last duet [`Gen::text`] wrote.
    pub lines_out: std::sync::Mutex<Option<Vec<crate::duet::Line>>>,
    /// Breaking news only from the focus repo ([`crate::focus`]): a story of any other repo
    /// that would be breaking is regular news; a focus one is breaking AND `air_asap`. `None` =
    /// no gate (the score alone decides, nothing is air_asap): one-off tools and tests.
    pub focus: Option<std::sync::Arc<crate::focus::Focus>>,
}

/// Offline: template words, no model, nothing called out.
impl Default for Gen {
    fn default() -> Self {
        Gen {
            offline: true,
            llms: vec![],
            recent: vec![],
            cancel: None,
            target_seconds: None,
            languages: vec![],
            phrase_chance: 0.0,
            breaking_score: DEFAULT_BREAKING_SCORE,
            relative_hours: when::DEFAULT_RELATIVE_HOURS,
            offline_reason: None,
            people: Default::default(),
            preamble: None,
            duet: None,
            lines_out: Default::default(),
            focus: None,
        }
    }
}

impl Gen {
    /// R5: the one way to build a generator: the `[writer]` settings applied. `offline`
    /// (--offline): templates and no `gh`; otherwise templates only when the settings say so
    /// ([`WatchSettings::template_reason`](crate::settings::WatchSettings::template_reason)).
    /// The caller sets what is its own: recent transcripts, the cancel flag, the length.
    pub fn from_settings(s: &crate::settings::WatchSettings, offline: bool) -> Gen {
        let offline_reason = if offline {
            Some("offline".to_string())
        } else {
            s.template_reason()
        };
        let offline = offline_reason.is_some();
        let llms = if offline { vec![] } else { s.llms() };
        // L4: no model can run here (the local model missing, no signed-in Claude): the
        // templates, labelled with the fallback line rather than "offline".
        let offline_reason = offline_reason.or_else(|| {
            llms.is_empty().then(|| {
                crate::llm::avail::last_note().unwrap_or_else(|| "no model can run".into())
            })
        });
        Gen {
            offline,
            llms,
            offline_reason,
            recent: vec![],
            cancel: None,
            target_seconds: None,
            languages: s.languages.clone(),
            phrase_chance: s.phrase_chance,
            breaking_score: s.breaking_score,
            relative_hours: s.relative_hours,
            people: crate::people::Namer::new(s.people.clone(), !offline),
            preamble: None,
            duet: None,
            lines_out: Default::default(),
            focus: None,
        }
    }

    /// The writing-time clock for when-words (local time zone).
    pub fn clock(&self, now: DateTime<Utc>) -> Clock {
        Clock::local(now, self.relative_hours)
    }

    /// A model's words, or the template when offline / when every model fails (the reason goes
    /// to stderr and to [`Words::fallback`]). With a `phrase` pick the text ends with that
    /// language's phrase (the model's own when it is usable, else the vetted one). The model's
    /// text must contain every `required` string verbatim. Progress stages: prompt, <model
    /// name> ("claude"), check.
    pub(crate) fn text(
        &self,
        prompt: &str,
        target_seconds: f64,
        fallback: String,
        phrase: Option<Pick>,
        required: &[&str],
    ) -> Words {
        if let Some(d) = &self.duet {
            return self.duet_text(d, prompt, target_seconds, fallback, required);
        }
        let template = |why: String| {
            crate::progress::stage("check", &format!("template words: {why}"));
            Words {
                text: match phrase {
                    Some(p) => lang::with_phrase(&fallback, p.phrase),
                    None => fallback.clone(),
                },
                origin: Origin::Template,
                title: None,
                fallback: Some(why),
            }
        };
        if self.offline || self.llms.is_empty() {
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
        let mut prompt = match &self.preamble {
            Some(pre) => format!("{}\n\n{prompt}", pre.trim_end()),
            None => prompt.to_string(),
        };
        if let Some(p) = &phrase {
            prompt.push_str(&lang::phrase_request(p));
        }
        let prompt = crate::prompts::with_recent(&prompt, &self.recent);
        let mut why: Vec<String> = vec![];
        for m in &self.llms {
            let name = m.name();
            crate::progress::stage(
                name,
                &format!("asking {name} (timeout {} s)", m.timeout().as_secs()),
            );
            let reply = m.complete_as(
                reply_shape(phrase),
                llm::SYSTEM_PROMPT,
                &prompt,
                self.cancel.as_deref(),
            );
            if self.cancelled() {
                // The caller exits 2 before writing; the template is never used.
                return Words {
                    text: fallback,
                    origin: Origin::Template,
                    title: None,
                    fallback: None,
                };
            }
            match reply.map_err(|e| {
                eprintln!("  {name} failed ({e:#}), using the template");
                crate::util::one_line(&format!("{e:#}"))
            }) {
                Ok(raw) => match self.check(&raw, m.as_ref(), target_seconds, phrase, required) {
                    Ok(w) => return w,
                    Err(e) => why.push(e),
                },
                Err(e) => why.push(e),
            }
        }
        template(why.join("; "))
    }

    /// Cast: a duet's words: the model's lines (JSON, checked; one retry), else the template's
    /// two lines. The lines go to [`Gen::lines_out`]; the text is them joined.
    fn duet_text(
        &self,
        d: &crate::duet::Duet,
        prompt: &str,
        target_seconds: f64,
        fallback: String,
        required: &[&str],
    ) -> Words {
        use crate::duet;
        let keep = |lines: Vec<duet::Line>, origin: Origin, title, why| {
            let text = duet::joined(&lines);
            *self.lines_out.lock().unwrap_or_else(|e| e.into_inner()) = Some(lines);
            Words {
                text,
                origin,
                title,
                fallback: why,
            }
        };
        let template = |why: String| {
            crate::progress::stage("check", &format!("template duet: {why}"));
            keep(d.template(&fallback), Origin::Template, None, Some(why))
        };
        if self.offline || self.llms.is_empty() {
            return template(
                self.offline_reason
                    .clone()
                    .unwrap_or_else(|| "offline".into()),
            );
        }
        let mut p = match &self.preamble {
            Some(pre) => format!("{}\n\n{prompt}", pre.trim_end()),
            None => prompt.to_string(),
        };
        p.push_str(&d.request(required));
        let p = crate::prompts::with_recent(&p, &self.recent);
        let mut why = vec![];
        // One retry: the first model twice when it is the only one, else the next one.
        for attempt in 0..2 {
            let m = &self.llms[attempt.min(self.llms.len() - 1)];
            let name = m.name();
            crate::progress::stage(name, &format!("asking {name} for a duet"));
            let reply = m.complete_as(
                llm::Reply::Lines,
                duet::SYSTEM_PROMPT,
                &p,
                self.cancel.as_deref(),
            );
            if self.cancelled() {
                return Words {
                    text: fallback,
                    origin: Origin::Template,
                    title: None,
                    fallback: None,
                };
            }
            match reply {
                Ok(raw) => match duet::check(&raw, d, target_seconds, required) {
                    Ok((lines, title)) => return keep(lines, m.origin(), title, None),
                    Err(e) => {
                        eprintln!("  {name}'s duet unusable: {e}");
                        why.push(format!("{name}: {e}"));
                    }
                },
                Err(e) => {
                    eprintln!("  {name} failed ({e:#}), duet template next");
                    why.push(crate::util::one_line(&format!("{e:#}")));
                }
            }
        }
        template(why.join("; "))
    }

    /// One model's reply as words, or why it is unusable.
    fn check(
        &self,
        raw: &str,
        m: &dyn llm::Llm,
        target_seconds: f64,
        phrase: Option<Pick>,
        required: &[&str],
    ) -> Result<Words, String> {
        let name = m.name();
        crate::progress::stage("check", &format!("checking {name}'s words"));
        let j = judge(raw, target_seconds, phrase, required);
        let text = match j.words {
            Ok(t) => t,
            Err(u) => {
                eprintln!("  {}", u.log(name));
                return Err(u.reason(name));
            }
        };
        if let (Some(p), Some(false)) = (phrase, j.phrase_ok) {
            eprintln!(
                "  {name}'s {} phrase unusable ({:?}), using a vetted one",
                p.lang.code(),
                j.said.unwrap_or_default()
            );
        }
        Ok(Words {
            text,
            origin: m.origin(),
            title: j.title,
            fallback: None,
        })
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

/// The reply shape [`Gen::text`] asks for: with a phrase, its own field for constrained models.
pub fn reply_shape(phrase: Option<Pick>) -> llm::Reply {
    if phrase.is_some() {
        llm::Reply::WordsPhrase
    } else {
        llm::Reply::Words
    }
}

/// Why a model's reply cannot air (the template airs instead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// It refused or asked a question ([`speak::meta_talk`]).
    MetaTalk,
    /// Empty or too long after [`speak::sanitize`].
    EmptyOrLong,
    /// A required string (a greeting, the time, a name) is missing.
    Required,
}

impl Unusable {
    /// The short label (`eval`).
    pub fn label(self) -> &'static str {
        match self {
            Unusable::MetaTalk => "meta_talk",
            Unusable::EmptyOrLong => "sanitize",
            Unusable::Required => "required",
        }
    }

    /// The reason recorded as the script's fallback reason.
    pub fn reason(self, name: &str) -> String {
        match self {
            Unusable::MetaTalk => format!("unusable: {name} refused or asked a question"),
            Unusable::EmptyOrLong => format!("unusable: {name}'s reply was empty or too long"),
            Unusable::Required => format!("unusable: {name} left out the fixed greetings"),
        }
    }

    /// The stderr line.
    fn log(self, name: &str) -> String {
        match self {
            Unusable::MetaTalk => format!("{name} refused or asked a question, using the template"),
            Unusable::EmptyOrLong => {
                format!("{name} reply unusable (empty or too long), using the template")
            }
            Unusable::Required => {
                format!("{name} left out the fixed greetings, using the template")
            }
        }
    }
}

/// A model's reply judged by the station's checks: what [`Gen::text`] airs, and the auto rubric
/// of `radio-writer eval` (the same checks, so the eval measures what airs).
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    /// The words to air (with the phrase when one was asked), or why the template airs.
    pub words: Result<String, Unusable>,
    /// The model's headline, cleaned ([`crate::headline::clean`]); `None`: none usable.
    pub title: Option<String>,
    /// The model's headline as written.
    pub raw_title: Option<String>,
    /// With a phrase asked: whether the model's own phrase was usable (else a vetted one airs).
    pub phrase_ok: Option<bool>,
    /// The model's phrase as written.
    pub said: Option<String>,
}

/// Judge one model reply: split the JSON and the phrase line, refuse meta talk, sanitize to the
/// length, check the required strings, say numbers in words and tidy doubled punctuation (L3),
/// clean the headline, and check the phrase.
pub fn judge(raw: &str, target_seconds: f64, phrase: Option<Pick>, required: &[&str]) -> Judged {
    let (words, raw_title) = llm::split_reply(raw);
    let (body, said) = lang::split_phrase(&words);
    let title = raw_title.as_deref().and_then(crate::headline::clean);
    let mut j = Judged {
        words: Err(Unusable::MetaTalk),
        title,
        raw_title,
        phrase_ok: None,
        said: said.clone(),
    };
    if speak::meta_talk(&body) {
        return j;
    }
    let t = match speak::sanitize(&body, target_seconds) {
        // L3: numbers in words and single punctuation, whoever wrote it (the required strings
        // stay as they are).
        Some(t) if required.iter().all(|r| t.contains(r)) => {
            crate::numbers::tidy_punct(&crate::numbers::spell_digits(&t, required))
        }
        Some(_) => {
            j.words = Err(Unusable::Required);
            return j;
        }
        None => {
            j.words = Err(Unusable::EmptyOrLong);
            return j;
        }
    };
    j.words = Ok(match phrase {
        Some(p) => match said.as_deref().and_then(|x| lang::clean_phrase(p.lang, x)) {
            Some(own) => {
                j.phrase_ok = Some(true);
                lang::with_phrase(&t, &own)
            }
            None => {
                j.phrase_ok = Some(false);
                lang::with_phrase(&t, p.phrase)
            }
        },
        None => t,
    });
    j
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

pub fn intro(g: &Gen, now: DateTime<Utc>) -> (Script, Byline) {
    intro_at(g, now, DayPart::of_hour(now.with_timezone(&Local).hour()))
}

/// The intro for a given part of the day (greetings follow the local time).
pub fn intro_at(g: &Gen, now: DateTime<Utc>, part: DayPart) -> (Script, Byline) {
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
            crate::prompts::NO_FLASH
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
            crate::prompts::NO_FLASH,
        )
    };
    let w = g.text(
        &prompt,
        target,
        lang::intro_template(&g.languages, part),
        None,
        &greetings,
    );
    let text = no_flash(w.text.clone());
    let s = Script::new(
        "station-intro",
        KIND_ROUTINE,
        // Opens the programme: airs ahead of the news it introduces.
        PRIORITY_INTRO,
        now,
        Duration::days(365),
        target,
        text,
        vec![Source::new("station", "Station ident")],
    )
    .routine("intro")
    .title(w.headline(match part {
        DayPart::Morning => "Good morning from Samurai Radio",
        DayPart::Afternoon => "Good afternoon from Samurai Radio",
        DayPart::Evening => "Good evening from Samurai Radio",
    }));
    (s, w.byline())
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

pub use crate::prompts::{news_prompt, with_people};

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

/// The kind of a git story under the focus gate: `breaking` only for a merge or tag of the
/// focus repo (when the score says breaking); else `news`, with the downgrade note when the score
/// said breaking.
pub fn gated_kind(g: &Gen, e: &GitEvent) -> (&'static str, Option<String>) {
    let kind = kind_for(e, g.breaking_score);
    let Some(f) = &g.focus else {
        return (kind, None);
    };
    if kind != KIND_BREAKING {
        return (kind, None);
    }
    let qualifies = matches!(e.kind, GitKind::Merge | GitKind::Tag);
    let from_focus = e.repo.as_deref().is_some_and(|c| f.allows_common(c));
    if qualifies && from_focus {
        return (KIND_BREAKING, None);
    }
    let what = e
        .repo
        .as_deref()
        .and_then(|c| f.repo_of_common(c))
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "this repo".into());
    let note = if from_focus {
        format!(
            "regular news, not breaking: only merges and tags of {what} break in ({})",
            f.line()
        )
    } else {
        f.downgrade_note(&what)
    };
    (KIND_NEWS, Some(note))
}

/// The inbox item id of a merge or tag (`git:<label>:sha:<7>`, `git:<label>:tag:<name>`), so
/// the news slots do not repeat a story that broke in.
pub fn item_id(g: &Gen, e: &GitEvent) -> Option<String> {
    let f = g.focus.as_ref()?;
    let label = &f.repo_of_common(e.repo.as_deref()?)?.label;
    match e.kind {
        GitKind::Merge => Some(format!(
            "git:{label}:sha:{}",
            crate::sources::short(e.sha.as_deref()?)
        )),
        GitKind::Tag => Some(format!("git:{label}:tag:{}", e.subject)),
        _ => None,
    }
}

pub fn news(g: &Gen, e: &GitEvent, now: DateTime<Utc>) -> (Script, Byline) {
    let (kind, downgraded) = gated_kind(g, e);
    let breaking = kind == KIND_BREAKING;
    let target = g
        .target_seconds
        .unwrap_or_else(|| crate::length::default_target(kind, None));
    let clock = g.clock(now);
    let who = g.people.names(e);
    let w = g.text(
        &news_prompt(e, target, &clock, breaking, &who),
        target,
        speak::template_news(e, &clock.say(e.ts), &who),
        g.phrase_for(&e.id),
        &[],
    );
    let s = Script::new(
        e.id.clone(),
        kind,
        priority_of(kind),
        now,
        Duration::days(3),
        target,
        w.text.clone(),
        vec![Source::new("git", e.title.clone())],
    )
    .title(w.headline(&crate::headline::for_event(e, &who)));
    let mut s = s;
    if breaking && g.focus.is_some() {
        // From the focus repo: it breaks in at once; its inbox item leaves the news slots' pool.
        s = s.air_asap(true);
        if let Some(id) = item_id(g, e) {
            s.sources[0].id = Some(id);
        }
    }
    if let Some(n) = downgraded {
        s.sources.push(Source::new("station", n));
    }
    (s, w.byline())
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
        let (s, b) = news(g, e, now);
        if g.cancelled() {
            break;
        }
        made.push((s, b.origin, b.fallback));
    }
    Ok((events, made))
}

/// One script for several small events (new branches, worktrees, commit batches): a `news` roundup
/// whose id is derived from the member ids, so the same batch always gets the same id.
pub fn roundup(g: &Gen, events: &[GitEvent], now: DateTime<Utc>) -> (Script, Byline) {
    use sha2::{Digest, Sha256};
    if events.len() == 1 {
        return news(g, &events[0], now);
    }
    let base = g.target_seconds.unwrap_or(crate::length::BREAKING_SECONDS);
    let target = crate::length::roundup(base, 5.0, speak::by_subject(events).len());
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
    let prompt = crate::prompts::roundup_prompt(&facts, &crew, target, &clock);
    let id = format!("git-roundup-{hex}");
    let w = g.text(
        &prompt,
        target,
        speak::template_roundup(events, &clock, &crew),
        g.phrase_for(&id),
        &[],
    );
    let s = Script::new(
        id,
        KIND_NEWS,
        PRIORITY_NEWS,
        now,
        Duration::days(3),
        target,
        w.text.clone(),
        events
            .iter()
            .map(|e| Source::new("git", e.title.clone()))
            .collect(),
    )
    .title(w.headline(&crate::headline::for_roundup(
        "Workshop roundup",
        events,
        &crew,
    )));
    (s, w.byline())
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

#[cfg(test)]
mod words_tests {
    use super::*;
    use crate::llm::{Fake, Llm};

    fn gen_with(llms: Vec<Arc<dyn Llm>>) -> Gen {
        Gen {
            offline: false,
            llms,
            ..Default::default()
        }
    }

    const REPLY: &str = r#"{"text": "Flash! The writer track landed. Back to the music!", "title": "Writer lands"}"#;

    /// Cast: the persona preamble reaches every backend (claude and the local model alike),
    /// and a duet asks for lines from either and keeps them.
    #[test]
    fn cast_preamble_and_duet_reach_claude_and_local() {
        let st = crate::cast::Station::default();
        let duet = crate::duet::Duet {
            lead: st.speakers[1].clone(),
            cohost: st.speakers[0].clone(),
            occasion: "retro".into(),
            langs: vec![],
        };
        for origin in [Origin::Claude, Origin::Local] {
            let fake = Arc::new(Fake::always(REPLY).named("m", origin));
            let mut g = gen_with(vec![fake.clone()]);
            g.preamble = Some("You are writing for KAEDE YUGURE, a female announcer.".into());
            let w = g.text("Write it.", 20.0, "Template.".into(), None, &[]);
            assert_eq!(w.origin, origin);
            let p = &fake.prompts()[0].prompt;
            assert!(p.starts_with("You are writing for KAEDE YUGURE"), "{p}");
            assert!(p.contains("Write it."), "{p}");
            // A duet: the lines JSON, Kaede first.
            let lines = r#"{"lines": [{"speaker": "kaede", "text": "Twelve merges this week, Kenta."},
                {"speaker": "kenta", "text": "And not one red build, Kaede!"}], "title": "A fine week"}"#;
            let fake = Arc::new(Fake::always(lines).named("m", origin));
            let mut g = gen_with(vec![fake.clone()]);
            g.duet = Some(duet.clone());
            let w = g.text(
                "Write the retro.",
                30.0,
                "Twelve merges. No red builds.".into(),
                None,
                &[],
            );
            assert_eq!(w.origin, origin);
            assert_eq!(
                w.text,
                "Twelve merges this week, Kenta.\n\nAnd not one red build, Kaede!"
            );
            let kept = g.lines_out.lock().unwrap().clone().unwrap();
            assert_eq!(kept[0].speaker, "kaede");
            assert!(fake.prompts()[0].system.contains("\"lines\""));
            assert!(fake.prompts()[0].prompt.contains("TWO-VOICE"));
        }
    }

    #[test]
    fn default_gen_is_offline_and_asks_nobody() {
        let fake = Arc::new(Fake::always(REPLY));
        let g = Gen {
            llms: vec![fake.clone()],
            ..Default::default()
        };
        let w = g.text("p", 20.0, "Template words.".into(), None, &[]);
        assert_eq!(
            w,
            Words {
                text: "Template words.".into(),
                origin: Origin::Template,
                title: None,
                fallback: Some("offline".into()),
            }
        );
        assert!(fake.prompts().is_empty());
        assert_eq!(w.headline("From the facts"), Some("From the facts".into()));
    }

    #[test]
    fn a_model_reply_gives_words_and_headline() {
        let fake = Arc::new(Fake::always(REPLY));
        let g = gen_with(vec![fake.clone()]);
        let w = g.text("Write it.", 20.0, "Template.".into(), None, &[]);
        assert_eq!(w.text, "Flash! The writer track landed. Back to the music!");
        assert_eq!((w.origin, w.fallback.as_deref()), (Origin::Claude, None));
        assert_eq!(w.headline("ignored"), Some("Writer lands".into()));
        assert_eq!(w.byline(), Origin::Claude);
        let asked = fake.prompts();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].system, llm::SYSTEM_PROMPT);
        assert_eq!(asked[0].prompt, "Write it.");
    }

    #[test]
    fn the_next_backend_then_the_template() {
        let local =
            Arc::new(Fake::new(vec![Err("not built".into())]).named("local", Origin::Local));
        let claude = Arc::new(Fake::always(REPLY));
        let g = gen_with(vec![local.clone(), claude.clone()]);
        let w = g.text("p", 20.0, "Template.".into(), None, &[]);
        assert_eq!((w.origin, w.fallback), (Origin::Claude, None));
        assert_eq!((local.prompts().len(), claude.prompts().len()), (1, 1));

        // Both fail (one errors, one refuses): the template, with both reasons.
        let refuses = Arc::new(Fake::always("I'm sorry, could you clarify the facts?"));
        let g = gen_with(vec![local, refuses]);
        let w = g.text("p", 20.0, "Template.".into(), None, &[]);
        assert_eq!((w.origin, w.text.as_str()), (Origin::Template, "Template."));
        assert_eq!(
            w.fallback.as_deref(),
            Some("not built; unusable: claude refused or asked a question")
        );
        assert_eq!(w.title, None);
    }

    #[test]
    fn a_local_reply_is_labelled_local() {
        let local = Arc::new(Fake::always(REPLY).named("local", Origin::Local));
        let w = gen_with(vec![local]).text("p", 20.0, "T.".into(), None, &[]);
        assert_eq!(w.origin, Origin::Local);
        assert_eq!(words_note(w.origin, None), "words: local");
    }
}

#[cfg(test)]
mod judge_tests {
    use super::*;

    /// L3: a model's digits are read out in words and doubled punctuation is made single, while
    /// a required string keeps its digits.
    #[test]
    fn numbers_in_words_and_single_punctuation() {
        let raw = r#"{"text": "Flash! Version 0.3.1 of the writer landed at 7:30 for Room 101, with 3 fixes!. Back to the music!!", "title": "Writer 0.3.1"}"#;
        let j = judge(raw, 20.0, None, &["Room 101"]);
        let w = j.words.unwrap();
        assert_eq!(
            w,
            "Flash! Version zero point three point one of the writer landed at seven thirty for Room 101, with three fixes! Back to the music!"
        );
        assert!(!crate::numbers::has_digits(&w, &["Room 101"]));
    }
}
