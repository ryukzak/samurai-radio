//! W3: writing from inbox items, and regenerating a script.
//!
//! - `git-news --from <item id>...`: ONE script about exactly these inbox items, in the order
//!   given (kind / routine / length / title / note overridable). Each item becomes a
//!   `sources[]` entry with its `id` (inbox.v1 item id), `repo` and `url`, so the inbox can show
//!   "used in" / "aired". This is what the desk's "tick + w" calls.
//! - `regenerate <script-id> [--note ...]`: a NEW script (fresh id `<base>-v<N+1>`,
//!   `replaces` = the old id) from the old one's items and text. It never overwrites: the old
//!   script stays (the player swaps it out once the new one is voiced). People's names and facts
//!   are carried over; time words are restated as of now.

use crate::news::{self, Byline, Gen, Made, Origin};
use crate::prompts;
use crate::script;
use crate::sources::{Item, ItemsFile};
use crate::when::Clock;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Local, Utc};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// What the caller may override.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub kind: Option<String>,
    pub routine: Option<String>,
    pub target_seconds: Option<f64>,
    pub title: Option<String>,
    pub note: Option<String>,
}

/// An item id that is neither in the inbox cache nor folded into an item there.
#[derive(Debug)]
pub struct Missing(pub Vec<String>);

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "not in the inbox: {} (run `radio-writer sources --refresh`)",
            self.0.join(", ")
        )
    }
}

impl std::error::Error for Missing {}

/// The items for `ids`, in that order, each once (an id folded into another item gives that
/// item).
pub fn pick(cache: &ItemsFile, ids: &[String]) -> std::result::Result<Vec<Item>, Missing> {
    let mut out: Vec<Item> = Vec::new();
    let mut missing = vec![];
    for id in ids {
        let found = cache
            .items
            .iter()
            .find(|i| &i.id == id)
            .or_else(|| cache.items.iter().find(|i| i.folded.contains(id)));
        match found {
            Some(i) if !out.iter().any(|o| o.id == i.id) => out.push(i.clone()),
            Some(_) => {}
            None => missing.push(id.clone()),
        }
    }
    if missing.is_empty() {
        Ok(out)
    } else {
        Err(Missing(missing))
    }
}

pub fn priority_of(kind: &str) -> u32 {
    match kind {
        news::KIND_BREAKING => news::PRIORITY_BREAKING,
        news::KIND_ROUTINE => news::PRIORITY_ROUTINE,
        news::KIND_RETRO => news::PRIORITY_RETRO,
        _ => news::PRIORITY_NEWS,
    }
}

/// The kind the items suggest, under the focus gate ([`crate::focus`]): `breaking` (and
/// `air_asap`) only when an item hinted "breaking" is of the focus repo; a "breaking" hint of
/// any other repo gives `news` and the downgrade note. No gate (`g.focus` unset): [`kind_for`].
pub fn gated_kind(g: &Gen, items: &[Item]) -> (String, bool, Option<String>) {
    let kind = kind_for(items);
    let Some(f) = &g.focus else {
        return (kind, false, None);
    };
    if kind != news::KIND_BREAKING {
        return (kind, false, None);
    }
    let hinted: Vec<&Item> = items
        .iter()
        .filter(|i| i.kind_hint.as_deref() == Some("breaking"))
        .collect();
    if hinted
        .iter()
        .any(|i| i.repo.as_deref().is_some_and(|r| f.allows_label(r)))
    {
        return (kind, true, None);
    }
    let mut names: Vec<String> = vec![];
    for i in &hinted {
        let n = repo_words(i.repo.as_deref());
        if !names.contains(&n) {
            names.push(n);
        }
    }
    (
        news::KIND_NEWS.into(),
        false,
        Some(f.downgrade_note(&names.join(", "))),
    )
}

/// `breaking` if any item suggests it, else `news`.
pub fn kind_for(items: &[Item]) -> String {
    if items
        .iter()
        .any(|i| i.kind_hint.as_deref() == Some("breaking"))
    {
        news::KIND_BREAKING.into()
    } else {
        news::KIND_NEWS.into()
    }
}

/// The longest suggestion, plus 6 s per further item, at most 45 s.
pub fn target_for(items: &[Item]) -> f64 {
    let top = items
        .iter()
        .filter_map(|i| i.seconds_hint)
        .max()
        .unwrap_or(20) as f64;
    crate::length::roundup(top, 6.0, items.len())
}

/// `sansara` for `HealthSamurai/sansara`, `samurai radio` for `~/src/samurai-radio`.
pub fn repo_words(repo: Option<&str>) -> String {
    let r = repo.unwrap_or("the workshop");
    let last = r.trim_end_matches('/').rsplit('/').next().unwrap_or(r);
    last.replace(['-', '_'], " ")
}

fn spoken_name(namer: &crate::people::Namer, who: &str) -> Option<String> {
    let p = crate::people::Person {
        name: who.to_string(),
        keys: vec![who.to_lowercase()],
        commits: 1,
    };
    namer.spoken(&p)
}

/// Spoken names of the items' people (`[writer.people]` applied), each once.
pub fn names(g: &Gen, items: &[Item]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for n in items
        .iter()
        .filter_map(|i| i.author.as_deref())
        .filter_map(|a| spoken_name(&g.people, a))
    {
        if !v.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
            v.push(n);
        }
    }
    v
}

/// One plain sentence about an item, for the template.
pub fn sentence(it: &Item, when: &str) -> String {
    let repo = repo_words(it.repo.as_deref());
    let t = it.title.as_str();
    let s = match it.source.as_str() {
        "ci" if t.contains(" green again") => {
            format!("the {repo} test bench is green again on the main line {when}")
        }
        "ci" if t.contains(" flaky") => format!(
            "the {repo} test bench passed only on a second try {when} ... a flaky one, friends"
        ),
        "ci" => format!("the {repo} test bench went red on the main line {when}"),
        "github" if it.id.contains(":release:") => {
            let tag = it.id.rsplit(":release:").next().unwrap_or("");
            format!(
                "{repo} released version {} {when}",
                crate::speak::speak_version(tag)
            )
        }
        "github" => {
            let what = it.summary.clone().unwrap_or_else(|| t.to_string());
            format!(
                "at {repo}, a pull request was merged {when}: {}",
                crate::speak::clean_subject(&what)
            )
        }
        _ if it.id.contains(":tag:") => {
            let tag = it.id.rsplit(":tag:").next().unwrap_or("");
            format!(
                "{repo} marked version {} {when}",
                crate::speak::speak_version(tag)
            )
        }
        _ => {
            let rest = t.strip_prefix("merge ").unwrap_or(t);
            let (branch, what) = rest.split_once(": ").unwrap_or((rest, ""));
            let branch = crate::speak::speak_branch(branch);
            if what.is_empty() {
                format!("at {repo}, {branch} was merged into the main line {when}")
            } else {
                format!(
                    "at {repo}, {branch} was merged into the main line {when}: {}",
                    crate::speak::clean_subject(what)
                )
            }
        }
    };
    crate::speak::capital(&s)
}

/// The template bulletin for items (the offline / fallback path).
pub fn template(kind: &str, items: &[Item], clock: &Clock, who: &[String], seed: &str) -> String {
    let open = if kind == news::KIND_BREAKING {
        "Flash! This just in from the Samurai workshop ..."
    } else {
        "Word from the Samurai workshop ..."
    };
    let body: Vec<String> = items
        .iter()
        .map(|i| format!("{}.", sentence(i, &clock.say(i.at))))
        .collect();
    let credit = crate::people::credit(who, seed);
    let credit = if credit.is_empty() {
        credit
    } else {
        format!(" ... {credit}")
    };
    let raw = format!(
        "{open} {}{credit} ... Now, back to the music!",
        body.join(" ... ")
    );
    crate::speak::sanitize(&raw, 180.0).unwrap_or(raw)
}

/// The facts block of the prompt.
pub fn facts_block(items: &[Item], clock: &Clock) -> String {
    let mut s = String::new();
    for (n, it) in items.iter().enumerate() {
        s.push_str(&format!(
            "{}. [{} in {}] {}\n   {}\n",
            n + 1,
            match it.source.as_str() {
                "ci" => "CI on the main line",
                "github" => "GitHub",
                _ => "git",
            },
            repo_words(it.repo.as_deref()),
            it.title,
            clock.line(it.at)
        ));
        if !it.facts.is_empty() {
            s.push_str(&format!("   Facts: {}\n", it.facts.join("; ")));
        }
        if let Some(b) = &it.body {
            s.push_str(&format!(
                "   Details: {}\n",
                crate::util::truncate(&crate::util::one_line(b), 700)
            ));
        }
    }
    s
}

pub fn prompt(
    kind: &str,
    items: &[Item],
    target: f64,
    clock: &Clock,
    who: &[String],
    note: Option<&str>,
) -> String {
    let mut lines = vec![
        format!(
            "{}\n{}",
            prompts::data_block(&facts_block(items, clock)),
            crate::people::prompt_rule(who)
        )
        .trim_end()
        .to_string(),
        clock.rule(),
        "Turn the technical details into plain words a listener understands; never read out \
         hashes, links, file names or pull request numbers. A red CI build is a setback reported \
         without blame."
            .into(),
    ];
    if let Some(n) = prompts::editor_note(note).strip_suffix('\n') {
        lines.push(n.into());
    }
    prompts::Bulletin {
        head: format!("Write a {kind} radio bulletin of"),
        target,
        about: format!(
            " about exactly these {} item(s) from the Samurai workshop (the team that builds \
             Samurai Radio and its sister projects), in this order, and nothing else:",
            items.len()
        ),
        lines,
        open: if kind == news::KIND_BREAKING {
            " (\"Flash!\", \"This just in\")"
        } else {
            ""
        },
        middle: "",
        tail: "",
    }
    .render()
}

/// `news-1218-1433-codegen-red`: kind, local time, slug of the title.
pub fn base_id(kind: &str, title: &str, now: DateTime<Utc>) -> String {
    let slug: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug: Vec<&str> = slug.split('-').filter(|w| !w.is_empty()).collect();
    let mut s = String::new();
    for w in slug {
        if s.len() + w.len() + 1 > 16 {
            break;
        }
        if !s.is_empty() {
            s.push('-');
        }
        s.push_str(w);
    }
    let t = now.with_timezone(&Local).format("%m%d-%H%M");
    if s.is_empty() {
        format!("{kind}-{t}")
    } else {
        format!("{kind}-{t}-{s}")
    }
}

/// The `sources[]` entry of an item.
pub fn source_of(it: &Item) -> Value {
    let mut v = json!({"type": it.source, "title": it.title, "id": it.id});
    if let Some(r) = &it.repo {
        v["repo"] = json!(r);
    }
    if let Some(u) = &it.url {
        v["url"] = json!(u);
    }
    v
}

/// Write a script JSON under a fresh id, with `origin` and the words note; never overwrites.
pub fn write(
    out_dir: &Path,
    home: &Path,
    mut v: Value,
    origin: Origin,
    fallback_reason: Option<String>,
) -> Result<Made> {
    let base = v["id"].as_str().unwrap_or("script").to_string();
    let id = script::fresh_slot(out_dir, home, &base)?;
    v["id"] = json!(id);
    v["origin"] = json!(origin.as_str());
    match origin.model() {
        Some(m) => v["model"] = json!(m),
        None => {
            if let Some(o) = v.as_object_mut() {
                o.remove("model");
            }
        }
    }
    let mut srcs: Vec<Value> = v["sources"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| {
            !script::is_words_note(
                s["type"].as_str().unwrap_or(""),
                s["title"].as_str().unwrap_or(""),
            )
        })
        .collect();
    srcs.push(
        json!({"type": "station", "title": news::words_note(origin, fallback_reason.as_deref())}),
    );
    v["sources"] = Value::Array(srcs);
    // T3e: every script carries a short headline (<= 60 chars).
    let headline = v["title"]
        .as_str()
        .and_then(crate::headline::clean)
        .or_else(|| crate::headline::from_text(v["text"].as_str().unwrap_or("")));
    if let Some(h) = &headline {
        v["title"] = json!(h);
    }
    let path = script::write_json(out_dir, &id, &crate::util::sorted_keys(v.clone()))?;
    Ok(Made::new(
        script::Wrote {
            path,
            id,
            kind: v["kind"].as_str().unwrap_or(""),
            routine: v["routine"].as_str(),
            text: v["text"].as_str().unwrap_or(""),
            target_seconds: v["target_seconds"].as_f64().unwrap_or(0.0),
            title: headline,
        },
        origin,
        fallback_reason,
    ))
}

fn expires(kind: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    match kind {
        news::KIND_ROUTINE => now + Duration::hours(12),
        news::KIND_RETRO => now + Duration::days(1),
        _ => now + Duration::days(3),
    }
}

/// One script about exactly `items` (not written yet: see [`write`]).
pub fn from_items(g: &Gen, items: &[Item], ask: &Ask, now: DateTime<Utc>) -> (Value, Byline) {
    // An explicit kind (the user's pick on the desk, a slot's kind) stands; the items' hint is
    // gated by the focus.
    let (kind, asap, downgraded) = match &ask.kind {
        Some(k) => (k.clone(), false, None),
        None => gated_kind(g, items),
    };
    let target = ask
        .target_seconds
        .or(g.target_seconds)
        .unwrap_or_else(|| target_for(items))
        .clamp(3.0, 180.0);
    let clock = g.clock(now);
    let who = names(g, items);
    let title = ask.title.clone().unwrap_or_else(|| match items {
        [one] => one.title.clone(),
        [first, rest @ ..] => format!("{} (+{} more)", first.title, rest.len()),
        [] => "news".into(),
    });
    let title = crate::util::truncate(&title, 200);
    let id = base_id(&kind, &title, now);
    let w = g.text(
        &prompt(&kind, items, target, &clock, &who, ask.note.as_deref()),
        target,
        template(&kind, items, &clock, &who, &id),
        g.phrase_for(&id),
        &[],
    );
    let text = if kind == news::KIND_ROUTINE || kind == news::KIND_RETRO {
        news::no_flash(w.text.clone())
    } else {
        w.text.clone()
    };
    let mut v = json!({
        "v": 1,
        "id": id,
        "kind": kind,
        "priority": priority_of(&kind),
        "created_at": news::ts(now),
        "expires_at": news::ts(expires(&kind, now)),
        "target_seconds": target,
        "text": text,
        "sources": items.iter().map(source_of).collect::<Vec<_>>(),
        "title": title,
    });
    if let Some(r) = &ask.routine {
        v["routine"] = json!(r);
    }
    if asap {
        v["air_asap"] = json!(true);
    }
    if let Some(n) = downgraded
        && let Some(a) = v["sources"].as_array_mut()
    {
        a.push(json!({"type": "station", "title": n}));
    }
    (v, w.byline())
}

/// `<base>-v<N+1>` for `<base>-v<N>`, else `<id>-v2`. A `-xxxx` clash suffix after the version
/// is dropped first.
pub fn next_version_id(id: &str) -> String {
    let re = regex::Regex::new(r"^(.*)-v(\d+)(-[0-9a-f]{4})?$").expect("regex");
    match re.captures(id) {
        Some(c) => {
            let n: u64 = c[2].parse().unwrap_or(1);
            format!("{}-v{}", &c[1], n + 1)
        }
        None => format!("{id}-v2"),
    }
}

/// The first free `<base>-v<N>` from [`next_version_id`] upward (a script, segment or aired
/// record with that id makes it taken), so regenerating v1 twice gives v2 and v3.
pub fn free_version_id(id: &str, out_dir: &Path, home: &Path) -> String {
    let mut next = next_version_id(id);
    for _ in 0..1000 {
        if !news::id_taken(&next, out_dir, home) {
            return next;
        }
        next = next_version_id(&next);
    }
    next
}

/// Where a script id lives: `<out_dir>/<id>.script.json`.
pub fn script_path(out_dir: &Path, id: &str) -> PathBuf {
    script::path(out_dir, id.trim_end_matches(".script.json"))
}

/// The old script's inbox items (from the cache; ids no longer there are skipped).
pub fn items_of(old: &Value, cache: Option<&ItemsFile>) -> Vec<Item> {
    let Some(c) = cache else { return vec![] };
    let ids: Vec<String> = old["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["id"].as_str().map(String::from))
        .collect();
    let mut out: Vec<Item> = vec![];
    for id in ids {
        if let Ok(mut v) = pick(c, std::slice::from_ref(&id))
            && let Some(i) = v.pop()
            && !out.iter().any(|o| o.id == i.id)
        {
            out.push(i);
        }
    }
    out
}

pub fn regen_prompt(
    old: &Value,
    kind: &str,
    items: &[Item],
    target: f64,
    clock: &Clock,
    who: &[String],
    note: Option<&str>,
) -> String {
    let written = crate::util::parse_ts(Some(&old["created_at"])).unwrap_or(clock.now);
    let titles: Vec<String> = old["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["type"] != "station")
        .filter_map(|s| s["title"].as_str().map(String::from))
        .collect();
    let stories = if items.is_empty() {
        if titles.is_empty() {
            String::new()
        } else {
            format!("What it is about: {}.\n", titles.join("; "))
        }
    } else {
        format!("The stories it covers:\n{}", facts_block(items, clock))
    };
    let rule = crate::people::prompt_rule(who);
    format!(
        "Write a NEW version of this {kind} radio bulletin for Samurai Radio, {length}, in the \
         same 1930s newsreader voice.\n\
         The earlier version was written {said} ({stamp}); it is now {now}. Restate every time \
         word as of now. {when}\n\
         Keep every person's name, number and fact it names, and invent none.\n\
         {stories}{rule}\n\
         {note}\
         The earlier version:\n\"\"\"\n{text}\n\"\"\"",
        length = prompts::length(target),
        said = clock.say(written),
        stamp = clock.stamp(written),
        now = clock.stamp(clock.now),
        when = clock.rule(),
        note = prompts::editor_note(note),
        text = old["text"].as_str().unwrap_or(""),
    )
}

/// A new version of `old` (not written yet: see [`write`]): fresh id, `replaces` = the old id,
/// kind / routine / target / title overridable, and the old optional fields kept (except
/// `draft` and `air_asap`, which belonged to the old one).
pub fn regenerate(
    g: &Gen,
    old: &Value,
    items: &[Item],
    ask: &Ask,
    now: DateTime<Utc>,
) -> Result<(Value, Byline)> {
    let old_id = old["id"].as_str().context("the script has no id")?;
    if old["text"].as_str().unwrap_or("").trim().is_empty() {
        bail!("{old_id}: the script has no text");
    }
    let kind = ask
        .kind
        .clone()
        .or_else(|| old["kind"].as_str().map(String::from))
        .unwrap_or_else(|| news::KIND_NEWS.into());
    let target = ask
        .target_seconds
        .or(g.target_seconds)
        .or(old["target_seconds"].as_f64())
        .unwrap_or(20.0)
        .clamp(3.0, 180.0);
    let clock = g.clock(now);
    let who = names(g, items);
    let id = next_version_id(old_id);
    let fallback = if items.is_empty() {
        old["text"].as_str().unwrap_or("").to_string()
    } else {
        template(&kind, items, &clock, &who, &id)
    };
    let w = g.text(
        &regen_prompt(old, &kind, items, target, &clock, &who, ask.note.as_deref()),
        target,
        fallback,
        g.phrase_for(&id),
        &[],
    );
    let text = if kind == news::KIND_ROUTINE || kind == news::KIND_RETRO {
        news::no_flash(w.text.clone())
    } else {
        w.text.clone()
    };
    let mut v = old.clone();
    let o = v
        .as_object_mut()
        .context("the script is not a JSON object")?;
    o.remove("draft");
    o.remove("air_asap");
    o.insert("id".into(), json!(id));
    o.insert("kind".into(), json!(kind));
    if ask.kind.is_some() {
        o.insert("priority".into(), json!(priority_of(&kind)));
    }
    o.insert("created_at".into(), json!(news::ts(now)));
    o.insert("expires_at".into(), json!(news::ts(expires(&kind, now))));
    o.insert("target_seconds".into(), json!(target));
    o.insert("text".into(), json!(text));
    o.insert("replaces".into(), json!(old_id));
    if let Some(r) = &ask.routine {
        o.insert("routine".into(), json!(r));
    }
    if let Some(t) = &ask.title {
        o.insert("title".into(), json!(crate::util::truncate(t, 200)));
    }
    Ok((v, w.byline()))
}
