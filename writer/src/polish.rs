//! T3c: `radio-writer polish`: the words backend (L4: the local model by default, else Claude)
//! rewrites a hand-written jingle draft in the station's house
//! style (the 1930s mid-Atlantic announcer, [`crate::llm::HOUSE_STYLE`]), keeping every fact,
//! name, number and link target, to fit the target length. For the player's "write a jingle"
//! editor (P3e): it prints `{"text", "notes", "seconds"}` and writes nothing.
//!
//! There is no template fallback: polishing without a model makes no sense. No model (local
//! missing, Claude missing or not signed in, failing, timed out) = [`PolishError::NoClaude`]
//! (exit 4); a reply that is not the asked JSON = [`PolishError::Malformed`] (exit 5).

use crate::lang::Lang;
use crate::llm;
use crate::speak::{self, WORDS_PER_SECOND};
use crate::when::Clock;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

/// Jingle kinds a draft can be for (script v1 `kind`).
pub const KINDS: [&str; 7] = [
    "routine",
    "news",
    "breaking",
    "retro",
    "roundup",
    "aside",
    "station_id",
];
/// Routines (script v1 `routine`).
pub const ROUTINES: [&str; 6] = [
    "intro",
    "closing",
    "station_id",
    "weather",
    "time_check",
    "reminder",
];

#[derive(Debug, Clone)]
pub struct Request {
    pub kind: String,
    pub routine: Option<String>,
    pub draft: String,
    /// The person's own wish ("make it funnier").
    pub instruction: Option<String>,
    pub target_seconds: f64,
    /// Team languages: phrases in them are kept and spelled right.
    pub languages: Vec<Lang>,
    /// The moment of polishing and the when-words rule ([`crate::when`]).
    pub clock: Clock,
    /// When the draft was written (an existing script's `created_at`), if known.
    pub written_at: Option<DateTime<Utc>>,
    /// W1: transcripts that aired lately (the `recent aired` rule of every command): their
    /// openings and sign-offs are not reused.
    pub recent: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Polished {
    pub text: String,
    pub notes: String,
    /// T3e: the headline for the player's title line (at most 60 characters): claude's, else
    /// the polished text's first sentence.
    pub title: String,
    /// Estimated read-aloud length of `text` (at [`WORDS_PER_SECOND`]).
    pub seconds: f64,
    /// Who polished it (`--json` done line's `origin`: claude, local-polish); not printed in the
    /// plain JSON.
    #[serde(skip)]
    pub origin: &'static str,
    /// L3: the local model that polished it (draft v1 `model`; the `--json` done line); `None`
    /// for claude.
    #[serde(skip)]
    pub model: Option<String>,
}

#[derive(Debug)]
pub enum PolishError {
    /// No usable Claude CLI (exit 4).
    NoClaude(String),
    /// Claude is there but reported an error, e.g. a rate limit (exit 4 too; code
    /// `rate_limited` or `claude_error`, W-2).
    Claude(llm::ClaudeReported),
    /// Claude answered, but not with the asked JSON (exit 5).
    Malformed(String),
}

impl PolishError {
    pub fn exit_code(&self) -> i32 {
        match self {
            PolishError::NoClaude(_) | PolishError::Claude(_) => 4,
            PolishError::Malformed(_) => 5,
        }
    }
}

impl std::fmt::Display for PolishError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PolishError::NoClaude(m) => write!(
                f,
                "polish needs a model (the local model or the Claude CLI): {m}"
            ),
            PolishError::Claude(e) => write!(f, "{e}"),
            PolishError::Malformed(m) => write!(f, "claude's reply is malformed: {m}"),
        }
    }
}

pub use crate::length::{default_target, estimate_seconds};

static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:https?://|www\.)\S+").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+(?:[.,:]\d+)*%?").unwrap());
/// A capitalised word (or run of them) that does not start a sentence: a name.
static NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[^.!?\s]\s+((?:\p{Lu}[\p{L}\d'-]*)(?:\s+\p{Lu}[\p{L}\d'-]*)*)").unwrap()
});
/// A run of words in a non-Latin script (the team's Russian).
static CYRILLIC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\p{Cyrillic}[\p{Cyrillic}\s,!?-]*\p{Cyrillic}[!?]?").unwrap());

/// The facts a polish must keep, in draft order: links, numbers, names, foreign phrases.
pub fn facts(draft: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        let s = s
            .trim()
            .trim_end_matches([',', '.', ';', ':', ')'])
            .to_string();
        if !s.is_empty() && !v.contains(&s) {
            v.push(s);
        }
    };
    let urls: Vec<&str> = URL.find_iter(draft).map(|m| m.as_str()).collect();
    for u in &urls {
        add(u);
    }
    let rest = URL.replace_all(draft, " ");
    for m in NUMBER.find_iter(&rest) {
        add(m.as_str());
    }
    for c in NAME.captures_iter(&rest) {
        let n = &c[1];
        if !["I", "I'm", "I'll", "OK"].contains(&n) {
            add(n);
        }
    }
    for m in CYRILLIC.find_iter(&rest) {
        add(m.as_str());
    }
    v
}

/// The system prompt: the house style, and the JSON reply.
pub fn system_prompt() -> String {
    format!(
        "{} You polish drafts that people on the team write by hand for the station. Reply with \
         ONLY a JSON object, no markdown fences, no prose around it.",
        llm::HOUSE_STYLE
    )
}

/// The prompt for one polish (the draft verbatim, the facts to keep, the length, the instruction).
pub fn prompt(r: &Request) -> String {
    let what = match (r.kind.as_str(), r.routine.as_deref()) {
        ("routine", Some(x)) => format!("a routine jingle ({})", x.replace('_', " ")),
        ("routine", None) => "a routine jingle (station furniture)".to_string(),
        ("breaking", _) => "a breaking news flash".to_string(),
        ("retro", _) => "a look back at a day or a week".to_string(),
        ("station_id", _) => "a station identification".to_string(),
        _ => "a news bulletin".to_string(),
    };
    let opening = match r.kind.as_str() {
        "breaking" => "It may open with \"Flash!\".",
        "news" | "roundup" | "aside" => "It may open like a 1930s newsreader (\"This just in\").",
        _ => crate::prompts::NO_FLASH,
    };
    let words = crate::length::words_for(r.target_seconds);
    let mut p = format!(
        "Polish this hand-written draft of {what} for Samurai Radio. Rewrite it in the station's \
         voice: {voice}. {opening}\n\
         Length: at most {words} words ({t} seconds read aloud at {wps} words per second); \
         shorten the draft if it is longer, do not pad it if it is shorter.\n\
         Keep every fact, name, number and link target of the draft; never add a fact, a name or \
         a number that is not in it.",
        voice = crate::prompts::POLISH_VOICE,
        t = r.target_seconds,
        wps = WORDS_PER_SECOND,
    );
    let f = facts(&r.draft);
    if !f.is_empty() {
        p.push_str(&format!(
            " These must all still be there, spelled the same (a number may be spelled out in \
             words, a link stays exactly as written): {}.",
            f.iter()
                .map(|x| format!("\"{x}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    p.push_str(&format!(
        "\nTime: it is now {}.",
        r.clock.stamp(r.clock.now)
    ));
    if let Some(w) = r.written_at {
        p.push_str(&format!(
            " The draft was written at {}: its time words were true then. The polished text is \
             read soon after now, so restate them as of now (\"just landed\" an hour ago is \
             now \"about an hour ago\").",
            r.clock.stamp(w)
        ));
    }
    p.push_str(&format!(
        " Keep every mention of WHEN something happened (\"twenty minutes ago\", \"at half past \
         nine this morning\", \"yesterday evening\"), pointing at the same moment; never invent \
         one. The station's rule for those words: {}",
        r.clock.rule()
    ));
    if !r.languages.is_empty() {
        let names: Vec<String> = r.languages.iter().map(|l| l.name().to_string()).collect();
        p.push_str(&format!(
            "\nThe team also speaks {}. Keep any phrase in those languages in that language (do \
             not translate it), spelled, accented and punctuated correctly: fix it if the draft got \
             it wrong.",
            speak::join_and(&names)
        ));
    }
    if let Some(i) = r
        .instruction
        .as_deref()
        .map(str::trim)
        .filter(|i| !i.is_empty())
    {
        p.push_str(&format!(
            "\nThe person who wrote it asks: \"{i}\". Follow that, as long as the facts stay."
        ));
    }
    if !r.recent.is_empty() {
        p.push_str(
            "\nThese bulletins aired just before; unless the draft itself says so, do not reuse their \
             openings, sign-offs or turns of phrase:",
        );
        for t in &r.recent {
            p.push_str(&format!(
                "\n- \"{}\"",
                crate::util::truncate(&crate::util::one_line(t), 400)
            ));
        }
    }
    p.push_str(&format!(
        "\n\nThe draft:\n<<<\n{}\n>>>\n\n\
         Reply with ONLY this JSON object: {{\"text\": \"<the polished words to read aloud: plain \
         sentences, no markdown, no emoji, no stage directions, '...' for a short pause, a blank \
         line for a longer one>\", \"title\": \"<a short headline for the station's display: at most \
         60 characters, plain text, no quotes, no emoji, newspaper-headline style in the station's \
         voice, e.g. Writer desk learns to put fresh news first; it may name a person the draft \
         credits>\", \"notes\": \"<one or two short sentences for the person: what you changed, and \
         anything you had to drop or could not do>\"}}",
        r.draft.trim()
    ));
    p
}

/// `{"text", "notes", "title"}` from Claude's reply (tolerates ```json fences and prose around
/// it). The title is optional (a reply without one still parses; see [`Polished::title`]).
pub fn parse_reply(raw: &str) -> Result<(String, String, Option<String>), PolishError> {
    let t = raw.trim();
    let (Some(a), Some(b)) = (t.find('{'), t.rfind('}')) else {
        return Err(PolishError::Malformed(format!(
            "no JSON object in {:?}",
            crate::util::truncate(&crate::util::one_line(t), 80)
        )));
    };
    if b < a {
        return Err(PolishError::Malformed("no JSON object".into()));
    }
    let v: serde_json::Value = serde_json::from_str(&t[a..=b])
        .map_err(|e| PolishError::Malformed(format!("not JSON ({e})")))?;
    let text = v["text"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PolishError::Malformed("no \"text\" in the reply".into()))?;
    let notes = v["notes"].as_str().unwrap_or("").trim().to_string();
    let title = v["title"].as_str().and_then(crate::headline::clean);
    Ok((text, notes, title))
}

/// The draft's names and links that the polished text lost (numbers may be spelled out).
pub fn lost(draft: &str, text: &str) -> Vec<String> {
    facts(draft)
        .into_iter()
        .filter(|f| !f.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .filter(|f| !text.contains(f.as_str()))
        .collect()
}

/// L3: the polished words as they air: numbers in words and single punctuation; the draft's
/// names and links (with any digits in them) stay as written.
pub fn aired(draft: &str, text: &str) -> String {
    let keep = kept(draft);
    let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
    crate::numbers::tidy_punct(&crate::numbers::spell_digits(text, &keep))
}

/// The draft's facts that keep their digits on air: names and links (not bare numbers).
pub fn kept(draft: &str) -> Vec<String> {
    facts(draft)
        .into_iter()
        .filter(|f| !f.starts_with(|c: char| c.is_ascii_digit()))
        .collect()
}

/// Polish with one model. A set `cancel` (SIGTERM) abandons the call at once (the Claude CLI's
/// process group is killed).
pub fn polish_with(
    m: &dyn llm::Llm,
    r: &Request,
    cancel: Option<&AtomicBool>,
) -> Result<Polished, PolishError> {
    let name = m.name();
    crate::progress::stage("prompt", "polish prompt");
    let p = prompt(r);
    crate::progress::stage(
        name,
        &format!("asking {name} (timeout {} s)", m.timeout().as_secs()),
    );
    let result = m
        .complete_as(llm::Reply::Polish, &system_prompt(), &p, cancel)
        .map_err(|e| {
            if let Some(c) = e.downcast_ref::<llm::ClaudeReported>() {
                return PolishError::Claude(c.clone());
            }
            match e.downcast_ref::<llm::BadReply>() {
                Some(llm::BadReply::NotJson { raw, .. }) => PolishError::Malformed(format!(
                    "claude output is not JSON: {:?}",
                    crate::util::truncate(&crate::util::one_line(raw), 80)
                )),
                Some(b @ llm::BadReply::NoResult) => PolishError::Malformed(b.to_string()),
                None => PolishError::NoClaude(format!("{e:#}")),
            }
        })?;
    crate::progress::stage("check", &format!("checking {name}'s reply"));
    let (text, mut notes, title) = parse_reply(&result)?;
    let text = aired(&r.draft, &text);
    let title = title
        .or_else(|| crate::headline::from_text(&text))
        .unwrap_or_else(|| "Samurai Radio".into());
    let gone = lost(&r.draft, &text);
    if !gone.is_empty() {
        if !notes.is_empty() {
            notes.push(' ');
        }
        notes.push_str(&format!(
            "Check: the draft's {} not in the text.",
            gone.iter()
                .map(|g| format!("\"{g}\""))
                .collect::<Vec<_>>()
                .join(", ")
                + if gone.len() == 1 { " is" } else { " are" }
        ));
    }
    Ok(Polished {
        seconds: estimate_seconds(&text),
        text,
        notes,
        title,
        origin: match m.origin() {
            llm::Origin::Local => "local-polish",
            o => o.as_str(),
        },
        model: m.origin().model(),
    })
}

/// Polish with the models of `[writer.llm]` in order (the next one when one fails); the last
/// error when all fail. No models: [`PolishError::NoClaude`].
pub fn polish(
    llms: &[std::sync::Arc<dyn llm::Llm>],
    r: &Request,
    cancel: Option<&AtomicBool>,
) -> Result<Polished, PolishError> {
    let mut last = PolishError::NoClaude("no model can run (see radio-writer doctor)".into());
    for m in llms {
        match polish_with(m.as_ref(), r, cancel) {
            Ok(p) => return Ok(p),
            Err(e) => last = e,
        }
        if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst)) {
            break;
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_are_links_numbers_names_and_foreign_phrases() {
        let f = facts(
            "Big news: the player now has 3 panels. Ask Anna Petrova at https://example.com/p3 \
             today ... Отличная работа, друзья! Version 0.4.1 is out.",
        );
        for want in [
            "https://example.com/p3",
            "3",
            "Anna Petrova",
            "Отличная работа, друзья!",
            "0.4.1",
        ] {
            assert!(f.contains(&want.to_string()), "{want} missing in {f:?}");
        }
        // A sentence opener is not a name.
        assert!(!f.contains(&"Big".to_string()) && !f.contains(&"Version".to_string()));
    }

    #[test]
    fn reply_parsing() {
        assert_eq!(
            parse_reply("```json\n{\"text\": \"Flash! Hello.\", \"notes\": \"shorter\"}\n```")
                .unwrap(),
            ("Flash! Hello.".into(), "shorter".into(), None)
        );
        assert_eq!(
            parse_reply("{\"text\": \"Hi.\", \"title\": \"\\\"Hi\\\" wins 🎉\"}")
                .unwrap()
                .2,
            Some("Hi wins".into())
        );
        assert_eq!(
            parse_reply("{\"text\": \"Hi there.\"}").unwrap().1,
            String::new()
        );
        assert!(matches!(
            parse_reply("Sure! Here it is: Flash!"),
            Err(PolishError::Malformed(_))
        ));
        assert!(matches!(
            parse_reply("{\"notes\": \"x\"}"),
            Err(PolishError::Malformed(_))
        ));
    }

    #[test]
    fn default_targets() {
        assert_eq!(default_target("news", None), 20.0);
        assert_eq!(default_target("breaking", None), 18.0);
        assert_eq!(default_target("routine", Some("station_id")), 6.0);
        assert_eq!(default_target("routine", Some("weather")), 20.0);
        assert_eq!(default_target("retro", None), 30.0);
        assert_eq!(estimate_seconds("one two three four five"), 2.0);
    }
}

#[cfg(test)]
mod backend_tests {
    use super::*;
    use crate::llm::{BadReply, Fake, Origin};

    fn req() -> Request {
        Request {
            kind: "news".into(),
            routine: None,
            draft: "Ivan shipped the player.".into(),
            instruction: None,
            target_seconds: 20.0,
            languages: vec![],
            clock: crate::when::Clock::local(chrono::Utc::now(), 6.0),
            written_at: None,
            recent: vec![],
        }
    }

    #[test]
    fn polish_through_the_seam() {
        let f = Fake::always(r#"{"text": "Flash! Ivan shipped the player.", "notes": "brisker"}"#);
        let p = polish_with(&f, &req(), None).unwrap();
        assert_eq!(p.text, "Flash! Ivan shipped the player.");
        assert_eq!(p.origin, "claude");
        assert_eq!(f.prompts()[0].system, system_prompt());
        let local =
            Fake::always(r#"{"text": "Ivan shipped the player."}"#).named("local", Origin::Local);
        assert_eq!(
            polish_with(&local, &req(), None).unwrap().origin,
            "local-polish"
        );
    }

    #[test]
    fn errors_keep_their_exit_codes() {
        struct Bad(BadReply);
        impl crate::llm::Llm for Bad {
            fn name(&self) -> &str {
                "claude"
            }
            fn origin(&self) -> Origin {
                Origin::Claude
            }
            fn timeout(&self) -> std::time::Duration {
                crate::llm::TIMEOUT
            }
            fn complete(&self, _: &str, _: &str, _: Option<&AtomicBool>) -> anyhow::Result<String> {
                Err(self.0.clone().into())
            }
        }
        let e = polish_with(
            &Bad(BadReply::NotJson {
                error: "x".into(),
                raw: "oops".into(),
            }),
            &req(),
            None,
        )
        .unwrap_err();
        assert_eq!(e.exit_code(), 5);
        assert_eq!(
            e.to_string(),
            "claude's reply is malformed: claude output is not JSON: \"oops\""
        );
        let e = polish_with(&Bad(BadReply::NoResult), &req(), None).unwrap_err();
        assert_eq!(e.exit_code(), 5);
        let e = polish_with(&Fake::new(vec![Err("gone".into())]), &req(), None).unwrap_err();
        assert!(matches!(e, PolishError::NoClaude(_)), "{e}");
        assert!(matches!(
            polish(&[], &req(), None),
            Err(PolishError::NoClaude(_))
        ));
        assert!(matches!(
            polish_with(&Fake::always("Sure thing!"), &req(), None),
            Err(PolishError::Malformed(_))
        ));
    }
}
