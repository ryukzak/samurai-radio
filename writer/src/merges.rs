//! T3c: `git-news --since-commit <sha> [--air-asap]`, the news about what was merged since the
//! station last started (integration/station.sh, contracts/README.md "Live station").
//!
//! The merges on the default branch's first-parent line between `<sha>` and its tip, plus the
//! tags on the new commits, in every repo that knows `<sha>` (the paths of config.toml
//! [[writer.repos]] and `--repo`; clones of one repo count once). One `news` script per item, or
//! one roundup when there are more than [`SINGLES_MAX`]. With `--air-asap` the scripts carry
//! `"air_asap": true` and [`PRIORITY_AIR_ASAP`].
//!
//! Ids are stable: a merge keeps the watch worker's id (`git-merge-<hex>`, so it never airs
//! twice), a roundup's id hashes its members. Re-running writes nothing new: an item is skipped
//! when it is in the ledger (`state/writer/merge-news.json`, every item announced here) or its
//! script is already queued, voiced or aired (scripts/, segments/, aired/).

use crate::gitlog::{GitEvent, Repo};
use crate::news::{
    self, Byline, Covers, Gen, KIND_NEWS, Origin, PRIORITY_NEWS, Script, Source, words_for,
};
use crate::speak;
use crate::util::write_atomic;
use crate::when::Clock;
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Air-asap merge news airs ahead of breaking news (90), only the intro (100) goes first.
pub const PRIORITY_AIR_ASAP: u32 = 95;
/// Up to this many items get a script each; more make one roundup.
pub const SINGLES_MAX: usize = 3;

/// `<sha>` is in none of the repos looked at (exit 2 in the CLI).
#[derive(Debug)]
pub struct UnknownCommit {
    pub rev: String,
    pub looked_in: Vec<PathBuf>,
}

impl std::fmt::Display for UnknownCommit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let dirs: Vec<String> = self
            .looked_in
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        write!(
            f,
            "unknown commit {:?}: not in {}",
            self.rev,
            if dirs.is_empty() {
                "any git repo (no [[writer.repos]] paths and --repo is not a git repo)".into()
            } else {
                dirs.join(", ")
            }
        )
    }
}

impl std::error::Error for UnknownCommit {}

/// What happened since the commit, in the repos that know it.
pub struct Found {
    pub repos: Vec<PathBuf>,
    /// Oldest first per repo (merges, then tags); one entry per id.
    pub events: Vec<GitEvent>,
}

/// Look for `rev` in each candidate repo (a missing or non-git path is skipped; worktrees and
/// the same clone listed twice count once) and collect the merges and tags after it.
pub fn find(candidates: &[PathBuf], rev: &str, now: DateTime<Utc>) -> Result<Found> {
    let mut seen_dirs = BTreeSet::new();
    let mut looked_in = Vec::new();
    let mut found = Found {
        repos: vec![],
        events: vec![],
    };
    let mut ids = BTreeSet::new();
    for c in candidates {
        let Ok(r) = Repo::open(c) else { continue };
        let Ok(common) = r.common_dir() else { continue };
        if !seen_dirs.insert(common) {
            continue;
        }
        looked_in.push(r.path.clone());
        if !r.has_commit(rev) {
            continue;
        }
        for e in r.merges_since_commit(rev, now)? {
            if ids.insert(e.id.clone()) {
                found.events.push(e);
            }
        }
        found.repos.push(r.path);
    }
    if found.repos.is_empty() {
        return Err(UnknownCommit {
            rev: rev.to_string(),
            looked_in,
        }
        .into());
    }
    Ok(found)
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Ledger {
    #[serde(default)]
    v: u32,
    /// Item id -> the script that announced it.
    #[serde(default)]
    announced: BTreeMap<String, String>,
}

fn ledger_path(home: &Path) -> PathBuf {
    crate::watch::state_dir(home).join("merge-news.json")
}

fn load_ledger(home: &Path) -> Ledger {
    std::fs::read_to_string(ledger_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_ledger(home: &Path, l: &Ledger) -> Result<()> {
    let mut json = serde_json::to_string_pretty(l)?;
    json.push('\n');
    write_atomic(&ledger_path(home), json.as_bytes())
}

/// Ids of the scripts in a dir (`<id>.script.json`).
fn script_ids(dir: &Path) -> impl Iterator<Item = String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            f.file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".script.json"))
                .map(String::from)
        })
}

/// `script_id` of every `*.<suffix>` JSON file in a dir (segments, aired).
fn script_ids_in(dir: &Path, suffix: &str) -> impl Iterator<Item = String> {
    let suffix = suffix.to_string();
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(move |f| f.file_name().to_string_lossy().ends_with(&suffix))
        .filter_map(|f| {
            let v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(f.path()).ok()?).ok()?;
            v["script_id"].as_str().map(String::from)
        })
}

/// Every id already announced: the ledger, plus scripts queued (in `out_dir` or the spool),
/// voiced (segments/) or aired (aired/).
pub fn announced(home: &Path, out_dir: &Path) -> BTreeSet<String> {
    let mut s: BTreeSet<String> = load_ledger(home).announced.into_keys().collect();
    s.extend(script_ids(out_dir));
    s.extend(script_ids(&home.join("scripts")));
    s.extend(script_ids_in(&home.join("segments"), ".segment.json"));
    s.extend(script_ids_in(&home.join("aired"), ".aired.json"));
    s
}

pub struct Report {
    /// New items (announced by this run).
    pub fresh: Vec<GitEvent>,
    /// Items already announced before: not written again.
    pub skipped: Vec<GitEvent>,
    pub written: Vec<news::Written>,
}

/// Write the scripts for the items not announced yet, and record them in the ledger.
pub fn write(
    g: &Gen,
    found: &Found,
    air_asap: bool,
    home: &Path,
    out_dir: &Path,
    now: DateTime<Utc>,
) -> Result<Report> {
    let done = announced(home, out_dir);
    let (skipped, fresh): (Vec<GitEvent>, Vec<GitEvent>) = found
        .events
        .iter()
        .cloned()
        .partition(|e| done.contains(&e.id));
    let mut written = Vec::new();
    type Made = (Script, Origin, Option<String>, Vec<String>);
    let scripts: Vec<Made> = if fresh.is_empty() {
        vec![]
    } else if fresh.len() <= SINGLES_MAX {
        let mut v = vec![];
        for e in &fresh {
            let (s, b) = single(g, e, air_asap, now);
            v.push((s, b.origin, b.fallback, vec![e.id.clone()]));
        }
        v
    } else {
        let (s, b) = roundup(g, &fresh, air_asap, now);
        vec![(
            s,
            b.origin,
            b.fallback,
            fresh.iter().map(|e| e.id.clone()).collect(),
        )]
    };
    // A cancel (SIGTERM) during claude: write nothing, record nothing.
    crate::progress::check_cancel();
    for (mut s, origin, why, members) in scripts {
        if done.contains(&s.id) {
            continue;
        }
        crate::progress::stage("write", &s.id);
        news::label(&mut s, origin, why.as_deref());
        written.push((news::write_script(out_dir, &s)?, origin, why));
        let mut l = load_ledger(home);
        l.v = 1;
        for m in members {
            l.announced.insert(m, s.id.clone());
        }
        save_ledger(home, &l)?;
    }
    Ok(Report {
        fresh,
        skipped,
        written,
    })
}

const BACK_ON_AIR: &str = "Samurai Radio has just come back on the air running a fresh build of \
itself, and this is what changed in the Samurai workshop's code repository (where the station is \
built by its player, voice and writer tracks) since it last went on air";

fn priority(air_asap: bool) -> u32 {
    if air_asap {
        PRIORITY_AIR_ASAP
    } else {
        PRIORITY_NEWS
    }
}

/// The prompt for one merge or tag; `who`: the people's spoken names (T3d).
pub fn single_prompt(e: &GitEvent, target: f64, clock: &Clock, who: &[String]) -> String {
    format!(
        "Write a radio news bulletin of at most {words} words ({target} seconds read aloud). \
         {BACK_ON_AIR}:\n{facts}\n{line}\n{rule}\n\
         Open like a 1930s newsreader announcing that the station is back with something new, \
         turn one or two of the changes into plain words a listener understands, and close by \
         handing back to the music.",
        words = words_for(target),
        facts = news::with_people(&news::event_facts(e), who),
        line = clock.line(e.ts),
        rule = clock.rule(),
    )
}

/// The prompt for a roundup of several merges and tags, with who did each (T3d).
pub fn roundup_prompt(
    events: &[GitEvent],
    target: f64,
    clock: &Clock,
    namer: &crate::people::Namer,
) -> String {
    let mut facts = String::new();
    for e in events {
        let hl = speak::highlights(e, 2);
        facts.push_str(&format!("\n- {}", capital_headline(e)));
        if !hl.is_empty() {
            facts.push_str(&format!(" (changes: {})", hl.join("; ")));
        }
        let who = namer.names(e);
        if !who.is_empty() {
            facts.push_str(&format!(" [by: {}]", crate::people::crew_phrase(&who)));
        }
        facts.push_str(&format!(" [when: {}]", clock.say(e.ts)));
    }
    let crew_rule = crate::people::crew_rule(&namer.crew(events));
    format!(
        "Write a short radio news roundup of at most {words} words ({target} seconds read aloud). \
         {BACK_ON_AIR}, {n} items:{facts}\n{crew_rule}\n{rule}\n\
         Open like a 1930s newsreader announcing that the station is back with a bundle of news, \
         give each item one brisk sentence in plain words a listener understands, and close by \
         handing back to the music.",
        words = words_for(target),
        n = events.len(),
        rule = clock.rule(),
    )
}

fn capital_headline(e: &GitEvent) -> String {
    speak::capital(&speak::headline(e))
}

fn template_single(e: &GitEvent, clock: &Clock, who: &[String]) -> String {
    let body = speak::template_news(e, &clock.say(e.ts), who);
    let body = body.strip_prefix("Flash! ").unwrap_or(&body).to_string();
    format!(
        "Welcome back, ladies and gentlemen ... Samurai Radio returns on a fresh build! ... {}",
        speak::capital(&body)
    )
}

/// The roundup's length (W-5): the configured news length plus 5 s per item after the first
/// (as the setting's help says), else 12 s + 5 s per item; at most 45 s.
pub fn roundup_target(configured: Option<f64>, items: usize) -> f64 {
    let extra = 5.0 * items.saturating_sub(1) as f64;
    match configured {
        Some(t) => (t + extra).min(ROUNDUP_MAX_SECONDS.max(t)),
        None => (12.0 + 5.0 * items as f64).min(ROUNDUP_MAX_SECONDS),
    }
}

/// The longest roundup.
pub const ROUNDUP_MAX_SECONDS: f64 = 45.0;

/// The template roundup, kept near `target` seconds (W-5): each item with a highlight if that
/// fits, else the headlines only.
fn template_roundup(events: &[GitEvent], clock: &Clock, crew: &[String], target: f64) -> String {
    let full = template_roundup_with(events, clock, crew, true);
    let words = full.split_whitespace().count() as f64;
    if words <= target * speak::WORDS_PER_SECOND * 1.2 {
        full
    } else {
        template_roundup_with(events, clock, crew, false)
    }
}

fn template_roundup_with(
    events: &[GitEvent],
    clock: &Clock,
    crew: &[String],
    highlights: bool,
) -> String {
    let items: Vec<String> = events
        .iter()
        .map(
            |e| match speak::highlights(e, 1).first().filter(|_| highlights) {
                Some(h) => format!("{} {}, with {h}", speak::headline(e), clock.say(e.ts)),
                None => format!("{} {}", speak::headline(e), clock.say(e.ts)),
            },
        )
        .collect();
    let thanks = if crew.is_empty() {
        String::new()
    } else {
        format!(
            " ... {}",
            crate::people::credit(
                crew,
                &events.iter().map(|e| e.id.as_str()).collect::<String>()
            )
        )
    };
    format!(
        "Welcome back, ladies and gentlemen ... Samurai Radio returns on a fresh build, with {} \
         pieces of news from the workshop ... {}.{thanks} ... That is the news. Now, back to the music!",
        speak::number(events.len()),
        speak::capital(&speak::join_and(&items))
    )
}

fn source(e: &GitEvent) -> Source {
    Source {
        kind: "git".into(),
        title: e.title.clone(),
    }
}

/// One merge or tag: a `news` script with the watch worker's id for the same item.
pub fn single(g: &Gen, e: &GitEvent, air_asap: bool, now: DateTime<Utc>) -> (Script, Byline) {
    let target = g.target_seconds.unwrap_or(18.0);
    let clock = g.clock(now);
    let who = g.people.names(e);
    let w = g.text(
        &single_prompt(e, target, &clock, &who),
        target,
        template_single(e, &clock, &who),
        g.phrase_for(&e.id),
        &[],
    );
    let s = Script {
        v: 1,
        id: e.id.clone(),
        kind: KIND_NEWS.into(),
        priority: priority(air_asap),
        created_at: news::ts(now),
        expires_at: news::ts(now + Duration::days(3)),
        target_seconds: target,
        text: w.text.clone(),
        sources: vec![source(e)],
        routine: None,
        covers: None,
        air_asap,
        origin: None,
        title: w.headline(&crate::headline::for_event(e, &who)),
    };
    (s, w.byline())
}

/// Several merges and tags in one `news` roundup: id `git-merges-<hex of the member ids>`,
/// `sources` one per item, `covers` from the oldest to the newest item.
pub fn roundup(
    g: &Gen,
    events: &[GitEvent],
    air_asap: bool,
    now: DateTime<Utc>,
) -> (Script, Byline) {
    use sha2::{Digest, Sha256};
    let mut ids: Vec<&str> = events.iter().map(|e| e.id.as_str()).collect();
    ids.sort();
    let mut h = Sha256::new();
    h.update(b"merges\0");
    h.update(ids.join("\0").as_bytes());
    let hex: String = h
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let id = format!("git-merges-{hex}");
    let target = roundup_target(g.target_seconds, events.len());
    let clock = g.clock(now);
    let crew = g.people.crew(events);
    let w = g.text(
        &roundup_prompt(events, target, &clock, &g.people),
        target,
        template_roundup(events, &clock, &crew, target),
        g.phrase_for(&id),
        &[],
    );
    let from = events.iter().map(|e| e.ts).min().unwrap_or(now);
    let to = events.iter().map(|e| e.ts).max().unwrap_or(now);
    let s = Script {
        v: 1,
        id,
        kind: KIND_NEWS.into(),
        priority: priority(air_asap),
        created_at: news::ts(now),
        expires_at: news::ts(now + Duration::days(3)),
        target_seconds: target,
        text: w.text.clone(),
        sources: events.iter().map(source).collect(),
        routine: None,
        covers: Some(Covers {
            from: news::ts(from),
            to: news::ts(to),
            label: format!("the {} changes since the last restart", events.len()),
        }),
        air_asap,
        origin: None,
        title: w.headline(&crate::headline::for_roundup(
            "Back on a fresh build",
            events,
            &crew,
        )),
    };
    (s, w.byline())
}
