//! W1 ground fixes, end to end against the built binary, throwaway repos and homes, and stub
//! `claude` scripts (never the real CLI): fresh ids (no overwrite), labelled template fallback,
//! the JSON-lines protocol, SIGTERM cancel, settings and recent airs in every command, ranking,
//! `kinds` and `measure`. Outputs stay in target/test-w1 (validated by contracts/validate.py).

use chrono::{Duration, Utc};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Instant;

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-w1")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn git_at(dir: &Path, args: &[&str], date: Option<&str>) {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    if let Some(d) = date {
        c.env("GIT_AUTHOR_DATE", d).env("GIT_COMMITTER_DATE", d);
    }
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repo with `n` commits on `track/<name>` merged --no-ff into master at `date`.
fn merge(repo: &Path, name: &str, n: usize, date: &str) {
    git_at(
        repo,
        &["checkout", "-q", "-b", &format!("track/{name}")],
        None,
    );
    for i in 0..n {
        std::fs::write(repo.join(format!("{name}{i}")), "x").unwrap();
        git_at(repo, &["add", "."], None);
        git_at(
            repo,
            &["commit", "-q", "-m", &format!("{name}: step {i}")],
            Some(date),
        );
    }
    git_at(repo, &["checkout", "-q", "master"], None);
    git_at(
        repo,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            &format!("Merge track/{name}: the {name} work"),
            &format!("track/{name}"),
        ],
        Some(date),
    );
}

fn rfc(t: chrono::DateTime<Utc>) -> String {
    t.to_rfc3339()
}

/// master with a 5-day-old merge of 20 commits and a 2-hour-old merge of 2 (before W1 the old
/// one won: 90 + 10 - 5 = 95 against 91).
fn workshop(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git_at(&repo, &["init", "-q", "-b", "master"], None);
    std::fs::write(repo.join("README"), "hi").unwrap();
    git_at(&repo, &["add", "README"], None);
    let now = Utc::now();
    git_at(
        &repo,
        &["commit", "-q", "-m", "Initial skeleton"],
        Some(&rfc(now - Duration::days(6))),
    );
    merge(&repo, "voice", 20, &rfc(now - Duration::days(5)));
    merge(&repo, "player", 2, &rfc(now - Duration::hours(2)));
    repo
}

/// A stub `claude`: logs its arguments to `<t>/args.log` and runs `body` (sh).
fn stub(t: &Path, body: &str) -> PathBuf {
    let bin = t.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("claude");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\n{body}\n",
            t.join("args.log").display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fake
}

fn reply(text: &str) -> String {
    format!(
        "cat <<'EOF'\n{}\nEOF",
        serde_json::json!({"type": "result", "is_error": false, "result": text})
    )
}

fn cmd(home: &Path, claude: Option<&Path>, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.arg("--home").arg(home).args(args).env(
        "RADIO_WRITER_CLAUDE",
        claude.unwrap_or(Path::new("/nonexistent/claude")),
    );
    c.env("RADIO_WRITER_BACKEND", "claude");
    c
}

fn run(home: &Path, claude: Option<&Path>, args: &[&str]) -> Output {
    cmd(home, claude, args).output().unwrap()
}

/// The JSON lines of a `--json-progress` run; asserts every stdout line is JSON.
fn lines(o: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON ({e}): {l}")))
        .collect()
}

fn done(o: &Output) -> Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let l = lines(o);
    let last = l.last().expect("no JSON line").clone();
    assert_eq!(last["event"], "done", "{last}");
    last
}

fn script(p: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn files(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn validate(d: &Path) {
    let has = Command::new("python3")
        .args(["-c", "import jsonschema"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !has {
        eprintln!("python3 jsonschema not available: validate.py skipped (make test runs it)");
        return;
    }
    let v = Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py");
    let out = Command::new("python3").arg(v).arg(d).output().unwrap();
    assert!(
        out.status.success(),
        "validate.py failed:\n{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

fn words_note(s: &Value) -> String {
    s["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["title"].as_str())
        .find(|t| t.starts_with("words: "))
        .unwrap_or("")
        .to_string()
}

#[test]
fn git_news_twice_gives_two_files_newest_story_first() {
    let t = dir("twice");
    let repo = workshop(&t);
    let (home, out) = (t.join("home"), t.join("scripts"));
    let args = [
        "git-news",
        "--repo",
        repo.to_str().unwrap(),
        "--since",
        "7d",
        "--out-dir",
        out.to_str().unwrap(),
        "--offline",
        "--json-progress",
    ];
    let a = done(&run(&home, None, &args));
    let b = done(&run(&home, None, &args));
    assert_ne!(a["id"], b["id"]);
    let (ia, ib) = (a["id"].as_str().unwrap(), b["id"].as_str().unwrap());
    assert!(
        ia.starts_with("git-merge-") && ib.starts_with(ia),
        "{ia} {ib}"
    );
    assert_eq!(ib.len(), ia.len() + 5, "{ib}: event id + -xxxx");
    assert_eq!(files(&out).len(), 2, "{:?}", files(&out));
    // The 2-hour-old merge of 2 commits beats the 5-day-old merge of 12.
    let s = script(a["script"].as_str().unwrap());
    assert!(
        s["sources"][0]["title"]
            .as_str()
            .unwrap()
            .contains("player"),
        "{s}"
    );
    assert!(a["events"].as_u64().unwrap() >= 4, "{a}"); // both merges are in the window
    assert_eq!(a["origin"], "template");
    assert_eq!(a["fallback_reason"], "offline");
    assert_eq!(words_note(&s), "words: template (offline)");
    assert_eq!(s["origin"], "template"); // script v1 `origin` (on master since Step 0)
    // A voiced id is taken too: its segment exists, so the next run gets a fresh one.
    std::fs::create_dir_all(home.join("segments")).unwrap();
    let c_id = format!("{ia}-zz");
    std::fs::write(
        home.join("segments").join(format!("{c_id}.segment.json")),
        "{}",
    )
    .unwrap();
    assert!(radio_writer::news::id_taken(&c_id, &out, &home));
    validate(&out);
}

#[test]
fn intro_routine_and_retro_never_overwrite() {
    let t = dir("fresh");
    let repo = workshop(&t);
    let (home, out) = (t.join("home"), t.join("scripts"));
    let o = out.to_str().unwrap();
    for args in [
        vec!["intro", "--out-dir", o, "--offline"],
        vec!["routine", "station-id", "--out-dir", o, "--offline"],
        vec![
            "retro",
            "--period",
            "week",
            "--repo",
            repo.to_str().unwrap(),
            "--out-dir",
            o,
            "--offline",
        ],
    ] {
        let before = files(&out).len();
        for _ in 0..2 {
            let r = run(&home, None, &args);
            assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
            assert_eq!(String::from_utf8_lossy(&r.stdout).lines().count(), 1);
        }
        assert_eq!(files(&out).len(), before + 2, "{args:?}: {:?}", files(&out));
    }
    assert!(files(&out).contains(&"station-intro.script.json".to_string()));
    validate(&out);
}

#[test]
fn a_failing_claude_is_a_labelled_template_with_the_reason() {
    let t = dir("fallback");
    let repo = workshop(&t);
    let (home, out) = (t.join("home"), t.join("scripts"));
    let fake = stub(&t, "echo 'Not logged in' >&2\nexit 1");
    let r = run(
        &home,
        Some(&fake),
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--out-dir",
            out.to_str().unwrap(),
            "--json",
        ],
    );
    let d = done(&r);
    assert_eq!(d["origin"], "template");
    let why = d["fallback_reason"].as_str().unwrap();
    assert!(why.contains("Not logged in"), "{why}");
    let s = script(d["script"].as_str().unwrap());
    assert_eq!(words_note(&s), format!("words: template ({why})"));
    assert!(String::from_utf8_lossy(&r.stderr).contains("TEMPLATE words: "));
    // A reply that is too long: "unusable".
    let long = "word ".repeat(400);
    let fake = stub(&t, &reply(&long));
    let d = done(&run(
        &home,
        Some(&fake),
        &["intro", "--out-dir", out.to_str().unwrap(), "--json"],
    ));
    assert!(
        d["fallback_reason"]
            .as_str()
            .unwrap()
            .starts_with("unusable"),
        "{d}"
    );
    // A good reply: origin claude, no reason.
    let fake = stub(
        &t,
        &reply("Flash! The player track landed this afternoon. Back to the music!"),
    );
    let d = done(&run(
        &home,
        Some(&fake),
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--out-dir",
            out.to_str().unwrap(),
            "--json",
        ],
    ));
    assert_eq!(
        (d["origin"].as_str(), d["fallback_reason"].as_null()),
        (Some("claude"), Some(()))
    );
    let s = script(d["script"].as_str().unwrap());
    assert_eq!(words_note(&s), "words: claude");
    assert_eq!(s["origin"], "claude");
    // Stages in order, then done.
    let l = lines(&run(
        &home,
        Some(&fake),
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--out-dir",
            out.to_str().unwrap(),
            "--json-progress",
        ],
    ));
    let stages: Vec<&str> = l.iter().filter_map(|v| v["stage"].as_str()).collect();
    assert_eq!(stages, ["collect", "prompt", "claude", "check", "write"]);
    assert!(l.iter().all(|v| v["t"].is_number() || v["event"] == "done"));
    validate(&out);
}

#[test]
fn sigterm_kills_claude_and_writes_nothing() {
    let t = dir("cancel");
    let repo = workshop(&t);
    let (home, out) = (t.join("home"), t.join("scripts"));
    let pids = t.join("pids");
    // claude and a grandchild both sleep; both pids are recorded.
    let fake = stub(
        &t,
        &format!(
            "sleep 300 &\necho $! >> '{p}'\necho $$ >> '{p}'\nsleep 300",
            p = pids.display()
        ),
    );
    let child = cmd(
        &home,
        Some(&fake),
        &[
            "git-news",
            "--repo",
            repo.to_str().unwrap(),
            "--out-dir",
            out.to_str().unwrap(),
            "--json-progress",
        ],
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let t0 = Instant::now();
    while std::fs::read_to_string(&pids)
        .map(|s| s.lines().count())
        .unwrap_or(0)
        < 2
    {
        assert!(t0.elapsed().as_secs() < 20, "stub claude never started");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let sent = Instant::now();
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let o = child.wait_with_output().unwrap();
    assert!(sent.elapsed().as_secs_f64() < 2.0, "{:?}", sent.elapsed());
    assert_eq!(
        o.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let l = lines(&o);
    let last = l.last().unwrap();
    assert_eq!(
        (last["event"].as_str(), last["code"].as_str()),
        (Some("error"), Some("cancelled"))
    );
    assert!(files(&out).is_empty(), "{:?}", files(&out));
    for pid in std::fs::read_to_string(&pids).unwrap().lines() {
        let t0 = Instant::now();
        while unsafe { libc::kill(pid.trim().parse().unwrap(), 0) } == 0 {
            assert!(t0.elapsed().as_secs() < 3, "claude process {pid} survived");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[test]
fn settings_and_recent_airs_reach_every_command() {
    let t = dir("settings");
    let repo = workshop(&t);
    let (home, out) = (t.join("home"), t.join("scripts"));
    std::fs::create_dir_all(home.join("aired")).unwrap();
    std::fs::write(
        home.join("aired/x.aired.json"),
        r#"{"v":1,"id":"x","script_id":"x","kind":"news","aired_at":"2026-12-18T10:05:00Z","played_seconds":3,"completed":true,"transcript":"Hark, the TELEGRAPH CLATTERS once more!"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join("config.toml"),
        "[writer]\ntarget_seconds = 12\nlanguages = \"es\"\nmin_score = 0\n",
    )
    .unwrap();
    let fake = stub(
        &t,
        &reply("Flash! Something happened today. Back to the music!"),
    );
    let o = out.to_str().unwrap();
    let r = repo.to_str().unwrap();
    let log = t.join("args.log");
    for args in [
        vec!["git-news", "--repo", r, "--out-dir", o],
        vec!["intro", "--out-dir", o],
        vec!["routine", "closing", "--out-dir", o],
        vec!["retro", "--period", "week", "--repo", r, "--out-dir", o],
        vec!["polish", "--kind", "news", "--text", "hello world"],
    ] {
        let _ = std::fs::remove_file(&log);
        let res = run(&home, Some(&fake), &args);
        // polish wants a JSON reply: this stub's plain text is "malformed" (exit 5); only the
        // prompt matters here.
        let want = if args[0] == "polish" {
            Some(5)
        } else {
            Some(0)
        };
        assert_eq!(
            res.status.code(),
            want,
            "{args:?}: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        let prompt = std::fs::read_to_string(&log).unwrap();
        assert!(
            prompt.contains("TELEGRAPH CLATTERS"),
            "{args:?}: no recent air in\n{prompt}"
        );
        if args[0] == "git-news" {
            // target_seconds = 12 -> "at most 30 words (12 seconds".
            assert!(prompt.contains("12 seconds"), "{prompt}");
        }
        if args[0] == "intro" {
            assert!(prompt.contains("Spanish"), "{prompt}");
        }
    }
    // use_claude = false: no claude call, labelled templates; polish refuses (exit 4).
    std::fs::write(home.join("config.toml"), "[writer]\nuse_claude = false\n").unwrap();
    let _ = std::fs::remove_file(&log);
    let d = done(&run(
        &home,
        Some(&fake),
        &["intro", "--out-dir", o, "--json"],
    ));
    assert_eq!(d["fallback_reason"], "use_claude = false");
    let p = run(
        &home,
        Some(&fake),
        &["polish", "--kind", "news", "--text", "hi", "--json"],
    );
    assert_eq!(p.status.code(), Some(4));
    assert_eq!(lines(&p).last().unwrap()["code"], "no_claude");
    assert!(!log.exists(), "claude was called with use_claude = false");
    // min_score from the settings: nothing reaches 200, so nothing is written.
    std::fs::write(home.join("config.toml"), "[writer]\nmin_score = 100\n").unwrap();
    let d = done(&run(
        &home,
        None,
        &[
            "git-news",
            "--repo",
            r,
            "--out-dir",
            o,
            "--offline",
            "--json",
        ],
    ));
    assert!(
        d["scripts"].as_array().unwrap().is_empty() && d["script"].is_null(),
        "{d}"
    );
    assert_eq!(d["min_score"], 100);
    validate(&out);
}

#[test]
fn a_fresh_merge_outranks_a_bigger_older_one() {
    use radio_writer::gitlog::{GitEvent, GitKind, score};
    let now = Utc::now();
    let ev = |count, age: Duration, kind| GitEvent {
        id: "x".into(),
        kind,
        subject: "s".into(),
        title: "t".into(),
        details: vec![],
        count,
        ts: now - age,
        score: 0,
        commits: vec![],
        people: vec![],
        pr: None,
        repo: None,
        sha: None,
    };
    let today = score(&ev(1, Duration::hours(3), GitKind::Merge), now);
    let old_big = score(&ev(20, Duration::days(5), GitKind::Merge), now);
    let yesterday_big = score(&ev(20, Duration::hours(30), GitKind::Merge), now);
    assert!(today > old_big, "{today} vs {old_big}");
    assert!(today >= 85, "a fresh merge stays breaking: {today}");
    assert!(yesterday_big > old_big);
    // A day-old merge still beats a brand-new branch.
    let branch = score(&ev(0, Duration::minutes(5), GitKind::NewBranch), now);
    assert!(yesterday_big > branch);
    // W-4: the merge that just landed ranks with (and, newer, sorts before) a bigger one from
    // five hours ago.
    let fresh_small = score(&ev(1, Duration::minutes(2), GitKind::Merge), now);
    let morning_big = score(&ev(12, Duration::hours(5), GitKind::Merge), now);
    assert!(fresh_small >= morning_big, "{fresh_small} vs {morning_big}");
}

#[test]
fn kinds_measure_and_usage() {
    let t = dir("kinds");
    let home = t.join("home");
    let k = done(&run(&home, None, &["kinds", "--json"]));
    assert_eq!(k["words_per_second"], 2.5);
    let kinds: Vec<&str> = k["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["news", "breaking", "retro", "routine"]);
    let f = t.join("text.txt");
    std::fs::write(&f, "Flash! ".repeat(25)).unwrap();
    let m = done(&run(
        &home,
        None,
        &[
            "measure",
            "--json",
            "--text-file",
            f.to_str().unwrap(),
            "--target-seconds",
            "8",
        ],
    ));
    assert_eq!(
        (m["words"].as_u64(), m["seconds"].as_f64()),
        (Some(25), Some(10.0))
    );
    assert_eq!(m["over_by"], 2.0);
    let c = done(&run(&home, None, &["measure", "--constants", "--json"]));
    assert_eq!(c["words_per_second"], 2.5);
    // Bad command line: exit 64, a JSON error line when --json was asked.
    let u = run(
        &home,
        None,
        &["git-news", "--no-such-flag", "--json-progress"],
    );
    assert_eq!(u.status.code(), Some(64));
    assert_eq!(lines(&u).last().unwrap()["code"], "usage");
}
