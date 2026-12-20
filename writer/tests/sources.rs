//! W3: the Writer desk's sources, end to end against the built binary: a fixture repo with three
//! clones (tests/data/w3/make_fixture.sh), recorded gh JSON behind a stub `gh` first on PATH,
//! stub `claude` scripts (never the real CLI). Outputs stay in target/test-w3 (validated by
//! contracts/validate.py in `make test`).

use radio_writer::sources::ci;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");
const NOW: &str = "2026-12-18T14:30:00Z";

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-w3")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The fixture in `t` (repos, clones, gh data, home/config.toml).
fn fixture(name: &str) -> PathBuf {
    let t = dir(name);
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/w3/make_fixture.sh");
    let o = Command::new("sh").arg(&script).arg(&t).output().unwrap();
    assert!(
        o.status.success(),
        "fixture: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    t
}

/// A stub `claude` that logs its arguments (the prompt) and replies `text`.
fn claude(t: &Path, text: &str) -> PathBuf {
    let p = t.join("bin/claude");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done >> '{}'\ncat <<'EOF'\n{}\nEOF\n",
            t.join("claude.log").display(),
            json!({"type": "result", "is_error": false, "result": text})
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn cmd(t: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.arg("--home")
        .arg(t.join("home"))
        .args(args)
        .env("PATH", format!("{}:/usr/bin:/bin", t.join("bin").display()))
        .env("GH_DATA", t.join("gh"))
        .env("GH_LOG", t.join("gh.log"))
        .env("RADIO_WRITER_CLAUDE", t.join("bin/claude"))
        .env("RADIO_WRITER_BACKEND", "claude")
        // The stub, by path: never a real gh on this machine's PATH (a test that removes the
        // stub then sees "gh not installed", whatever is installed here).
        .env("RADIO_WRITER_GH", t.join("bin/gh"));
    c
}

fn run(t: &Path, args: &[&str]) -> Output {
    cmd(t, args).output().unwrap()
}

fn lines(o: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("not JSON: {l}")))
        .collect()
}

/// The `done` line of a successful run.
fn done(o: &Output) -> Value {
    assert!(
        o.status.success(),
        "exit {:?}: {}",
        o.status.code(),
        String::from_utf8_lossy(&o.stderr)
    );
    let l = lines(o);
    let d = l.last().expect("no output").clone();
    assert_eq!(d["event"], "done", "{d}");
    d
}

fn sources(t: &Path, extra: &[&str]) -> Value {
    let mut a = vec!["sources", "--json", "--now", NOW];
    a.extend_from_slice(extra);
    done(&run(t, &a))
}

fn ids(d: &Value) -> Vec<String> {
    d["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

fn item<'a>(d: &'a Value, id: &str) -> &'a Value {
    d["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .unwrap_or_else(|| panic!("no item {id} in {:?}", ids(d)))
}

fn sha_pr(t: &Path) -> String {
    std::fs::read_to_string(t.join("sha_pr"))
        .unwrap()
        .trim()
        .to_string()
}

#[test]
fn ids_are_stable_clones_fold_and_fresh_red_ci_ranks_first() {
    let t = fixture("refresh");
    let o = run(&t, &["sources", "--json", "--refresh", "--now", NOW]);
    let l = lines(&o);
    let d = done(&o);
    // Progress while fetching, the cache written, then done.
    assert!(l.iter().any(|x| x["stage"] == "collect"));
    assert!(l.iter().any(|x| x["stage"] == "write"));
    assert_eq!(d["cached"], false);
    let pr7 = &sha_pr(&t)[..7];
    let first = ids(&d);
    // Exactly these items: the 3 clones give each merge once; the PR #233 merge and the v1.0.0
    // tag fold into their GitHub items; the draft release, the old PR (outside 7 days), the
    // branch run and the running one give nothing.
    let mut want = vec![
        "ci:acme/codegen:run:9001".to_string(),
        "ci:acme/codegen:run:8000".into(),
        "gh:acme/codegen:pr:233".into(),
        "gh:acme/codegen:pr:234".into(),
        "gh:acme/codegen:release:v1.0.0".into(),
    ];
    let git: Vec<&String> = first.iter().filter(|i| i.starts_with("git:")).collect();
    assert_eq!(git.len(), 2, "{first:?}");
    want.extend(git.iter().map(|s| s.to_string()));
    let mut got = first.clone();
    got.sort();
    want.sort();
    assert_eq!(got, want);
    let n = |pat: &str| {
        d["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["title"].as_str().unwrap().contains(pat))
            .count()
    };
    assert_eq!(
        n("track/old"),
        1,
        "the old merge is in all 3 clones: one item"
    );
    assert_eq!(
        n("track/local"),
        1,
        "the merge only in clone b is there too"
    );
    let pr = item(&d, "gh:acme/codegen:pr:233");
    assert_eq!(pr["folded"], json!([format!("git:acme/codegen:sha:{pr7}")]));
    assert_eq!(pr["author"], "Alice Smith");
    let rel = item(&d, "gh:acme/codegen:release:v1.0.0");
    assert_eq!(rel["folded"], json!(["git:acme/codegen:tag:v1.0.0"]));

    // CI folded per commit: the red streak is one breaking item keyed by its first commit,
    // the later red commit folded in; it names the PR whose merge broke it.
    let red = item(&d, "ci:acme/codegen:run:9001");
    assert_eq!(red["folded"], json!(["ci:acme/codegen:run:9010"]));
    assert_eq!(red["kind_hint"], "breaking");
    assert!(red["title"].as_str().unwrap().contains("still red"));
    assert_eq!(red["dedupe_key"], format!("sha:{pr7}"));
    assert!(
        red["facts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f.as_str().unwrap().contains("PR #233"))
    );
    assert!(
        item(&d, "ci:acme/codegen:run:8000")["title"]
            .as_str()
            .unwrap()
            .contains("flaky")
    );
    // Scores: fresh red CI first, the 5-day-old merge last; the parts add up; the bot PR is
    // pushed down.
    assert_eq!(first[0], "ci:acme/codegen:run:9001");
    let old = d["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["title"].as_str().unwrap().contains("track/old"))
        .unwrap();
    assert_eq!(first.last().unwrap(), old["id"].as_str().unwrap());
    assert!(red["score"].as_i64().unwrap() > old["score"].as_i64().unwrap() + 30);
    for i in d["items"].as_array().unwrap() {
        let sum: i64 = i["score_parts"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_i64().unwrap())
            .sum();
        assert_eq!(i["score"].as_i64().unwrap(), sum.clamp(0, 100), "{i}");
        assert_eq!(i["state"], "new");
    }
    assert_eq!(red["score_parts"]["fresh"], 20);
    assert!(old["score_parts"]["age"].as_i64().unwrap() <= -20);
    assert_eq!(
        item(&d, "gh:acme/codegen:pr:234")["score_parts"]["bot"],
        -25
    );
    // Feeds health.
    let feeds = d["feeds"].as_array().unwrap();
    assert_eq!(feeds.len(), 3);
    assert!(
        feeds
            .iter()
            .all(|f| f["ok"] == true && f["error"].is_null())
    );

    // A second refresh: the same ids, nothing new; --cached answers the same at once.
    let d2 = sources(&t, &["--refresh"]);
    assert_eq!(ids(&d2), first);
    assert!(
        d2["feeds"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["new"] == 0)
    );
    let d3 = sources(&t, &["--cached"]);
    assert_eq!(d3["cached"], true);
    assert_eq!(ids(&d3), first);
    // Filters.
    let ci_only = sources(&t, &["--cached", "--kind", "ci"]);
    assert_eq!(ci_only["items"].as_array().unwrap().len(), 2);
    let gh_only = sources(&t, &["--cached", "--kind", "gh", "--min-score", "50"]);
    assert!(
        gh_only["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["source"] == "github" && i["score"].as_i64().unwrap() >= 50)
    );
    assert_eq!(
        sources(&t, &["--cached", "--repo", "elsewhere"])["items"],
        json!([])
    );
    assert_eq!(
        sources(&t, &["--cached", "--since", "1d"])["items"]
            .as_array()
            .unwrap()
            .len(),
        first.len() - 1
    );
    // gh is only read: auth status, repo view, list.
    let log = std::fs::read_to_string(t.join("gh.log")).unwrap();
    for l in log.lines() {
        assert!(
            l.starts_with("gh auth status")
                || l.starts_with("gh repo view")
                || l.contains(" list "),
            "gh call that is not read-only: {l}"
        );
    }
    // The cache file is inbox.v1 (validated by `make test`).
    let cache: Value =
        serde_json::from_str(&std::fs::read_to_string(t.join("home/inbox/items.json")).unwrap())
            .unwrap();
    assert_eq!(cache["v"], 1);
    assert_eq!(cache["fetched_at"], NOW);
}

#[test]
fn no_gh_means_git_only_with_a_feed_error() {
    let t = fixture("nogh");
    std::fs::remove_file(t.join("bin/gh")).unwrap();
    let d = sources(&t, &["--refresh"]);
    let feeds = d["feeds"].as_array().unwrap();
    let git = feeds.iter().find(|f| f["source"] == "git").unwrap();
    assert_eq!(git["ok"], true);
    for f in feeds.iter().filter(|f| f["source"] != "git") {
        assert_eq!(f["ok"], false);
        assert_eq!(f["error"], "gh not installed");
    }
    assert!(ids(&d).iter().all(|i| i.starts_with("git:")));
    // Unfolded: the PR merge and the tag are git items now.
    assert_eq!(ids(&d).len(), 4, "{:?}", ids(&d));

    let t = fixture("signedout");
    std::fs::write(t.join("gh/signed-out"), "").unwrap();
    let d = sources(&t, &["--refresh"]);
    let errs: Vec<&Value> = d["feeds"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["ok"] == false)
        .collect();
    assert_eq!(errs.len(), 2);
    assert!(errs.iter().all(|f| f["error"] == "gh not signed in"));
    // gh comes back: a refresh has everything again.
    std::fs::remove_file(t.join("gh/signed-out")).unwrap();
    assert_eq!(
        sources(&t, &["--refresh"])["items"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
}

#[test]
fn used_in_and_aired_come_from_scripts_and_aired_files() {
    let t = fixture("used");
    sources(&t, &["--refresh"]);
    let pr7 = sha_pr(&t)[..7].to_string();
    let home = t.join("home");
    std::fs::create_dir_all(home.join("scripts")).unwrap();
    std::fs::create_dir_all(home.join("aired")).unwrap();
    // A script citing the git id of the PR merge (folded into the PR item), aired once; another
    // citing the release, not aired yet.
    let script = |id: &str, src: &str| {
        json!({"v":1,"id":id,"kind":"news","priority":50,"created_at":"2026-12-18T13:00:00Z",
               "expires_at":"2026-12-21T13:00:00Z","target_seconds":20,"text":"Flash! News.",
               "sources":[{"type":"git","title":"x","id":src}]})
    };
    std::fs::write(
        home.join("scripts/news-a.script.json"),
        script("news-a", &format!("git:acme/codegen:sha:{pr7}")).to_string(),
    )
    .unwrap();
    std::fs::write(
        home.join("scripts/news-b.script.json"),
        script("news-b", "gh:acme/codegen:release:v1.0.0").to_string(),
    )
    .unwrap();
    std::fs::write(
        home.join("aired/news-a.aired.json"),
        json!({"v":1,"id":"news-a","script_id":"news-a","kind":"news","aired_at":"2026-12-18T13:10:00Z",
               "played_seconds":12.0,"completed":true,"transcript":"Flash! News."})
        .to_string(),
    )
    .unwrap();
    let d = sources(&t, &["--cached"]);
    let pr = item(&d, "gh:acme/codegen:pr:233");
    assert_eq!(
        pr["used_in"],
        json!([{"draft":"news-a","script":"news-a","aired_at":"2026-12-18T13:10:00Z"}])
    );
    assert_eq!(pr["score_parts"]["used"], -20);
    let rel = item(&d, "gh:acme/codegen:release:v1.0.0");
    assert_eq!(
        rel["used_in"],
        json!([{"draft":"news-b","script":"news-b","aired_at":null}])
    );
    assert_eq!(rel["score_parts"]["used"], -10);
    assert_eq!(item(&d, "ci:acme/codegen:run:9001")["used_in"], json!([]));
}

#[test]
fn mark_state_round_trip() {
    let t = fixture("mark");
    sources(&t, &["--refresh"]);
    let a = "ci:acme/codegen:run:8000";
    let b = "gh:acme/codegen:pr:234";
    let d = done(&run(&t, &["inbox", "mark", a, b, "--seen", "--json"]));
    assert_eq!(d["changed"], 2);
    let d = done(&run(&t, &["inbox", "mark", a, b, "--seen", "--json"]));
    assert_eq!(d["changed"], 0, "marking again changes nothing");
    done(&run(&t, &["inbox", "mark", b, "--archived", "--json"]));
    let v = sources(&t, &["--cached"]);
    assert_eq!(item(&v, a)["state"], "seen");
    assert!(
        !ids(&v).contains(&b.to_string()),
        "archived items are hidden"
    );
    let v = sources(&t, &["--cached", "--include-archived"]);
    assert_eq!(item(&v, b)["state"], "archived");
    let st: Value =
        serde_json::from_str(&std::fs::read_to_string(t.join("home/inbox/state.json")).unwrap())
            .unwrap();
    assert_eq!(st["items"][a]["state"], "seen");
    assert_eq!(st["items"][b]["state"], "archived");
    // Back to new: the entry goes away.
    done(&run(&t, &["inbox", "mark", a, b, "--new", "--json"]));
    let st: Value =
        serde_json::from_str(&std::fs::read_to_string(t.join("home/inbox/state.json")).unwrap())
            .unwrap();
    assert_eq!(st["items"], json!({}));
    assert_eq!(item(&sources(&t, &["--cached"]), b)["state"], "new");
    // A state is required.
    assert_eq!(run(&t, &["inbox", "mark", a]).status.code(), Some(64));
    // Keep a state file with entries for validate.py.
    done(&run(&t, &["inbox", "mark", a, "--seen", "--json"]));
    done(&run(&t, &["inbox", "mark", b, "--archived", "--json"]));
}

const TEXT: &str = "Flash! This just in from the Samurai workshop... the codegen test bench went \
                    red ten minutes ago, and Alice's enums came home two hours ago. Back to the music!";

#[test]
fn from_writes_exactly_the_ticked_items_and_regenerate_never_overwrites() {
    let t = fixture("from");
    claude(&t, TEXT);
    sources(&t, &["--refresh"]);
    let out = t.join("home/scripts");
    let pr7 = sha_pr(&t)[..7].to_string();
    // Ticked: the red CI and the PR (by its folded git id: the PR item is used).
    let ticked = [
        "ci:acme/codegen:run:9001".to_string(),
        format!("git:acme/codegen:sha:{pr7}"),
    ];
    let o = run(
        &t,
        &[
            "git-news",
            "--from",
            &ticked.join(","),
            "--note",
            "mention the Kyoto room",
            "--out-dir",
            out.to_str().unwrap(),
            "--json-progress",
            "--now",
            NOW,
        ],
    );
    let d = done(&o);
    assert_eq!(d["origin"], "claude");
    assert_eq!(
        d["from"],
        json!(["ci:acme/codegen:run:9001", "gh:acme/codegen:pr:233"])
    );
    let p = PathBuf::from(d["script"].as_str().unwrap());
    let s: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let src_ids: Vec<&str> = s["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["id"].as_str())
        .collect();
    assert_eq!(
        src_ids,
        ["ci:acme/codegen:run:9001", "gh:acme/codegen:pr:233"]
    );
    assert_eq!(s["sources"][0]["type"], "ci");
    assert_eq!(s["sources"][1]["type"], "github");
    assert_eq!(s["sources"][1]["repo"], "acme/codegen");
    assert_eq!(s["kind"], "breaking", "a red CI suggests breaking");
    assert_eq!(s["priority"], 90);
    assert_eq!(s["text"], TEXT);
    assert!(s["title"].as_str().unwrap().contains("still red"));
    // The prompt holds exactly the ticked items, the note and the people.
    let prompt = std::fs::read_to_string(t.join("claude.log")).unwrap();
    assert!(prompt.contains("exactly these 2 item(s)"));
    assert!(prompt.contains("PR #233 merged"));
    assert!(prompt.contains("still red"));
    assert!(prompt.contains("mention the Kyoto room"));
    assert!(prompt.contains("Alice"));
    for other in [
        "release v1.0.0",
        "track/old",
        "track/local",
        "flaky",
        "Bump serde",
    ] {
        assert!(
            !prompt.contains(other),
            "unticked item {other} in the prompt"
        );
    }
    // The inbox now shows them as used.
    let v = sources(&t, &["--cached"]);
    let sid = s["id"].as_str().unwrap();
    assert_eq!(
        item(&v, "gh:acme/codegen:pr:233")["used_in"][0]["script"],
        sid
    );
    assert_eq!(
        item(&v, "ci:acme/codegen:run:9001")["used_in"][0]["script"],
        sid
    );
    assert_eq!(
        item(&v, "gh:acme/codegen:release:v1.0.0")["used_in"],
        json!([])
    );

    // Overrides: kind, length, title.
    let d = done(&run(
        &t,
        &[
            "git-news",
            "--from",
            "gh:acme/codegen:release:v1.0.0",
            "--kind",
            "news",
            "--target-seconds",
            "12",
            "--title",
            "One-oh",
            "--out-dir",
            out.to_str().unwrap(),
            "--json",
            "--now",
            NOW,
        ],
    ));
    let s2: Value =
        serde_json::from_str(&std::fs::read_to_string(d["script"].as_str().unwrap()).unwrap())
            .unwrap();
    assert_eq!(s2["kind"], "news");
    assert_eq!(s2["target_seconds"], 12.0);
    assert_eq!(s2["title"], "One-oh");

    // An unknown id: exit 3, nothing written.
    let before = std::fs::read_dir(&out).unwrap().count();
    let o = run(
        &t,
        &[
            "git-news",
            "--from",
            "gh:acme/codegen:pr:999",
            "--offline",
            "--out-dir",
            out.to_str().unwrap(),
            "--json",
            "--now",
            NOW,
        ],
    );
    assert_eq!(o.status.code(), Some(3));
    assert_eq!(lines(&o).last().unwrap()["code"], "not_found");
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), before);

    // Regenerate twice: v2 then v3, each replaces the one before; the old files never change.
    let old_bytes = std::fs::read(&p).unwrap();
    std::fs::remove_file(t.join("claude.log")).unwrap();
    let r1 = done(&run(
        &t,
        &[
            "regenerate",
            sid,
            "--note",
            "shorter",
            "--json",
            "--now",
            NOW,
        ],
    ));
    let v2 = r1["id"].as_str().unwrap().to_string();
    assert_eq!(v2, format!("{sid}-v2"));
    assert_eq!(r1["replaces"], sid);
    let r2 = done(&run(
        &t,
        &["regenerate", &v2, "--json", "--now", "2026-12-18T15:30:00Z"],
    ));
    let v3 = r2["id"].as_str().unwrap();
    assert_eq!(v3, format!("{sid}-v3"));
    assert_eq!(std::fs::read(&p).unwrap(), old_bytes, "v1 was overwritten");
    let s_v2: Value = serde_json::from_str(
        &std::fs::read_to_string(out.join(format!("{v2}.script.json"))).unwrap(),
    )
    .unwrap();
    let s_v3: Value = serde_json::from_str(
        &std::fs::read_to_string(out.join(format!("{v3}.script.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(s_v2["replaces"], sid);
    assert_eq!(s_v3["replaces"], v2.as_str());
    assert_eq!(s_v3["sources"][0]["id"], "ci:acme/codegen:run:9001");
    assert_eq!(s_v2["kind"], "breaking");
    // The regenerate prompt carries the old text, the note, the names and the time words.
    let prompt = std::fs::read_to_string(t.join("claude.log")).unwrap();
    assert!(prompt.contains("NEW version"));
    assert!(prompt.contains("shorter"));
    assert!(prompt.contains(TEXT));
    assert!(prompt.contains("Alice"));
    assert!(prompt.contains("Restate every time word as of now"));
    // v1 regenerated again: the next free version (never an overwrite of v2 or v3).
    let r3 = done(&run(
        &t,
        &["regenerate", sid, "--offline", "--json", "--now", NOW],
    ));
    assert_eq!(r3["id"], format!("{sid}-v4"));
    assert_eq!(r3["replaces"], sid);
    assert_eq!(r3["origin"], "template");
    // Unknown script: exit 3.
    assert_eq!(
        run(&t, &["regenerate", "nope", "--json"]).status.code(),
        Some(3)
    );
}

#[test]
fn ci_fold_red_streak_green_again_and_flaky() {
    let run = |id: u64, sha: &str, wf: &str, c: &str, at: &str, attempt: u64| {
        json!({"databaseId": id, "workflowName": wf, "headBranch": "main", "headSha": sha,
               "status": "completed", "conclusion": c, "attempt": attempt, "createdAt": at,
               "displayTitle": format!("commit {sha}"), "url": format!("u/{id}")})
    };
    let runs = json!([
        run(1, "a1", "CI", "success", "2026-12-18T08:00:00Z", 1),
        run(2, "b2", "CI", "failure", "2026-12-18T09:00:00Z", 1),
        run(3, "c3", "CI", "timed_out", "2026-12-18T10:00:00Z", 1),
        run(4, "c3", "Lint", "success", "2026-12-18T10:00:01Z", 1),
        run(5, "d4", "CI", "success", "2026-12-18T11:00:00Z", 1),
        run(6, "e5", "CI", "success", "2026-12-18T12:00:00Z", 2),
        run(7, "f6", "CI", "cancelled", "2026-12-18T13:00:00Z", 1),
    ]);
    let t = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().to_utc();
    let items = ci::items_from(
        "o/r",
        "main",
        &runs,
        t("2026-12-17T00:00:00Z"),
        t("2026-12-18T14:00:00Z"),
    );
    let got: Vec<(String, String)> = items
        .iter()
        .map(|i| (i.id.clone(), i.title.clone()))
        .collect();
    assert_eq!(
        got,
        [
            (
                "ci:o/r:run:2".to_string(),
                "main still red: CI failed, 2 commits in a row".to_string()
            ),
            (
                "ci:o/r:run:5".into(),
                "main green again after 2 red commits".into()
            ),
            (
                "ci:o/r:run:6".into(),
                "main flaky: CI passed only on a retry".into()
            ),
        ]
    );
    assert_eq!(items[0].folded, ["ci:o/r:run:3"]);
    // The streak is over: scored down and no longer breaking.
    assert_eq!(items[0].score_parts["fixed"], -25);
    assert_eq!(items[0].kind_hint.as_deref(), Some("news"));
    assert_eq!(items[1].kind_hint.as_deref(), Some("news"));
    // The streak's id is its first commit's: the same before the second red commit came in.
    let early = ci::items_from(
        "o/r",
        "main",
        &runs,
        t("2026-12-17T00:00:00Z"),
        t("2026-12-18T09:30:00Z"),
    );
    assert_eq!(early.len(), 1);
    assert_eq!(early[0].id, "ci:o/r:run:2");
    assert!(early[0].title.starts_with("main red: CI failed"));
    assert_eq!(early[0].kind_hint.as_deref(), Some("breaking"));
    assert!(!early[0].score_parts.contains_key("fixed"));
}
