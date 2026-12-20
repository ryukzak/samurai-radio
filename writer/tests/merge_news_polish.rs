//! T3c: `git-news --since-commit` (merge news after a station restart) on throwaway git repos,
//! and `polish` against a stub `claude` on PATH. Offline: never calls the real claude. Script
//! outputs stay in target/test-t3c and are checked with contracts/validate.py.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-t3c")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn git_out(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn git(dir: &Path, args: &[&str]) {
    git_out(dir, args);
}

/// A repo with one commit on master; returns (repo, base sha).
fn repo(root: &Path) -> (PathBuf, String) {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "master"]);
    std::fs::write(repo.join("README"), "hi").unwrap();
    git(&repo, &["add", "README"]);
    git(&repo, &["commit", "-q", "-m", "Initial skeleton"]);
    let base = git_out(&repo, &["rev-parse", "HEAD"]);
    (repo, base)
}

/// Branch `track/<name>` with one commit, merged --no-ff into master.
fn merge(repo: &Path, name: &str, what: &str) {
    git(repo, &["checkout", "-q", "-b", &format!("track/{name}")]);
    std::fs::write(repo.join(name), what).unwrap();
    git(repo, &["add", name]);
    git(repo, &["commit", "-q", "-m", &format!("{name}: {what}")]);
    git(repo, &["checkout", "-q", "master"]);
    git(
        repo,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            &format!("Merge track/{name}: {what}"),
            &format!("track/{name}"),
        ],
    );
}

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .arg("--home")
        .arg(home)
        .args(args)
        .env("RADIO_WRITER_CLAUDE", "/nonexistent/claude")
        .env("RADIO_WRITER_BACKEND", "claude")
        .output()
        .unwrap()
}

fn news(home: &Path, repo: &Path, sha: &str, out: &Path, asap: bool) -> Output {
    let mut a = vec![
        "git-news",
        "--repo",
        repo.to_str().unwrap(),
        "--since-commit",
        sha,
        "--out-dir",
        out.to_str().unwrap(),
        "--offline",
    ];
    if asap {
        a.push("--air-asap");
    }
    run(home, &a)
}

/// The scripts a run printed (one path per line).
fn written(o: &Output) -> Vec<Value> {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|p| serde_json::from_str(&std::fs::read_to_string(p.trim()).unwrap()).unwrap())
        .collect()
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
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "validate.py failed:\n{text}");
}

#[test]
fn up_to_three_items_get_one_air_asap_script_each_with_the_watch_ids() {
    let t = dir("singles");
    let (r, base) = repo(&t);
    merge(&r, "player", "seek and resume");
    merge(&r, "voice", "the announcer on Metal");
    git(&r, &["tag", "-a", "v0.2.0", "-m", "Second build"]);
    let out = t.join("out");
    let s = written(&news(&t.join("home"), &r, &base, &out, true));
    assert_eq!(s.len(), 3, "two merges and a tag");
    for x in &s {
        assert_eq!(x["kind"], "news");
        assert_eq!(x["air_asap"], true);
        assert_eq!(x["priority"], 95);
        assert!(x["text"].as_str().unwrap().contains("fresh build"));
    }
    // Same ids as the watch worker / plain git-news give these items: never aired twice.
    let now = chrono::Utc::now() + chrono::Duration::minutes(1);
    let ev = radio_writer::gitlog::Repo::open(&r)
        .unwrap()
        .events(now - chrono::Duration::days(1), now)
        .unwrap();
    for x in &s {
        assert!(
            ev.iter().any(|e| e.id == x["id"].as_str().unwrap()),
            "{} is not a watch id",
            x["id"]
        );
    }
    let ids: Vec<&str> = s.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert!(ids[0].starts_with("git-merge-") && ids[2].starts_with("git-tag-"));
    // Oldest merge first.
    assert!(
        s[0]["sources"][0]["title"]
            .as_str()
            .unwrap()
            .contains("player")
    );
    validate(&out);
}

#[test]
fn more_than_three_make_one_roundup_and_a_rerun_writes_nothing() {
    let t = dir("roundup");
    let (r, base) = repo(&t);
    for (n, w) in [
        ("player", "seek and resume"),
        ("voice", "the announcer on Metal"),
        ("writer", "merge news after a restart"),
        ("integration", "the live station"),
    ] {
        merge(&r, n, w);
    }
    let home = t.join("home");
    let out = t.join("out");
    let s = written(&news(&home, &r, &base, &out, true));
    assert_eq!(s.len(), 1);
    let x = &s[0];
    assert!(x["id"].as_str().unwrap().starts_with("git-merges-"));
    // The four merges, then the W1 words note.
    assert_eq!(x["sources"].as_array().unwrap().len(), 5);
    assert_eq!(x["sources"][4]["title"], "words: template (offline)");
    assert!(x["covers"]["label"].as_str().unwrap().contains('4'));
    assert_eq!(x["air_asap"], true);
    let text = x["text"].as_str().unwrap();
    for w in ["player", "voice", "writer", "integration"] {
        assert!(text.contains(w), "{w} missing in {text}");
    }
    validate(&out);

    // Same range again: nothing new, nothing written.
    let again = news(&home, &r, &base, &out, true);
    assert!(written(&again).is_empty());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already announced"));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);

    // One more merge: only that one goes out (a single, not a second roundup of all five).
    merge(&r, "docs", "the about page");
    let s = written(&news(&home, &r, &base, &out, true));
    assert_eq!(s.len(), 1);
    assert!(s[0]["id"].as_str().unwrap().starts_with("git-merge-"));
    assert!(
        s[0]["sources"][0]["title"]
            .as_str()
            .unwrap()
            .contains("docs")
    );
}

#[test]
fn already_aired_or_voiced_items_are_skipped() {
    let t = dir("dedup");
    let (r, base) = repo(&t);
    merge(&r, "player", "seek");
    merge(&r, "voice", "metal");
    let home = t.join("home");
    // First, without --air-asap into a scratch dir to learn the ids (no ledger yet there).
    let probe = written(&news(
        &t.join("probe-home"),
        &r,
        &base,
        &t.join("probe"),
        false,
    ));
    assert_eq!(probe.len(), 2);
    assert!(probe[0].get("air_asap").is_none(), "no air_asap key");
    assert_eq!(probe[0]["priority"], 50);
    // The player merge already aired, the voice merge is voiced and waiting.
    std::fs::create_dir_all(home.join("aired")).unwrap();
    std::fs::create_dir_all(home.join("segments")).unwrap();
    std::fs::write(
        home.join("aired/a1.aired.json"),
        format!(r#"{{"script_id": {}}}"#, probe[0]["id"]),
    )
    .unwrap();
    std::fs::write(
        home.join("segments/s1.segment.json"),
        format!(r#"{{"script_id": {}}}"#, probe[1]["id"]),
    )
    .unwrap();
    let o = news(&home, &r, &base, &t.join("out"), true);
    assert!(written(&o).is_empty());
    assert!(String::from_utf8_lossy(&o.stderr).contains("2 already announced"));
}

#[test]
fn unknown_commit_exits_3_not_found_with_a_clear_message() {
    let t = dir("unknown");
    let (r, _) = repo(&t);
    let o = news(
        &t.join("home"),
        &r,
        "0123456789abcdef0123456789abcdef01234567",
        &t.join("out"),
        true,
    );
    // W1: 3 = not found (2 is now "cancelled").
    assert_eq!(o.status.code(), Some(3));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("unknown commit"), "{err}");
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    // An option-looking sha is not passed to git.
    let o = news(&t.join("home"), &r, "--all", &t.join("out"), true);
    assert_ne!(o.status.code(), Some(0));
}

#[test]
fn the_repos_of_config_toml_are_searched_too() {
    let t = dir("config");
    let (r, base) = repo(&t);
    merge(&r, "player", "seek");
    let home = t.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.toml"),
        format!(
            "[writer]\n\n[[writer.repos]]\npaths = [\"{}\"]\n",
            r.display()
        ),
    )
    .unwrap();
    let not_git = t.join("not-git");
    std::fs::create_dir_all(&not_git).unwrap();
    let s = written(&news(&home, &not_git, &base, &t.join("out"), true));
    assert_eq!(s.len(), 1);
}

#[test]
fn the_station_can_detect_the_flag() {
    // integration/station.sh: `git-news --help | grep -q -- --since-commit`.
    let o = run(Path::new("/nonexistent"), &["git-news", "--help"]);
    let h = String::from_utf8_lossy(&o.stdout);
    assert!(h.contains("--since-commit") && h.contains("--air-asap"));
}

// ------------------------------------------------------------------ polish

/// A fake `claude` on PATH: logs its arguments to `log`, prints `reply` as its stdout.
fn stub(t: &Path, reply: &str) -> (PathBuf, PathBuf) {
    let bin = t.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let reply_file = t.join("reply.json");
    std::fs::write(&reply_file, reply).unwrap();
    let log = t.join("args.log");
    let fake = bin.join("claude");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\ncat '{}'\n",
            log.display(),
            reply_file.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    (bin, log)
}

/// A claude JSON envelope whose `.result` is `result`.
fn envelope(result: &str) -> String {
    serde_json::json!({"type": "result", "is_error": false, "result": result}).to_string()
}

fn polish(t: &Path, path: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .arg("--home")
        .arg(t.join("home"))
        .arg("polish")
        .args(args)
        .env_remove("RADIO_WRITER_CLAUDE")
        .env("RADIO_WRITER_BACKEND", "claude")
        .env("PATH", format!("{}:/usr/bin:/bin", path.display()))
        .output()
        .unwrap()
}

const DRAFT: &str = "hey all, Anna Petrova shipped the new player, 3 panels now. \
docs at https://example.com/p3 . Отличная работа, друзья!";

#[test]
fn polish_sends_the_draft_facts_length_and_instruction_and_prints_json() {
    let t = dir("polish");
    let reply = envelope(
        "{\"text\": \"Flash! Ladies and gentlemen ... Anna Petrova has shipped the new player, \
         with three panels! The docs are at https://example.com/p3 ... Отличная работа, друзья!\", \
         \"notes\": \"Made it period-style and funnier.\"}",
    );
    let (bin, log) = stub(&t, &reply);
    let o = polish(
        &t,
        &bin,
        &[
            "--kind",
            "breaking",
            "--text",
            DRAFT,
            "--instruction",
            "make it funnier",
            "--target-seconds",
            "12",
            "--language",
            "ru,es",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(j["text"].as_str().unwrap().starts_with("Flash! Ladies"));
    assert_eq!(j["notes"], "Made it period-style and funnier.");
    assert!(j["seconds"].as_f64().unwrap() > 5.0);
    let args = std::fs::read_to_string(&log).unwrap();
    // The instruction, the length (12 s = 30 words), the facts, the draft, the house style.
    for want in [
        "make it funnier",
        "at most 30 words (12 seconds",
        "\"Anna Petrova\"",
        "\"3\"",
        "\"https://example.com/p3\"",
        "\"Отличная работа, друзья!\"",
        "Russian and Spanish",
        DRAFT,
        "1930s mid-Atlantic",
        "a breaking news flash",
        "--system-prompt",
    ] {
        assert!(
            args.contains(want),
            "{want:?} not in the claude call:\n{args}"
        );
    }
}

#[test]
fn polish_default_length_comes_from_the_kind_and_lost_facts_are_flagged() {
    let t = dir("polish-default");
    // The reply drops the name and the link.
    let (bin, log) = stub(
        &t,
        &envelope("{\"text\": \"Good evening! The new player is here.\", \"notes\": \"\"}"),
    );
    let draft = t.join("draft.txt");
    std::fs::write(&draft, DRAFT).unwrap();
    let o = polish(
        &t,
        &bin,
        &[
            "--kind",
            "routine",
            "--routine",
            "station_id",
            "--text-file",
            draft.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    let notes = j["notes"].as_str().unwrap();
    assert!(
        notes.contains("Check:") && notes.contains("Anna Petrova"),
        "{notes}"
    );
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(args.contains("at most 15 words (6 seconds"), "{args}");
    assert!(args.contains("station id") && args.contains("Do not open with \"Flash\""));
}

#[test]
fn polish_json_in_takes_the_scripts_text_kind_and_length() {
    let t = dir("polish-json");
    let (bin, log) = stub(
        &t,
        &envelope(
            "{\"text\": \"Hold the phone, folks! The player is on master.\", \"notes\": \"Tightened.\"}",
        ),
    );
    let fx = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/scripts/fx-010-redeploy-news.script.json");
    let o = polish(&t, &bin, &["--json-in", fx.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(j["notes"], "Tightened.");
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(args.contains("(15 seconds") && args.contains("seek, playlist and resume"));
    assert!(args.contains("a news bulletin"));
}

#[test]
fn polish_without_claude_exits_4() {
    let t = dir("polish-none");
    let empty = t.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let o = polish(&t, &empty, &["--kind", "news", "--text", DRAFT]);
    assert_eq!(o.status.code(), Some(4));
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    assert!(err.contains("Claude CLI"), "{err}");
    assert!(o.stdout.is_empty());
    // Signed out: claude answers with is_error.
    let (bin, _) = stub(
        &t,
        r#"{"type":"result","is_error":true,"result":"Not logged in"}"#,
    );
    let o = polish(&t, &bin, &["--kind", "news", "--text", DRAFT]);
    assert_eq!(o.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&o.stderr).contains("Not logged in"));
}

#[test]
fn polish_malformed_reply_exits_5() {
    let t = dir("polish-bad");
    for reply in [
        envelope("Sure! Flash, ladies and gentlemen, the player is here."),
        envelope("{\"notes\": \"no text\"}"),
        "this is not json".to_string(),
    ] {
        let (bin, _) = stub(&t, &reply);
        let o = polish(&t, &bin, &["--kind", "news", "--text", DRAFT]);
        assert_eq!(o.status.code(), Some(5), "{reply}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("malformed"), "{err}");
        assert_eq!(err.trim().lines().count(), 1, "{err}");
    }
}

// ------------------------------------------------------------------ when-words (user ask: "add
// to the jingle the time, if less than 4 hours -- relative")

/// `merge` with the merge commit (and its branch commit) dated `date` (RFC 3339).
fn merge_at(repo: &Path, name: &str, what: &str, date: &str) {
    let g = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    g(&["checkout", "-q", "-b", &format!("track/{name}")]);
    std::fs::write(repo.join(name), what).unwrap();
    g(&["add", name]);
    g(&["commit", "-q", "-m", &format!("{name}: {what}")]);
    g(&["checkout", "-q", "master"]);
    g(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        &format!("Merge track/{name}: {what}"),
        &format!("track/{name}"),
    ]);
}

fn clock_says(mins_ago: i64) -> (String, String) {
    use chrono::{Duration, SecondsFormat, Utc};
    let now = Utc::now();
    let t = now - Duration::minutes(mins_ago);
    (
        t.to_rfc3339_opts(SecondsFormat::Secs, true),
        radio_writer::when::Clock::local(now, 4.0).say(t),
    )
}

#[test]
fn merge_news_says_when_relative_under_four_hours_absolute_beyond() {
    let t = dir("when");
    let (r, base) = repo(&t);
    // 90 minutes ago, yesterday, and fresh: three singles. "Yesterday" is yesterday at local
    // noon (12 to 36 hours ago): a fixed 26 hours ago is two days back before 02:00.
    let (d90, w90) = clock_says(90);
    let since_midnight = {
        use chrono::{Local, Timelike};
        Local::now().num_seconds_from_midnight() as i64 / 60
    };
    let (dy, wy) = clock_says(since_midnight + 12 * 60);
    assert_eq!(w90, "about an hour and a half ago");
    assert!(
        wy.starts_with("yesterday") || wy.starts_with("early yesterday"),
        "{wy}"
    );
    merge_at(&r, "voice", "the announcer on Metal", &dy);
    merge_at(&r, "player", "seek and resume", &d90);
    merge(&r, "writer", "merge news");
    let s = written(&news(&t.join("home"), &r, &base, &t.join("out"), true));
    assert_eq!(s.len(), 3);
    let text = |w: &str| -> String {
        s.iter()
            .map(|x| x["text"].as_str().unwrap().to_string())
            .find(|x| x.contains(w))
            .unwrap_or_else(|| panic!("no script about {w}"))
    };
    assert!(
        text("voice").contains(&format!("main line {wy}")),
        "{}",
        text("voice")
    );
    assert!(text("player").contains("main line about an hour and a half ago"));
    assert!(
        text("writer").contains("main line just a moment ago"),
        "{}",
        text("writer")
    );
    validate(&t.join("out"));

    // relative_hours = 0 in config.toml: even the fresh one gets a time of day.
    let t2 = dir("when-absolute");
    let home = t2.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), "[writer]\nrelative_hours = 0\n").unwrap();
    let s = written(&news(&home, &r, &base, &t2.join("out"), true));
    let writer = s
        .iter()
        .map(|x| x["text"].as_str().unwrap())
        .find(|x| x.contains("writer"))
        .unwrap();
    assert!(writer.contains("main line at "), "{writer}");
    assert!(!writer.contains(" ago"), "{writer}");
}

#[test]
fn merge_roundup_template_says_when_for_each_item() {
    let t = dir("when-roundup");
    let (r, base) = repo(&t);
    let (d, w) = clock_says(20);
    assert_eq!(w, "twenty minutes ago");
    for n in ["a", "b", "c"] {
        merge_at(&r, n, "work", &d);
    }
    merge(&r, "d", "work");
    let s = written(&news(&t.join("home"), &r, &base, &t.join("out"), false));
    let text = s[0]["text"].as_str().unwrap();
    assert_eq!(text.matches("twenty minutes ago").count(), 3, "{text}");
    assert!(text.contains("just a moment ago"), "{text}");
}

#[test]
fn the_claude_prompt_carries_the_event_time_the_writing_time_and_the_rule() {
    let t = dir("when-prompt");
    let (r, base) = repo(&t);
    let (d, _) = clock_says(10);
    merge_at(&r, "player", "seek and resume", &d);
    let (bin, log) = stub(
        &t,
        &envelope(
            "Flash! Ladies and gentlemen, the player track was merged just a few minutes ago. \
             Back to the music!",
        ),
    );
    let o = Command::new(BIN)
        .arg("--home")
        .arg(t.join("home"))
        .args([
            "git-news",
            "--repo",
            r.to_str().unwrap(),
            "--since-commit",
            &base,
            "--out-dir",
            t.join("out").to_str().unwrap(),
            "--languages",
            "",
        ])
        .env("RADIO_WRITER_CLAUDE", bin.join("claude"))
        .env("RADIO_WRITER_BACKEND", "claude")
        .output()
        .unwrap();
    let s = written(&o);
    assert_eq!(s.len(), 1);
    assert!(s[0]["text"].as_str().unwrap().contains("a few minutes ago"));
    let args = std::fs::read_to_string(&log).unwrap();
    for want in [
        "It happened just a few minutes ago (event time ",
        "this is written at ",
        "less than four hours before the time of writing",
        "relative to now",
        "yesterday evening",
    ] {
        assert!(args.contains(want), "{want:?} not in:\n{args}");
    }
}

#[test]
fn polish_keeps_the_when_words_and_knows_when_the_draft_was_written() {
    let t = dir("polish-when");
    let (bin, log) = stub(
        &t,
        &envelope("{\"text\": \"Flash! The player landed twenty minutes ago.\", \"notes\": \"\"}"),
    );
    let o = polish(
        &t,
        &bin,
        &[
            "--kind",
            "news",
            "--text",
            "player merged twenty minutes ago",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(args.contains("Time: it is now "), "{args}");
    assert!(args.contains("Keep every mention of WHEN"), "{args}");
    assert!(args.contains("less than four hours"), "{args}");
    assert!(!args.contains("The draft was written at"), "{args}");
    // An existing script: its created_at is the moment its time words were true.
    let fx = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/scripts/fx-010-redeploy-news.script.json");
    let o = polish(&t, &bin, &["--json-in", fx.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(args.contains("The draft was written at "), "{args}");
}

/// W-5: a roundup's length grows 5 s per item after the first (from the news length setting,
/// 18 s by default), and the template keeps close to it.
#[test]
fn a_roundup_is_sized_for_its_items_and_the_template_fits() {
    let t = dir("roundup-size");
    let (r, base) = repo(&t);
    for (n, w) in [
        ("player", "seek and resume with a long list of small fixes"),
        ("voice", "the announcer on Metal and a faster render"),
        ("writer", "merge news after a restart and the polish verb"),
        ("integration", "the live station and its supervisor"),
        ("docs", "the about page and the history"),
    ] {
        merge(&r, n, w);
    }
    let s = written(&news(&t.join("home"), &r, &base, &t.join("out"), true));
    assert_eq!(s.len(), 1);
    let target = s[0]["target_seconds"].as_f64().unwrap();
    assert_eq!(target, 38.0, "18 s + 4 × 5 s");
    let words = s[0]["text"].as_str().unwrap().split_whitespace().count() as f64;
    assert!(words <= target * 2.5 * 1.2, "{words} words for {target} s");
}

/// W-3: a refusal from Claude never airs: the template words go out, labelled with why.
#[test]
fn a_claude_refusal_falls_back_to_the_template() {
    let t = dir("refusal");
    let (r, base) = repo(&t);
    merge(&r, "player", "seek and resume");
    let (bin, _) = stub(
        &t,
        &envelope(
            "I'm sorry, but I can't help with writing that announcement. \
             Is there anything else I can help you with?",
        ),
    );
    let out = t.join("out");
    let o = Command::new(BIN)
        .arg("--home")
        .arg(t.join("home"))
        .args([
            "git-news",
            "--repo",
            r.to_str().unwrap(),
            "--since-commit",
            &base,
        ])
        .arg("--out-dir")
        .arg(&out)
        .env("RADIO_WRITER_CLAUDE", bin.join("claude"))
        .env("RADIO_WRITER_BACKEND", "claude")
        .output()
        .unwrap();
    let s = written(&o);
    assert_eq!(s.len(), 1, "{}", String::from_utf8_lossy(&o.stderr));
    let text = s[0]["text"].as_str().unwrap();
    assert!(!text.contains("sorry"), "{text}");
    let note = s[0]["sources"].as_array().unwrap().last().unwrap()["title"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(note.contains("refused"), "{note}");
}

/// W-1, W-2: a rate-limited claude (exit 1, an is_error envelope with 429) is reported as
/// `rate_limited` with its reason, not as "no Claude" with the raw JSON.
#[test]
fn polish_says_rate_limited_with_the_reason() {
    let t = dir("polish-429");
    let bin = t.join("bin429");
    std::fs::create_dir_all(&bin).unwrap();
    let reply = t.join("429.json");
    std::fs::write(
        &reply,
        r#"{"type":"result","is_error":true,"api_error_status":429,"result":"You have hit your 5-hour limit, resets 5:40pm","session_id":"x","usage":{}}"#,
    )
    .unwrap();
    let fake = bin.join("claude");
    std::fs::write(
        &fake,
        format!("#!/bin/sh\ncat '{}'\nexit 1\n", reply.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let o = polish(
        &t,
        &bin,
        &["--kind", "news", "--text", DRAFT, "--json-progress"],
    );
    assert_eq!(o.status.code(), Some(4));
    let out = String::from_utf8_lossy(&o.stdout);
    let err_line = out
        .lines()
        .find(|l| l.contains("\"error\""))
        .unwrap_or_default();
    let v: Value = serde_json::from_str(err_line).unwrap();
    assert_eq!(v["code"], "rate_limited", "{v}");
    let msg = v["message"].as_str().unwrap();
    assert!(
        msg.contains("5-hour limit") && !msg.contains("session_id"),
        "{msg}"
    );
}

/// W-8: a repo without a commit is no news, not an error.
#[test]
fn an_empty_repo_is_no_news() {
    let t = dir("empty-repo");
    let r = t.join("emp");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "master"]);
    let o = run(
        &t.join("home"),
        &[
            "git-news",
            "--repo",
            r.to_str().unwrap(),
            "--since",
            "2d",
            "--out-dir",
            t.join("out").to_str().unwrap(),
            "--offline",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(written(&o).is_empty());
}

/// W-9: a usage error with --json-progress names what is missing.
#[test]
fn a_json_usage_error_names_the_missing_argument() {
    let o = run(
        &dir("usage-json").join("home"),
        &["git-news", "--json-progress"],
    );
    assert_eq!(o.status.code(), Some(64));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("--out-dir"), "{out}");
}
