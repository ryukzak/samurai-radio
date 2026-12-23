//! C2: the cast on the writer side (docs/cast-design.md section 11, writer) through the binary:
//! a Monday morning of the fixture's "Cast workday" (by_daypart, Morning show alternate from
//! Hanzō) with a fake clock (`--now`, TZ=Europe/Amsterdam), a fake calendar (Standup
//! 11:30-11:45), template words or a stub claude, a stand-in player that airs what is due.
//! Checks: alternation and by_daypart, hand-offs only to a soon slot of the other speaker (and
//! `handoff_to` only with the hand-off sentence), takes, duets (2-4 alternating lines, the lead
//! first, `text` = the lines joined; claude's JSON lines, one retry, the template), gendered
//! phrases, persona and rundown prompts (golden), `--keep-text`, cast off = no new fields.
//! Homes stay under target/test-cast/ for contracts/validate.py (`make test`).
//! `UPDATE_GOLDEN=1 cargo test --test cast` rewrites tests/golden/cast/.

mod common;

use common::{BIN, NO_BIN, out_dir};
use radio_writer::cast::{self, Station};
use radio_writer::lang::Lang;
use radio_writer::slots::DayFile;
use radio_writer::slots::speakers;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TZ: &str = "Europe/Amsterdam";
const DATE: &str = "2027-01-11";
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

fn fixture(rel: &str) -> String {
    std::fs::read_to_string(format!("{ROOT}/contracts/fixtures/{rel}")).unwrap()
}

/// A home with the fixture cast and program, the fake calendar and the inbox.
/// The fixture's cast as the default cast now stands: the same ids, voices and styles, the
/// default names (Hattori Hanzō, Gogo Yubari).
fn default_names(cast: &str) -> String {
    cast.replace("Kenta Ikazuchi", "Hattori Hanzō")
        .replace("call = \"Kenta\"", "call = \"Hanzō\"")
        .replace("Кента Икадзути", "Хаттори Хандзо")
        .replace("teases Kenta", "teases Hanzō")
        .replace("Kaede Yūgure", "Gogo Yubari")
        .replace("call = \"Kaede\"", "call = \"Gogo\"")
        .replace("Каэдэ Югурэ", "Гого Юбари")
}

fn home(name: &str, cast_emit: bool) -> PathBuf {
    let h = out_dir("test-cast", name);
    // The fixture's cast (contracts v1) with today's default names: the built-in hosts.
    let cast = default_names(&fixture("config/cast.toml"));
    let station = &cast[cast.find("\n[station]").unwrap()..];
    std::fs::write(
        h.join("config.toml"),
        format!("[writer]\ncast_emit = {cast_emit}\nlanguages = \"ru,es\"\n\n{station}"),
    )
    .unwrap();
    std::fs::write(
        h.join("cal.json"),
        r#"{"access": "granted", "calendars": [{"id": "work", "title": "me@health-samurai.io"}],
 "events": [{"uid": "standup", "calendar": "work", "title": "Standup",
             "starts_at": "2027-01-11T10:30:00Z", "ends_at": "2027-01-11T10:45:00Z"}]}"#,
    )
    .unwrap();
    std::fs::create_dir_all(h.join("inbox")).unwrap();
    let stories = [
        ("08:05", "codegen", "pr:633", "codegen 0.9 is out the door"),
        (
            "08:25",
            "sansara",
            "pr:4101",
            "sansara: the build is green again",
        ),
        (
            "08:45",
            "fhirtone",
            "pr:88",
            "fhirtone learns the new date format",
        ),
        (
            "09:05",
            "aidbox-docs",
            "pr:512",
            "aidbox docs: a fresh guide",
        ),
        (
            "09:25",
            "formbox-renderer",
            "pr:77",
            "formbox draws tables faster",
        ),
        (
            "09:45",
            "hyper-fhirchat",
            "pr:31",
            "fhirchat answers in Spanish now",
        ),
        ("10:05", "sansara", "pr:4120", "sansara: a new search index"),
        ("10:25", "codegen", "pr:640", "codegen writes Kotlin types"),
    ];
    let items: Vec<Value> = stories
        .iter()
        .map(|(at, r, k, t)| {
            serde_json::json!({"id": format!("gh:HealthSamurai/{r}:{k}"), "source": "github",
                "repo": format!("HealthSamurai/{r}"), "title": t, "facts": [],
                "at": format!("{DATE}T{at}:00Z"), "score": 70, "state": "new", "used_in": []})
        })
        .collect();
    std::fs::write(
        h.join("inbox/items.json"),
        serde_json::to_string_pretty(&serde_json::json!({"v": 1,
            "fetched_at": "2027-01-11T11:59:00Z", "feeds": [], "items": items}))
        .unwrap(),
    )
    .unwrap();
    h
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

fn day(h: &Path) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(h.join(format!("state/slots-{DATE}.json"))).unwrap(),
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

fn script_of(h: &Path, s: &Value) -> Value {
    let id = s["script_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no script: {s}"));
    serde_json::from_str(
        &std::fs::read_to_string(h.join(format!("scripts/{id}.script.json"))).unwrap(),
    )
    .unwrap()
}

/// The stand-in player: written slots due by `now` aired at their time.
fn air(h: &Path, now: &str) {
    let p = h.join(format!("state/slots-{DATE}.json"));
    let mut d: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    for s in d["slots"].as_array_mut().unwrap() {
        let due = s["at"].as_str().unwrap() <= now;
        if due && matches!(s["state"].as_str(), Some("voicing" | "ready")) {
            s["state"] = "aired".into();
            s["aired_at"] = s["at"].clone();
            s["segment_id"] = s["script_id"].clone();
        }
    }
    d["rev"] = (d["rev"].as_u64().unwrap() + 1).into();
    std::fs::write(&p, serde_json::to_string_pretty(&d).unwrap()).unwrap();
}

fn at(min: i64) -> String {
    (chrono::DateTime::parse_from_rfc3339("2027-01-11T08:00:00Z").unwrap()
        + chrono::Duration::minutes(min))
    .with_timezone(&chrono::Utc)
    .format("%Y-%m-%dT%H:%M:00Z")
    .to_string()
}

/// Start the program at 09:00 and run the morning until `until_min` after 09:00, plan every
/// 5 minutes.
fn morning(h: &Path, until_min: i64) {
    ok(&mut rw(
        h,
        &["program", "start", "Cast workday", "--now", &at(0)],
    ));
    for m in (0..=until_min).step_by(5) {
        let now = at(m);
        air(h, &now);
        ok(&mut rw(
            h,
            &["plan", "--no-llm", "--no-refresh", "--now", &now],
        ));
    }
}

fn validate(dirs: &[PathBuf]) {
    let mut c = Command::new("python3");
    c.arg(format!("{ROOT}/contracts/validate.py"));
    for d in dirs {
        c.arg(d);
    }
    match c.output() {
        Ok(o) => assert!(
            o.status.success(),
            "validate.py: {}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(e) => eprintln!("validate.py not run: {e}"),
    }
}

const SIGN_ON: &str = "20270111-0900-routine-sign_on";
const N0915: &str = "20270111-0915-news";
const N0945: &str = "20270111-0945-news";
const T1000: &str = "20270111-1000-routine-time_check";
const N1045: &str = "20270111-1045-news";
const T1100: &str = "20270111-1100-routine-time_check";
const N1215: &str = "20270111-1215-news";

fn lines_ok(sc: &Value, lead: &str, co: &str) {
    let lines = sc["lines"].as_array().expect("lines");
    assert!((2..=4).contains(&lines.len()), "{sc}");
    for (i, l) in lines.iter().enumerate() {
        assert_eq!(l["speaker"], if i % 2 == 0 { lead } else { co }, "{sc}");
        assert!(l["voice"].is_string());
    }
    let joined: Vec<&str> = lines.iter().map(|l| l["text"].as_str().unwrap()).collect();
    assert_eq!(sc["text"], joined.join("\n\n"));
    assert_eq!(sc["speaker"], lead);
}

#[test]
fn a_morning_alternates_hands_off_and_takes() {
    let h = home("morning", true);
    morning(&h, 210);
    let d = day(&h);
    let who = |id: &str| slot(&d, id)["speaker"].as_str().unwrap_or("-").to_string();
    // Alternation in the Morning show, from Hanzō (the sign-on duet's lead).
    assert_eq!(
        [SIGN_ON, N0915, N0945, T1000, N1045, T1100].map(who),
        ["kenta", "kaede", "kenta", "kaede", "kaede", "kenta"],
        "10:15 is Hanzō between them"
    );
    assert_eq!(who("20270111-1015-news"), "kenta");
    // The sign-on is a duet: Hanzō leads, Gogo answers (feminine in Russian).
    let s = slot(&d, SIGN_ON);
    assert_eq!(s["cohost"], "kaede");
    let sc = script_of(&h, &s);
    lines_ok(&sc, "kenta", "kaede");
    assert!(
        sc["lines"][1]["text"].as_str().unwrap().contains("Я рада"),
        "{sc}"
    );
    assert_eq!(sc["lines"][1]["voice"], "G");
    // Hand-offs: 09:45 Hanzō -> 10:00 Gogo (15 min, the time check always airs).
    assert_eq!(slot(&d, N0945)["handoff_to"], T1000);
    let t = script_of(&h, &slot(&d, N0945))["text"]
        .as_str()
        .unwrap()
        .to_string();
    let body = t.split("\n\n").next().unwrap();
    assert!(
        // The 10:00 slot id draws the playful honorific (cast::address).
        body.ends_with("And now, over to Gogo-san with the time!"),
        "{t}"
    );
    // ... and only with the sentence; never across lunch (12:15 -> 13:45), never from the
    // meeting reminder, never to the same speaker.
    for s in d["slots"].as_array().unwrap() {
        let Some(sid) = s["script_id"].as_str() else {
            continue;
        };
        let sc: Value = serde_json::from_str(
            &std::fs::read_to_string(h.join(format!("scripts/{sid}.script.json"))).unwrap(),
        )
        .unwrap();
        let text = sc["text"].as_str().unwrap();
        assert_eq!(sc["speaker"], s["speaker"], "{sid}");
        match s["handoff_to"].as_str() {
            Some(b) => {
                let to = slot(&d, b);
                assert_ne!(to["speaker"], s["speaker"], "{sid}");
                assert!(text.contains("over to "), "{sid}: {text}");
                let gap = chrono::DateTime::parse_from_rfc3339(to["at"].as_str().unwrap()).unwrap()
                    - chrono::DateTime::parse_from_rfc3339(s["at"].as_str().unwrap()).unwrap();
                assert!(gap <= chrono::Duration::minutes(20) && gap > chrono::Duration::zero());
                assert_ne!(s["routine"], "meeting_before");
            }
            None => assert!(!text.contains("over to "), "{sid}: {text}"),
        }
    }
    assert!(slot(&d, N1215)["handoff_to"].is_null());
    assert!(slot(&d, "20270111-1125-reminder-8b6b5cb8")["handoff_to"].is_null());
    // The take: 10:45 Gogo passed to 11:00 Hanzō before it was written.
    let t = script_of(&h, &slot(&d, T1100))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(t.starts_with("Thank you, Gogo! Hattori Hanzo here."), "{t}");
    // 10:00 was written before 09:45 passed to it: no take.
    let t = script_of(&h, &slot(&d, T1000))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!t.contains("Thank you"), "{t}");
    // At most 2 hand-offs per clock hour.
    let mut per_hour = std::collections::BTreeMap::<String, usize>::new();
    for s in d["slots"].as_array().unwrap() {
        if s["handoff_to"].is_string() {
            *per_hour
                .entry(s["id"].as_str().unwrap()[..11].to_string())
                .or_default() += 1;
        }
    }
    assert!(per_hour.values().all(|n| *n <= 2), "{per_hour:?}");
    assert!(!per_hour.is_empty());
    validate(&[h.join("state"), h.join("scripts")]);
}

#[test]
fn by_daypart_gives_every_slot_of_the_day_a_speaker() {
    let h = home("by-daypart", true);
    ok(&mut rw(
        &h,
        &["program", "start", "Cast workday", "--now", &at(0)],
    ));
    ok(&mut rw(
        &h,
        &[
            "plan",
            "--no-llm",
            "--no-refresh",
            "--ahead",
            "1",
            "--now",
            "2027-01-11T07:30:00Z",
        ],
    ));
    let d = day(&h);
    let p = &d["program"];
    assert_eq!(
        (p["hosts"].as_str(), p["host"].as_str()),
        (Some("by_daypart"), Some("kenta"))
    );
    assert_eq!(p["dayparts"][0]["hosts"], "alternate");
    assert_eq!(p["dayparts"][2]["host"], "kaede");
    for s in d["slots"].as_array().unwrap() {
        let id = s["id"].as_str().unwrap();
        let hhmm = &id[9..13];
        match s["state"].as_str().unwrap() {
            "skipped" => assert!(s["speaker"].is_null(), "{id}: held slots get nobody"),
            _ if ("1330".."1700").contains(&hhmm) => assert_eq!(s["speaker"], "kaede", "{id}"),
            _ => assert!(s["speaker"].is_string(), "{id}"),
        }
    }
    assert_eq!(slot(&d, "20270111-1730-retro")["cohost"], "kaede");
    assert_eq!(slot(&d, "20270111-1730-retro")["speaker"], "kenta");
    assert_eq!(
        slot(&d, "20270111-1800-routine-sign_off")["speaker"],
        "kenta"
    );
    assert_eq!(
        slot(&d, "20270111-1700-routine-time_check")["speaker"],
        "kenta"
    );
    assert_eq!(slot(&d, "20270111-1715-news")["speaker"], "kaede");
    // The rundown shows them.
    let out = ok(&mut rw(
        &h,
        &["program", "rundown", "--date", DATE, "--now", &at(0)],
    ));
    let r = String::from_utf8_lossy(&out.stdout);
    assert!(r.contains("retro (end of day)   Han+Gog"), "{r}");
    validate(&[h.join("state")]);
}

#[test]
fn cast_off_writes_no_cast_fields() {
    let h = home("off", false);
    morning(&h, 30);
    for dir in ["state", "scripts"] {
        for e in std::fs::read_dir(h.join(dir)).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "json") {
                let t = std::fs::read_to_string(&p).unwrap();
                for k in [
                    "\"speaker\"",
                    "\"cohost\"",
                    "\"lines\"",
                    "\"handoff_to\"",
                    "\"hosts\"",
                ] {
                    assert!(!t.contains(k), "{}: {k}", p.display());
                }
            }
        }
    }
}

/// A stub claude: the replies in order (the last repeats), each call's args logged.
fn stub_claude(h: &Path, replies: &[&str]) -> PathBuf {
    let dir = h.join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    for (i, r) in replies.iter().enumerate() {
        let env = serde_json::json!({"type": "result", "is_error": false, "result": r});
        std::fs::write(dir.join(format!("reply-{i}.json")), env.to_string()).unwrap();
    }
    let last = replies.len() - 1;
    let p = dir.join("claude");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\nd='{d}'\nn=$(cat \"$d/n\" 2>/dev/null || echo 0)\necho $((n+1)) >\"$d/n\"\n\
             {{ echo '=== call'; for a in \"$@\"; do printf '%s\\n' \"$a\"; done; }} >>\"$d/log\"\n\
             [ \"$n\" -gt {last} ] && n={last}\ncat \"$d/reply-$n.json\"\n",
            d = dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    p
}

fn sign_on_with(name: &str, replies: &[&str]) -> (PathBuf, Value, String) {
    let h = home(name, true);
    ok(&mut rw(
        &h,
        &["program", "start", "Cast workday", "--now", &at(0)],
    ));
    let claude = stub_claude(&h, replies);
    ok(rw(
        &h,
        &[
            "plan",
            "--no-refresh",
            "--slot",
            SIGN_ON,
            "--now",
            "2027-01-11T07:55:00Z",
        ],
    )
    .env("RADIO_WRITER_CLAUDE", &claude)
    .env("RADIO_WRITER_BACKEND", "claude"));
    let sc = script_of(&h, &slot(&day(&h), SIGN_ON));
    let log = std::fs::read_to_string(h.join("bin/log")).unwrap_or_default();
    (h, sc, log)
}

const GOOD_LINES: &str = r#"{"lines": [
 {"speaker": "kenta", "text": "Good morning, Samurai Radio! Hattori Hanzo here, and the Cast workday is on the air!"},
 {"speaker": "kaede", "text": "And Gogo Yubari beside him. One meeting today, Hanzo: Standup at half past eleven."},
 {"speaker": "kenta", "text": "Standup at half past eleven, folks! Now, music!"}], "title": "Hanzo and Gogo open the day"}"#;

#[test]
fn duet_lines_from_claude() {
    let (h, sc, log) = sign_on_with("duet-claude", &[GOOD_LINES]);
    assert_eq!(sc["origin"], "claude");
    lines_ok(&sc, "kenta", "kaede");
    assert_eq!(sc["lines"].as_array().unwrap().len(), 3);
    assert_eq!(log.matches("=== call").count(), 1);
    assert!(log.contains("You are writing for HATTORI HANZO"), "{log}");
    assert!(log.contains("TWO-VOICE jingle"), "{log}");
    assert!(log.contains("RUNDOWN (local times):"), "{log}");
    assert!(
        log.contains("{\"lines\": [{\"speaker\": \"<speaker id>\""),
        "system prompt: {log}"
    );
    validate(&[h.join("scripts")]);
}

#[test]
fn bad_duet_json_retries_once_then_the_template() {
    let one_line =
        r#"{"lines": [{"speaker": "kenta", "text": "Only me today, folks."}], "title": "Solo"}"#;
    let (_, sc, log) = sign_on_with("duet-retry", &[one_line, GOOD_LINES]);
    assert_eq!(sc["origin"], "claude");
    assert_eq!(log.matches("=== call").count(), 2);
    lines_ok(&sc, "kenta", "kaede");
    let wrong_lead = r#"{"lines": [{"speaker": "kaede", "text": "Me first, Hanzo."}, {"speaker": "kenta", "text": "Fine by me."}]}"#;
    let (h, sc, log) = sign_on_with("duet-template", &[wrong_lead, "not json at all"]);
    assert_eq!(log.matches("=== call").count(), 2);
    assert_eq!(sc["origin"], "template");
    lines_ok(&sc, "kenta", "kaede");
    assert_eq!(sc["lines"].as_array().unwrap().len(), 2);
    let note = sc["sources"].to_string();
    assert!(note.contains("duet"), "{note}");
    validate(&[h.join("scripts")]);
}

/// A model that leaves the hand-off out gets the template's sentence; the prompt is in the
/// speaker's persona with the rundown.
#[test]
fn claude_words_keep_the_handoff_and_persona() {
    let h = home("claude-handoff", true);
    morning(&h, 20);
    let reply = r#"{"text": "Hot off the wire, folks: the sansara build is green again!", "title": "Green again"}"#;
    let claude = stub_claude(&h, &[reply]);
    let now = at(25);
    air(&h, &now);
    ok(rw(&h, &["plan", "--no-refresh", "--now", &now])
        .env("RADIO_WRITER_CLAUDE", &claude)
        .env("RADIO_WRITER_BACKEND", "claude"));
    let d = day(&h);
    let s = slot(&d, N0945);
    assert_eq!(s["handoff_to"], T1000);
    let sc = script_of(&h, &s);
    assert_eq!(sc["origin"], "claude");
    let t = sc["text"].as_str().unwrap();
    assert!(
        t.starts_with("Hot off the wire, folks: the sansara build is green again!"),
        "{t}"
    );
    assert!(
        t.split("\n\n")
            .next()
            .unwrap()
            .ends_with("over to Gogo-san with the time!"),
        "{t}"
    );
    let log = std::fs::read_to_string(h.join("bin/log")).unwrap();
    assert!(
        log.contains("You are writing for HATTORI HANZO, a male"),
        "{log}"
    );
    assert!(
        log.contains("HAND-OFF OUT: allowed: the next talk is Gogo Yubari in 15 min."),
        "{log}"
    );
    // The prompt spells every name plain (the screen keeps "Hanzō").
    assert!(!log.contains('ō'), "{log}");
}

#[test]
fn keep_text_swaps_only_the_speaker() {
    let h = home("keep-text", true);
    morning(&h, 10);
    let p = h.join(format!("state/slots-{DATE}.json"));
    let mut d = day(&h);
    let old = script_of(&h, &slot(&d, SIGN_ON));
    for s in d["slots"].as_array_mut().unwrap() {
        if s["id"] == SIGN_ON {
            s["speaker"] = "kaede".into();
            s["cohost"] = "kenta".into();
            s["speaker_pinned"] = true.into();
            s["locked"] = true.into();
        }
    }
    std::fs::write(&p, serde_json::to_string_pretty(&d).unwrap()).unwrap();
    ok(&mut rw(
        &h,
        &[
            "plan",
            "--no-llm",
            "--no-refresh",
            "--slot",
            SIGN_ON,
            "--regenerate",
            "--keep-text",
            "--now",
            &at(12),
        ],
    ));
    let d = day(&h);
    let s = slot(&d, SIGN_ON);
    assert_eq!(
        (s["speaker"].as_str(), s["locked"].as_bool()),
        (Some("kaede"), Some(true))
    );
    let new = script_of(&h, &s);
    assert_eq!(new["text"], old["text"]);
    assert_eq!(new["replaces"], old["id"]);
    lines_ok(&new, "kaede", "kenta");
    assert_eq!(new["lines"][0]["text"], old["lines"][0]["text"]);
    assert_eq!(new["lines"][0]["voice"], "G");
    validate(&[h.join("state"), h.join("scripts")]);
}

/// `--keep-text` on a hand-off source now read by the hand-off's target speaker: the slot
/// drops `handoff_to` (no hand-off to oneself), so the day file stays valid.
#[test]
fn keep_text_drops_a_handoff_to_the_same_speaker() {
    let h = home("keep-text-handoff", true);
    morning(&h, 25);
    let p = h.join(format!("state/slots-{DATE}.json"));
    let mut d = day(&h);
    assert_eq!(slot(&d, N0945)["handoff_to"], T1000);
    assert_eq!(slot(&d, T1000)["speaker"], "kaede");
    let old = script_of(&h, &slot(&d, N0945));
    for s in d["slots"].as_array_mut().unwrap() {
        if s["id"] == N0945 {
            s["speaker"] = "kaede".into();
            s["speaker_pinned"] = true.into();
            s["locked"] = true.into();
        }
    }
    d["rev"] = (d["rev"].as_u64().unwrap() + 1).into();
    std::fs::write(&p, serde_json::to_string_pretty(&d).unwrap()).unwrap();
    let out = ok(&mut rw(
        &h,
        &[
            "plan",
            "--no-llm",
            "--no-refresh",
            "--slot",
            N0945,
            "--regenerate",
            "--keep-text",
            "--now",
            &at(26),
        ],
    ));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("hand-off to 20270111-1000-routine-time_check dropped"),
        "{err}"
    );
    let d = day(&h);
    let s = slot(&d, N0945);
    assert_eq!(s["speaker"], "kaede");
    assert!(s["handoff_to"].is_null(), "{s}");
    let new = script_of(&h, &s);
    assert_eq!(new["text"], old["text"]);
    assert_eq!(new["speaker"], "kaede");
    validate(&[h.join("state"), h.join("scripts")]);
}

/// A roundup with 3+ stories is a duet; the next news (2 stories) is single-voice again.
#[test]
fn a_roundup_of_three_stories_is_a_duet() {
    let h = home("roundup", true);
    let cfg = std::fs::read_to_string(h.join("config.toml")).unwrap();
    let cfg = &cfg[..cfg.find("[[program]]").unwrap()];
    std::fs::write(
        h.join("config.toml"),
        format!("{cfg}[[program]]\nname = \"Roundups\"\npreset = \"focus-2h\"\nnews_style = \"roundup\"\nhosts = \"alternate\"\n"),
    )
    .unwrap();
    ok(&mut rw(
        &h,
        &[
            "program",
            "start",
            "Roundups",
            "--now",
            "2027-01-11T10:00:00Z",
        ],
    ));
    ok(&mut rw(
        &h,
        &[
            "plan",
            "--no-llm",
            "--no-refresh",
            "--now",
            "2027-01-11T10:10:00Z",
        ],
    ));
    let d = day(&h);
    let r = slot(&d, "20270111-1115-news");
    assert!(r["source_ids"].as_array().unwrap().len() >= 3);
    assert_eq!(
        (r["speaker"].as_str(), r["cohost"].as_str()),
        (Some("kaede"), Some("kenta"))
    );
    let sc = script_of(&h, &r);
    lines_ok(&sc, "kaede", "kenta");
    let n = slot(&d, "20270111-1145-news");
    assert!(n["cohost"].is_null());
    assert!(script_of(&h, &n)["lines"].is_null());
    validate(&[h.join("state"), h.join("scripts")]);
}

/// One speaker: everything is theirs, no duets, no hand-offs.
#[test]
fn one_speaker_no_duets_no_handoffs() {
    let h = home("solo", true);
    let cfg = std::fs::read_to_string(h.join("config.toml")).unwrap();
    let head = &cfg[..cfg.find("[station]").unwrap()];
    let prog = &cfg[cfg.find("[[program]]").unwrap()..];
    let prog = prog.replace("host = \"kaede\"", "host = \"kenta\"");
    std::fs::write(
        h.join("config.toml"),
        format!("{head}[[station.speakers]]\nid = \"kenta\"\nname = \"Hattori Hanzō\"\nvoice = \"C\"\ngender = \"male\"\n\n{prog}"),
    )
    .unwrap();
    morning(&h, 60);
    let d = day(&h);
    for s in d["slots"].as_array().unwrap() {
        assert!(s["cohost"].is_null() && s["handoff_to"].is_null(), "{s}");
        if s["state"] != "skipped" {
            assert_eq!(s["speaker"], "kenta", "{s}");
        }
    }
    let sc = script_of(&h, &slot(&d, SIGN_ON));
    assert!(sc["lines"].is_null());
    assert!(
        sc["text"].as_str().unwrap().contains("рад вас слышать"),
        "{sc}"
    );
    validate(&[h.join("state"), h.join("scripts")]);
}

/// Scripts written outside `plan` (the intro, the desk, the watch) get the speaker the rundown
/// gives their time.
#[test]
fn every_spool_script_gets_a_speaker() {
    let h = home("intro", true);
    morning(&h, 15);
    let out = ok(&mut rw(
        &h,
        &[
            "intro",
            "--offline",
            "--out-dir",
            h.join("scripts").to_str().unwrap(),
        ],
    ));
    let p = String::from_utf8_lossy(&out.stdout)
        .lines()
        .last()
        .unwrap()
        .trim()
        .to_string();
    let sc: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert!(
        matches!(sc["speaker"].as_str(), Some("kenta" | "kaede")),
        "{sc}"
    );
    // The voice is the one the home's cast (the contracts fixture) gives that speaker.
    let st = Station::parse(&std::fs::read_to_string(h.join("config.toml")).unwrap()).unwrap();
    let who = st
        .speakers
        .iter()
        .find(|s| sc["speaker"] == s.id.as_str())
        .unwrap();
    assert_eq!(sc["voice"], who.voice.as_str(), "{sc}");
    // Elsewhere than a spool's scripts/ (a test dir): written as before.
    let other = h.join("elsewhere");
    let out = ok(&mut rw(
        &h,
        &["intro", "--offline", "--out-dir", other.to_str().unwrap()],
    ));
    let p = String::from_utf8_lossy(&out.stdout)
        .lines()
        .last()
        .unwrap()
        .trim()
        .to_string();
    assert!(!std::fs::read_to_string(&p).unwrap().contains("\"speaker\""));
    validate(&[h.join("scripts")]);
}

/// Every new slot and program field survives a read-modify-write by this writer.
#[test]
fn the_fixture_day_file_survives_a_rewrite() {
    let t = fixture("pending/state/slots-2027-01-11.json");
    let mut before: Value = serde_json::from_str(&t).unwrap();
    // An empty `blocks` is left out on write (as before the cast).
    before.as_object_mut().unwrap().remove("blocks");
    let d: DayFile = serde_json::from_str(&t).unwrap();
    let after: Value = serde_json::from_str(&d.to_json()).unwrap();
    assert_eq!(before, after);
}

// ---------------------------------------------------------------- goldens

fn golden(name: &str, got: &str) {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/cast")
        .join(format!("{name}.txt"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{}: {e} (UPDATE_GOLDEN=1 writes it)", p.display()));
    assert_eq!(
        got, want,
        "golden {name} differs (UPDATE_GOLDEN=1 rewrites it)"
    );
}

#[test]
fn persona_blocks_golden() {
    let st = Station::default();
    for sp in &st.speakers {
        golden(
            &format!("persona-{}", sp.id),
            &cast::persona(&st, sp, &[Lang::Ru, Lang::Es]),
        );
    }
}

/// The template phrases of each speaker in each team language: both genders.
#[test]
fn gendered_phrases_golden() {
    let st = Station::default();
    for sp in &st.speakers {
        let co = st.next_after(&sp.id);
        for l in [Lang::Ru, Lang::Es] {
            let got = format!(
                "hello: {}\nglad: {}\nabout the co-host: {}\nco-host ready: {}\nhand-off to the co-host: {}\ntake from the co-host: {}\n",
                cast::hello(l, sp),
                cast::glad(l, sp.gender),
                cast::colleague(l, co),
                cast::colleague_ready(l, co),
                cast::handoff_in(l, co),
                cast::take_in(l, co),
            );
            golden(&format!("phrases-{}-{}", sp.id, l.code()), &got);
        }
    }
}

/// The rundown block of the fixture's 10:00 time check (design 4.3).
#[test]
fn rundown_block_golden() {
    let st = Station::default();
    let mut d: DayFile =
        serde_json::from_str(&fixture("pending/state/slots-2027-01-11.json")).unwrap();
    let id = "20270111-1000-routine-time_check";
    d.slot_mut(id).unwrap().state = "writing".into();
    let s = d.slot(id).unwrap().clone();
    let tz = chrono::FixedOffset::east_opt(3600).unwrap();
    let hour = |t| radio_writer::slots::rundown::hour_of(&tz, t);
    let t = speakers::turn(&d, &st, &s, &hour).unwrap();
    golden("rundown-1000", &speakers::context(&d, &st, &s, &t, &tz));
}

/// The rundown block of the fixture's 10:15 news when 10:45 is Gogo's planned news, 30 min
/// away (no hand-off: too far): the NEXT READER line (design 6.1a).
#[test]
fn rundown_next_reader_golden() {
    let st = Station::default();
    let mut d: DayFile =
        serde_json::from_str(&fixture("pending/state/slots-2027-01-11.json")).unwrap();
    let id = "20270111-1015-news";
    d.slot_mut(id).unwrap().state = "writing".into();
    {
        let b = d.slot_mut("20270111-1045-news").unwrap();
        b.speaker = Some("kaede".into());
        b.source_ids = vec!["gh:HealthSamurai/codegen:pr:640".into()];
    }
    let s = d.slot(id).unwrap().clone();
    let tz = chrono::FixedOffset::east_opt(3600).unwrap();
    let hour = |t| radio_writer::slots::rundown::hour_of(&tz, t);
    let t = speakers::turn(&d, &st, &s, &hour).unwrap();
    let got = speakers::context(&d, &st, &s, &t, &tz);
    assert!(got.contains("NEXT READER: The news at 10:45"), "{got}");
    golden("rundown-1015-next-reader", &got);
}

/// hosts = random through the binary: a template day of a random program without clock news
/// (hourly time checks: never soon enough for a hand-off); the day file says random, and a
/// template that names the next reader names the other host, never with a hand-off.
#[test]
fn a_random_day_names_the_next_reader() {
    let h = home("random", true);
    let cfg = std::fs::read_to_string(h.join("config.toml")).unwrap();
    std::fs::write(
        h.join("config.toml"),
        format!(
            "{cfg}\n[[program]]\nname = \"Lucky day\"\npreset = \"long-6h\"\nlength = \"8h\"\nhosts = \"random\"\n\
             news_at = []\nweather_every = 0\ntease_at = []\n"
        ),
    )
    .unwrap();
    ok(&mut rw(
        &h,
        &["program", "start", "Lucky day", "--now", &at(0)],
    ));
    for m in (0..=540).step_by(5) {
        let now = at(m);
        air(&h, &now);
        ok(&mut rw(
            &h,
            &["plan", "--no-llm", "--no-refresh", "--now", &now],
        ));
    }
    let d = day(&h);
    assert_eq!(d["program"]["hosts"], "random");
    let mut named = 0;
    for s in d["slots"].as_array().unwrap() {
        let Some(sid) = s["script_id"].as_str() else {
            continue;
        };
        let sc: Value = serde_json::from_str(
            &std::fs::read_to_string(h.join(format!("scripts/{sid}.script.json"))).unwrap(),
        )
        .unwrap();
        let text = sc["text"].as_str().unwrap();
        if let Some(i) = text.find("My colleague ") {
            named += 1;
            eprintln!("{sid}: {}", &text[i..]);
            assert!(s["handoff_to"].is_null(), "{sid}: {text}");
            let me = if s["speaker"] == "kenta" {
                "Hanzo"
            } else {
                "Gogo"
            };
            assert!(
                !text[i..].starts_with(&format!("My colleague {me}")),
                "{sid}: {text}"
            );
        }
    }
    assert!(named > 0, "no template named the next reader");
    validate(&[h.join("state"), h.join("scripts")]);
}
