//! CAL end to end with the fake calendar (RADIO_WRITER_FAKE_CALENDAR): `calendar --json`,
//! `reminder --next` (once per meeting), and the watch worker writing each reminder once and
//! retracting a moved meeting's reminder. Outputs are kept in target/test-cal/ for
//! contracts/validate.py (make test). Never the real calendar, never claude.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod common;
use common::{BIN, wait_for};

fn out_dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-cal")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn now_rfc() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A fake calendar anchored at now: a stand-up in 12 min (due now: 12 - 5 lead - 10 margin < 0),
/// a 1:1 with a deny word in 14 min, an all-day day off, a declined meeting, a free slot, and a
/// meeting in a calendar that does not match.
fn fake(home: &Path, standup_in: f64) -> PathBuf {
    let p = home.join("fake-calendar.json");
    let doc = serde_json::json!({
        "anchor": now_rfc(),
        "calendars": [
            {"id": "work", "title": "someone@health-samurai.io", "account": "Google"},
            {"id": "home", "title": "Personal", "account": "iCloud"}
        ],
        "events": [
            {"uid": "standup@google.com", "calendar": "work", "title": "Daily stand-up",
             "starts_in_minutes": standup_in, "minutes": 15, "location": "Kyoto room"},
            {"uid": "doc@google.com", "calendar": "work", "title": "Doctor visit",
             "starts_in_minutes": 14, "minutes": 30, "location": "Main street 5, Valencia"},
            {"uid": "off@google.com", "calendar": "work", "title": "Day off",
             "starts_in_minutes": 0, "minutes": 1440, "all_day": true},
            {"uid": "nope@google.com", "calendar": "work", "title": "Optional sync",
             "starts_in_minutes": 13, "declined": true},
            {"uid": "free@google.com", "calendar": "work", "title": "Focus time",
             "starts_in_minutes": 13, "availability": "free"},
            {"uid": "gym@icloud.com", "calendar": "home", "title": "Gym",
             "starts_in_minutes": 12}
        ]
    });
    std::fs::write(&p, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    p
}

fn run(home: &Path, fake: &Path, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(BIN)
        .arg("--home")
        .arg(home)
        .args(args)
        .env("RADIO_WRITER_FAKE_CALENDAR", fake)
        .env("RADIO_WRITER_CLAUDE", "/nonexistent/claude")
        .env("RADIO_WRITER_BACKEND", "claude")
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into(),
        String::from_utf8_lossy(&o.stderr).into(),
    )
}

/// S2: the reminder slots of every day file (hard, origin reminder).
fn reminder_slots(home: &Path) -> Vec<Value> {
    let mut v = vec![];
    for f in std::fs::read_dir(home.join("state"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let n = f.file_name().to_string_lossy().into_owned();
        if !(n.starts_with("slots-") && n.ends_with(".json")) {
            continue;
        }
        let Ok(d) = serde_json::from_str::<Value>(&std::fs::read_to_string(f.path()).unwrap())
        else {
            continue;
        };
        for s in d["slots"].as_array().into_iter().flatten() {
            if s["origin"] == "reminder" {
                assert_eq!(s["hardness"], "hard");
                assert!(s["event_uid"].is_string());
                v.push(s.clone());
            }
        }
    }
    v
}

fn scripts(home: &Path) -> Vec<Value> {
    let mut v: Vec<Value> = std::fs::read_dir(home.join("scripts"))
        .map(|rd| {
            rd.flatten()
                .filter(|f| f.file_name().to_string_lossy().ends_with(".script.json"))
                .map(|f| serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|j: &Value| j["id"].as_str().unwrap_or("").to_string());
    v
}

/// The scripts not withdrawn (`expires_at` still ahead).
fn live_scripts(home: &Path) -> Vec<Value> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    scripts(home)
        .into_iter()
        .filter(|j| j["expires_at"].as_str().is_some_and(|e| e > now.as_str()))
        .collect()
}

fn expires_at(p: &Path) -> String {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|j| j["expires_at"].as_str().map(String::from))
        .unwrap_or_default()
}

fn validate(dir: &Path) {
    let v = Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py");
    let has = Command::new("python3")
        .args(["-c", "import jsonschema"])
        .status()
        .is_ok_and(|s| s.success());
    if !has {
        eprintln!("python3 jsonschema missing: validate.py skipped");
        return;
    }
    let out = Command::new("python3").arg(v).arg(dir).output().unwrap();
    assert!(
        out.status.success(),
        "validate.py: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn calendar_json_lists_only_the_work_calendar_with_skips() {
    let home = out_dir("list");
    let f = fake(&home, 12.0);
    let (code, out, err) = run(&home, &f, &["calendar", "--json", "--all"]);
    assert_eq!(code, 0, "{err}");
    let j: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        j["calendars"],
        serde_json::json!(["someone@health-samurai.io"])
    );
    let ev = j["events"].as_array().unwrap();
    let uids: Vec<&str> = ev.iter().map(|e| e["uid"].as_str().unwrap()).collect();
    assert!(
        !uids.contains(&"gym@icloud.com"),
        "other calendars are never read"
    );
    let by = |u: &str| ev.iter().find(|e| e["uid"] == u).unwrap();
    assert_eq!(by("off@google.com")["skip"], "all-day");
    assert_eq!(by("nope@google.com")["skip"], "declined");
    assert_eq!(by("free@google.com")["skip"], "free");
    assert_eq!(by("doc@google.com")["title_on_air"], Value::Null);
    assert_eq!(by("doc@google.com")["title_hidden"], "deny_word");
    assert_eq!(
        by("doc@google.com")["location"],
        Value::Null,
        "a hidden meeting's location is never printed"
    );
    assert_eq!(by("doc@google.com")["place"], "");
    assert!(!out.contains("Main street"), "{out}");
    let s = by("standup@google.com");
    assert_eq!(s["skip"], Value::Null);
    assert_eq!(s["title_on_air"], "Daily stand-up");
    assert_eq!(s["title_hidden"], Value::Null);
    assert_eq!(s["place"], "in the Kyoto room");
    assert!(s["id"].as_str().unwrap().starts_with("reminder-"));
    assert!(s["will_remind_at"].is_string());
    // Without --all only the meetings that get a reminder.
    let (_, out, _) = run(&home, &f, &["calendar", "--json"]);
    let j: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(j["events"].as_array().unwrap().len(), 2);
    // A match that finds nothing: exit 2.
    std::fs::write(
        home.join("config.toml"),
        "[writer]\n[writer.calendar]\nmatch = [\"nothing-like-this\"]\n",
    )
    .unwrap();
    let (code, _, err) = run(&home, &f, &["calendar"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("no calendar title contains"), "{err}");
}

#[test]
fn reminder_next_writes_once_and_validates() {
    let home = out_dir("reminder");
    let f = fake(&home, 12.0);
    let (code, out, err) = run(&home, &f, &["reminder", "--next", "--offline"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.trim().ends_with(".script.json"), "{out}");
    let s = scripts(&home);
    assert_eq!(s.len(), 1);
    let j = &s[0];
    assert_eq!(j["kind"], "routine");
    assert_eq!(j["routine"], "reminder");
    assert_eq!(j["air_hint"]["mode"], "at");
    assert_eq!(j["event"]["uid"], "standup@google.com");
    assert_eq!(j["expires_at"], j["event"]["starts_at"]);
    let text = j["text"].as_str().unwrap();
    assert!(
        text.contains("Daily stand-up") && text.contains("Kyoto room"),
        "{text}"
    );
    // Again: same meeting, same time = no second script.
    let (code, _, err) = run(&home, &f, &["reminder", "--next", "--offline"]);
    assert_eq!(code, 0);
    assert!(err.contains("not written again"), "{err}");
    assert_eq!(scripts(&home).len(), 1);
    // The deny-word meeting: written as "a meeting", no title, no address anywhere.
    let (code, _, err) = run(
        &home,
        &f,
        &["reminder", "--uid", "doc@google.com", "--offline"],
    );
    assert_eq!(code, 0, "{err}");
    let all = scripts(&home);
    let doc = all
        .iter()
        .find(|j| j["event"]["uid"] == "doc@google.com")
        .unwrap();
    let raw = serde_json::to_string(doc).unwrap();
    assert!(
        !raw.contains("Doctor") && !raw.contains("Valencia"),
        "{raw}"
    );
    // A declined one is refused (exit 2) unless --force.
    let (code, _, _) = run(
        &home,
        &f,
        &["reminder", "--uid", "nope@google.com", "--offline"],
    );
    assert_eq!(code, 2);
    // No permission: exit 3 with the hint line.
    let denied = home.join("denied.json");
    std::fs::write(&denied, r#"{"access": "denied"}"#).unwrap();
    let (code, _, err) = run(&home, &denied, &["reminder", "--next", "--offline"]);
    assert_eq!(code, 3);
    assert!(
        err.contains("calendar: no permission (System Settings > Privacy & Security > Calendars"),
        "{err}"
    );
    validate(&home.join("scripts"));
}

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(self.0.id().to_string())
            .status();
        let _ = self.0.wait();
    }
}

/// The watch worker's status line.
fn status_message(home: &Path) -> String {
    std::fs::read_to_string(home.join("status/writer.status.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["message"].as_str().map(String::from))
        .unwrap_or_default()
}

/// Waits until the worker has finished two more calendar polls, instead of sleeping for
/// them: a far meeting is added, then removed, and each change shows in the status line only
/// once a whole poll has run (a poll writes its reminders before it updates the line), so
/// anything those polls would write is on disk by then. `upcoming`: the meetings ahead
/// without the extra one; `written`: the reminders written so far (a duplicate would raise it).
fn two_more_polls(f: &Path, doc: &mut Value, home: &Path, upcoming: usize, written: usize) {
    let extra = serde_json::json!({"uid": "later@google.com", "calendar": "work",
        "title": "Later sync", "starts_in_minutes": 120});
    for (with, n) in [(true, upcoming + 1), (false, upcoming)] {
        let events = doc["events"].as_array_mut().unwrap();
        events.retain(|e| e["uid"] != "later@google.com");
        if with {
            events.push(extra.clone());
        }
        std::fs::write(f, serde_json::to_string_pretty(doc).unwrap()).unwrap();
        let want = format!("calendar: {n} meeting(s) ahead, {written} reminder(s) written");
        wait_for(&want, 20, || status_message(home).contains(&want));
    }
}

#[test]
fn watch_writes_each_reminder_once_and_retracts_a_moved_meeting() {
    let home = out_dir("watch");
    let f = fake(&home, 12.0);
    std::fs::write(
        home.join("config.toml"),
        "[writer]\nintro_on_start = false\ninterval_seconds = 3600\n[writer.calendar]\npoll_seconds = 1\n\n# S2: no clock slots (their scripts would join the counts); reminder slots still come.\n[schedule]\nenabled = false\n",
    )
    .unwrap();
    let repo = home.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &["commit", "-q", "--allow-empty", "-m", "start"][..],
    ] {
        let ok = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(ok.success());
    }
    let log = std::fs::File::create(home.join("watch.log")).unwrap();
    let _w = Kill(
        Command::new(BIN)
            .arg("--home")
            .arg(&home)
            .args(["watch", "--offline", "--repo"])
            .arg(&repo)
            .env("RADIO_WRITER_FAKE_CALENDAR", &f)
            .env("RADIO_WRITER_CLAUDE", "/nonexistent/claude")
            .env("RADIO_WRITER_BACKEND", "claude")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    // Both work meetings within 15 minutes are due: the stand-up and the hidden one.
    wait_for("two reminders", 20, || scripts(&home).len() == 2);
    wait_for("two reminder slots", 20, || {
        reminder_slots(&home).len() == 2
    });
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
    two_more_polls(&f, &mut doc, &home, 2, 2);
    let s = scripts(&home);
    assert_eq!(s.len(), 2, "written once each");
    let old = s
        .iter()
        .find(|j| j["event"]["uid"] == "standup@google.com")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // The stand-up moves 40 minutes later: its old (not voiced) script expires now (withdrawn,
    // never deleted: the voice skips it), the new time is not due yet.
    let gone = home.join("scripts").join(format!("{old}.script.json"));
    let first = expires_at(&gone);
    doc["events"][0]["starts_in_minutes"] = 52.into();
    std::fs::write(&f, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    wait_for("old reminder retracted", 20, || expires_at(&gone) < first);
    wait_for("its slot superseded", 20, || {
        reminder_slots(&home).iter().any(|s| {
            s["script_id"] == old && s["state"] == "skipped" && s["reason"] == "superseded"
        })
    });
    two_more_polls(&f, &mut doc, &home, 2, 2);
    assert_eq!(live_scripts(&home).len(), 1);
    // ... and moves back: the same reminder (same id) is written again, once.
    let withdrawn = expires_at(&gone);
    doc["events"][0]["starts_in_minutes"] = 12.into();
    std::fs::write(&f, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    wait_for("reminder back after the move back", 20, || {
        expires_at(&gone) > withdrawn
    });
    wait_for("its slot back", 20, || {
        reminder_slots(&home)
            .iter()
            .any(|s| s["script_id"] == old && s["state"] == "voicing")
    });
    two_more_polls(&f, &mut doc, &home, 2, 3);
    assert_eq!(scripts(&home).len(), 2);
    let logtext = std::fs::read_to_string(home.join("watch.log")).unwrap();
    assert!(logtext.contains("moved or was cancelled"), "{logtext}");
    assert!(
        !logtext.contains("Daily stand-up") && !logtext.contains("Doctor"),
        "titles are not logged: {logtext}"
    );
    let st: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("status/writer.status.json")).unwrap(),
    )
    .unwrap();
    assert!(
        st["message"].as_str().unwrap().contains("calendar: "),
        "{st}"
    );
    validate(&home.join("scripts"));
}
