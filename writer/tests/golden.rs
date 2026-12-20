//! R0 safety net: golden files for every generator, so refactors of the prompt builders, the
//! script builders and the LLM seam stay byte-identical.
//!
//! - `prompts`: each generator runs online against a stub `claude` that logs its whole argv
//!   (prompt, system prompt and CLI flags) per call: tests/golden/prompts/<case>.txt.
//! - `offline`: each generator runs with `--offline` (template words): the scripts it writes,
//!   tests/golden/offline/<case>.txt.
//!
//! What depends on the clock or on commit hashes is masked first (see [`mask`]). The fixtures
//! and the clock are fixed: every command runs with `--now` (git-news's is hidden), the repos
//! are dated against it (the W3 fixture for retro and the desk), TZ=UTC.
//! `UPDATE_GOLDEN=1 cargo test --test golden` rewrites the files (only for an intended,
//! reviewed change).

mod common;

use common::{BIN, NO_BIN, git, out_dir, rev_parse, script};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The W3 fixture's clock (tests/data/w3/make_fixture.sh).
const NOW: &str = "2026-12-18T14:30:00Z";
/// A Friday evening for the routines.
const EVENING: &str = "2026-12-18T19:30:00Z";
/// git-news's clock (its repo is dated against it).
const NEWS_NOW: &str = "2026-12-18T19:00:00Z";

/// Masks what changes from run to run: the run's own directory, the moment a script was
/// written (`created_at`: the real clock even with `--now`), and polish's clock (polish has
/// no `--now`). Everything else is exact (but see [`REAL_CLOCK_EXPIRY`]).
fn mask(s: &str, root: &Path) -> String {
    let s = s.replace(root.to_str().unwrap(), "<T>");
    let stamp = Regex::new(r#""created_at": "[^"]*""#).unwrap();
    let s = stamp.replace_all(&s, r#""created_at": "<NOW>""#);
    let clock =
        Regex::new(r"it is now [A-Z][a-z]+day \d{1,2} [A-Z][a-z]+ \d{4}, \d{2}:\d{2}").unwrap();
    clock.replace_all(&s, "it is now <NOW>").into_owned()
}

/// Masks the retro's period name. It is measured against the real clock, not `--now`: the
/// script airs now, so the fixed Friday is "today" on 18 December and "on Friday" after it,
/// and its week is "this week", then "last week", then "the week of December 14" (a longer
/// name, so the 60-character headline may keep fewer counts: those are masked too).
fn mask_period(name: &str, s: &str) -> String {
    let re = match name {
        "retro-day" => r"\b(on Friday|Friday|today|Today)\b",
        "retro-week" => r"\b([Tt]his week|[Ll]ast week|[Tt]he week of December 14)\b",
        _ => return s.to_string(),
    };
    let s = Regex::new(re).unwrap().replace_all(s, "<PERIOD>");
    let counts = Regex::new(r#""title": "<PERIOD> in review: [^"]*""#).unwrap();
    counts
        .replace_all(&s, r#""title": "<PERIOD> in review: <COUNTS>""#)
        .into_owned()
}

/// The cases whose `expires_at` follows the real clock, not `--now`: masked too.
const REAL_CLOCK_EXPIRY: &[&str] = &["routine-weather", "retro-day", "retro-week"];

/// Compares `got` with tests/golden/<rel> (or writes it with UPDATE_GOLDEN=1). Returns the
/// difference as a message instead of panicking, so one run reports every case.
fn check(rel: &str, got: &str) -> Option<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(rel);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, got).unwrap();
    }
    let want = match std::fs::read_to_string(&path) {
        Ok(w) => w,
        Err(e) => {
            return Some(format!(
                "{}: {e} (UPDATE_GOLDEN=1 writes it)",
                path.display()
            ));
        }
    };
    if got == want {
        return None;
    }
    let line = got
        .lines()
        .zip(want.lines())
        .position(|(a, b)| a != b)
        .unwrap_or(got.lines().count().min(want.lines().count()));
    Some(format!(
        "{rel} differs at line {}:\n   got: {}\n  want: {}\n--- got in full:\n{got}",
        line + 1,
        got.lines().nth(line).unwrap_or("<end>"),
        want.lines().nth(line).unwrap_or("<end>"),
    ))
}

/// The stub `claude`: logs its argv to $GOLDEN_LOG/call-<n>.txt, replies with words and a
/// headline in the {"text", "title"} format.
fn stub_claude(t: &Path) -> PathBuf {
    let reply = serde_json::json!({
        "type": "result",
        "is_error": false,
        "result": serde_json::json!({
            "text": "Flash! This just in from the Samurai workshop ... good news all round. Back to the music!",
            "title": "Good news from the workshop"
        }).to_string()
    });
    script(
        &t.join("bin/claude"),
        &format!(
            "#!/bin/sh\nn=$(ls \"$GOLDEN_LOG\" | wc -l | tr -d ' ')\n\
             for a in \"$@\"; do printf '%s\\n<<ARG>>\\n' \"$a\"; done > \"$GOLDEN_LOG/call-$n.txt\"\n\
             cat <<'EOF'\n{reply}\nEOF\n"
        ),
    )
}

/// The calls the stub logged, in order.
fn calls(log: &Path) -> Vec<String> {
    let mut n = 0;
    let mut v = vec![];
    while let Ok(c) = std::fs::read_to_string(log.join(format!("call-{n}.txt"))) {
        v.push(c);
        n += 1;
    }
    v
}

/// git-news's repo, dated against NEWS_NOW: master with a skeleton (base), the writer track merged
/// 200 min ago, the voice track 140 min ago, tags v0.3.0 / v0.3.1 30 and 20 min ago.
/// Returns (repo, base, the writer merge).
fn news_repo(t: &Path) -> (PathBuf, String, String) {
    let repo = t.join("news-repo");
    std::fs::create_dir_all(&repo).unwrap();
    let now: chrono::DateTime<chrono::Utc> = NEWS_NOW.parse().unwrap();
    let at = |m: i64| (now - chrono::Duration::minutes(m)).to_rfc3339();
    let ivan = ("Ivan Petrov", "ivan@example.invalid");
    let g = |m: i64, args: &[&str]| git(&repo, ivan, &at(m), args);
    g(300, &["init", "-q", "-b", "master"]);
    std::fs::write(repo.join("README"), "hi").unwrap();
    g(300, &["add", "."]);
    g(300, &["commit", "-q", "-m", "Initial skeleton"]);
    let base = rev_parse(&repo, "HEAD");
    let mut merges = vec![];
    for (m, name, summary, subjects) in [
        (
            200,
            "writer",
            "fresh news first, labelled fallback",
            &["writer: newest story first", "writer: label template words"][..],
        ),
        (
            140,
            "voice",
            "the voice workshop opens its doors",
            &["voice: an original announcer voice"][..],
        ),
    ] {
        g(m, &["checkout", "-q", "-b", &format!("track/{name}")]);
        for (j, s) in subjects.iter().enumerate() {
            std::fs::write(repo.join(format!("{name}{j}")), s).unwrap();
            g(m, &["add", "."]);
            g(m, &["commit", "-q", "-m", s]);
        }
        g(m, &["checkout", "-q", "master"]);
        let msg = format!("Merge track/{name}: {summary}");
        g(
            m,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                &msg,
                &format!("track/{name}"),
            ],
        );
        merges.push(rev_parse(&repo, "HEAD"));
    }
    g(30, &["tag", "-a", "v0.3.0", "-m", "v0.3.0"]);
    g(20, &["tag", "-a", "v0.3.1", "-m", "v0.3.1"]);
    (repo, base, merges[0].clone())
}

/// The W3 fixture (fixed dates; tests/data/w3/make_fixture.sh) in `t/w3`.
fn w3_fixture(t: &Path) -> PathBuf {
    let w = t.join("w3");
    std::fs::create_dir_all(&w).unwrap();
    let s = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/w3/make_fixture.sh");
    let o = Command::new("sh").arg(&s).arg(&w).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    w
}

/// A fake calendar anchored at NOW: a stand-up in 12 min (due) and a 1:1 in 14 min.
fn fake_calendar(t: &Path) -> PathBuf {
    let p = t.join("fake-calendar.json");
    let doc = serde_json::json!({
        "anchor": NOW,
        "calendars": [{"id": "work", "title": "someone@health-samurai.io", "account": "Google"}],
        "events": [
            {"uid": "standup@example.invalid", "calendar": "work", "title": "Daily stand-up",
             "starts_in_minutes": 12, "minutes": 15, "location": "Kyoto room"},
            {"uid": "one@example.invalid", "calendar": "work", "title": "One on one",
             "starts_in_minutes": 14, "minutes": 30}
        ]
    });
    std::fs::write(&p, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    p
}

struct World {
    t: PathBuf,
    /// Home for the routines, git-news and polish: one team language (Russian, every
    /// news script), so the phrase instruction is always there and always Russian.
    home: PathBuf,
    /// Home for the repo weather (atomic-ehr/codegen, recorded CI runs).
    weather_home: PathBuf,
    news: PathBuf,
    base: String,
    writer_merge: String,
    w3: PathBuf,
    calendar: PathBuf,
}

fn world(t: &Path) -> World {
    let home = t.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.toml"),
        "[writer]\nlanguages = \"ru\"\nphrase_chance = 1.0\n",
    )
    .unwrap();
    let weather_home = t.join("weather-home");
    std::fs::create_dir_all(&weather_home).unwrap();
    std::fs::write(
        weather_home.join("config.toml"),
        "[writer]\nweather_window_hours = 6\n\n[[writer.repos]]\ngithub = \"atomic-ehr/codegen\"\n",
    )
    .unwrap();
    let (news, base, writer_merge) = news_repo(t);
    World {
        t: t.to_path_buf(),
        home,
        weather_home,
        news,
        base,
        writer_merge,
        w3: w3_fixture(t),
        calendar: fake_calendar(t),
    }
}

/// One generator run: its name, its home, its arguments (`{out}` = its own output dir).
struct Case {
    name: &'static str,
    home: PathBuf,
    args: Vec<String>,
}

fn cases(w: &World) -> Vec<Case> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let news = w.news.to_str().unwrap();
    let w3_home = w.w3.join("home");
    let origin = w.w3.join("origin");
    let origin = origin.to_str().unwrap();
    let weather_fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/repo-weather");
    let mut v = vec![];
    for r in ["intro", "closing", "station-id", "time-check"] {
        v.push(Case {
            name: match r {
                "intro" => "routine-intro",
                "closing" => "routine-closing",
                "station-id" => "routine-station-id",
                _ => "routine-time-check",
            },
            home: w.home.clone(),
            args: s(&["routine", r, "--out-dir", "{out}", "--now", EVENING]),
        });
    }
    v.push(Case {
        name: "routine-weather",
        home: w.weather_home.clone(),
        args: s(&[
            "routine",
            "weather",
            "--out-dir",
            "{out}",
            "--now",
            "2026-12-18T17:00:00Z",
            "--weather-fixtures",
            weather_fx.to_str().unwrap(),
        ]),
    });
    for p in ["day", "week"] {
        v.push(Case {
            name: if p == "day" {
                "retro-day"
            } else {
                "retro-week"
            },
            home: w.home.clone(),
            args: s(&[
                "retro",
                "--period",
                p,
                "--repo",
                origin,
                "--now",
                NOW,
                "--out-dir",
                "{out}",
            ]),
        });
    }
    v.push(Case {
        name: "git-news",
        home: w.home.clone(),
        args: s(&[
            "git-news",
            "--repo",
            news,
            "--since",
            "1d",
            "--max",
            "4",
            "--now",
            NEWS_NOW,
            "--out-dir",
            "{out}",
        ]),
    });
    // Four items since the base: one roundup. Three since the writer merge: three singles.
    v.push(Case {
        name: "merges-roundup",
        home: w.home.clone(),
        args: s(&[
            "git-news",
            "--repo",
            news,
            "--since-commit",
            &w.base,
            "--air-asap",
            "--now",
            NEWS_NOW,
            "--out-dir",
            "{out}",
        ]),
    });
    v.push(Case {
        name: "merges-singles",
        home: w.home.clone(),
        args: s(&[
            "git-news",
            "--repo",
            news,
            "--since-commit",
            &w.writer_merge,
            "--now",
            NEWS_NOW,
            "--out-dir",
            "{out}",
        ]),
    });
    v.push(Case {
        name: "reminder",
        home: w.home.clone(),
        args: s(&["reminder", "--next", "--now", NOW, "--out-dir", "{out}"]),
    });
    // The desk: the ticked inbox items (red CI + PR #233), then a new version of that script.
    v.push(Case {
        name: "desk-from",
        home: w3_home.clone(),
        args: s(&[
            "git-news",
            "--from",
            "ci:acme/codegen:run:9001,gh:acme/codegen:pr:233",
            "--note",
            "mention the Kyoto room",
            "--now",
            NOW,
            "--out-dir",
            "{out}",
        ]),
    });
    v
}

/// A copy of `home` for one case, so no case sees what another wrote (announced stories,
/// written reminders).
fn home_for(w: &World, name: &str, home: &Path) -> PathBuf {
    let to = w.t.join("homes").join(name);
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    let ok = Command::new("cp")
        .arg("-R")
        .arg(home)
        .arg(&to)
        .status()
        .unwrap();
    assert!(ok.success());
    to
}

/// Runs a case: TZ=UTC, the stub claude (or none), the fake calendar, the stub gh.
fn run(w: &World, home: &Path, args: &[String], out: &Path, claude: &Path, log: &Path) -> Output {
    let args: Vec<String> = args
        .iter()
        .map(|a| a.replace("{out}", out.to_str().unwrap()))
        .collect();
    Command::new(BIN)
        .arg("--home")
        .arg(home)
        .args(&args)
        .env("TZ", "UTC")
        .env("RADIO_WRITER_CLAUDE", claude)
        .env("RADIO_WRITER_BACKEND", "claude")
        .env("RADIO_WRITER_GH", w.w3.join("bin/gh"))
        .env("GH_DATA", w.w3.join("gh"))
        .env("GH_LOG", w.t.join("gh.log"))
        .env("RADIO_WRITER_FAKE_CALENDAR", &w.calendar)
        .env("GOLDEN_LOG", log)
        .output()
        .unwrap()
}

/// The inbox cache the desk cases read (`sources --refresh` with the stub gh).
fn refresh_inbox(w: &World) {
    let o = run(
        w,
        &w.w3.join("home"),
        &[
            "sources".into(),
            "--refresh".into(),
            "--json".into(),
            "--now".into(),
            NOW.into(),
        ],
        &w.t,
        Path::new(NO_BIN),
        &w.t,
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

/// The scripts in `dir` (and below), each masked, sorted.
fn scripts(dir: &Path, root: &Path) -> String {
    let mut v = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.to_string_lossy().ends_with(".script.json") {
                v.push(mask(&std::fs::read_to_string(&p).unwrap(), root));
            }
        }
    }
    v.sort();
    v.join("\n")
}

#[test]
fn prompts_match_their_golden_files() {
    let t = out_dir("test-golden", "prompts");
    let w = world(&t);
    refresh_inbox(&w);
    let claude = stub_claude(&t);
    let mut bad = vec![];
    let mut all = cases(&w);
    all.push(Case {
        name: "polish",
        home: w.home.clone(),
        args: vec![
            "polish".into(),
            "--kind".into(),
            "news".into(),
            "--text".into(),
            "the writer now puts fresh news first. thanks Ivan! PR #12 at https://example.invalid/pr/12".into(),
            "--instruction".into(),
            "make it brisker".into(),
        ],
    });
    for c in &all {
        let out = t.join("out").join(c.name);
        let log = t.join("log").join(c.name);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(&log).unwrap();
        let home = home_for(&w, c.name, &c.home);
        let o = run(&w, &home, &c.args, &out, &claude, &log);
        let got = calls(&log);
        assert!(
            !got.is_empty(),
            "{}: claude was never asked: {}",
            c.name,
            String::from_utf8_lossy(&o.stderr)
        );
        let text = got
            .iter()
            .enumerate()
            .map(|(i, a)| format!("=== call {}\n{}", i + 1, mask_period(c.name, &mask(a, &t))))
            .collect::<String>();
        bad.extend(check(&format!("prompts/{}.txt", c.name), &text));
    }
    // A new version of the desk script: its prompt carries the old text and the note.
    let from = std::fs::read_dir(t.join("out/desk-from"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".script.json"))
        .expect("desk-from wrote a script")
        .path();
    let log = t.join("log/regenerate");
    std::fs::create_dir_all(&log).unwrap();
    run(
        &w,
        &t.join("homes/desk-from"),
        &[
            "regenerate".into(),
            from.to_string_lossy().into_owned(),
            "--note".into(),
            "shorter".into(),
            "--now".into(),
            NOW.into(),
            "--out-dir".into(),
            "{out}".into(),
        ],
        &t.join("out/desk-from"),
        &claude,
        &log,
    );
    let text = calls(&log)
        .iter()
        .enumerate()
        .map(|(i, a)| format!("=== call {}\n{}", i + 1, mask(a, &t)))
        .collect::<String>();
    assert!(!text.is_empty(), "regenerate never asked claude");
    bad.extend(check("prompts/regenerate.txt", &text));
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

#[test]
fn offline_scripts_match_their_golden_files() {
    let t = out_dir("test-golden", "offline");
    let w = world(&t);
    refresh_inbox(&w);
    let mut bad = vec![];
    let expiry = Regex::new(r#""expires_at": "[^"]*""#).unwrap();
    for c in cases(&w) {
        let out = t.join("out").join(c.name);
        std::fs::create_dir_all(&out).unwrap();
        let mut args = c.args.clone();
        args.push("--offline".into());
        let home = home_for(&w, c.name, &c.home);
        let o = run(&w, &home, &args, &out, Path::new(NO_BIN), &t);
        assert!(
            o.status.success(),
            "{}: {}",
            c.name,
            String::from_utf8_lossy(&o.stderr)
        );
        let mut got = scripts(&out, &t);
        if REAL_CLOCK_EXPIRY.contains(&c.name) {
            got = expiry
                .replace_all(&got, r#""expires_at": "<NOW+>""#)
                .into_owned();
        }
        assert!(!got.is_empty(), "{}: no script", c.name);
        bad.extend(check(
            &format!("offline/{}.txt", c.name),
            &mask_period(c.name, &got),
        ));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}
