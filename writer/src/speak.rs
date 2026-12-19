//! Turning git facts into words a 1930s newsreader can say: speakable names, clean commit
//! subjects, deterministic bulletin templates, and a sanitizer for LLM output.

use crate::gitlog::{GitEvent, GitKind};
use regex::Regex;
use std::sync::LazyLock;

/// Words per second for a measured announcer read (used to size text to `target_seconds`).
pub use crate::length::WORDS_PER_SECOND;

static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b[0-9a-f]{7,40}\b").unwrap());
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bhttps?://\S+").unwrap());
static PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][\w\-]*( [A-Z]\d+)?(\([^)]*\))?!?:\s+").unwrap());
static ISSUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(?#\d+\)?").unwrap());
/// A leading `[owner/repo#123]` (or any `[tag]`) and `owner/repo#123` refs (W-7).
static REF_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[[^\]]*\]\s*|\b[\w.-]+/[\w.-]+#\d+\b").unwrap());
static BORING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(checkpoint|report|clippy|cleanups?|fmt|format|typo|lint|bump|wip|readme|docs?)\b",
    )
    .unwrap()
});
static PARENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^)]*\)").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+").unwrap());

/// `track/player` -> "the player track", `feature/live-seek` -> "the live seek feature",
/// `fix/x` -> "the x fix", `master` -> "the master line", anything else -> "the x branch".
pub fn speak_branch(b: &str) -> String {
    let words = |s: &str| {
        s.replace(['-', '_', '.', '/'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    if matches!(b, "master" | "main" | "trunk") {
        return format!("the {b} line");
    }
    match b.split_once('/') {
        Some(("track", rest)) => format!("the {} track", words(rest)),
        Some(("feature" | "feat", rest)) => format!("the {} feature", words(rest)),
        Some(("fix" | "bugfix" | "hotfix", rest)) => format!("the {} fix", words(rest)),
        Some(("release", rest)) => format!("release {}", speak_version(rest)),
        _ if b.starts_with("a ") => b.to_string(),
        _ => format!("the {} branch", words(b)),
    }
}

/// `v1.2.0` -> "version 1 point 2 point 0".
pub fn speak_version(t: &str) -> String {
    let core = t
        .strip_prefix('v')
        .or_else(|| t.strip_prefix('V'))
        .unwrap_or(t);
    if !core.is_empty() && core.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return format!(
            "version {}",
            core.split('.').collect::<Vec<_>>().join(" point ")
        );
    }
    t.replace(['-', '_', '/'], " ")
}

/// Commit subject -> short spoken phrase: no "scope:" prefix, SHAs, URLs, issue refs or markup.
pub fn clean_subject(s: &str) -> String {
    let s = REF_TAG.replace_all(s.trim(), "");
    let s = PREFIX.replace(s.trim(), "");
    let s = URL.replace_all(&s, "");
    let s = HEX.replace_all(&s, "");
    let s = ISSUE.replace_all(&s, "");
    let s = PARENS.replace_all(&s, "");
    let s: String =
        s.chars()
            .map(|c| match c {
                '`' | '*' | '#' | '~' | '<' | '>' | '[' | ']' | '{' | '}' | '|' | '(' | ')'
                | '$' => ' ',
                '/' | '_' => ' ',
                '+' => '&',
                _ => c,
            })
            .collect();
    let s = s.replace('&', " and ");
    let s = SPACES.replace_all(s.trim(), " ");
    let s = s.trim_end_matches(['.', ',', ';', ':']).trim();
    // Cap long subjects: a newsreader says a headline, not a paragraph.
    let w: Vec<&str> = s.split_whitespace().collect();
    if w.len() > 12 {
        w[..12].join(" ")
    } else {
        s.to_string()
    }
}

/// Lower-case the first letter unless it looks like an acronym ("MFP", "P2").
fn decap(s: &str) -> String {
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(a), Some(b)) if a.is_uppercase() && b.is_lowercase() => {
            a.to_lowercase().chain(s.chars().skip(1)).collect()
        }
        _ => s.to_string(),
    }
}

/// "a, b and c".
pub fn join_and(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        n => format!("{}, and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

pub fn number(n: usize) -> String {
    const W: [&str; 13] = [
        "no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve",
    ];
    W.get(n)
        .map(|s| s.to_string())
        .unwrap_or_else(|| n.to_string())
}

/// Speakable subject of the event (branch, tag or worktree branch).
pub fn speak_subject(e: &GitEvent) -> String {
    match e.kind {
        GitKind::Tag => speak_version(&e.subject),
        _ => speak_branch(&e.subject),
    }
}

/// The best few cleaned change descriptions for the event.
pub fn highlights(e: &GitEvent, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Housekeeping commits go last: a listener wants the feature, not the lint fix.
    let mut ds: Vec<&String> = e.details.iter().collect();
    ds.sort_by_key(|d| BORING.is_match(d));
    for d in ds {
        if d.starts_with("Merge ") {
            continue;
        }
        let c = clean_subject(d);
        if c.split_whitespace().count() >= 2 && !out.iter().any(|o| o.eq_ignore_ascii_case(&c)) {
            out.push(decap(&c));
        }
        if out.len() == max {
            break;
        }
    }
    out
}

/// Deterministic radio bulletin for one git event (the offline / fallback path). `when` is the
/// event's when-words ("twenty minutes ago", "yesterday evening": [`crate::when::Clock::say`]);
/// `people` the spoken names (T3d: one credit sentence, phrased by the event id).
pub fn template_news(e: &GitEvent, when: &str, people: &[String]) -> String {
    let who = speak_subject(e);
    let hl = highlights(e, 2);
    let among = if hl.is_empty() {
        String::new()
    } else {
        format!(" ... Among the changes: {}.", join_and(&hl))
    };
    let commits = |n: usize| {
        if n == 1 {
            "one commit".to_string()
        } else {
            format!("{} commits", number(n))
        }
    };
    let body = match e.kind {
        GitKind::Merge => format!(
            "Flash! From the Samurai workshop ... {} was merged into the main line {when}, {} in all.{among}",
            capital(&who),
            commits(e.count)
        ),
        GitKind::Tag => {
            format!(
                "Flash! A new milestone was marked in the Samurai workshop {when}: {who}.{among}"
            )
        }
        GitKind::NewBranch => {
            format!("This just in from the Samurai workshop ... work began on {who} {when}.{among}")
        }
        GitKind::Worktree => format!(
            "Word from the Samurai workshop ... a fresh workbench was set up for {who} {when}."
        ),
        GitKind::Commits => format!(
            "And now, the workshop roundup ... {} on {who}, {when}.{among}",
            commits(e.count)
        ),
    };
    let credit = crate::people::credit(people, &e.id);
    let credit = if credit.is_empty() {
        credit
    } else {
        format!(" ... {credit}")
    };
    format!("{body}{credit} ... More news as it breaks. Now, back to the music!")
}

pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// Short spoken phrase for one event, used in roundups and status lines:
/// "merge of the voice track", "work begun on the writer track", "three commits on the player track".
pub fn headline(e: &GitEvent) -> String {
    let who = speak_subject(e);
    match e.kind {
        GitKind::Merge => format!("merge of {who}"),
        GitKind::Tag => format!("new milestone {who}"),
        GitKind::NewBranch => format!("work begun on {who}"),
        GitKind::Worktree => format!("a new workbench for {who}"),
        GitKind::Commits if e.count == 1 => format!("one commit on {who}"),
        GitKind::Commits => format!("{} commits on {who}", number(e.count)),
    }
}

/// Events grouped by what they are about (branch or tag), in first-seen order: a roundup says
/// one thing per branch, not "work began on the writer track" and "five commits on the writer track".
pub fn by_subject(events: &[GitEvent]) -> Vec<Vec<&GitEvent>> {
    let mut groups: Vec<Vec<&GitEvent>> = Vec::new();
    for e in events {
        match groups.iter_mut().find(|g| g[0].subject == e.subject) {
            Some(g) => g.push(e),
            None => groups.push(vec![e]),
        }
    }
    groups
}

/// What happened to one subject, as short clauses: "work has begun", "five new commits landed, among them x".
fn group_clauses(g: &[&GitEvent]) -> Vec<String> {
    let mut v = Vec::new();
    for e in g {
        let hl = highlights(e, 1);
        v.push(match e.kind {
            GitKind::NewBranch => "work has begun".to_string(),
            GitKind::Worktree => "a fresh workbench has been set up".to_string(),
            GitKind::Commits => match (e.count, hl.first()) {
                (1, Some(h)) => format!("one new commit landed: {h}"),
                (1, None) => "one new commit landed".to_string(),
                (n, Some(h)) => format!("{} new commits landed, among them {h}", number(n)),
                (n, None) => format!("{} new commits landed", number(n)),
            },
            GitKind::Merge => "it was merged into the main line".to_string(),
            GitKind::Tag => "a new milestone was marked".to_string(),
        });
    }
    v
}

/// Prompt facts for a roundup: one line per subject, with who did it and when its latest event
/// happened.
pub fn roundup_facts(
    events: &[GitEvent],
    clock: &crate::when::Clock,
    namer: &crate::people::Namer,
) -> String {
    let mut facts = String::new();
    for g in by_subject(events) {
        let mut hl: Vec<String> = Vec::new();
        for e in &g {
            for h in highlights(e, 3) {
                if !hl.contains(&h) && hl.len() < 3 {
                    hl.push(h);
                }
            }
        }
        let what: Vec<String> = g.iter().map(|e| headline(e)).collect();
        facts.push_str(&format!("\n- {}: {}", speak_subject(g[0]), what.join("; ")));
        if !hl.is_empty() {
            facts.push_str(&format!(" (changes: {})", hl.join("; ")));
        }
        let owned: Vec<GitEvent> = g.iter().map(|e| (*e).clone()).collect();
        let who = namer.crew(&owned);
        if !who.is_empty() {
            facts.push_str(&format!(" [by: {}]", crate::people::crew_phrase(&who)));
        }
        facts.push_str(&format!(" [when: {}]", clock.say(latest(&g))));
    }
    facts
}

/// The newest time in a group of events.
fn latest(g: &[&GitEvent]) -> chrono::DateTime<chrono::Utc> {
    g.iter()
        .map(|e| e.ts)
        .max()
        .expect("a group is never empty")
}

/// Deterministic roundup of several small events (the offline / fallback path), one sentence per
/// subject, each ending with when its latest event happened; then the main contributors (`crew`,
/// at most three and friends).
pub fn template_roundup(
    events: &[GitEvent],
    clock: &crate::when::Clock,
    crew: &[String],
) -> String {
    let parts: Vec<String> = by_subject(events)
        .iter()
        .map(|g| {
            format!(
                "on {}, {}, {}",
                speak_subject(g[0]),
                join_and(&group_clauses(g)),
                clock.say(latest(g))
            )
        })
        .collect();
    let thanks = if crew.is_empty() {
        String::new()
    } else {
        format!(
            " ... At the workbench: {}.",
            crate::people::crew_phrase(crew)
        )
    };
    format!(
        "And now, the workshop roundup ... {}.{thanks} ... That is the roundup. Now, back to the music!",
        capital(&parts.join(" ... "))
    )
}

/// Whether a reply is the assistant talking to the user instead of radio words (W-3): a refusal,
/// an apology, a question back, or a "here is a draft" wrapper. Such a reply must never air.
pub fn meta_talk(raw: &str) -> bool {
    let t = raw
        .trim()
        .trim_start_matches(['"', '\u{201c}', '*', '#', ' '])
        .replace('\u{2019}', "'")
        .to_lowercase();
    const STARTS: &[&str] = &[
        "i'm sorry",
        "i am sorry",
        "sorry,",
        "sorry but",
        "i can't",
        "i cannot",
        "i can not",
        "i won't",
        "i will not",
        "i'm not able",
        "i am not able",
        "i'm unable",
        "i am unable",
        "i need more",
        "i'd be happy",
        "i would be happy",
        "could you",
        "can you",
        "would you",
        "please provide",
        "please share",
        "here is a draft",
        "here's a draft",
        "here is your",
        "here's your",
        "sure,",
        "sure!",
        "certainly",
        "as an ai",
    ];
    const ANYWHERE: &[&str] = &[
        "as an ai",
        "language model",
        "is there anything else",
        "anything else i can",
        "could you share",
        "could you provide",
        "could you clarify",
        "can you share",
        "can you provide",
        "let me know if",
        "i can't help",
        "i cannot help",
        "i can't assist",
        "i cannot assist",
        "here is a draft",
        "here's a draft",
    ];
    STARTS.iter().any(|p| t.starts_with(p)) || ANYWHERE.iter().any(|p| t.contains(p))
}

/// Clean LLM output into plain spoken text, or `None` if it is unusable.
/// Keeps `...` pauses, blank-line paragraph breaks and letters of any alphabet (the team's Russian
/// and Spanish words); drops markdown, emoji, hashes, URLs.
pub fn sanitize(raw: &str, target_seconds: f64) -> Option<String> {
    let t = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '\u{201c}' || c == '\u{201d}');
    let t = URL.replace_all(t, "");
    let t = HEX.replace_all(&t, "");
    let mut paras = Vec::new();
    for p in t.split("\n\n") {
        let line: String = p
            .lines()
            .map(|l| l.trim().trim_start_matches(['-', '*', '#', '>', ' ']))
            .collect::<Vec<_>>()
            .join(" ")
            .replace('\u{2026}', "...")
            .replace(['\u{2014}', '\u{2013}'], " ... ")
            .replace(['\u{2018}', '\u{2019}'], "'")
            .replace(['\u{201c}', '\u{201d}'], "\"")
            .chars()
            .filter(|c| {
                (c.is_ascii() || c.is_alphabetic() || matches!(c, '¡' | '¿'))
                    && !matches!(c, '*' | '#' | '`' | '_' | '~' | '<' | '>' | '[' | ']' | '|')
                    && (!c.is_control())
            })
            .collect();
        let line = SPACES.replace_all(line.trim(), " ").to_string();
        if !line.is_empty() {
            paras.push(line);
        }
    }
    let text = paras.join("\n\n");
    let words = text.split_whitespace().count() as f64;
    let max_words = (target_seconds * WORDS_PER_SECOND * 1.8).max(12.0);
    if words < 4.0
        || words > max_words
        || text.len() > 4000
        || !text.chars().any(|c| c.is_ascii_alphabetic())
    {
        return None;
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_are_speakable() {
        assert_eq!(speak_branch("track/player"), "the player track");
        assert_eq!(speak_branch("feature/live-seek"), "the live seek feature");
        assert_eq!(
            speak_branch("hotfix/crash_on_start"),
            "the crash on start fix"
        );
        assert_eq!(speak_branch("master"), "the master line");
        assert_eq!(speak_branch("spike-tts"), "the spike tts branch");
        assert_eq!(speak_branch("release/v2.0"), "release version 2 point 0");
        assert_eq!(speak_version("v0.1.0"), "version 0 point 1 point 0");
    }

    #[test]
    fn subjects_are_clean() {
        assert_eq!(
            clean_subject("player: mpv seek, volume and start offset"),
            "mpv seek, volume and start offset"
        );
        assert_eq!(
            clean_subject("feat(voice)!: add `radio` cmd (#12)"),
            "add radio cmd"
        );
        assert_eq!(
            clean_subject("writer T1: config and store"),
            "config and store"
        );
        assert_eq!(
            clean_subject("Merge track/player: P1 plays MFP (approved)"),
            "Merge track player: P1 plays MFP"
        );
        assert_eq!(
            clean_subject("revert 5f887381fc1e see https://x.y/z"),
            "revert see"
        );
        assert_eq!(
            clean_subject("contracts: add 'git' source type to script v1 (+ fixture)"),
            "add 'git' source type to script v1"
        );
        // W-7: cross-repo refs and a leading tag are not read aloud.
        assert_eq!(
            clean_subject(
                "[HealthSamurai/smartbox#1068] Count only readable scopes in Group $export"
            ),
            "Count only readable scopes in Group export"
        );
        assert_eq!(
            clean_subject("fix the seek bar, see acme/radio#12"),
            "fix the seek bar, see"
        );
    }

    #[test]
    fn sanitize_strips_markup_and_rejects_junk() {
        let s = sanitize("**Flash!** From the workshop \u{2014} the *player* track landed 🎉\n\n# Back to the music!", 20.0).unwrap();
        assert_eq!(
            s,
            "Flash! From the workshop ... the player track landed\n\nBack to the music!"
        );
        assert!(sanitize("", 20.0).is_none());
        // W-3: refusals and questions back are not radio words.
        for reply in [
            "I'm sorry, but I can't help with writing that announcement. Is there anything else I can help you with?",
            "I need more context. Could you share the commit details? Here is a draft:\n\n**Flash!** See https://x.example for more.",
            "Sure! Here's your announcement: Flash! The build is green.",
            "\u{201c}I\u{2019}m unable to write this.\u{201d}",
        ] {
            assert!(meta_talk(reply), "{reply}");
        }
        for news in [
            "Flash! The player track landed ... seek with the arrow keys. Back to the music!",
            "Here is the news from the workshop ... the voice renders on Metal. Can you hear it? Back to the music!",
            "¡Buenas noches, señoras y señores! ¿Listos para la música?",
        ] {
            assert!(!meta_talk(news), "{news}");
        }
        // Team-language words survive; emoji do not.
        assert_eq!(
            sanitize(
                "Good evening! Добрый вечер, друзья! ¡Buenas noches, amigos! 📻",
                10.0
            )
            .unwrap(),
            "Good evening! Добрый вечер, друзья! ¡Buenas noches, amigos!"
        );
        assert!(sanitize(&"word ".repeat(500), 20.0).is_none());
    }
}
