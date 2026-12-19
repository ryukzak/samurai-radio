//! L2: `radio-writer eval`: the writer's models side by side on frozen cases (a dev tool).
//!
//! - **Cases** (`eval/cases.json`, built in): the R0 golden prompts of every generator (git news
//!   and breaking news, the back-on-air singles and roundup, the desk bulletin and its
//!   regeneration, the daily and weekly retro, every routine including the calendar reminder),
//!   with and without a Russian or Spanish phrase, plus five polish drafts. The phrase request is
//!   added here exactly as [`crate::news::Gen::text`] adds it.
//! - **Backends:** `local:<model>` (the `local` backend, in its `llm-serve` child) and `claude`
//!   (the signed-in CLI), each case run `seeds` times. mistral.rs 0.8.1 has no per-request seed:
//!   the child's sampler is seeded once (0), so a fresh child answering the same requests in
//!   the same order gives the same words; the runs of one case differ because the sampler moved
//!   on. Claude's runs are plain repeats. Claude runs in a thread beside the local models.
//! - **Auto rubric**, the station's own checks ([`crate::news::judge`], and for polish
//!   [`crate::polish::parse_reply`] and [`crate::polish::lost`]): the backend answered; no meta
//!   talk; [`crate::speak::sanitize`] keeps it (not empty, not too long); the required strings
//!   are there; a headline that [`crate::headline::clean`] keeps, at most 60 characters as asked;
//!   the asked phrase is usable and no `PHRASE:` marker is left in the words; no fact lost (the
//!   case's names, and for polish every name and link of the draft). A run passes when all of
//!   them hold. **Template fallback**: what airs the template ([`crate::news::Gen::text`]
//!   falls back: an error, meta talk, sanitize, required).
//! - **Measured:** latency per reply (the writer's wall clock: starting the child and loading
//!   the model included), the child's load time, tokens per second and memory, and the writer's
//!   own peak memory.
//! - **Pass bar (the plan):** at least 95% rubric passes, a template-fallback rate within 2
//!   points of Claude's, median latency under 20 s.

use crate::lang::{self, Lang, Pick};
use crate::llm::{self, Llm, LlmCfg, Reply, local};
use crate::news::{self, Unusable};
use crate::polish;
use crate::when::Clock;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

/// The frozen cases.
pub const CASES: &str = include_str!("../eval/cases.json");

/// The polish cases' clock (the golden fixtures' Friday).
const NOW: &str = "2026-12-18T14:35:00Z";

#[derive(Debug, Clone, Deserialize)]
pub struct Case {
    pub id: String,
    /// breaking, news, roundup, retro, routine, polish.
    pub kind: String,
    #[serde(default)]
    pub prompt: String,
    pub target_seconds: Option<f64>,
    /// A phrase language to ask for (ru, es).
    pub phrase: Option<String>,
    #[serde(default)]
    pub required: Vec<String>,
    /// Facts (names) the words must keep.
    #[serde(default)]
    pub keep: Vec<String>,
    // Polish cases.
    #[serde(default)]
    pub draft: String,
    #[serde(default)]
    pub polish_kind: String,
    pub ask: Option<String>,
    #[serde(default)]
    pub languages: Vec<String>,
}

#[derive(Deserialize)]
struct CaseFile {
    cases: Vec<Case>,
}

pub fn cases() -> Result<Vec<Case>> {
    let f: CaseFile = serde_json::from_str(CASES).context("eval/cases.json")?;
    Ok(f.cases)
}

/// One backend under test.
#[derive(Debug, Clone, PartialEq)]
pub enum Under {
    Local(String),
    Claude,
}

impl Under {
    pub fn parse(s: &str) -> Result<Under> {
        let s = s.trim();
        if s == "claude" {
            return Ok(Under::Claude);
        }
        match s.strip_prefix("local:").or((s == "local").then_some("")) {
            Some(m) => {
                local::model_path(m).map_err(anyhow::Error::msg)?;
                Ok(Under::Local(m.to_string()))
            }
            None => bail!("unknown backend {s:?}: want claude or local:<model>"),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Under::Claude => "claude".into(),
            Under::Local(m) if m.is_empty() => format!("local:{}", local::DEFAULT_MODEL),
            Under::Local(m) => format!("local:{m}"),
        }
    }
}

/// One check of the rubric: `None` = does not apply to this case.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Checks {
    pub reply: bool,
    pub meta_talk: Option<bool>,
    pub sanitize: Option<bool>,
    pub required: Option<bool>,
    pub headline: Option<bool>,
    pub phrase: Option<bool>,
    pub lost: Option<bool>,
    /// L3: no digit left in the aired words (outside the required strings): numbers are read
    /// out in words.
    pub digits: Option<bool>,
}

impl Checks {
    pub fn named(&self) -> [(&'static str, Option<bool>); 8] {
        [
            ("reply", Some(self.reply)),
            ("meta_talk", self.meta_talk),
            ("sanitize", self.sanitize),
            ("required", self.required),
            ("headline", self.headline),
            ("phrase", self.phrase),
            ("lost", self.lost),
            ("digits", self.digits),
        ]
    }

    pub fn pass(&self) -> bool {
        self.named().iter().all(|(_, v)| v.unwrap_or(true))
    }

    pub fn failed(&self) -> Vec<&'static str> {
        self.named()
            .iter()
            .filter(|(_, v)| *v == Some(false))
            .map(|(n, _)| *n)
            .collect()
    }
}

/// One reply, judged.
#[derive(Debug, Clone, Serialize)]
pub struct Run {
    pub backend: String,
    pub case: String,
    pub kind: String,
    pub seed: u32,
    pub secs: f64,
    pub checks: Checks,
    pub pass: bool,
    /// The template would air.
    pub fallback: bool,
    pub why: Option<String>,
    pub text: String,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub stats: Option<local::Stats>,
}

fn pick(c: &Case) -> Option<Pick> {
    let l = Lang::from_code(c.phrase.as_deref()?)?;
    lang::pick(&c.id, &[l], 1.0)
}

/// The prompt a case sends (with the phrase request, as [`crate::news::Gen::text`] adds it).
pub fn words_prompt(c: &Case) -> String {
    let mut p = c.prompt.clone();
    if let Some(k) = pick(c) {
        p.push_str(&lang::phrase_request(&k));
    }
    p
}

pub fn polish_request(c: &Case) -> polish::Request {
    let now: DateTime<Utc> = NOW.parse().expect("fixed clock");
    let routine = (c.polish_kind == "routine").then(|| "reminder".to_string());
    polish::Request {
        kind: c.polish_kind.clone(),
        target_seconds: c
            .target_seconds
            .unwrap_or_else(|| polish::default_target(&c.polish_kind, routine.as_deref())),
        routine,
        draft: c.draft.clone(),
        instruction: c.ask.clone(),
        languages: c
            .languages
            .iter()
            .filter_map(|l| Lang::from_code(l))
            .collect(),
        clock: Clock::local(now, crate::when::DEFAULT_RELATIVE_HOURS),
        written_at: None,
        recent: vec![],
    }
}

fn no_marker(text: &str) -> bool {
    !text.to_ascii_uppercase().contains("PHRASE:")
}

fn headline_ok(raw: Option<&str>, clean: Option<&str>) -> bool {
    clean.is_some() && raw.is_some_and(|r| r.trim().chars().count() <= 60)
}

/// Ask one backend one case and judge the reply.
pub fn run_one(m: &dyn Llm, backend: &str, c: &Case, seed: u32) -> Run {
    let t = Instant::now();
    let is_local = m.name() == "local";
    let mut r = Run {
        backend: backend.into(),
        case: c.id.clone(),
        kind: c.kind.clone(),
        seed,
        secs: 0.0,
        checks: Checks::default(),
        pass: false,
        fallback: true,
        why: None,
        text: String::new(),
        title: None,
        notes: None,
        stats: None,
    };
    if c.kind == "polish" {
        let req = polish_request(c);
        let raw = m.complete_as(
            Reply::Polish,
            &polish::system_prompt(),
            &polish::prompt(&req),
            None,
        );
        r.secs = t.elapsed().as_secs_f64();
        if is_local {
            r.stats = local::last_stats();
        }
        let raw = match raw {
            Ok(x) => x,
            Err(e) => {
                r.why = Some(crate::util::one_line(&format!("{e:#}")));
                return r;
            }
        };
        r.checks.reply = true;
        match polish::parse_reply(&raw) {
            Err(e) => {
                r.checks.sanitize = Some(false);
                r.why = Some(e.to_string());
            }
            Ok((text, notes, title)) => {
                let text = polish::aired(&req.draft, &text);
                let keep = polish::kept(&req.draft);
                let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
                r.checks.digits = Some(!crate::numbers::has_digits(&text, &keep));
                let raw_title = serde_json::from_str::<serde_json::Value>(raw.trim())
                    .ok()
                    .and_then(|v| v["title"].as_str().map(String::from));
                let meta = crate::speak::meta_talk(&text);
                let gone = polish::lost(&req.draft, &text);
                r.checks.meta_talk = Some(!meta);
                r.checks.sanitize = Some(true);
                r.checks.headline = Some(headline_ok(raw_title.as_deref(), title.as_deref()));
                r.checks.phrase = Some(no_marker(&text));
                r.checks.lost = Some(gone.is_empty());
                if !gone.is_empty() {
                    r.why = Some(format!("lost {gone:?}"));
                }
                r.fallback = meta;
                r.text = text;
                r.title = title;
                r.notes = Some(notes);
            }
        }
        r.pass = r.checks.pass();
        return r;
    }
    let target = c.target_seconds.unwrap_or(20.0);
    let p = pick(c);
    let required: Vec<&str> = c.required.iter().map(String::as_str).collect();
    let raw = m.complete_as(
        news::reply_shape(p),
        llm::SYSTEM_PROMPT,
        &words_prompt(c),
        None,
    );
    r.secs = t.elapsed().as_secs_f64();
    if is_local {
        r.stats = local::last_stats();
    }
    let raw = match raw {
        Ok(x) => x,
        Err(e) => {
            r.why = Some(crate::util::one_line(&format!("{e:#}")));
            return r;
        }
    };
    r.checks.reply = true;
    let j = news::judge(&raw, target, p, &required);
    r.title = j.title.clone();
    r.checks.headline = Some(headline_ok(j.raw_title.as_deref(), j.title.as_deref()));
    match &j.words {
        Err(u) => {
            r.checks.meta_talk = Some(*u != Unusable::MetaTalk);
            if *u != Unusable::MetaTalk {
                r.checks.sanitize = Some(*u != Unusable::EmptyOrLong);
            }
            if *u == Unusable::Required {
                r.checks.required = Some(false);
            }
            r.why = Some(u.label().to_string());
            r.text = llm::split_reply(&raw).0;
        }
        Ok(text) => {
            r.fallback = false;
            r.checks.meta_talk = Some(true);
            r.checks.sanitize = Some(true);
            if !required.is_empty() {
                r.checks.required = Some(true);
            }
            r.checks.phrase = Some(no_marker(text) && j.phrase_ok.unwrap_or(true));
            if j.phrase_ok == Some(false) {
                r.why = Some(format!("phrase {:?}", j.said.clone().unwrap_or_default()));
            }
            let gone: Vec<&String> = c.keep.iter().filter(|k| !text.contains(*k)).collect();
            r.checks.lost = Some(gone.is_empty());
            if !gone.is_empty() {
                r.why = Some(format!("lost {gone:?}"));
            }
            r.checks.digits = Some(!crate::numbers::has_digits(text, &required));
            if r.checks.digits == Some(false) {
                r.why = Some("digits in the aired words".into());
            }
            r.text = text.clone();
        }
    }
    r.pass = r.checks.pass();
    r
}

/// What `eval` runs.
pub struct Plan {
    pub backends: Vec<Under>,
    pub seeds: u32,
    pub only: Option<String>,
    pub cfg: LlmCfg,
}

fn backend_of(u: &Under, cfg: &LlmCfg) -> Arc<dyn Llm> {
    match u {
        Under::Claude => Arc::new(llm::ClaudeCli::from_env(cfg.timeout())),
        Under::Local(m) => Arc::new(local::Local::new(LlmCfg {
            model: m.clone(),
            ..cfg.clone()
        })),
    }
}

/// Every run of the plan: the local models one after the other (each in a fresh child, stopped
/// after its runs), Claude beside them in a thread. `progress` gets one line per run.
pub fn run(plan: &Plan, progress: &(dyn Fn(&Run, usize, usize) + Sync)) -> Result<Vec<Run>> {
    let cases: Vec<Case> = cases()?
        .into_iter()
        .filter(|c| plan.only.as_ref().is_none_or(|o| c.id.contains(o.as_str())))
        .collect();
    if cases.is_empty() {
        bail!("no case matches");
    }
    let per = cases.len() * plan.seeds as usize;
    let total = per * plan.backends.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let one = |u: &Under| -> Vec<Run> {
        let m = backend_of(u, &plan.cfg);
        let label = u.label();
        let mut out = vec![];
        for seed in 1..=plan.seeds {
            for c in &cases {
                let r = run_one(m.as_ref(), &label, c, seed);
                let n = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                progress(&r, n, total);
                out.push(r);
            }
        }
        out
    };
    let mut runs = vec![];
    std::thread::scope(|s| {
        let claude = plan
            .backends
            .iter()
            .find(|u| **u == Under::Claude)
            .map(|u| s.spawn(|| one(u)));
        for u in plan.backends.iter().filter(|u| **u != Under::Claude) {
            local::stop();
            runs.extend(one(u));
            local::stop();
        }
        if let Some(h) = claude {
            runs.extend(h.join().unwrap_or_default());
        }
    });
    Ok(runs)
}

/// The numbers of one backend.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub backend: String,
    pub runs: usize,
    pub pass: usize,
    pub fallback: usize,
    pub median_secs: f64,
    pub p90_secs: f64,
    pub max_secs: f64,
    pub median_tok_per_sec: Option<f64>,
    pub load_secs: Vec<f64>,
    pub child_peak_mb: Option<u64>,
    pub child_rss_mb: Option<u64>,
    /// Checks failed, by name.
    pub failed: Vec<(String, usize)>,
    /// L3: runs whose aired words still have digits (the `digits` check; 0 is the bar for every
    /// backend).
    pub digits: usize,
}

impl Summary {
    pub fn pass_pct(&self) -> f64 {
        pct(self.pass, self.runs)
    }
    pub fn fallback_pct(&self) -> f64 {
        pct(self.fallback, self.runs)
    }
}

fn pct(a: usize, b: usize) -> f64 {
    if b == 0 {
        0.0
    } else {
        100.0 * a as f64 / b as f64
    }
}

fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let i = ((v.len() - 1) as f64 * q).round() as usize;
    v[i]
}

pub fn summarize(runs: &[Run], backends: &[Under]) -> Vec<Summary> {
    backends
        .iter()
        .map(|u| {
            let label = u.label();
            let rs: Vec<&Run> = runs.iter().filter(|r| r.backend == label).collect();
            let mut secs: Vec<f64> = rs.iter().map(|r| r.secs).collect();
            let mut tps: Vec<f64> = rs
                .iter()
                .filter_map(|r| r.stats.as_ref())
                .map(|s| s.tok_per_sec)
                .filter(|x| *x > 0.0)
                .collect();
            let mut failed: Vec<(String, usize)> = vec![];
            for r in &rs {
                for f in r.checks.failed() {
                    match failed.iter_mut().find(|(n, _)| n == f) {
                        Some(x) => x.1 += 1,
                        None => failed.push((f.to_string(), 1)),
                    }
                }
            }
            Summary {
                backend: label,
                runs: rs.len(),
                pass: rs.iter().filter(|r| r.pass).count(),
                fallback: rs.iter().filter(|r| r.fallback).count(),
                median_secs: quantile(&mut secs, 0.5),
                p90_secs: quantile(&mut secs, 0.9),
                max_secs: secs.iter().cloned().fold(0.0, f64::max),
                median_tok_per_sec: (!tps.is_empty()).then(|| quantile(&mut tps, 0.5)),
                load_secs: rs
                    .iter()
                    .filter_map(|r| r.stats.as_ref()?.load_secs)
                    .collect(),
                child_peak_mb: rs
                    .iter()
                    .filter_map(|r| Some(r.stats.as_ref()?.peak_mb))
                    .max(),
                child_rss_mb: rs
                    .iter()
                    .filter_map(|r| Some(r.stats.as_ref()?.rss_mb))
                    .max(),
                failed,
                digits: rs.iter().filter(|r| r.checks.digits == Some(false)).count(),
            }
        })
        .collect()
}

/// The plan's pass bar for one local backend against Claude: (passes, reasons).
pub fn verdict(s: &Summary, claude: Option<&Summary>) -> (bool, Vec<String>) {
    let mut why = vec![];
    let pass_ok = s.pass_pct() >= 95.0;
    why.push(format!(
        "rubric {:.1}% {} 95%",
        s.pass_pct(),
        if pass_ok { ">=" } else { "<" }
    ));
    let fb_ok = match claude {
        Some(c) => {
            let d = s.fallback_pct() - c.fallback_pct();
            why.push(format!(
                "template fallback {:.1}% vs claude {:.1}% ({:+.1} points{})",
                s.fallback_pct(),
                c.fallback_pct(),
                d,
                if d <= 2.0 { "" } else { ", over 2" }
            ));
            d <= 2.0
        }
        None => {
            why.push("template fallback: no claude run to compare".into());
            false
        }
    };
    let lat_ok = s.median_secs < 20.0;
    why.push(format!(
        "median latency {:.1} s {} 20 s",
        s.median_secs,
        if lat_ok { "<" } else { ">=" }
    ));
    let digits_ok = s.digits == 0;
    why.push(format!("digits left in aired words: {} (want 0)", s.digits));
    (pass_ok && fb_ok && lat_ok && digits_ok, why)
}

/// The summary table (stdout and the report).
pub fn table(sums: &[Summary], writer_peak_mb: u64) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "| backend | runs | rubric pass | template fallback | median s | p90 s | max s | gen tok/s | load s | model process peak / after reply MB | checks failed | digits left (want 0) |"
    );
    let _ = writeln!(s, "|---|---|---|---|---|---|---|---|---|---|---|---|");
    for x in sums {
        let loads = if x.load_secs.is_empty() {
            "-".into()
        } else {
            let mut l = x.load_secs.clone();
            format!("{:.1} (x{})", quantile(&mut l, 0.5), l.len())
        };
        let mem = match (x.child_peak_mb, x.child_rss_mb) {
            (Some(p), Some(r)) => format!("{p} / {r}"),
            _ => "-".into(),
        };
        let failed = if x.failed.is_empty() {
            "-".into()
        } else {
            x.failed
                .iter()
                .map(|(n, c)| format!("{n} {c}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            s,
            "| {} | {} | {:.1}% ({}) | {:.1}% ({}) | {:.1} | {:.1} | {:.1} | {} | {} | {} | {} | {} |",
            x.backend,
            x.runs,
            x.pass_pct(),
            x.pass,
            x.fallback_pct(),
            x.fallback,
            x.median_secs,
            x.p90_secs,
            x.max_secs,
            x.median_tok_per_sec
                .map_or("-".into(), |t| format!("{t:.1}")),
            loads,
            mem,
            failed,
            x.digits
        );
    }
    let _ = writeln!(
        s,
        "\nThe writer process itself (`radio-writer eval`, the model in its child): peak RSS {writer_peak_mb} MB."
    );
    s
}

/// The markdown report.
pub fn report(runs: &[Run], plan: &Plan, writer_peak_mb: u64, started: DateTime<Utc>) -> String {
    let sums = summarize(runs, &plan.backends);
    let claude = sums.iter().find(|s| s.backend == "claude");
    let mut s = String::new();
    let _ = writeln!(s, "# Writer LLM eval (L2)\n");
    let _ = writeln!(
        s,
        "{} cases x {} seeds per backend, started {}. Temperature {}, max_tokens {}, timeout {} s. \
         Rubric: the station's own checks (see `writer/src/eval.rs`).\n",
        runs.iter()
            .map(|r| r.case.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        plan.seeds,
        started.format("%Y-%m-%d %H:%M UTC"),
        plan.cfg.temperature,
        plan.cfg.max_tokens,
        plan.cfg.timeout_secs
    );
    let _ = writeln!(s, "## Summary\n");
    s.push_str(&table(&sums, writer_peak_mb));
    let _ = writeln!(
        s,
        "\n## Pass bar (>= 95% rubric, template fallback within 2 points of Claude, median < 20 s)\n"
    );
    for x in sums.iter().filter(|x| x.backend != "claude") {
        let (ok, why) = verdict(x, claude);
        let _ = writeln!(
            s,
            "- **{}: {}**: {}",
            x.backend,
            if ok { "PASS" } else { "FAIL" },
            why.join("; ")
        );
    }
    let _ = writeln!(s, "\n## By kind (rubric pass / runs)\n");
    let kinds: Vec<&str> = {
        let mut k: Vec<&str> = runs.iter().map(|r| r.kind.as_str()).collect();
        k.sort();
        k.dedup();
        k
    };
    let _ = writeln!(
        s,
        "| backend | {} |\n|---|{}",
        kinds.join(" | "),
        "---|".repeat(kinds.len())
    );
    for x in &sums {
        let cells: Vec<String> = kinds
            .iter()
            .map(|k| {
                let rs: Vec<&Run> = runs
                    .iter()
                    .filter(|r| r.backend == x.backend && r.kind == *k)
                    .collect();
                format!("{}/{}", rs.iter().filter(|r| r.pass).count(), rs.len())
            })
            .collect();
        let _ = writeln!(s, "| {} | {} |", x.backend, cells.join(" | "));
    }
    let _ = writeln!(s, "\n## Failures\n");
    let mut any = false;
    for r in runs.iter().filter(|r| !r.pass) {
        any = true;
        let _ = writeln!(
            s,
            "- {} `{}` seed {}: {}{} ({})\n  > {}",
            r.backend,
            r.case,
            r.seed,
            r.checks.failed().join(", "),
            if r.fallback { " -> TEMPLATE" } else { "" },
            r.why.as_deref().unwrap_or("-"),
            crate::util::truncate(&crate::util::one_line(&r.text), 400)
        );
    }
    if !any {
        let _ = writeln!(s, "None.");
    }
    let _ = writeln!(s, "\n## Samples (seed 1)\n");
    let ids: Vec<&str> = {
        let mut v: Vec<&str> = vec![];
        for r in runs {
            if !v.contains(&r.case.as_str()) {
                v.push(&r.case);
            }
        }
        v
    };
    for id in ids {
        let _ = writeln!(s, "### {id}\n");
        for r in runs.iter().filter(|r| r.case == id && r.seed == 1) {
            let _ = writeln!(
                s,
                "- **{}** ({:.1} s{}) *{}*\n\n  {}\n",
                r.backend,
                r.secs,
                if r.pass { "" } else { ", FAIL" },
                r.title.as_deref().unwrap_or("(no title)"),
                r.text.replace('\n', " / ")
            );
        }
    }
    s
}

/// L3 (plan L4): the blind A/B kit's ten cases: news, breaking, roundup, retro, routine closing,
/// reminder, polish, one Russian phrase, one Spanish phrase, merge news.
pub const AB_CASES: [&str; 10] = [
    "news-back-voice",
    "breaking-release-031",
    "roundup-back",
    "retro-day",
    "routine-closing",
    "routine-reminder",
    "polish-player",
    "breaking-voice-merge-ru",
    "news-back-release-es",
    "breaking-writer-merge",
];

/// One A/B script: the words as they would air, written by `backend`.
#[derive(Debug, Clone, Serialize)]
pub struct AbScript {
    pub case: String,
    pub backend: String,
    pub path: std::path::PathBuf,
    /// Tries until the station's checks passed (a failed try would have aired the template).
    pub tries: u32,
    pub pass: bool,
}

/// The kind and routine a case's script gets (script v1 kinds).
fn ab_kind(c: &Case) -> (&'static str, Option<&'static str>) {
    match c.kind.as_str() {
        "breaking" => (news::KIND_BREAKING, None),
        "retro" => (news::KIND_RETRO, None),
        "routine" if c.id.contains("reminder") => (news::KIND_ROUTINE, Some("reminder")),
        "routine" if c.id.contains("closing") => (news::KIND_ROUTINE, Some("closing")),
        "routine" => (news::KIND_ROUTINE, Some("intro")),
        "polish" if c.polish_kind == "routine" => (news::KIND_ROUTINE, Some("reminder")),
        _ => (news::KIND_NEWS, None),
    }
}

/// Write the A/B kit's scripts into `dir`: each of [`AB_CASES`] by each backend, as it would
/// air (the judged words, a phrase applied, numbers in words), as script v1
/// `ab-<case>-<n>.json` (`n` = the backend's index, so the file names do not tell who wrote
/// it). A reply that fails the station's checks is asked again (up to `tries` times).
pub fn ab_scripts(
    backends: &[Under],
    cfg: &LlmCfg,
    dir: &std::path::Path,
    tries: u32,
    progress: &dyn Fn(&str),
) -> Result<Vec<AbScript>> {
    std::fs::create_dir_all(dir)?;
    let all = cases()?;
    let mut out = vec![];
    let now = Utc::now();
    for (bi, u) in backends.iter().enumerate() {
        local::stop();
        let m = backend_of(u, cfg);
        let label = u.label();
        for id in AB_CASES {
            let c = all
                .iter()
                .find(|c| c.id == id)
                .with_context(|| format!("no eval case {id}"))?;
            let mut r = run_one(m.as_ref(), &label, c, 1);
            let mut n = 1;
            while !r.pass && n < tries {
                n += 1;
                r = run_one(m.as_ref(), &label, c, n);
            }
            progress(&format!(
                "{label:<16} {id:<26} {} after {n} tr{}: {}",
                if r.pass { "pass" } else { "FAIL" },
                if n == 1 { "y" } else { "ies" },
                crate::util::truncate(&crate::util::one_line(&r.text), 90)
            ));
            let (kind, routine) = ab_kind(c);
            let sid = format!("ab-{id}-{bi}");
            let mut s = news::Script::new(
                sid.clone(),
                kind,
                news::PRIORITY_NEWS,
                now,
                chrono::Duration::days(30),
                c.target_seconds.unwrap_or(20.0),
                r.text.clone(),
                vec![crate::script::Source::new(
                    "station",
                    format!("A/B case {id}"),
                )],
            )
            .title(r.title.clone().or_else(|| Some(id.to_string())));
            if let Some(rt) = routine {
                s = s.routine(rt);
            }
            let origin = match u {
                Under::Claude => llm::Origin::Claude,
                Under::Local(_) => llm::Origin::Local,
            };
            news::label(&mut s, origin, None);
            if c.kind == "polish" {
                s.origin = Some(
                    match origin {
                        llm::Origin::Local => "local-polish",
                        _ => "claude-polish",
                    }
                    .into(),
                );
            }
            let path = news::write_script(dir, &s)?;
            out.push(AbScript {
                case: id.into(),
                backend: label.clone(),
                path,
                tries: n,
                pass: r.pass,
            });
        }
        local::stop();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Fake;

    #[test]
    fn the_cases_load_and_cover_every_kind() {
        let c = cases().unwrap();
        assert!(c.len() >= 30, "{}", c.len());
        for k in ["breaking", "news", "roundup", "retro", "routine", "polish"] {
            assert!(c.iter().any(|x| x.kind == k), "{k}");
        }
        assert!(c.iter().any(|x| x.phrase.as_deref() == Some("ru")));
        assert!(c.iter().any(|x| x.phrase.as_deref() == Some("es")));
        assert!(c.iter().any(|x| x.id == "routine-reminder"));
        let mut ids: Vec<&str> = c.iter().map(|x| x.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), c.len(), "unique ids");
        // The phrase request is added like Gen::text does.
        let ru = c
            .iter()
            .find(|x| x.id == "breaking-voice-merge-ru")
            .unwrap();
        assert!(words_prompt(ru).contains("PHRASE: "));
        assert!(
            !words_prompt(c.iter().find(|x| x.id == "breaking-voice-merge").unwrap())
                .contains("PHRASE")
        );
    }

    fn case(id: &str) -> Case {
        cases().unwrap().into_iter().find(|c| c.id == id).unwrap()
    }

    #[test]
    fn a_good_reply_passes_and_a_bad_one_falls_back() {
        let c = case("breaking-voice-merge-ru");
        let good = Fake::always(
            r#"{"text": "Flash! The voice track is in, thanks to Ivan. Back to the music!\nPHRASE: Удачи, друзья!", "title": "Ivan opens the voice workshop"}"#,
        );
        let r = run_one(&good, "claude", &c, 1);
        assert!(r.pass, "{r:?}");
        assert!(!r.fallback);
        assert!(r.text.ends_with("Удачи, друзья!"));

        // The phrase marker inside the line: split off, not aired.
        let inline = Fake::always(
            r#"{"text": "Flash! The voice track is in, thanks to Ivan. Back to the music! PHRASE: Удачи, друзья!", "title": "Ivan opens the voice workshop"}"#,
        );
        let r = run_one(&inline, "claude", &c, 1);
        assert!(r.pass, "{r:?}");
        assert!(!r.text.contains("PHRASE"));

        let refusal = Fake::always(
            r#"{"text": "I'm sorry, I cannot write that. Could you clarify?", "title": "x"}"#,
        );
        let r = run_one(&refusal, "claude", &c, 1);
        assert!(!r.pass && r.fallback);
        assert_eq!(r.checks.failed(), ["meta_talk"]);

        let failed = Fake::new(vec![Err("timed out".into())]);
        let r = run_one(&failed, "claude", &c, 1);
        assert!(!r.pass && r.fallback && !r.checks.reply);
    }

    #[test]
    fn soft_checks_fail_the_rubric_without_a_fallback() {
        let c = case("breaking-voice-merge-ru");
        // A lost name, an unusable phrase and an over-long headline: words still air.
        let m = Fake::always(
            r#"{"text": "Flash! The voice track is in. Back to the music!\nPHRASE: Good luck!", "title": "The voice track has been merged into the main line of the workshop today"}"#,
        );
        let r = run_one(&m, "claude", &c, 1);
        assert!(!r.pass && !r.fallback, "{r:?}");
        assert_eq!(r.checks.failed(), ["headline", "phrase", "lost"]);

        let req = case("routine-time-check");
        let m = Fake::always(
            r#"{"text": "It is seven thirty at Health Samurai, back to the music.", "title": "Time check"}"#,
        );
        let r = run_one(&m, "claude", &req, 1);
        assert!(r.fallback);
        assert_eq!(r.checks.failed(), ["required"]);
    }

    #[test]
    fn polish_checks_lost_facts() {
        let c = case("polish-pr-ru");
        let m = Fake::always(
            r#"{"text": "This just in: the writer puts fresh news first! Thanks, Ivan. PR 12 at https://example.invalid/pr/12", "title": "Fresh news first", "notes": "Brisker."}"#,
        );
        let r = run_one(&m, "claude", &c, 1);
        assert!(r.pass, "{r:?}");
        let m = Fake::always(
            r#"{"text": "This just in: the writer puts fresh news first!", "title": "Fresh news first", "notes": "Brisker."}"#,
        );
        let r = run_one(&m, "claude", &c, 1);
        assert!(!r.pass && !r.fallback);
        assert_eq!(r.checks.failed(), ["lost"]);
    }

    #[test]
    fn the_pass_bar() {
        let runs: Vec<Run> = (0..20)
            .map(|i| Run {
                backend: if i < 10 { "local:qwen3-4b" } else { "claude" }.into(),
                case: format!("c{i}"),
                kind: "news".into(),
                seed: 1,
                secs: if i < 10 { 5.0 } else { 9.0 },
                checks: Checks {
                    reply: true,
                    ..Default::default()
                },
                pass: true,
                fallback: false,
                why: None,
                text: String::new(),
                title: None,
                notes: None,
                stats: None,
            })
            .collect();
        let b = [Under::Local("qwen3-4b".into()), Under::Claude];
        let s = summarize(&runs, &b);
        let (ok, why) = verdict(&s[0], Some(&s[1]));
        assert!(ok, "{why:?}");
        assert_eq!(s[0].median_secs, 5.0);
        let mut worse = runs.clone();
        worse[0].fallback = true;
        worse[0].pass = false;
        let s = summarize(&worse, &b);
        let (ok, why) = verdict(&s[0], Some(&s[1]));
        assert!(!ok, "{why:?}"); // 90% rubric, +10 points fallback
        assert_eq!(Under::parse("local:qwen3-4b").unwrap(), b[0]);
        assert!(Under::parse("local:gpt").is_err());
        assert!(Under::parse("gpt").is_err());
    }
}
