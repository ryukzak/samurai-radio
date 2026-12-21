//! T3e: the jingle's headline, script v1's optional `title`: one short line (at most
//! [`MAX_CHARS`] characters, plain text, no quotes or emoji) that the player rolls along the
//! music position line while the jingle airs. Claude writes it with the words; without Claude
//! (or when its reply has none) a deterministic headline comes from the facts.

use crate::gitlog::{GitEvent, GitKind};
use crate::speak;

/// The longest headline, in characters.
pub const MAX_CHARS: usize = 60;

/// Small words a trimmed headline must not end on.
const DANGLING: [&str; 14] = [
    "and", "or", "the", "a", "an", "of", "to", "in", "on", "for", "with", "from", "at", "by",
];

/// A headline made fit for the title line: one line, no quotes, emoji or markup, no trailing
/// full stop, at most [`MAX_CHARS`] characters cut on a word boundary. `None` when nothing is left.
pub fn clean(raw: &str) -> Option<String> {
    let one = crate::util::one_line(raw);
    let mut t = one.trim();
    // "Title: ..." or "Headline: ..." from a chatty reply.
    for p in ["title:", "headline:"] {
        if t.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)) {
            t = t[p.len()..].trim();
        }
    }
    let chars: Vec<char> = t.chars().collect();
    let mut s = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let keep = match c {
            c if c.is_alphanumeric() => Some(c),
            c if c.is_whitespace() => Some(' '),
            // An apostrophe inside a word ("Ivan's") stays; quote marks go.
            '\'' | '’' => {
                let inside = i > 0
                    && chars[i - 1].is_alphanumeric()
                    && chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
                inside.then_some('\'')
            }
            '.' | ',' | ':' | ';' | '!' | '?' | '-' | '–' | '—' | '&' | '/' | '+' | '%' | '('
            | ')' => Some(c),
            // Quotes, backticks, markdown, emoji, symbols.
            _ => Some(' '),
        };
        if let Some(k) = keep {
            s.push(k);
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = fit(&s);
    (!s.is_empty()).then_some(s)
}

/// Cut to [`MAX_CHARS`] on a word boundary, then drop trailing punctuation and dangling words.
fn fit(s: &str) -> String {
    let trim_end = |s: &str| {
        s.trim_end_matches(|c: char| ".,:;-–—/&+(".contains(c) || c.is_whitespace())
            .to_string()
    };
    let mut out = trim_end(s.trim());
    if out.chars().count() > MAX_CHARS {
        let mut words: Vec<&str> = Vec::new();
        let mut len = 0;
        for w in out.split_whitespace() {
            let add = w.chars().count() + usize::from(!words.is_empty());
            if len + add > MAX_CHARS {
                break;
            }
            len += add;
            words.push(w);
        }
        out = if words.is_empty() {
            out.chars().take(MAX_CHARS).collect()
        } else {
            words.join(" ")
        };
        loop {
            out = trim_end(&out);
            match out.rsplit_once(' ') {
                Some((head, last)) if DANGLING.contains(&last.to_ascii_lowercase().as_str()) => {
                    out = head.to_string()
                }
                _ => break,
            }
        }
    }
    // A lone unclosed bracket after the cut reads oddly: close the books on it.
    if out.matches('(').count() > out.matches(')').count() {
        out = trim_end(out.rsplit_once('(').map(|x| x.0).unwrap_or(&out));
    }
    out
}

/// The first of `candidates` that fits whole, else the last one cut to fit.
pub fn first_fit(candidates: &[String]) -> String {
    for c in candidates {
        if let Some(t) = clean(c)
            && t.eq_ignore_ascii_case(crate::util::one_line(c).trim().trim_end_matches('.'))
        {
            return t;
        }
    }
    candidates
        .last()
        .and_then(|c| clean(c))
        .unwrap_or_else(|| "Samurai Radio".into())
}

/// A headline from spoken words (the first sentence, without the newsreader's opener). For a
/// polished draft whose reply had no title.
pub fn from_text(text: &str) -> Option<String> {
    let t = crate::util::one_line(text);
    let mut t = t.trim();
    for opener in [
        "flash!",
        "flash:",
        "flash",
        "this just in from the samurai workshop",
        "this just in",
        "ladies and gentlemen,",
        "ladies and gentlemen",
    ] {
        if t.get(..opener.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(opener))
        {
            t = t[opener.len()..].trim_start_matches(|c: char| "!:.,-— ".contains(c));
        }
    }
    // First sentence ("..." is a pause, not an end).
    let t = t.replace("...", " ");
    let end = t
        .char_indices()
        .find(|&(i, c)| {
            matches!(c, '.' | '!' | '?')
                && t[i + 1..].starts_with(' ')
                && t[..i].split_whitespace().count() >= 3
        })
        .map(|(i, _)| i)
        .unwrap_or(t.len());
    clean(&speak::capital(t[..end].trim()))
}

/// `the writer track` -> `Writer track`; `the master line` -> `Master line`.
pub fn label(spoken: &str) -> String {
    speak::capital(spoken.strip_prefix("the ").unwrap_or(spoken))
}

/// The people for a headline: "Ivan", "Ivan and Anna", "Ivan and crew".
fn who(names: &[String]) -> Option<(String, bool)> {
    match names.len() {
        0 => None,
        1 => Some((names[0].clone(), false)),
        2 => Some((format!("{} and {}", names[0], names[1]), true)),
        _ => Some((format!("{} and crew", names[0]), true)),
    }
}

/// The merge message's own summary: "Merge track/writer: T3d names in the news (verified)"
/// -> "T3d names in the news"; `None` for "Merge branch 'x'" / "Merge pull request #1 from x".
fn merge_summary(e: &GitEvent) -> Option<String> {
    let first = e.details.first()?;
    // details[0] is the merge summary only when the title carries it after ": ".
    if !e.title.ends_with(first.as_str()) || first.starts_with("Merge ") {
        return None;
    }
    let s = speak::clean_subject(first);
    (s.split_whitespace().count() >= 2).then_some(s)
}

/// The deterministic headline for one git event; `names`: the people's spoken names (T3d).
/// "Ivan ships the writer track: T3d names in the news", "Release v1.2.0 is out".
pub fn for_event(e: &GitEvent, names: &[String]) -> String {
    let b = label(&speak::speak_subject(e));
    let who = who(names);
    let by = |one: &str, many: &str, rest: &str| -> Option<String> {
        who.as_ref()
            .map(|(w, plural)| format!("{w} {} {rest}", if *plural { many } else { one }))
    };
    let hl = speak::highlights(e, 1).into_iter().next();
    let mut c: Vec<String> = Vec::new();
    match e.kind {
        GitKind::Merge => {
            let lower = speak::speak_subject(e);
            match merge_summary(e).or(hl) {
                Some(s) => {
                    let s = speak::capital(&s);
                    c.extend(by("ships", "ship", &format!("{lower}: {s}")));
                    c.push(format!("{b}: {s}"));
                }
                None => {
                    c.extend(by("ships", "ship", &lower));
                    c.push(format!("{b} merged into the main line"));
                }
            }
        }
        GitKind::Tag => {
            let v = e.subject.clone();
            c.extend(by("tags", "tag", &format!("release {v}")));
            c.push(format!("Release {v} is out"));
        }
        GitKind::NewBranch => {
            let lower = speak::speak_subject(e);
            c.extend(by("starts", "start", &format!("work on {lower}")));
            c.push(format!("Work begins on {lower}"));
        }
        GitKind::Worktree => c.push(format!("A new workbench for {}", speak::speak_subject(e))),
        GitKind::Commits => {
            let n = if e.count == 1 {
                "One commit".to_string()
            } else {
                format!("{} commits", e.count)
            };
            let lower = speak::speak_subject(e);
            match hl {
                Some(h) => {
                    c.push(format!("{n} on {lower}: {h}"));
                    c.push(format!("{b}: {}", speak::capital(&h)));
                }
                None => c.push(format!("{n} on {lower}")),
            }
        }
    }
    first_fit(&c)
}

/// The deterministic headline for a roundup of several events: "Workshop roundup: writer
/// track, voice track and player track".
pub fn for_roundup(prefix: &str, events: &[GitEvent], crew: &[String]) -> String {
    if events.len() == 1 {
        return for_event(&events[0], crew);
    }
    let mut subjects: Vec<String> = Vec::new();
    for g in speak::by_subject(events) {
        let s = match g[0].kind {
            GitKind::Tag => format!("release {}", g[0].subject),
            _ => label(&speak::speak_subject(g[0])).to_lowercase(),
        };
        if !subjects.contains(&s) {
            subjects.push(s);
        }
    }
    let mut c = vec![format!("{prefix}: {}", speak::join_and(&subjects))];
    if let Some((w, _)) = who(crew) {
        c.push(format!("{prefix}: {} stories from {w}", events.len()));
    }
    c.push(format!("{prefix}: {} stories from the bench", events.len()));
    first_fit(&c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn ev(kind: GitKind, subject: &str, title: &str, details: &[&str], count: usize) -> GitEvent {
        GitEvent {
            id: "git-x-1".into(),
            kind,
            subject: subject.into(),
            title: title.into(),
            details: details.iter().map(|s| s.to_string()).collect(),
            count,
            ts: Utc::now(),
            score: 90,
            commits: vec![],
            people: vec![],
            pr: None,
            repo: None,
            sha: None,
        }
    }

    #[test]
    fn clean_strips_quotes_emoji_and_fits_60() {
        assert_eq!(
            clean("\"Flash: Writer desk 🎙 learns to put *fresh* news first.\"").unwrap(),
            "Flash: Writer desk learns to put fresh news first"
        );
        assert_eq!(
            clean("Ivan's voice workshop").unwrap(),
            "Ivan's voice workshop"
        );
        assert_eq!(
            clean("Title: Red skies over codegen").unwrap(),
            "Red skies over codegen"
        );
        assert!(clean(" \"\" 🎉 ").is_none());
        let long =
            "The writer desk learns to put the freshest news first and the oldest last of all";
        let t = clean(long).unwrap();
        assert!(t.chars().count() <= MAX_CHARS, "{t}");
        assert!(long.starts_with(&t));
        assert!(!t.ends_with(" the") && !t.ends_with(" and"), "{t}");
        let one = "x".repeat(80);
        assert_eq!(clean(&one).unwrap().chars().count(), MAX_CHARS);
    }

    #[test]
    fn merge_headlines() {
        let e = ev(
            GitKind::Merge,
            "track/writer",
            "Merge track/writer into master (5 commits): Merge track/writer: T3d names in the news (verified)",
            &[
                "T3d names in the news (verified)",
                "writer T3d: credit people",
            ],
            5,
        );
        assert_eq!(for_event(&e, &[]), "Writer track: T3d names in the news");
        assert_eq!(
            for_event(&e, &["Ivan".into()]),
            "Ivan ships the writer track: T3d names in the news"
        );
        assert_eq!(
            for_event(&e, &["Ivan".into(), "Anna".into()]),
            "Ivan and Anna ship the writer track: T3d names in the news"
        );
        // "Merge branch 'x'": no summary, the first change instead.
        let b = ev(
            GitKind::Merge,
            "feature/live-seek",
            "Merge feature/live-seek into main (2 commits): Merge branch 'feature/live-seek'",
            &["feat(player): seek in the live stream", "fmt"],
            2,
        );
        assert_eq!(
            for_event(&b, &[]),
            "Live seek feature: Seek in the live stream"
        );
        // A GitHub PR merge with nothing but a fmt commit.
        let p = ev(
            GitKind::Merge,
            "fix/ci-cache",
            "Merge fix/ci-cache into main (1 commits): Merge pull request #42 from org/fix/ci-cache",
            &["fmt"],
            1,
        );
        assert_eq!(for_event(&p, &[]), "Ci cache fix merged into the main line");
        assert_eq!(
            for_event(&p, &["Olga".into()]),
            "Olga ships the ci cache fix"
        );
    }

    #[test]
    fn other_kinds_and_roundups() {
        let t = ev(GitKind::Tag, "v1.2.0", "Tag v1.2.0", &[], 0);
        assert_eq!(for_event(&t, &[]), "Release v1.2.0 is out");
        let n = ev(
            GitKind::NewBranch,
            "track/voice",
            "New branch track/voice",
            &[],
            0,
        );
        assert_eq!(for_event(&n, &[]), "Work begins on the voice track");
        let c = ev(
            GitKind::Commits,
            "track/player",
            "3 new commit(s) on track/player",
            &["player: timeline shows the voiced story"],
            3,
        );
        // Too long whole ("3 commits on the player track: timeline shows ..."): the short form.
        assert_eq!(
            for_event(&c, &[]),
            "Player track: Timeline shows the voiced story"
        );
        assert!(for_event(&c, &[]).chars().count() <= MAX_CHARS);
        let r = for_roundup("Workshop roundup", &[n.clone(), c.clone()], &[]);
        assert_eq!(r, "Workshop roundup: voice track and player track");
        let many: Vec<GitEvent> = (0..6)
            .map(|i| {
                ev(
                    GitKind::NewBranch,
                    &format!("track/long-branch-name-{i}"),
                    "x",
                    &[],
                    0,
                )
            })
            .collect();
        let r = for_roundup("Workshop roundup", &many, &["Ivan".into()]);
        assert_eq!(r, "Workshop roundup: 6 stories from Ivan");
    }

    #[test]
    fn from_text_takes_the_first_sentence() {
        assert_eq!(
            from_text("Flash! The writer desk now puts fresh news first. More at eleven.").unwrap(),
            "The writer desk now puts fresh news first"
        );
        assert_eq!(
            from_text("Ladies and gentlemen ... the voice workshop is open!").unwrap(),
            "The voice workshop is open!"
        );
    }
}
