//! S2: `radio-writer plan` against fixtures with a fake clock (`--now`), TZ=Europe/Amsterdam
//! (+01:00 in December), the contract's inbox fixture, template words (`--no-llm`) or a stub
//! `claude`. Homes stay under target/test-slots/ for contracts/validate.py (`make test`).

mod common;

use common::{BIN, NO_BIN, out_dir, script};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Friday 18 Dec 2026, 15:31 local: 15:30 weather is in its window, 15:45 news and 16:00 time
/// check are within the 45 min lead, 16:15 news is the edge.
const NOW: &str = "2026-12-18T14:31:00Z";
const TZ: &str = "Europe/Amsterdam";
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../contracts/fixtures");

fn home(name: &str) -> PathBuf {
    let h = out_dir("test-slots", name);
    std::fs::create_dir_all(h.join("inbox")).unwrap();
    for f in ["items.json", "state.json"] {
        std::fs::copy(
            Path::new(FIXTURES).join("inbox").join(f),
            h.join("inbox").join(f),
        )
        .unwrap();
    }
    h
}

fn cmd(h: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.arg("--home")
        .arg(h)
        .arg("plan")
        .args(args)
        .current_dir("/")
        .env("TZ", TZ)
        .env("RADIO_WRITER_CLAUDE", NO_BIN)
        .env("RADIO_WRITER_BACKEND", "claude")
        .env("RADIO_WRITER_GH", NO_BIN);
    c
}

fn plan(h: &Path, args: &[&str]) -> Output {
    let out = cmd(h, args).output().unwrap();
    assert!(
        out.status.success(),
        "plan {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// `plan --no-llm --no-refresh --now <now>` + args.
fn plan_at(h: &Path, now: &str, args: &[&str]) -> Output {
    let mut a = vec!["--no-llm", "--no-refresh", "--now", now];
    a.extend_from_slice(args);
    plan(h, &a)
}

fn day_path(h: &Path) -> PathBuf {
    h.join("state/slots-2026-12-18.json")
}

fn day(h: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(day_path(h)).unwrap()).unwrap()
}

fn slot(h: &Path, id: &str) -> Value {
    day(h)["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("no slot {id}"))
        .clone()
}

/// Change a slot as the player would (a test stand-in: the real player takes the lock too).
fn edit(h: &Path, id: &str, f: impl Fn(&mut Value)) {
    let mut d = day(h);
    for s in d["slots"].as_array_mut().unwrap() {
        if s["id"] == id {
            f(s);
        }
    }
    d["rev"] = Value::from(d["rev"].as_u64().unwrap() + 1);
    std::fs::write(
        day_path(h),
        serde_json::to_string_pretty(&d).unwrap() + "\n",
    )
    .unwrap();
}

fn add(h: &Path, s: Value) {
    let mut d = day(h);
    d["slots"].as_array_mut().unwrap().push(s);
    let mut v = d["slots"].as_array().unwrap().clone();
    v.sort_by(|a, b| {
        a["at"]
            .as_str()
            .cmp(&b["at"].as_str())
            .then(a["id"].as_str().cmp(&b["id"].as_str()))
    });
    d["slots"] = Value::from(v);
    std::fs::write(
        day_path(h),
        serde_json::to_string_pretty(&d).unwrap() + "\n",
    )
    .unwrap();
}

fn lines(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
        .collect()
}

fn script_files(h: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(h.join("scripts"))
        .map(|rd| {
            rd.flatten()
                .map(|f| f.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Every file under `d` with its bytes.
fn snapshot(d: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(d) {
        for f in rd.flatten() {
            let p = f.path();
            if p.is_dir() {
                v.extend(snapshot(&p));
            } else {
                v.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    v.sort();
    v
}

#[test]
fn fills_the_lead_window_and_is_idempotent() {
    let h = home("fill");
    let out = plan_at(&h, NOW, &["--json-progress"]);
    let ev = lines(&out);
    assert_eq!(ev[0]["event"], "start");
    assert_eq!(ev.last().unwrap()["event"], "done");
    assert!(ev.iter().all(|e| e["v"] == 1));
    let d = day(&h);
    assert_eq!(
        d["slots"].as_array().unwrap().len(),
        36,
        "the default clock"
    );
    assert_eq!(d["tz"], "+01:00");
    // 15:30 weather: no repos configured -> skipped with a reason, never silently dropped.
    let w = slot(&h, "20261218-1530-routine-weather");
    assert_eq!(
        (w["state"].as_str(), w["reason"].as_str()),
        (Some("skipped"), Some("failed"))
    );
    let n = slot(&h, "20261218-1545-news");
    assert_eq!(n["state"], "voicing");
    assert_eq!(n["script_id"], "slot-20261218-1545-news");
    // The archived item (inbox/state.json) is never news.
    assert_eq!(
        n["source_ids"],
        serde_json::json!([
            "ci:HealthSamurai/codegen:run:8812",
            "gh:HealthSamurai/codegen:pr:233"
        ])
    );
    let t = slot(&h, "20261218-1600-routine-time_check");
    assert_eq!(t["state"], "voicing");
    let ts: Value = serde_json::from_str(
        &std::fs::read_to_string(
            h.join("scripts/slot-20261218-1600-routine-time_check.script.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(
        ts["text"].as_str().unwrap().contains("four o'clock"),
        "{ts}"
    );
    assert_eq!(ts["air_hint"]["at"], "2026-12-18T15:00:00Z");
    assert!(ts["expires_at"].as_str().unwrap() >= "2026-12-18T15:10:00Z");
    // 16:15 news: every item is in 15:45, nothing new yet -> waits.
    assert_eq!(slot(&h, "20261218-1615-news")["state"], "empty");
    let s = ev.iter().find(|e| e["id"] == "20261218-1615-news").unwrap();
    assert!(s["wait"].as_str().unwrap().contains("16:10"), "{s}");
    // Second run, same clock: nothing new is written, the file is byte-identical.
    let before = std::fs::read(day_path(&h)).unwrap();
    let files = script_files(&h);
    let out2 = plan_at(&h, NOW, &["--json-progress"]);
    assert_eq!(std::fs::read(day_path(&h)).unwrap(), before, "no rev bump");
    assert_eq!(script_files(&h), files);
    let done = lines(&out2).pop().unwrap();
    assert_eq!(done["filled"], 0);
}

#[test]
fn an_empty_pool_waits_then_skips_nothing_new() {
    let h = home("nothing-new");
    std::fs::remove_file(h.join("inbox/items.json")).unwrap();
    plan_at(&h, "2026-12-18T14:31:00Z", &[]);
    assert_eq!(slot(&h, "20261218-1545-news")["state"], "empty");
    // 15:41: past at - 5 min.
    plan_at(&h, "2026-12-18T14:41:00Z", &[]);
    let n = slot(&h, "20261218-1545-news");
    assert_eq!(
        (n["state"].as_str(), n["reason"].as_str()),
        (Some("skipped"), Some("nothing_new"))
    );
}

#[test]
fn a_missed_slots_items_fold_into_the_next_news() {
    let h = home("fold");
    plan_at(&h, NOW, &[]);
    let ids = slot(&h, "20261218-1545-news")["source_ids"].clone();
    // The player: 15:45 never aired.
    edit(&h, "20261218-1545-news", |s| {
        s["state"] = "missed".into();
        s["reason"] = "late".into();
    });
    plan_at(&h, "2026-12-18T15:01:00Z", &[]);
    let n = slot(&h, "20261218-1615-news");
    assert_eq!(n["state"], "voicing");
    assert_eq!(n["source_ids"], ids, "the same stories, folded");
    assert!(n["note"].as_str().unwrap().contains("15:45"), "{n}");
    // Never one item in two live slots.
    let live: Vec<Value> = day(&h)["slots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| {
            ["planned", "writing", "voicing", "ready", "aired"]
                .contains(&s["state"].as_str().unwrap())
        })
        .flat_map(|s| s["source_ids"].as_array().unwrap().clone())
        .collect();
    let mut uniq = live.clone();
    uniq.sort_by_key(|v| v.to_string());
    uniq.dedup();
    assert_eq!(live.len(), uniq.len());
}

fn merge_slot(id: &str, at: &str) -> Value {
    serde_json::json!({"id": id, "at": at, "kind": "news", "hardness": "hard", "origin": "merge",
        "state": "voicing", "script_id": "git-merge-x", "locked": false, "source_ids": []})
}

#[test]
fn news_rules_gap_and_cap() {
    // Merge news at 15:54: no point of 15:45..16:00 is 10 min from it -> news_gap; 16:15 is fine.
    let h = home("gap");
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]); // make the file only
    add(
        &h,
        merge_slot("20261218-1554-merge-abc1234", "2026-12-18T14:54:00Z"),
    );
    plan_at(&h, NOW, &[]);
    let n = slot(&h, "20261218-1545-news");
    assert_eq!(
        (n["state"].as_str(), n["reason"].as_str()),
        (Some("skipped"), Some("news_gap"))
    );
    assert!(
        n["note"].as_str().unwrap().contains("merge news at 15:54"),
        "{n}"
    );
    // Its items stay in the pool: 16:15 takes them.
    plan_at(&h, "2026-12-18T15:01:00Z", &[]);
    assert_eq!(slot(&h, "20261218-1615-news")["state"], "voicing");

    // Merge news at 15:42: 15:52 is free -> 15:45 is filled (it airs from 15:52).
    let h = home("gap-ok");
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]);
    add(
        &h,
        merge_slot("20261218-1542-merge-abc1234", "2026-12-18T14:42:00Z"),
    );
    plan_at(&h, NOW, &[]);
    assert_eq!(slot(&h, "20261218-1545-news")["state"], "voicing");

    // Merge news at 15:54 and 16:12: the gaps chain to 16:22, past the 15:45 window (16:00),
    // so 15:45 is news_gap even though a later point is free.
    let h = home("gap-chain");
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]);
    add(
        &h,
        merge_slot("20261218-1554-merge-abc1234", "2026-12-18T14:54:00Z"),
    );
    add(
        &h,
        merge_slot("20261218-1620-merge-def5678", "2026-12-18T15:20:00Z"),
    );
    plan_at(&h, NOW, &[]);
    let n = slot(&h, "20261218-1545-news");
    assert_eq!(
        (n["state"].as_str(), n["reason"].as_str()),
        (Some("skipped"), Some("news_gap")),
        "{n}"
    );

    // Cap 2 per hour, no gap: two news in the hour before -> 15:45 is news_cap.
    let h = home("cap");
    std::fs::write(
        h.join("config.toml"),
        "[schedule]\nnews_min_gap_minutes = 0\nnews_max_per_hour = 2\n",
    )
    .unwrap();
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]);
    add(
        &h,
        merge_slot("20261218-1450-merge-aaa1111", "2026-12-18T13:50:00Z"),
    );
    add(
        &h,
        merge_slot("20261218-1520-merge-bbb2222", "2026-12-18T14:20:00Z"),
    );
    plan_at(&h, NOW, &[]);
    let n = slot(&h, "20261218-1545-news");
    assert_eq!(
        (n["state"].as_str(), n["reason"].as_str()),
        (Some("skipped"), Some("news_cap"))
    );
}

#[test]
fn locked_slots_are_untouched_and_regenerate_makes_r2() {
    let h = home("locked");
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]);
    edit(&h, "20261218-1545-news", |s| s["locked"] = true.into());
    plan_at(&h, NOW, &[]);
    let n = slot(&h, "20261218-1545-news");
    assert_eq!(
        (n["state"].as_str(), n["locked"].as_bool()),
        (Some("empty"), Some(true))
    );
    // The time check was filled; regenerate it while locked (the user asked).
    let id = "20261218-1600-routine-time_check";
    edit(&h, id, |s| s["locked"] = true.into());
    plan_at(&h, NOW, &["--slot", id, "--regenerate"]);
    let t = slot(&h, id);
    assert_eq!(t["script_id"], format!("slot-{id}-r2"));
    assert_eq!(t["locked"], true);
    assert_eq!(t["state"], "voicing");
    let s: Value = serde_json::from_str(
        &std::fs::read_to_string(h.join(format!("scripts/slot-{id}-r2.script.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(s["replaces"], format!("slot-{id}"));
    // A ready slot stays ready (the old segment airs until the new one is voiced).
    edit(&h, id, |s| {
        s["state"] = "ready".into();
        s["segment_id"] = format!("slot-{id}-r2").into();
    });
    plan_at(&h, NOW, &["--slot", id, "--regenerate"]);
    let t = slot(&h, id);
    assert_eq!(
        (t["state"].as_str(), t["script_id"].as_str()),
        (Some("ready"), Some(&*format!("slot-{id}-r3")))
    );
    // --regenerate without --slot: a usage error.
    let out = cmd(&h, &["--no-llm", "--regenerate"]).output().unwrap();
    assert_eq!(out.status.code(), Some(64));
}

#[test]
fn a_clock_change_never_touches_a_locked_slot() {
    let h = home("locked-clock");
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]);
    let locked = "20261218-1630-routine-weather";
    let open = "20261218-1645-news";
    edit(&h, locked, |s| {
        s["state"] = "voicing".into();
        s["locked"] = true.into();
        s["headline"] = "user text".into();
        s["script_id"] = "slot-user-weather".into();
    });
    edit(&h, open, |s| {
        s["state"] = "voicing".into();
        s["script_id"] = "slot-open-news".into();
    });
    // The new clock drops :30 and :45.
    std::fs::write(
        h.join("config.toml"),
        "[schedule]\n\n[[schedule.clock]]\nat = \"00\"\nkind = \"routine\"\nroutine = \"time_check\"\n\n\
         [[schedule.clock]]\nat = \"15\"\nkind = \"news\"\n",
    )
    .unwrap();
    plan_at(&h, NOW, &[]);
    let l = slot(&h, locked);
    assert_eq!(
        (
            l["state"].as_str(),
            l["locked"].as_bool(),
            l["headline"].as_str()
        ),
        (Some("voicing"), Some(true), Some("user text")),
        "{l}"
    );
    assert!(l.get("reason").is_none_or(|r| r.is_null()), "{l}");
    let o = slot(&h, open);
    assert_eq!(
        (o["state"].as_str(), o["reason"].as_str()),
        (Some("skipped"), Some("superseded")),
        "{o}"
    );
}

#[test]
fn fill_now_on_a_user_skipped_slot_and_unknown_slot() {
    let h = home("fill-now");
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]);
    let id = "20261218-1700-routine-time_check";
    edit(&h, id, |s| {
        s["state"] = "skipped".into();
        s["reason"] = "user".into();
    });
    // Outside the lead and skipped: a plain run leaves it.
    plan_at(&h, NOW, &[]);
    assert_eq!(slot(&h, id)["state"], "skipped");
    plan_at(&h, NOW, &["--slot", id]);
    assert_eq!(slot(&h, id)["state"], "voicing");
    let out = cmd(
        &h,
        &[
            "--no-llm",
            "--no-refresh",
            "--now",
            NOW,
            "--slot",
            "20261218-1701-news",
        ],
    )
    .output()
    .unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn dry_run_writes_nothing() {
    let h = home("dry");
    let before = snapshot(&h);
    let out = plan_at(&h, NOW, &["--dry-run", "--json"]);
    assert!(snapshot(&h) == before, "nothing written");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = doc["slots"].as_array().unwrap();
    let r = rows
        .iter()
        .find(|r| r["id"] == "20261218-1545-news")
        .unwrap();
    assert_eq!(r["action"], "fill");
    let r = rows
        .iter()
        .find(|r| r["id"] == "20261218-1615-news")
        .unwrap();
    assert_eq!(
        r["action"], "wait",
        "the items went to 15:45 in the same dry run"
    );
    let out = plan_at(&h, NOW, &["--dry-run"]);
    let t = String::from_utf8_lossy(&out.stdout);
    assert!(t.contains("15:45 news") && t.contains("fill:"), "{t}");
    assert!(snapshot(&h) == before);
}

#[test]
fn until_crossing_midnight_and_date() {
    let h = home("until");
    // 23:00 local Friday, --until 09:30 = Saturday morning: both files, no slots on Saturday.
    plan_at(&h, "2026-12-18T22:00:00Z", &["--until", "09:30"]);
    assert!(h.join("state/slots-2026-12-19.json").exists());
    let sat: Value = serde_json::from_str(
        &std::fs::read_to_string(h.join("state/slots-2026-12-19.json")).unwrap(),
    )
    .unwrap();
    assert!(sat["slots"].as_array().unwrap().is_empty());
    // --date + --until on Monday (from Friday): the 09:00 time check only.
    let out = plan_at(
        &h,
        NOW,
        &[
            "--date",
            "2026-12-21",
            "--until",
            "09:10",
            "--json-progress",
        ],
    );
    let done = lines(&out).pop().unwrap();
    assert_eq!(done["filled"], 1, "{done}");
}

fn stub_claude(dir: &Path, before: &str) -> PathBuf {
    let reply = serde_json::json!({
        "type": "result", "is_error": false,
        "result": serde_json::json!({"text": "It is four o'clock at Health Samurai, and this is Samurai Radio.",
                                      "title": "Four o'clock"}).to_string()
    });
    script(
        &dir.join("bin/claude"),
        &format!("#!/bin/sh\n{before}\ncat <<'EOF'\n{reply}\nEOF\n"),
    )
}

#[test]
fn the_user_wins_while_the_writer_writes() {
    let h = home("user-wins");
    plan_at(&h, "2026-12-18T14:00:00Z", &["--ahead", "1"]);
    let id = "20261218-1600-routine-time_check";
    // The stub claude plays the user: it skips and locks the slot mid-write.
    let p = day_path(&h);
    let claude = stub_claude(
        &h,
        &format!(
            "sed -i '' -e 's/\"state\": \"writing\"/\"state\": \"skipped\", \"reason\": \"user\"/' -e 's/\"locked\": false/\"locked\": true/' '{}'",
            p.display()
        ),
    );
    let out = cmd(&h, &["--no-refresh", "--now", NOW, "--slot", id])
        .env("RADIO_WRITER_CLAUDE", &claude)
        .env("RADIO_WRITER_BACKEND", "claude")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let t = slot(&h, id);
    assert_eq!(
        (t["state"].as_str(), t["reason"].as_str()),
        (Some("skipped"), Some("user"))
    );
    assert!(t.get("script_id").is_none());
    assert!(
        !h.join(format!("scripts/slot-{id}.script.json")).exists(),
        "script deleted"
    );
}

#[test]
fn a_second_plan_exits_3() {
    let h = home("busy");
    let claude = stub_claude(&h, "sleep 3");
    let mut first = cmd(
        &h,
        &[
            "--no-refresh",
            "--now",
            NOW,
            "--slot",
            "20261218-1600-routine-time_check",
        ],
    )
    .env("RADIO_WRITER_CLAUDE", &claude)
    .env("RADIO_WRITER_BACKEND", "claude")
    .spawn()
    .unwrap();
    common::wait_for("the first plan is writing", 20, || {
        std::fs::read_to_string(day_path(&h)).is_ok_and(|t| t.contains("\"writing\""))
    });
    let out = cmd(
        &h,
        &["--no-llm", "--no-refresh", "--now", NOW, "--json-progress"],
    )
    .output()
    .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(lines(&out).pop().unwrap()["code"], "busy");
    assert!(first.wait().unwrap().success());
    let t = slot(&h, "20261218-1600-routine-time_check");
    assert_eq!(t["state"], "voicing");
    let s = std::fs::read_to_string(
        h.join("scripts/slot-20261218-1600-routine-time_check.script.json"),
    )
    .unwrap();
    assert!(s.contains("\"origin\": \"claude\""), "{s}");
}

#[test]
fn concurrent_writers_keep_every_change() {
    use radio_writer::slots::{Schedule, day};
    let h = out_dir("test-slots", "flock");
    let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
    let now = chrono::Utc::now();
    let tz = chrono::FixedOffset::east_opt(3600).unwrap();
    let n = 100;
    let ids = ["20261218-1015-news", "20261218-1115-news"];
    std::thread::scope(|sc| {
        for id in ids {
            let h = h.clone();
            sc.spawn(move || {
                for i in 0..n {
                    day::update(
                        &h,
                        date,
                        now,
                        || Schedule::default().new_day(date, &tz),
                        |d| {
                            let s = d.slot_mut(id).unwrap();
                            let k: u32 = s.note.as_deref().unwrap_or("0").parse().unwrap();
                            assert_eq!(k, i);
                            s.note = Some((k + 1).to_string());
                        },
                    )
                    .unwrap();
                }
            });
        }
    });
    let d = day::read(&h, date).unwrap().unwrap();
    for id in ids {
        assert_eq!(d.slot(id).unwrap().note.as_deref(), Some("100"));
    }
    assert_eq!(d.rev, 2 * n as u64);
}

#[test]
fn weather_fills_once_then_nothing_changed() {
    let h = home("weather");
    std::fs::write(
        h.join("config.toml"),
        "[writer]\nweather_window_hours = 6\n\n[[writer.repos]]\ngithub = \"atomic-ehr/codegen\"\n\n\
         [schedule]\n\n[[schedule.clock]]\nat = \"30\"\nkind = \"routine\"\nroutine = \"weather\"\npolicy = \"if_due\"\n\n\
         [[schedule.clock]]\nat = \"35\"\nkind = \"routine\"\nroutine = \"weather\"\npolicy = \"if_due\"\n",
    )
    .unwrap();
    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/repo-weather");
    // 16:26 local: 16:30 and 16:35 are both decided now; the weather did not change between.
    let out = plan_at(
        &h,
        "2026-12-18T15:26:00Z",
        &["--weather-fixtures", fx, "--json-progress"],
    );
    let w1 = slot(&h, "20261218-1630-routine-weather");
    assert_eq!(
        w1["state"],
        "voicing",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(w1["headline"].as_str().unwrap().contains("codegen"), "{w1}");
    let w2 = slot(&h, "20261218-1635-routine-weather");
    assert_eq!(
        (w2["state"].as_str(), w2["reason"].as_str()),
        (Some("skipped"), Some("nothing_changed"))
    );
    // 17:20 is not decided yet at 16:26 (it waits for 17:20).
    let ev = lines(&out);
    assert!(
        ev.iter()
            .all(|e| e["id"] != "20261218-1730-routine-weather")
    );
    let plan_json = std::fs::read_to_string(h.join("state/writer/plan.json")).unwrap();
    assert!(plan_json.contains("20261218-1630-routine-weather"));
}

#[test]
fn the_retro_reads_the_configured_repo() {
    let h = home("retro");
    let repo = h.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let who = ("Ada Lovelace", "ada@example.com");
    common::git(
        &repo,
        who,
        "2026-12-18T09:00:00Z",
        &["init", "-q", "-b", "master"],
    );
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    common::git(&repo, who, "2026-12-18T09:00:00Z", &["add", "."]);
    common::git(
        &repo,
        who,
        "2026-12-18T09:00:00Z",
        &["commit", "-qm", "Add the a file"],
    );
    std::fs::write(
        h.join("config.toml"),
        format!("[[writer.repos]]\npaths = \"{}\"\n", repo.display()),
    )
    .unwrap();
    // 17:19 local: the retro waits (decides at 17:20); --slot fills it now.
    plan_at(&h, "2026-12-18T16:19:00Z", &[]);
    assert_eq!(slot(&h, "20261218-1730-retro")["state"], "empty");
    plan_at(
        &h,
        "2026-12-18T16:19:00Z",
        &["--slot", "20261218-1730-retro"],
    );
    let r = slot(&h, "20261218-1730-retro");
    assert_eq!(r["state"], "voicing", "{r}");
    let s: Value = serde_json::from_str(
        &std::fs::read_to_string(h.join("scripts/slot-20261218-1730-retro.script.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(s["kind"], "retro");
    assert!(s["covers"].is_object());
}

struct Kill(std::process::Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn watch_fills_the_slots_every_minute() {
    // The real clock: a clock with a time check every 10 minutes, all day, every day, so the
    // 45 min lead always holds some.
    let h = home("watch");
    let repo = h.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let who = ("Ada Lovelace", "ada@example.com");
    common::git(
        &repo,
        who,
        "2026-12-18T09:00:00Z",
        &["init", "-q", "-b", "master"],
    );
    common::git(
        &repo,
        who,
        "2026-12-18T09:00:00Z",
        &["commit", "-q", "--allow-empty", "-m", "start"],
    );
    let mut cfg = String::from(
        "[writer]\nintro_on_start = false\ninterval_seconds = 3600\n\n[schedule]\nhours = \"00:00-24:00\"\n\
         days = [\"mon\", \"tue\", \"wed\", \"thu\", \"fri\", \"sat\", \"sun\"]\n",
    );
    for m in ["00", "10", "20", "30", "40", "50"] {
        cfg.push_str(&format!(
            "\n[[schedule.clock]]\nat = \"{m}\"\nkind = \"routine\"\nroutine = \"time_check\"\n"
        ));
    }
    std::fs::write(h.join("config.toml"), cfg).unwrap();
    let log = std::fs::File::create(h.join("watch.log")).unwrap();
    let _w = Kill(
        Command::new(BIN)
            .arg("--home")
            .arg(&h)
            .args(["watch", "--offline", "--repo"])
            .arg(&repo)
            .env("RADIO_WRITER_FAKE_CALENDAR", "off")
            .env("RADIO_WRITER_CLAUDE", NO_BIN)
            .env("RADIO_WRITER_BACKEND", "claude")
            .env("RADIO_WRITER_GH", NO_BIN)
            .stdout(std::process::Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    common::wait_for("slot scripts from the watch", 30, || {
        script_files(&h)
            .iter()
            .any(|f| f.starts_with("slot-") && f.contains("time_check"))
    });
    // The script is written before the day file and the log line: wait for the log too.
    common::wait_for("the plan log line", 30, || {
        let t = std::fs::read_to_string(h.join("watch.log")).unwrap_or_default();
        t.contains("plan: ") && t.contains("-> voicing")
    });
}
