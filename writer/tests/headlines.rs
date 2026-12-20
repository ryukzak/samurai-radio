//! T3e: every generated script carries a `title`, a headline of at most 60 characters for the
//! player's rolling title line. End to end against the built binary, throwaway repos and homes,
//! and stub `claude` scripts (never the real CLI): template headlines from every command, Claude's
//! headline from the `{text, title}` reply, the older reply formats (no title, plain text), a
//! messy headline cleaned, `polish` with and without a title. Outputs stay in target/test-t3e
//! (validated by contracts/validate.py in `make test`).

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-t3e")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn git(repo: &Path, date: &str, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Ivan Petrov")
        .env("GIT_AUTHOR_EMAIL", "ivan@example.invalid")
        .env("GIT_COMMITTER_NAME", "Ivan Petrov")
        .env("GIT_COMMITTER_EMAIL", "ivan@example.invalid")
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// master: a skeleton (the base), then two track merges and a tag, all an hour or two old.
/// Returns (repo, base sha).
fn workshop(root: &Path) -> (PathBuf, String) {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let now = chrono::Utc::now();
    let at = |h: i64| (now - chrono::Duration::minutes(h)).to_rfc3339();
    git(&repo, &at(300), &["init", "-q", "-b", "master"]);
    std::fs::write(repo.join("README"), "hi").unwrap();
    git(&repo, &at(300), &["add", "."]);
    git(&repo, &at(300), &["commit", "-q", "-m", "Initial skeleton"]);
    let base = String::from_utf8(
        Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    for (i, (name, summary, subjects)) in [
        (
            "writer",
            "fresh news first, labelled fallback (verified)",
            vec!["writer: newest story first", "writer: label template words"],
        ),
        (
            "voice",
            "the voice workshop opens its doors",
            vec!["voice: an original announcer voice"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let t = at(200 - 60 * i as i64);
        git(
            &repo,
            &t,
            &["checkout", "-q", "-b", &format!("track/{name}")],
        );
        for (j, s) in subjects.iter().enumerate() {
            std::fs::write(repo.join(format!("{name}{j}")), s).unwrap();
            git(&repo, &t, &["add", "."]);
            git(&repo, &t, &["commit", "-q", "-m", s]);
        }
        git(&repo, &t, &["checkout", "-q", "master"]);
        git(
            &repo,
            &t,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                &format!("Merge track/{name}: {summary}"),
                &format!("track/{name}"),
            ],
        );
    }
    git(&repo, &at(30), &["tag", "-a", "v0.3.0", "-m", "v0.3.0"]);
    git(&repo, &at(20), &["tag", "-a", "v0.3.1", "-m", "v0.3.1"]);
    (repo, base)
}

/// A stub `claude` printing `result` as its `.result`.
fn stub(t: &Path, result: &str) -> PathBuf {
    let bin = t.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("claude");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\ncat <<'EOF'\n{}\nEOF\n",
            serde_json::json!({"type": "result", "is_error": false, "result": result})
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fake
}

/// A fixed-offset zone where it is now about 14:00, so the workshop's commits (at most five
/// hours old) are always on today's local date and in this week, whatever the real clock
/// says: retro day/week cut at local midnight. (Etc/GMT-N is UTC+N.)
fn afternoon_tz() -> String {
    use chrono::Timelike;
    let off = 14 - chrono::Utc::now().hour() as i32; // -9..=14
    format!("Etc/GMT{:+}", -off)
}

fn run(home: &Path, claude: Option<&Path>, args: &[&str]) -> Output {
    let out = Command::new(BIN)
        .arg("--home")
        .arg(home)
        .args(args)
        .env("TZ", afternoon_tz())
        .env(
            "RADIO_WRITER_CLAUDE",
            claude.unwrap_or(Path::new("/nonexistent/claude")),
        )
        .env("RADIO_WRITER_BACKEND", "claude")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// The scripts a run printed (one path per stdout line).
fn scripts(o: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter(|l| l.ends_with(".script.json"))
        .map(|p| serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap())
        .collect()
}

fn title(s: &Value) -> String {
    let t = s["title"]
        .as_str()
        .unwrap_or_else(|| panic!("no title in {s}"))
        .to_string();
    assert!(
        !t.trim().is_empty() && t.chars().count() <= 60,
        "title {t:?} ({} chars)",
        t.chars().count()
    );
    assert!(
        !t.contains(['"', '“', '”', '`', '*']),
        "title has quotes or markup: {t:?}"
    );
    t
}

#[test]
fn every_command_writes_a_title_of_at_most_60_chars() {
    let t = dir("every");
    let (repo, base) = workshop(&t);
    let home = t.join("home");
    let out = t.join("scripts");
    let o = out.to_str().unwrap();
    let r = repo.to_str().unwrap();
    let mut all: Vec<(String, String)> = Vec::new();
    let mut take = |label: &str, out: Output| {
        let ss = scripts(&out);
        assert!(!ss.is_empty(), "{label}: no script");
        for s in ss {
            all.push((label.to_string(), title(&s)));
        }
    };
    take(
        "intro",
        run(&home, None, &["intro", "--out-dir", o, "--offline"]),
    );
    for r_ in ["closing", "station-id", "time-check"] {
        take(
            r_,
            run(&home, None, &["routine", r_, "--out-dir", o, "--offline"]),
        );
    }
    take(
        "git-news",
        run(
            &home,
            None,
            &[
                "git-news",
                "--repo",
                r,
                "--since",
                "1d",
                "--max",
                "4",
                "--out-dir",
                o,
                "--offline",
            ],
        ),
    );
    take(
        "since-commit",
        run(
            &home,
            None,
            &[
                "git-news",
                "--repo",
                r,
                "--since-commit",
                &base,
                "--air-asap",
                "--out-dir",
                t.join("merged").to_str().unwrap(),
                "--offline",
            ],
        ),
    );
    for p in ["day", "week"] {
        take(
            p,
            run(
                &home,
                None,
                &[
                    "retro",
                    "--period",
                    p,
                    "--repo",
                    r,
                    "--out-dir",
                    o,
                    "--offline",
                ],
            ),
        );
    }
    // The repo weather from recorded CI runs (atomic-ehr/codegen: red builds).
    let wh = t.join("weather-home");
    std::fs::create_dir_all(&wh).unwrap();
    std::fs::write(
        wh.join("config.toml"),
        "[writer]\nweather_window_hours = 6\n\n[[writer.repos]]\ngithub = \"atomic-ehr/codegen\"\n",
    )
    .unwrap();
    let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/repo-weather");
    take(
        "weather",
        run(
            &wh,
            None,
            &[
                "routine",
                "weather",
                "--out-dir",
                o,
                "--offline",
                "--now",
                "2026-12-18T17:00:00Z",
                "--weather-fixtures",
                fx.to_str().unwrap(),
            ],
        ),
    );
    for (l, t) in &all {
        eprintln!("{l:<13} {t}");
    }
    let find = |l: &str| {
        all.iter()
            .filter(|(x, _)| x == l)
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
    };
    let news = find("git-news");
    assert!(
        news.contains(&"Writer track: Fresh news first, labelled fallback")
            && news.contains(&"Ivan tags release v0.3.1"),
        "{news:?}"
    );
    assert_eq!(
        find("day"),
        ["Today in review: 2 merges, 2 releases, 4 commits"]
    );
    assert_eq!(find("closing"), ["Samurai Radio signs off for the day"]);
    assert!(
        find("weather")[0].contains("codegen"),
        "{:?}",
        find("weather")
    );
    // Four items since the base: one restart roundup.
    assert_eq!(
        find("since-commit"),
        ["Back on a fresh build: 4 stories from Ivan"]
    );
}

#[test]
fn claude_title_is_used_cleaned_or_derived_when_missing() {
    let t = dir("claude");
    let (repo, _) = workshop(&t);
    let r = repo.to_str().unwrap();
    let words = "Flash! This just in from the Samurai workshop ... the writer track was merged \
                 into the main line, and the news now comes fresh. Back to the music!";
    let cases: [(&str, String, Option<&str>); 4] = [
        (
            "with-title",
            serde_json::json!({"text": words, "title": "Writer desk learns to put fresh news first"})
                .to_string(),
            Some("Writer desk learns to put fresh news first"),
        ),
        (
            "messy-title",
            serde_json::json!({"text": words, "title": "\"Flash! 🎙 The writer desk learns, at long last, to put the freshest news first of all\""})
                .to_string(),
            None,
        ),
        // A {text} reply without a title, and the older plain-text reply: the template headline.
        (
            "no-title",
            serde_json::json!({ "text": words }).to_string(),
            Some("Voice track: The voice workshop opens its doors"),
        ),
        (
            "plain-text",
            words.to_string(),
            Some("Voice track: The voice workshop opens its doors"),
        ),
    ];
    for (name, reply, want) in cases {
        let d = t.join(name);
        let fake = stub(&d, &reply);
        let out = run(
            &d.join("home"),
            Some(&fake),
            &[
                "git-news",
                "--repo",
                r,
                "--since",
                "1d",
                "--max",
                "1",
                "--out-dir",
                d.join("scripts").to_str().unwrap(),
                "--phrase-chance",
                "0",
            ],
        );
        let s = &scripts(&out)[0];
        assert_eq!(s["origin"], "claude", "{name}: {s}");
        assert!(
            s["text"]
                .as_str()
                .unwrap()
                .starts_with("Flash! This just in"),
            "{name}"
        );
        assert!(
            !s["text"].as_str().unwrap().contains('{'),
            "{name}: JSON in the words"
        );
        let got = title(s);
        eprintln!("{name:<11} {got}");
        match want {
            Some(w) => assert_eq!(got, w, "{name}"),
            None => assert!(
                got.starts_with("Flash! The writer desk learns, at long last"),
                "{name}: {got}"
            ),
        }
    }
}

#[test]
fn polish_returns_a_title_with_or_without_claude_giving_one() {
    let t = dir("polish");
    let draft = "Ivan finished the voice workshop today, come and listen.";
    for (name, reply, want) in [
        (
            "with",
            serde_json::json!({"text": "Ladies and gentlemen ... Ivan has finished the voice workshop today! Come and listen.", "notes": "period voice", "title": "Ivan ships the voice workshop"}),
            "Ivan ships the voice workshop",
        ),
        (
            "without",
            serde_json::json!({"text": "Ladies and gentlemen ... Ivan has finished the voice workshop today! Come and listen.", "notes": "period voice"}),
            "Ivan has finished the voice workshop today",
        ),
    ] {
        let d = t.join(name);
        let fake = stub(&d, &reply.to_string());
        let out = run(
            &d.join("home"),
            Some(&fake),
            &["polish", "--kind", "news", "--text", draft],
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["title"], want, "{name}: {v}");
        assert!(v["title"].as_str().unwrap().chars().count() <= 60);
    }
}
