//! P2: programs end to end through the binary (docs/rundown-design.md P11, writer): each
//! preset's rundown (golden), a Friday Workday with meetings from a fake calendar (block,
//! reminder 5 min before, welcome back, held slots, week retro), moved and declined meetings,
//! a hidden title that never reaches the day file, a script or the claude prompt, auto start,
//! stop, a program across midnight, a byte-identical second run. Fake clock (`--now`),
//! TZ=Europe/Amsterdam, template words or a logging stub claude. Homes stay under
//! target/test-programs/ for contracts/validate.py (`make test`).
//! `UPDATE_GOLDEN=1 cargo test --test programs` rewrites tests/golden/programs/.

mod common;

use common::{BIN, NO_BIN, out_dir, script};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TZ: &str = "Europe/Amsterdam";

fn home(name: &str) -> PathBuf {
    let h = out_dir("test-programs", name);
    calendar(&h, &[]);
    h
}

/// The fake calendar file of a home: these events in the work calendar.
fn calendar(h: &Path, events: &[Value]) {
    let doc = serde_json::json!({
        "access": "granted",
        "calendars": [{"id": "work", "title": "me@health-samurai.io"}],
        "events": events,
    });
    std::fs::write(
        h.join("cal.json"),
        serde_json::to_string_pretty(&doc).unwrap(),
    )
    .unwrap();
}

fn event(uid: &str, title: &str, from: &str, to: &str) -> Value {
    serde_json::json!({"uid": uid, "calendar": "work", "title": title, "starts_at": from, "ends_at": to})
}

fn rw(h: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.arg("--home")
        .arg(h)
        .args(args)
        .current_dir("/")
        .env("TZ", TZ)
        .env("RADIO_WRITER_FAKE_CALENDAR", h.join("cal.json"))
        .env("RADIO_WRITER_CLAUDE", NO_BIN)
        .env("RADIO_WRITER_BACKEND", "claude")
        .env("RADIO_WRITER_GH", NO_BIN);
    c
}

fn ok(c: &mut Command) -> Output {
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "{:?}: {}",
        c,
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn start(h: &Path, name: &str, now: &str) -> String {
    stdout(&ok(&mut rw(h, &["program", "start", name, "--now", now])))
}

fn plan(h: &Path, now: &str) -> Output {
    ok(&mut rw(
        h,
        &["plan", "--no-llm", "--no-refresh", "--now", now],
    ))
}

fn day(h: &Path, date: &str) -> Value {
    let p = h.join(format!("state/slots-{date}.json"));
    serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
    )
    .unwrap()
}

fn slot(d: &Value, id: &str) -> Value {
    d["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("no slot {id}"))
        .clone()
}

fn has(d: &Value, id: &str) -> bool {
    d["slots"].as_array().unwrap().iter().any(|s| s["id"] == id)
}

fn st(d: &Value, id: &str) -> (String, String) {
    let s = slot(d, id);
    (
        s["state"].as_str().unwrap_or("").into(),
        s["reason"].as_str().unwrap_or("").into(),
    )
}

/// Compares with tests/golden/programs/<name>.txt (UPDATE_GOLDEN=1 writes it).
fn golden(name: &str, got: &str) {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/programs")
        .join(format!("{name}.txt"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{}: {e} (UPDATE_GOLDEN=1 writes it)", p.display()));
    assert_eq!(
        got,
        want,
        "{} differs (UPDATE_GOLDEN=1 rewrites it)",
        p.display()
    );
}

/// 14 Dec 2026 is a Monday, 8 Jan 2027 a Friday, 19 Dec 2026 a Saturday.
#[test]
fn each_preset_makes_its_rundown() {
    for (name, now, date) in [
        ("workday", "2026-12-14T08:00:00Z", "2026-12-14"),
        ("focus-2h", "2026-12-14T13:07:00Z", "2026-12-14"),
        ("half-day-4h", "2026-12-14T09:00:00Z", "2026-12-14"),
        ("long-6h", "2026-12-14T08:00:00Z", "2026-12-14"),
    ] {
        let h = home(&format!("preset-{name}"));
        let out = start(&h, name, now);
        golden(name, &out);
        let d = day(&h, date);
        assert_eq!(d["program"]["preset"], name);
        assert_eq!(d["program"]["started_by"], "user");
        // A second start of the same program at the same time changes nothing.
        let before = std::fs::read(h.join(format!("state/slots-{date}.json"))).unwrap();
        start(&h, name, now);
        assert_eq!(
            before,
            std::fs::read(h.join(format!("state/slots-{date}.json"))).unwrap()
        );
    }
}

#[test]
fn workday_monday_has_27_clock_slots_24_can_air() {
    let h = home("workday-monday");
    start(&h, "Workday", "2026-12-14T08:00:00Z");
    let d = day(&h, "2026-12-14");
    let slots = d["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 27, "{slots:#?}");
    let held: Vec<&str> = slots
        .iter()
        .filter(|s| s["reason"] == "quiet")
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        held,
        [
            "20261214-1245-news",
            "20261214-1300-routine-time_check",
            "20261214-1315-news"
        ]
    );
    assert_eq!(slot(&d, "20261214-1730-retro")["label"], "end of day");
}

/// The Friday of contracts/fixtures/state/slots-2027-01-08.json: the Sprint review 14:00-14:45
/// and a private meeting at 16:30 (a deny word: its title is never read).
fn friday(h: &Path) {
    calendar(
        h,
        &[
            event(
                "sprint",
                "Sprint review",
                "2027-01-08T13:00:00Z",
                "2027-01-08T13:45:00Z",
            ),
            event(
                "doc",
                "Doctor (private)",
                "2027-01-08T15:30:00Z",
                "2027-01-08T15:50:00Z",
            ),
        ],
    );
}

#[test]
fn friday_workday_with_two_meetings() {
    let h = home("friday");
    friday(&h);
    let out = start(&h, "Workday", "2027-01-08T08:00:00Z");
    golden("workday-friday-meetings", &out);
    let d = day(&h, "2027-01-08");
    let meet: Vec<&Value> = d["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "meeting")
        .collect();
    assert_eq!(meet.len(), 2);
    assert_eq!(meet[0]["title"], "Sprint review");
    assert_eq!(meet[0]["action"], "silence");
    assert!(meet[1].get("title").is_none());
    assert_eq!(meet[1]["title_hidden"], "deny_word");
    let raw = std::fs::read_to_string(h.join("state/slots-2027-01-08.json")).unwrap();
    assert!(
        !raw.contains("Doctor") && !raw.contains("private"),
        "hidden title in the day file"
    );
    assert!(!raw.contains("Kyoto"), "a location in the day file");
    let bid = meet[0]["id"].as_str().unwrap();
    let key = &bid[bid.len() - 8..];
    let before = slot(&d, &format!("20270108-1355-reminder-{key}"));
    assert_eq!(
        (
            before["routine"].as_str(),
            before["hardness"].as_str(),
            before["block_id"].as_str()
        ),
        (Some("meeting_before"), Some("hard"), Some(bid))
    );
    let after = slot(&d, &format!("20270108-1445-reminder-{key}-after"));
    assert_eq!(after["routine"], "meeting_after");
    assert_eq!(
        st(&d, "20270108-1400-routine-time_check"),
        ("skipped".into(), "meeting".into())
    );
    assert_eq!(
        st(&d, "20270108-1430-news"),
        ("skipped".into(), "meeting".into())
    );
    assert_eq!(slot(&d, "20270108-1730-retro")["label"], "end of week");

    // Through the day with template words; a stub claude logs every prompt for the privacy
    // check in the next test. Here: the words.
    for now in [
        "2027-01-08T08:00:00Z",
        "2027-01-08T12:50:00Z",
        "2027-01-08T13:40:00Z",
        "2027-01-08T15:20:00Z",
        "2027-01-08T15:45:00Z",
        "2027-01-08T16:58:00Z",
    ] {
        plan(&h, now);
    }
    let text = |id: &str| -> String {
        let p = h.join(format!("scripts/slot-{id}.script.json"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        v["text"].as_str().unwrap().to_string()
    };
    let on = text("20270108-0900-routine-sign_on");
    assert!(
        on.contains("Sprint review at two o'clock") && on.contains("one more at half past four"),
        "{on}"
    );
    let b = text(&format!("20270108-1355-reminder-{key}"));
    assert!(
        b.contains("Sprint review begins in five minutes, at two o'clock"),
        "{b}"
    );
    let a = text(&format!("20270108-1445-reminder-{key}-after"));
    assert!(
        a.to_lowercase().contains("again") || a.contains("back"),
        "{a}"
    );
    assert!(
        !a.contains("Sprint"),
        "the welcome back never names the meeting: {a}"
    );
    let k2 = &meet[1]["id"].as_str().unwrap()[meet[1]["id"].as_str().unwrap().len() - 8..];
    let b2 = text(&format!("20270108-1625-reminder-{k2}"));
    assert!(
        b2.contains("Your next meeting") && !b2.contains("Doctor"),
        "{b2}"
    );
    let off = text("20270108-1800-routine-sign_off");
    assert!(off.contains("Monday"), "{off}");
    // Idempotent: nothing new at the same time, the day file is byte-identical.
    let p = h.join("state/slots-2027-01-08.json");
    let before = std::fs::read(&p).unwrap();
    plan(&h, "2027-01-08T16:58:00Z");
    assert_eq!(before, std::fs::read(&p).unwrap());
}

#[test]
fn a_hidden_title_never_reaches_claude() {
    let h = home("hidden-title");
    friday(&h);
    let log = h.join("claude.log");
    let reply = serde_json::json!({"type": "result", "is_error": false,
        "result": serde_json::json!({"text": "Hello again, folks, at half past four and a quarter to five.",
                                      "title": "x"}).to_string()});
    let claude = script(
        &h.join("bin/claude"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\ncat <<'EOF'\n{reply}\nEOF\n",
            log.display()
        ),
    );
    start(&h, "Workday", "2027-01-08T08:00:00Z");
    for now in [
        "2027-01-08T08:00:00Z",
        "2027-01-08T15:20:00Z",
        "2027-01-08T15:45:00Z",
    ] {
        ok(rw(&h, &["plan", "--no-refresh", "--now", now])
            .env("RADIO_WRITER_CLAUDE", &claude)
            .env("RADIO_WRITER_BACKEND", "claude"));
    }
    let asked = std::fs::read_to_string(&log).unwrap();
    assert!(
        asked.contains("Sprint review"),
        "the readable title is asked about"
    );
    assert!(asked.contains("a meeting"));
    assert!(
        !asked.contains("Doctor") && !asked.to_lowercase().contains("private"),
        "{asked}"
    );
    for f in std::fs::read_dir(h.join("scripts")).unwrap() {
        let t = std::fs::read_to_string(f.unwrap().path()).unwrap();
        assert!(!t.contains("Doctor"), "{t}");
    }
}

#[test]
fn moved_and_declined_meetings_cancel_and_remake() {
    let h = home("moved");
    friday(&h);
    start(&h, "Workday", "2027-01-08T08:00:00Z");
    // The review moves to 15:30-16:00; the private one is declined.
    let mut moved = event(
        "sprint",
        "Sprint review",
        "2027-01-08T14:30:00Z",
        "2027-01-08T15:00:00Z",
    );
    let mut declined = event(
        "doc",
        "Doctor (private)",
        "2027-01-08T15:30:00Z",
        "2027-01-08T15:50:00Z",
    );
    declined["declined"] = Value::Bool(true);
    moved["location"] = Value::from("Kyoto room");
    calendar(&h, &[moved, declined]);
    plan(&h, "2027-01-08T09:00:00Z");
    let d = day(&h, "2027-01-08");
    let states: Vec<(String, String)> = d["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "meeting")
        .map(|b| {
            (
                b["id"].as_str().unwrap()[9..13].to_string(),
                b["state"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("1400".to_string(), "cancelled".to_string()),
            ("1530".to_string(), "upcoming".to_string()),
            ("1630".to_string(), "cancelled".to_string()),
        ]
    );
    // The held slots are back; the new silence holds 15:30 news.
    assert_eq!(st(&d, "20270108-1400-routine-time_check").0, "empty");
    assert_eq!(st(&d, "20270108-1630-news").0, "empty");
    assert_eq!(
        st(&d, "20270108-1530-news"),
        ("skipped".into(), "meeting".into())
    );
    let befores: Vec<(String, String, String)> = d["slots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["routine"] == "meeting_before")
        .map(|s| {
            (
                s["id"].as_str().unwrap()[9..13].to_string(),
                s["state"].as_str().unwrap().to_string(),
                s["reason"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert_eq!(
        befores,
        [
            ("1355".into(), "skipped".into(), "superseded".into()),
            ("1525".into(), "empty".into(), "".into()),
            ("1625".into(), "skipped".into(), "superseded".into()),
        ]
    );
}

#[test]
fn auto_start_on_weekdays_only_and_stop() {
    let h = home("auto");
    std::fs::write(
        h.join("config.toml"),
        "[[program]]\nname = \"My workday\"\npreset = \"workday\"\nauto = true\ntalk_cap_min_per_hour = 3\n",
    )
    .unwrap();
    // Saturday: nothing (the [schedule] clock, which is off on Saturdays too).
    plan(&h, "2026-12-19T08:30:00Z");
    let sat = day(&h, "2026-12-19");
    assert!(sat.get("program").is_none());
    // Monday 09:00:30: it starts by itself.
    plan(&h, "2026-12-14T08:00:30Z");
    let d = day(&h, "2026-12-14");
    assert_eq!(d["program"]["name"], "My workday");
    assert_eq!(d["program"]["started_by"], "auto");
    assert_eq!(d["program"]["started_at"], "2026-12-14T08:00:00Z");
    assert_eq!(st(&d, "20261214-0900-routine-sign_on").0, "voicing");
    // Picked by hand on a Saturday: it starts, with a note.
    let out = ok(&mut rw(
        &h,
        &[
            "program",
            "start",
            "2h focus",
            "--now",
            "2026-12-19T10:00:00Z",
        ],
    ));
    assert!(stdout(&out).starts_with("started 2h focus 11:00-13:00"));
    // Stop on Monday at 11:00: future jingles go, the clock comes back, no auto restart.
    let out = ok(&mut rw(
        &h,
        &["program", "stop", "--now", "2026-12-14T10:00:00Z"],
    ));
    assert_eq!(stdout(&out), "stopped My workday at 11:00\n");
    plan(&h, "2026-12-14T10:01:00Z");
    let d = day(&h, "2026-12-14");
    assert_eq!(d["program"]["stopped_at"], "2026-12-14T10:00:00Z");
    assert!(!has(&d, "20261214-1800-routine-sign_off"));
    assert!(
        has(&d, "20261214-1130-routine-weather"),
        "the [schedule] clock's weather"
    );
    assert_eq!(d["program"]["name"], "My workday");
}

#[test]
fn a_program_across_midnight_writes_both_days() {
    let h = home("midnight");
    std::fs::write(
        h.join("config.toml"),
        "[[program]]\nname = \"Night shift\"\nstart = \"22:00\"\nend = \"02:00\"\nnews_every = 60\n",
    )
    .unwrap();
    let out = start(&h, "Night shift", "2026-12-14T21:00:00Z");
    assert!(out.starts_with("started Night shift 22:00-02:00"), "{out}");
    let (a, b) = (day(&h, "2026-12-14"), day(&h, "2026-12-15"));
    assert_eq!(a["program"]["started_at"], b["program"]["started_at"]);
    assert!(has(&a, "20261214-2230-news") && has(&a, "20261214-2300-routine-time_check"));
    assert!(has(&b, "20261215-0030-news") && has(&b, "20261215-0200-routine-sign_off"));
}

/// Review fix: an auto program across midnight signs on once (it used to sign on again after
/// midnight: the day after had no program on air, so the auto start fired a second time).
#[test]
fn an_auto_program_across_midnight_signs_on_once() {
    let sign_ons = |d: &Value| -> Vec<String> {
        d["slots"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["id"].as_str())
            .filter(|id| id.ends_with("routine-sign_on"))
            .map(String::from)
            .collect()
    };
    let cfg = "[[program]]\nname = \"Night shift\"\nstart = \"22:00\"\nend = \"02:00\"\nauto = true\nnews_every = 60\n";
    // Started by itself at 22:00: both dates carry it; at 00:30 no second sign-on.
    let h = home("auto-midnight");
    std::fs::write(h.join("config.toml"), cfg).unwrap();
    plan(&h, "2026-12-23T21:00:30Z");
    plan(&h, "2026-12-23T23:30:00Z");
    let (a, b) = (day(&h, "2026-12-23"), day(&h, "2026-12-24"));
    assert_eq!(a["program"]["started_at"], "2026-12-23T21:00:00Z");
    assert_eq!(b["program"]["started_at"], "2026-12-23T21:00:00Z");
    assert_eq!(sign_ons(&a), ["20261223-2200-routine-sign_on"]);
    assert!(sign_ons(&b).is_empty(), "{:?}", sign_ons(&b));
    assert!(has(&b, "20261224-0200-routine-sign_off"));
    // Only the first date written (a run before the fix): the day after takes it over.
    let h = home("auto-midnight-old");
    std::fs::write(h.join("config.toml"), cfg).unwrap();
    plan(&h, "2026-12-23T21:00:30Z");
    std::fs::remove_file(h.join("state/slots-2026-12-24.json")).unwrap();
    plan(&h, "2026-12-23T23:30:00Z");
    let b = day(&h, "2026-12-24");
    assert_eq!(b["program"]["started_at"], "2026-12-23T21:00:00Z");
    assert!(sign_ons(&b).is_empty(), "{:?}", sign_ons(&b));
}

/// Review fix: a config.toml that does not parse (or a bad [schedule]) never stops planning:
/// one line, then the default clock.
#[test]
fn a_broken_config_does_not_stop_planning() {
    for (name, cfg) in [
        ("broken-toml", "[schedule\nenabled = tru"),
        ("broken-schedule", "[schedule]\nhours = \"25-99\"\n"),
    ] {
        let h = home(name);
        std::fs::write(h.join("config.toml"), cfg).unwrap();
        let out = plan(&h, "2026-12-14T08:00:30Z");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("using the default [schedule]"),
            "{name}: {err}"
        );
        assert_eq!(
            err.matches("using the default [schedule]").count(),
            1,
            "{name}: {err}"
        );
        assert!(h.join("state/slots-2026-12-14.json").exists(), "{name}");
    }
}

/// Review fix: a slot the user locks while its words are written gets no script: the slot is
/// re-checked under the day lock right before the script reaches the spool (it used to be
/// written, then deleted, racing the voice).
#[test]
fn a_slot_locked_while_its_words_are_written_gets_no_script() {
    // Not under test-programs/: a locked slot stuck in `writing` is this test's own state.
    let h = out_dir("test-review", "locked-meanwhile");
    calendar(&h, &[]);
    let day_file = h.join("state/slots-2027-01-08.json");
    let reply = serde_json::json!({"type": "result", "is_error": false,
        "result": serde_json::json!({"text": "Good morning, folks, the station is on the air.",
                                      "title": "x"}).to_string()});
    // The stub "user": locks the slot being written, then answers.
    let claude = script(
        &h.join("bin/claude"),
        &format!(
            "#!/bin/sh\nperl -0pi -e 's/(\"state\": \"writing\",(?:\\n[^\\n{{}}]*?)*?\\n\\s*\"locked\": )false/${{1}}true/g' '{}'\ncat <<'EOF'\n{reply}\nEOF\n",
            day_file.display()
        ),
    );
    start(&h, "Workday", "2027-01-08T08:00:00Z");
    ok(rw(
        &h,
        &["plan", "--no-refresh", "--now", "2027-01-08T08:00:00Z"],
    )
    .env("RADIO_WRITER_CLAUDE", &claude)
    .env("RADIO_WRITER_BACKEND", "claude"));
    let d = day(&h, "2027-01-08");
    let s = slot(&d, "20270108-0900-routine-sign_on");
    assert_eq!(s["locked"], true, "the stub locked it: {s}");
    assert!(s.get("script_id").is_none_or(|x| x.is_null()), "{s}");
    let scripts: Vec<String> = std::fs::read_dir(h.join("scripts"))
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !scripts.iter().any(|f| f.contains("0900-routine-sign_on")),
        "{scripts:?}"
    );
}

/// Review fix: the repo of the current folder is read only with --cwd-repo (the player starts
/// plan from wherever it was started).
#[test]
fn plan_reads_the_current_folders_repo_only_when_asked() {
    let h = home("cwd-repo");
    let repo = h.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let who = ("Ann", "ann@example.invalid");
    common::git(
        &repo,
        who,
        "2026-12-14T08:00:00Z",
        &["init", "-q", "-b", "master"],
    );
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    common::git(&repo, who, "2026-12-14T08:00:00Z", &["add", "."]);
    common::git(
        &repo,
        who,
        "2026-12-14T08:00:00Z",
        &["commit", "-qm", "first"],
    );
    let items = h.join("inbox/items.json");
    let run = |extra: &[&str]| {
        let mut args = vec!["plan", "--no-llm", "--now", "2026-12-14T09:00:00Z"];
        args.extend_from_slice(extra);
        ok(rw(&h, &args).current_dir(&repo));
    };
    run(&[]);
    assert!(!items.exists(), "no repo read without --cwd-repo");
    run(&["--cwd-repo"]);
    assert!(items.exists(), "--cwd-repo reads it");
}

#[test]
fn programs_list_and_documented_toml() {
    let h = home("list");
    let out = stdout(&ok(&mut rw(&h, &["program", "list"])));
    for n in ["2h focus", "4h half day", "6h", "Workday"] {
        assert!(out.contains(n), "{out}");
    }
    let t = stdout(&ok(&mut rw(&h, &["program", "list", "--toml"])));
    // The documented tables parse back to the same programs.
    std::fs::write(h.join("config.toml"), &t).unwrap();
    let again = stdout(&ok(&mut rw(&h, &["program", "list", "--json"])));
    let v: Value = serde_json::from_str(&again).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 4);
    assert!(
        v.as_array()
            .unwrap()
            .iter()
            .all(|e| e["origin"] == "config")
    );
    let base = stdout(&ok(&mut rw(
        &home("list-base"),
        &["program", "list", "--json"],
    )));
    let base: Value = serde_json::from_str(&base).unwrap();
    for (x, y) in v.as_array().unwrap().iter().zip(base.as_array().unwrap()) {
        assert_eq!(x["program"], y["program"]);
    }
    assert!(t.contains("# unique; shown in the Programs picker"));
}

/// The block id's last 8 characters: the reminder ids' key.
fn meeting_key(d: &Value, title: &str) -> String {
    let b = d["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "meeting" && b["title"] == title)
        .unwrap_or_else(|| panic!("no meeting block {title}"));
    let id = b["id"].as_str().unwrap();
    id[id.len() - 8..].to_string()
}

fn script_text(h: &Path, id: &str) -> String {
    let p = h.join(format!("scripts/slot-{id}.script.json"));
    let v: Value = serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
    )
    .unwrap();
    v["text"].as_str().unwrap().to_string()
}

#[test]
fn a_meeting_less_than_five_minutes_away_still_gets_its_reminder() {
    // (a) A Workday on air; a meeting at 10:16 shows up at 10:13: its 10:11 reminder is due
    // now, written by the next plan, and says the real lead and the exact time.
    let h = home("short-notice");
    start(&h, "Workday", "2026-12-14T08:00:00Z");
    plan(&h, "2026-12-14T08:00:00Z");
    calendar(
        &h,
        &[event(
            "sync",
            "Quick sync",
            "2026-12-14T09:16:00Z",
            "2026-12-14T09:30:00Z",
        )],
    );
    plan(&h, "2026-12-14T09:13:20Z");
    let d = day(&h, "2026-12-14");
    let key = meeting_key(&d, "Quick sync");
    let id = format!("20261214-1011-reminder-{key}");
    let s = slot(&d, &id);
    assert_eq!(s["routine"], "meeting_before");
    assert_eq!(s["at"], "2026-12-14T09:13:20Z", "due now, not in the past");
    assert_eq!(st(&d, &id).0, "voicing", "written at once");
    let t = script_text(&h, &id);
    assert!(
        t.contains("Quick sync begins in three minutes, at sixteen minutes past ten"),
        "{t}"
    );
    let after = format!("20261214-1030-reminder-{key}-after");
    assert_eq!(slot(&d, &after)["routine"], "meeting_after");

    // (b) The reminder existed already but was not written in time (no plan ran): a plan
    // after its time and before the meeting still writes it.
    let h = home("short-notice-late-plan");
    calendar(
        &h,
        &[event(
            "sync",
            "Quick sync",
            "2026-12-14T09:16:00Z",
            "2026-12-14T09:30:00Z",
        )],
    );
    start(&h, "Workday", "2026-12-14T08:00:00Z");
    let d = day(&h, "2026-12-14");
    let key = meeting_key(&d, "Quick sync");
    let id = format!("20261214-1011-reminder-{key}");
    assert_eq!(st(&d, &id).0, "empty");
    plan(&h, "2026-12-14T09:14:00Z");
    let d = day(&h, "2026-12-14");
    assert_eq!(st(&d, &id).0, "voicing", "still due before the meeting");
    let t = script_text(&h, &id);
    assert!(
        t.contains("in two minutes, at sixteen minutes past ten"),
        "{t}"
    );
    // Once the meeting has started it is no longer written.
    let h2 = home("short-notice-too-late");
    calendar(
        &h2,
        &[event(
            "sync",
            "Quick sync",
            "2026-12-14T09:16:00Z",
            "2026-12-14T09:30:00Z",
        )],
    );
    start(&h2, "Workday", "2026-12-14T08:00:00Z");
    plan(&h2, "2026-12-14T09:17:00Z");
    let d = day(&h2, "2026-12-14");
    assert_eq!(
        st(&d, &id.replace(&key, &meeting_key(&d, "Quick sync"))).0,
        "empty"
    );

    // (c) A program started 3 minutes before a meeting: the reminder at the start is written.
    let h = home("short-notice-start");
    calendar(
        &h,
        &[event(
            "sync",
            "Quick sync",
            "2026-12-14T09:26:00Z",
            "2026-12-14T09:28:00Z",
        )],
    );
    start(&h, "2h focus", "2026-12-14T09:23:00Z");
    plan(&h, "2026-12-14T09:23:40Z");
    let d = day(&h, "2026-12-14");
    let key = meeting_key(&d, "Quick sync");
    let id = format!("20261214-1023-reminder-{key}");
    assert_eq!(slot(&d, &id)["routine"], "meeting_before");
    assert_eq!(st(&d, &id).0, "voicing");
    let t = script_text(&h, &id);
    assert!(
        t.contains("Quick sync begins in two minutes, at twenty-six minutes past ten"),
        "{t}"
    );
}
