//! T2b: `radio-writer watch` as a real process on a throwaway git repo and spool. Offline
//! (templates, never claude) and silent. Spools are kept under target/test-watch/ so
//! `make test` can run contracts/validate.py over them.

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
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

fn commit(dir: &Path, file: &str, msg: &str) {
    std::fs::write(dir.join(file), msg).unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-q", "-m", msg]);
}

/// master with a merged track/player and an unmerged track/voice (one commit).
fn workshop(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "master"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    commit(&repo, "README", "Initial skeleton");
    git(&repo, &["checkout", "-q", "-b", "track/player"]);
    commit(&repo, "player.rs", "player: mpv seek and volume");
    commit(&repo, "playlist.rs", "player: playlist panel with resume");
    git(&repo, &["checkout", "-q", "master"]);
    git(
        &repo,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge track/player: seek, playlist, resume (approved)",
            "track/player",
        ],
    );
    git(&repo, &["checkout", "-q", "-b", "track/voice"]);
    commit(&repo, "voice.rs", "voice: announcer voice on Metal");
    git(&repo, &["checkout", "-q", "master"]);
    repo
}

/// Merge new work into master WITHOUT creating a branch (fetched from a side clone), so the
/// merge is the only new event.
fn merge_from_side(root: &Path, repo: &Path) {
    let side = root.join("side");
    let out = Command::new("git")
        .args(["clone", "-q"])
        .arg(repo)
        .arg(&side)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    git(&side, &["config", "commit.gpgsign", "false"]);
    git(&side, &["checkout", "-q", "-b", "work", "origin/master"]);
    commit(&side, "writer.rs", "writer: git news worker");
    commit(
        &side,
        "status.rs",
        "writer: status file for the station panel",
    );
    git(repo, &["fetch", "-q", side.to_str().unwrap(), "work"]);
    git(
        repo,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge track/writer: T2b git news worker (approved)",
            "FETCH_HEAD",
        ],
    );
}

fn spool(name: &str) -> PathBuf {
    let h = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-watch")
        .join(name);
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    h
}

struct Worker {
    child: Child,
}

impl Worker {
    fn start(home: &Path, repo: &Path, extra: &[&str]) -> Worker {
        Worker::start_with(
            home,
            repo,
            extra,
            true,
            &[("RADIO_WRITER_CLAUDE", "/nonexistent/claude")],
        )
    }

    /// `offline = false` only with a fake `RADIO_WRITER_CLAUDE` in `env`.
    fn start_with(
        home: &Path,
        repo: &Path,
        extra: &[&str],
        offline: bool,
        env: &[(&str, &str)],
    ) -> Worker {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(home.join("watch.log"))
            .unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_radio-writer"));
        cmd.arg("--home").arg(home).arg("watch");
        // S2: no slot filling here (its scripts would join the counts); tests/slots.rs.
        cmd.arg("--no-plan");
        if offline {
            cmd.arg("--offline");
        }
        // Never reach a real claude, even if --offline regressed.
        cmd.env("RADIO_WRITER_CLAUDE", "/nonexistent/claude")
            .env("RADIO_WRITER_BACKEND", "claude");
        // Never the real calendar (CAL); tests/cal.rs covers the calendar part.
        cmd.env("RADIO_WRITER_FAKE_CALENDAR", "off");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = cmd
            .arg("--repo")
            .arg(repo)
            .args(extra)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap();
        Worker { child }
    }

    /// SIGTERM, then wait for a clean exit.
    fn term(mut self) -> std::process::ExitStatus {
        let ok = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(ok.success());
        let start = Instant::now();
        loop {
            if let Some(st) = self.child.try_wait().unwrap() {
                return st;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "worker did not stop on SIGTERM"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn status(home: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(home.join("status/writer.status.json")).ok()?)
        .ok()
}

fn scans(home: &Path) -> u64 {
    status(home)
        .and_then(|s| s["counters"]["scans"].as_f64())
        .unwrap_or(0.0) as u64
}

/// Wait until the worker has completed `n` scans more than `from` (and is idle again).
fn wait_scans(home: &Path, from: u64, n: u64, timeout: Duration) {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if scans(home) >= from + n && status(home).is_some_and(|s| s["state"] == "idle") {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "no {n} scans after {from} within {timeout:?}; status {:?}; log:\n{}",
        status(home),
        log(home)
    );
}

fn log(home: &Path) -> String {
    std::fs::read_to_string(home.join("watch.log")).unwrap_or_default()
}

fn scripts(home: &Path) -> BTreeSet<String> {
    std::fs::read_dir(home.join("scripts"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn read(home: &Path, name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(home.join("scripts").join(name)).unwrap())
        .unwrap()
}

/// contracts/validate.py over the spool, when Python + jsonschema are available (dev tool only).
fn validate(home: &Path) {
    let has = Command::new("python3")
        .args(["-c", "import jsonschema"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !has {
        eprintln!("python3 jsonschema not available: validate.py skipped (make test runs it)");
        return;
    }
    let v = Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py");
    let out = Command::new("python3").arg(v).arg(home).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "validate.py failed:\n{text}");
    eprintln!("validate {}: {}", home.display(), text.trim());
}

fn assert_status_v1(s: &Value) {
    let keys = [
        "v",
        "track",
        "state",
        "message",
        "updated_at",
        "pid",
        "counters",
        "current",
        "breaking_focus",
    ];
    assert!(
        s.as_object()
            .unwrap()
            .keys()
            .all(|k| keys.contains(&k.as_str())),
        "{s}"
    );
    assert_eq!(s["v"], 1);
    assert_eq!(s["track"], "writer");
    assert!(
        ["starting", "idle", "working", "error", "stopped"].contains(&s["state"].as_str().unwrap())
    );
    chrono::DateTime::parse_from_rfc3339(s["updated_at"].as_str().unwrap()).unwrap();
    assert!(
        s["counters"]
            .as_object()
            .unwrap()
            .values()
            .all(|v| v.is_number())
    );
}

const T: Duration = Duration::from_secs(20);

#[test]
fn new_merge_gives_exactly_one_script_and_restarts_never_repeat() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let home = spool("merge-restart");
    // This test is about the backlog: quiet start off.
    std::fs::create_dir_all(home.join("config")).unwrap();
    std::fs::write(home.join("config.toml"), "[writer]\nquiet_start = false\n").unwrap();

    // 1. Backlog: intro, the player merge on its own, small events in one roundup.
    let w = Worker::start(&home, &repo, &["--interval", "1"]);
    wait_scans(&home, 0, 2, T);
    let first = scripts(&home);
    assert!(first.contains("station-intro.script.json"), "{first:?}");
    let merges: Vec<_> = first
        .iter()
        .filter(|f| f.starts_with("git-merge-"))
        .collect();
    assert_eq!(merges.len(), 1, "{first:?}");
    assert_eq!(read(&home, merges[0])["kind"], "breaking");
    let roundups: Vec<_> = first
        .iter()
        .filter(|f| f.starts_with("git-roundup-"))
        .collect();
    assert_eq!(
        roundups.len(),
        1,
        "small events batched into one roundup: {first:?}"
    );
    let r = read(&home, roundups[0]);
    assert_eq!(r["kind"], "news");
    assert!(r["sources"].as_array().unwrap().len() >= 2, "{r}");
    assert_eq!(first.len(), 3, "{first:?}");
    let s = status(&home).unwrap();
    assert_status_v1(&s);
    assert_eq!(s["state"], "idle");
    assert!(
        s["message"]
            .as_str()
            .unwrap()
            .starts_with("watching 1 repo, "),
        "{s}"
    );

    // 2. A merge made while the worker runs: exactly one new script, the merge.
    let before = scans(&home);
    merge_from_side(tmp.path(), &repo);
    wait_scans(&home, before, 3, T);
    let second = scripts(&home);
    let new: Vec<_> = second.difference(&first).cloned().collect();
    assert_eq!(
        new.len(),
        1,
        "exactly one new script: {new:?}\n{}",
        log(&home)
    );
    assert!(new[0].starts_with("git-merge-"), "{new:?}");
    let m = read(&home, &new[0]);
    assert_eq!(m["kind"], "breaking");
    assert!(
        m["text"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("the writer track"),
        "{m}"
    );

    // 3. SIGTERM: clean exit, status "stopped".
    let st = w.term();
    assert!(st.success(), "{st:?}");
    let s = status(&home).unwrap();
    assert_status_v1(&s);
    assert_eq!(s["state"], "stopped", "{s}");
    validate(&home);

    // 4. Restart: nothing is written again. The intro was consumed by the voice and aired: still not rewritten.
    std::fs::remove_file(home.join("scripts/station-intro.script.json")).unwrap();
    std::fs::create_dir_all(home.join("aired")).unwrap();
    std::fs::write(
        home.join("aired/station-intro.aired.json"),
        r#"{"v":1,"id":"station-intro","script_id":"station-intro","kind":"station_id","aired_at":"2026-12-18T12:00:00Z","played_seconds":8.0,"completed":true,"transcript":"Good evening, ladies and gentlemen, this is Samurai Radio."}"#,
    )
    .unwrap();
    let mtimes: Vec<_> = second
        .iter()
        .filter(|f| *f != "station-intro.script.json")
        .map(|f| {
            std::fs::metadata(home.join("scripts").join(f))
                .unwrap()
                .modified()
                .unwrap()
        })
        .collect();
    let w = Worker::start(&home, &repo, &["--interval", "1"]);
    wait_scans(&home, 0, 3, T);
    let third = scripts(&home);
    let expect: BTreeSet<String> = second
        .iter()
        .filter(|f| *f != "station-intro.script.json")
        .cloned()
        .collect();
    assert_eq!(third, expect, "restart wrote something\n{}", log(&home));
    let mtimes2: Vec<_> = third
        .iter()
        .map(|f| {
            std::fs::metadata(home.join("scripts").join(f))
                .unwrap()
                .modified()
                .unwrap()
        })
        .collect();
    assert_eq!(mtimes, mtimes2, "no script rewritten");
    assert!(w.term().success());
    assert_eq!(status(&home).unwrap()["state"], "stopped");
    assert!(log(&home).contains("station intro already queued or aired"));
    // No temp files left anywhere.
    for d in ["scripts", "status", "state/writer"] {
        assert!(
            std::fs::read_dir(home.join(d)).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")),
            "{d}"
        );
    }
}

#[test]
fn config_reload_changes_interval_and_rate_limit_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let home = spool("config-reload");
    std::fs::create_dir_all(home.join("config")).unwrap();
    // One script per hour: the merge goes out, the roundup waits. Unknown keys are ignored.
    std::fs::write(
        home.join("config.toml"),
        "[writer]\nmax_per_hour = 1\nintro_on_start = false\nquiet_start = false\nfuture_key = \"x\"\n",
    )
    .unwrap();

    let w = Worker::start(&home, &repo, &["--interval", "3600"]);
    wait_scans(&home, 0, 1, T);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(scans(&home), 1, "interval 3600: no second scan yet");
    let s = scripts(&home);
    assert_eq!(s.len(), 1, "{s:?}");
    assert!(
        s.iter().next().unwrap().starts_with("git-merge-"),
        "intro off, merge first: {s:?}"
    );
    let st = status(&home).unwrap();
    assert_eq!(st["counters"]["interval_seconds"], 3600.0);
    assert_eq!(st["counters"]["scripts_last_hour"], 1.0);
    assert!(
        st["message"]
            .as_str()
            .unwrap()
            .contains("1/1 scripts this hour"),
        "{st}"
    );

    // The TUI changes the interval (tmp + rename): the worker picks it up and scans every second.
    std::fs::write(
        home.join("config.toml.tmp"),
        "[writer]\ninterval_seconds = 1\nmax_per_hour = 1\nintro_on_start = false\n",
    )
    .unwrap();
    std::fs::rename(home.join("config.toml.tmp"), home.join("config.toml")).unwrap();
    wait_scans(&home, 1, 3, T);
    assert_eq!(status(&home).unwrap()["counters"]["interval_seconds"], 1.0);
    assert_eq!(
        scripts(&home).len(),
        1,
        "rate limit still holds the roundup"
    );
    assert!(log(&home).contains("interval now 1 s"));

    // Raise the limit: the waiting roundup goes out on the next scan.
    std::fs::write(
        home.join("config.toml"),
        "[writer]\ninterval_seconds = 1\nmax_per_hour = 5\nintro_on_start = false\n",
    )
    .unwrap();
    let start = Instant::now();
    while scripts(&home).len() < 2 && start.elapsed() < T {
        std::thread::sleep(Duration::from_millis(50));
    }
    let s = scripts(&home);
    assert_eq!(s.len(), 2, "{s:?}\n{}", log(&home));
    assert!(s.iter().any(|f| f.starts_with("git-roundup-")), "{s:?}");

    // SIGINT stops it cleanly too.
    let ok = Command::new("kill")
        .args(["-INT", &w.child.id().to_string()])
        .status()
        .unwrap();
    assert!(ok.success());
    let mut w = w;
    let start = Instant::now();
    let st = loop {
        if let Some(st) = w.child.try_wait().unwrap() {
            break st;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no exit on SIGINT"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(st.success());
    assert_eq!(status(&home).unwrap()["state"], "stopped");
    validate(&home);
}

#[test]
fn settings_schema_is_a_writer_descriptor() {
    let out = Command::new(env!("CARGO_BIN_EXE_radio-writer"))
        .args(["settings", "--schema"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let d: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(d["v"], 1);
    assert_eq!(d["track"], "writer");
    let keys: Vec<&str> = d["settings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect();
    // CAL: plus the ten `calendar.*` keys of [writer.calendar]. Cast: + cast_emit. L4: the old
    // use_claude left the form (llm.backend, "Words by", is the switch; default local).
    let flat = keys.iter().filter(|k| !k.contains('.')).count();
    assert_eq!(flat, 18, "{keys:?}");
    assert!(!keys.contains(&"use_claude"));
    let b = d["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "llm.backend")
        .unwrap();
    assert_eq!(
        (b["default"].as_str(), b["label"].as_str()),
        (Some("local"), Some("Words by"))
    );
    assert!(keys.contains(&"cast_emit"));
    assert_eq!(
        keys.iter().filter(|k| k.starts_with("calendar.")).count(),
        11
    );
    assert!(
        !keys.contains(&"repos"),
        "repos live in [[writer.repos]] now"
    );
    for k in [
        "breaking_score",
        "weather_window_hours",
        "relative_hours",
        "retro_daily_at",
        "retro_weekly_day",
        "languages",
        "phrase_chance",
        "quiet_start",
        "roundup_min_events",
        "roundup_max_wait_minutes",
        "roundup_max_branches",
    ] {
        assert!(keys.contains(&k), "{k}: {keys:?}");
    }
    let lang = d["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "languages")
        .unwrap();
    assert_eq!(lang["default"], "ru,es");
    assert_eq!(lang["type"], "text");
    let home = spool("settings");
    std::fs::write(home.join("writer.settings.json"), &out.stdout).unwrap();
    validate(&home);
}

/// The offline intro's greetings for the local time (the worker uses the same rule).
fn greetings_now() -> (&'static str, &'static str, &'static str) {
    use chrono::Timelike;
    match chrono::Local::now().hour() {
        5..=11 => (
            "Good morning, ladies and gentlemen!",
            "Доброе утро, друзья!",
            "¡Buenos días, amigos!",
        ),
        12..=17 => (
            "Good afternoon, ladies and gentlemen!",
            "Добрый день, друзья!",
            "¡Buenas tardes, amigos!",
        ),
        _ => (
            "Good evening, ladies and gentlemen!",
            "Добрый вечер, друзья!",
            "¡Buenas noches, amigos!",
        ),
    }
}

#[test]
fn quiet_start_announces_nothing_old_but_a_new_merge() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let home = spool("quiet-start");

    // No config file: defaults (quiet_start = true, languages = ru,es). Only the intro is written.
    let w = Worker::start(&home, &repo, &["--interval", "1"]);
    wait_scans(&home, 0, 3, T);
    let first = scripts(&home);
    assert_eq!(
        first.iter().collect::<Vec<_>>(),
        ["station-intro.script.json"],
        "{first:?}\n{}",
        log(&home)
    );
    assert!(
        log(&home).contains("quiet start: 5 existing event(s) marked as seen"),
        "{}",
        log(&home)
    );
    let intro = read(&home, "station-intro.script.json")["text"]
        .as_str()
        .unwrap()
        .to_string();
    let (en, ru, es) = greetings_now();
    let want = format!("{en} {ru} {es} This is Samurai Radio");
    assert!(intro.starts_with(&want), "{intro}");
    eprintln!("intro: {intro}");

    // A merge made while it runs is announced, and only that.
    let before = scans(&home);
    merge_from_side(tmp.path(), &repo);
    wait_scans(&home, before, 3, T);
    let new: Vec<_> = scripts(&home).difference(&first).cloned().collect();
    assert_eq!(new.len(), 1, "{new:?}\n{}", log(&home));
    assert!(new[0].starts_with("git-merge-"), "{new:?}");
    assert!(w.term().success());

    // A restart (state exists now) is not a first start: no quiet-start line again, nothing written.
    let w = Worker::start(&home, &repo, &["--interval", "1"]);
    wait_scans(&home, 0, 2, T);
    assert!(w.term().success());
    assert_eq!(log(&home).matches("quiet start:").count(), 1);
    assert_eq!(scripts(&home).len(), 2);
    validate(&home);
}

#[test]
fn roundup_pacing_follows_the_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let home = spool("pacing");
    std::fs::create_dir_all(home.join("config")).unwrap();
    // A new branch with one commit is 2 small events: one branch waits, two branches go out.
    std::fs::write(
        home.join("config.toml"),
        "[writer]\nintro_on_start = false\nroundup_min_events = 3\nroundup_max_wait_minutes = 60\n",
    )
    .unwrap();
    let new_branch = |name: &str| {
        git(&repo, &["checkout", "-q", "-b", name]);
        commit(
            &repo,
            &format!("{}.rs", name.replace('/', "-")),
            &format!("{name}: first steps"),
        );
        git(&repo, &["checkout", "-q", "master"]);
    };

    let w = Worker::start(&home, &repo, &["--interval", "1"]);
    wait_scans(&home, 0, 2, T);
    assert!(scripts(&home).is_empty(), "quiet start");
    new_branch("track/alpha");
    let n = scans(&home);
    wait_scans(&home, n, 3, T);
    assert!(
        scripts(&home).is_empty(),
        "one branch (2 events) waits for a third event\n{}",
        log(&home)
    );
    assert!(
        status(&home).unwrap()["counters"]["pending"]
            .as_f64()
            .unwrap()
            >= 1.0
    );

    new_branch("track/beta");
    let n = scans(&home);
    wait_scans(&home, n, 2, T);
    let s = scripts(&home);
    assert_eq!(s.len(), 1, "{s:?}\n{}", log(&home));
    let r = read(&home, s.iter().next().unwrap());
    assert_eq!(r["kind"], "news");
    let titles = r["sources"].to_string();
    assert!(
        titles.contains("alpha") && titles.contains("beta"),
        "{titles}"
    );

    // roundup_max_wait_minutes = 0: a lone branch goes out at once (the file is reloaded live).
    let reloads = log(&home).matches("config.toml: reloaded").count();
    // Written aside and renamed, so the reload never sees a half-written file.
    std::fs::write(
        home.join("config.toml.tmp"),
        "[writer]\nintro_on_start = false\nroundup_min_events = 3\nroundup_max_wait_minutes = 0\n",
    )
    .unwrap();
    std::fs::rename(home.join("config.toml.tmp"), home.join("config.toml")).unwrap();
    // Wait for the reload itself (logged), not for a fixed time.
    let start = Instant::now();
    while log(&home).matches("config.toml: reloaded").count() <= reloads {
        assert!(
            start.elapsed() < T,
            "config.toml not reloaded\n{}",
            log(&home)
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    new_branch("track/gamma");
    let n = scans(&home);
    wait_scans(&home, n, 2, T);
    let s2 = scripts(&home);
    assert_eq!(s2.len(), 2, "{s2:?}\n{}", log(&home));
    let new: Vec<_> = s2.difference(&s).collect();
    assert!(read(&home, new[0])["sources"].to_string().contains("gamma"));
    assert!(w.term().success());
    validate(&home);
}

/// A fake `claude` that starts a long-lived grandchild (pid appended to $FAKE_PIDS), takes
/// $FAKE_SLEEP seconds, then answers like `claude --output-format json`.
fn fake_claude(dir: &Path) -> PathBuf {
    let p = dir.join("fake-claude");
    std::fs::write(
        &p,
        "#!/bin/sh\nsleep 300 &\necho $! >> \"$FAKE_PIDS\"\nsleep \"$FAKE_SLEEP\"\n\
         printf '%s' '{\"type\":\"result\",\"is_error\":false,\"result\":\"Good evening, ladies and gentlemen! This is Samurai Radio, live from the workshop. Stay tuned!\"}'\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn wait_dead(pid: &str) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn status_heartbeat_during_a_slow_claude_and_group_kill_on_sigterm() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let home = spool("heartbeat");
    std::fs::create_dir_all(home.join("config")).unwrap();
    // English only (the fake's intro has no greetings), every news script plain.
    std::fs::write(
        home.join("config.toml"),
        "[writer]\nlanguages = \"\"\nphrase_chance = 0\n",
    )
    .unwrap();
    let fake = fake_claude(tmp.path());
    let pids = tmp.path().join("pids");
    let env = [
        ("RADIO_WRITER_CLAUDE", fake.to_str().unwrap()),
        ("RADIO_WRITER_STATUS_EVERY", "1"),
        ("FAKE_PIDS", pids.to_str().unwrap()),
        ("FAKE_SLEEP", "5"),
    ];
    let w = Worker::start_with(&home, &repo, &["--interval", "1"], false, &env);

    // 1. The intro call takes 5 s: the status keeps ticking, state working, current station-intro.
    let mut stamps = BTreeSet::new();
    let mut ticking = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15)
        && !scripts(&home).contains("station-intro.script.json")
    {
        if let Some(s) = status(&home)
            && s["state"] == "working"
            && s["current"] == "station-intro"
        {
            stamps.insert(s["updated_at"].as_str().unwrap().to_string());
            if s["message"].as_str().unwrap().ends_with(" s)") {
                ticking = Some(s["message"].as_str().unwrap().to_string());
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!(
        "heartbeat: {} distinct updated_at during the call, last message {ticking:?}",
        stamps.len()
    );
    assert!(
        stamps.len() >= 3,
        "status not refreshed during the claude call: {stamps:?}\n{}",
        log(&home)
    );
    assert!(ticking.is_some_and(|m| m.starts_with("writing: station intro (")));
    let intro = read(&home, "station-intro.script.json");
    assert!(
        intro["text"]
            .as_str()
            .unwrap()
            .contains("live from the workshop"),
        "claude's words used: {intro}"
    );
    // The finished call's grandchild did not outlive it.
    let first_pid = std::fs::read_to_string(&pids)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_string();
    assert!(
        wait_dead(&first_pid),
        "grandchild {first_pid} of a finished call still alive"
    );

    // 2. Quiet start, then a merge: claude is called again; SIGTERM mid-call kills the whole group.
    wait_scans(&home, 0, 1, T);
    merge_from_side(tmp.path(), &repo);
    let start = Instant::now();
    while std::fs::read_to_string(&pids).unwrap().lines().count() < 2 {
        assert!(start.elapsed() < T, "no second claude call\n{}", log(&home));
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    let second_pid = std::fs::read_to_string(&pids)
        .unwrap()
        .lines()
        .nth(1)
        .unwrap()
        .to_string();
    assert!(alive(&second_pid), "grandchild runs during the call");
    let t0 = Instant::now();
    let st = w.term();
    assert!(st.success());
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "stop took {:?}",
        t0.elapsed()
    );
    assert!(
        wait_dead(&second_pid),
        "grandchild {second_pid} survived the cancel"
    );
    assert_eq!(status(&home).unwrap()["state"], "stopped");
    assert_eq!(
        scripts(&home).len(),
        1,
        "the cancelled news was not written"
    );
    validate(&home);
}
