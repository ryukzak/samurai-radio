//! T3: jingle kinds. Every routine, weather from a recorded Open-Meteo reply, retro day/week on a
//! throwaway repo with fixed dates. Offline: never calls claude or the network. Outputs stay in
//! target/test-t3 and are checked with contracts/validate.py (here when jsonschema is installed,
//! always by `make test`).

use radio_writer::lang::{DayPart, Lang};
use radio_writer::news::Gen;
use radio_writer::routine;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-t3")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The CLI in UTC with an empty home (defaults) unless one is given.
fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .arg("--home")
        .arg(home)
        .args(args)
        .env("TZ", "UTC")
        .env("RADIO_WRITER_CLAUDE", "/nonexistent/claude")
        .output()
        .unwrap()
}

fn written(out: &Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()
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
    eprintln!("validate {}: {}", d.display(), text.trim());
}

#[test]
fn every_routine_is_kind_routine_with_its_name() {
    let out = dir("routine");
    let home = dir("routine-home");
    let o = out.to_str().unwrap();
    let evening = "2026-12-18T21:00:00Z";
    let common = [
        "--out-dir",
        o,
        "--offline",
        "--now",
        evening,
        "--languages",
        "ru,es",
    ];
    let mut seen = vec![];
    for (which, name) in [
        ("intro", "intro"),
        ("closing", "closing"),
        ("station-id", "station_id"),
        ("time-check", "time_check"),
    ] {
        let mut a = vec!["routine", which];
        a.extend(common);
        let v = written(&run(&home, &a));
        assert_eq!(v["kind"], "routine", "{which}");
        assert_eq!(v["routine"], name, "{which}");
        assert!(v.get("covers").is_none());
        seen.push((which, v));
    }
    let text = |w: &str| {
        seen.iter().find(|(x, _)| *x == w).unwrap().1["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // The intro keeps its id (the watch worker looks for it) and still airs first.
    let intro = &seen[0].1;
    assert_eq!(intro["id"], "station-intro");
    assert_eq!(intro["priority"], 100);
    assert!(text("intro").contains("Добрый вечер, друзья! ¡Buenas noches, amigos!"));
    // Evening closing: good night in all three languages.
    let c = text("closing");
    assert!(c.starts_with("Good night, ladies and gentlemen!"), "{c}");
    assert!(
        c.contains("Спокойной ночи, друзья! ¡Buenas noches, amigos!"),
        "{c}"
    );
    assert!(c.contains("signing off"), "{c}");
    assert_eq!(seen[1].1["id"], "routine-closing-20261218");
    assert_eq!(seen[1].1["priority"], 20);
    assert!(text("station-id").contains("Samurai Radio"));
    assert_eq!(seen[2].1["id"], "routine-station-id-20261218-2100");
    let t = text("time-check");
    assert!(t.starts_with("It's nine o'clock at Health Samurai"), "{t}");
    assert_eq!(seen[3].1["id"], "routine-time-check-20261218-2100");
    // `intro` is still a command of its own (the player's studio uses it).
    let v = written(&run(&home, &["intro", "--out-dir", o, "--offline"]));
    assert_eq!(
        (&v["kind"], &v["routine"]),
        (&"routine".into(), &"intro".into())
    );
    validate(&out);
}

#[test]
fn closing_says_good_night_only_in_the_evening() {
    let g = Gen {
        offline: true,
        languages: vec![Lang::Ru, Lang::Es],
        ..Default::default()
    };
    let now = chrono::Utc::now();
    let (s, _) = routine::closing_at(&g, now, DayPart::Afternoon);
    assert!(
        s.text
            .contains("Хорошего вечера, друзья! ¡Buenas tardes, amigos!"),
        "{}",
        s.text
    );
    assert!(!s.text.contains("Спокойной ночи"));
    let (s, _) = routine::closing_at(&g, now, DayPart::Evening);
    assert!(s.text.contains("Спокойной ночи, друзья!"));
    // English only: no Cyrillic, no Spanish.
    let en = Gen {
        offline: true,
        ..Default::default()
    };
    let (s, _) = routine::closing_at(&en, now, DayPart::Evening);
    assert!(s.text.is_ascii(), "{}", s.text);
}

#[test]
fn weather_needs_coordinates_and_reads_open_meteo() {
    let out = dir("weather");
    let home = dir("weather-home");
    let o = out.to_str().unwrap();
    let fx =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/weather/open-meteo-barcelona.json");
    let args = [
        "routine",
        "weather",
        "--out-dir",
        o,
        "--offline",
        "--now",
        "2026-12-18T14:30:00Z",
        "--weather-json",
        fx.to_str().unwrap(),
    ];
    // Not configured: exit 3, a clear message, nothing written.
    let r = run(&home, &args);
    assert_eq!(r.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&r.stderr).contains("weather is not configured"));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    // Half configured is still not configured.
    std::fs::create_dir_all(home.join("config")).unwrap();
    std::fs::write(
        home.join("config/writer.toml"),
        "weather_lat = \"41.39\"\nweather_lon = \"\"\n",
    )
    .unwrap();
    assert_eq!(run(&home, &args).status.code(), Some(3));
    // Configured: the recorded reply (13.1 C, code 2, high 13.3, low 10.3) becomes the report.
    std::fs::write(
        home.join("config/writer.toml"),
        "weather_city = \"Barcelona\"\nweather_lat = \"41.39\"\nweather_lon = 2.17\n",
    )
    .unwrap();
    let v = written(&run(&home, &args));
    assert_eq!(
        (&v["kind"], &v["routine"]),
        (&"routine".into(), &"weather".into())
    );
    assert_eq!(v["id"], "routine-weather-20261218-14");
    let t = v["text"].as_str().unwrap();
    for want in [
        "in Barcelona",
        "a few clouds",
        "13 degrees Celsius",
        "a high of 13 degrees",
        "a low of 10 degrees",
    ] {
        assert!(t.contains(want), "{want:?} in {t:?}");
    }
    let w = routine::parse_open_meteo(&std::fs::read_to_string(&fx).unwrap()).unwrap();
    assert_eq!((w.temp, w.code), (13.1, 2));
    assert!(routine::parse_open_meteo("{\"current\":{}}").is_err());
    validate(&out);
}

// ---------------------------------------------------------------- retro on a fixed-date repo

fn git(dir: &Path, who: &str, when: &str, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", who)
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", who)
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("GIT_AUTHOR_DATE", when)
        .env("GIT_COMMITTER_DATE", when)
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

fn commit(dir: &Path, who: &str, when: &str, file: &str, msg: &str) {
    std::fs::write(dir.join(file), msg).unwrap();
    git(dir, who, when, &["add", file]);
    git(dir, who, when, &["commit", "-q", "-m", msg]);
}

/// Monday: Alice starts. Tuesday/Wednesday: Bob's player track, merged. Friday 18 Dec: Carol's
/// voice track merged at 11:00, release v0.2.0 at 12:00, Alice and a bot commit on master,
/// and Dave commits at 18:00 (after the retro's --now 17:30, so never counted).
fn week_repo(root: &Path) -> PathBuf {
    let r = root.join("repo");
    std::fs::create_dir_all(&r).unwrap();
    let a = "Alice Anders";
    git(
        &r,
        a,
        "2026-12-14T10:00:00Z",
        &["init", "-q", "-b", "master"],
    );
    git(
        &r,
        a,
        "2026-12-14T10:00:00Z",
        &["config", "commit.gpgsign", "false"],
    );
    git(
        &r,
        a,
        "2026-12-14T10:00:00Z",
        &["config", "tag.gpgsign", "false"],
    );
    commit(&r, a, "2026-12-14T10:00:00Z", "README", "Initial skeleton");
    git(
        &r,
        a,
        "2026-12-15T09:00:00Z",
        &["checkout", "-q", "-b", "track/player"],
    );
    commit(
        &r,
        "Bob Brown",
        "2026-12-15T10:00:00Z",
        "p.rs",
        "player: mpv seek and volume",
    );
    commit(
        &r,
        "Bob Brown",
        "2026-12-15T11:00:00Z",
        "q.rs",
        "player: playlist panel",
    );
    git(&r, a, "2026-12-16T10:00:00Z", &["checkout", "-q", "master"]);
    git(
        &r,
        a,
        "2026-12-16T10:00:00Z",
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge track/player: seek and playlist",
            "track/player",
        ],
    );
    git(
        &r,
        a,
        "2026-12-18T08:00:00Z",
        &["checkout", "-q", "-b", "track/voice"],
    );
    commit(
        &r,
        "Carol Cruz",
        "2026-12-18T09:00:00Z",
        "v.rs",
        "voice: announcer voice on Metal",
    );
    commit(
        &r,
        "Carol Cruz",
        "2026-12-18T10:00:00Z",
        "w.rs",
        "voice: warmer microphone",
    );
    git(&r, a, "2026-12-18T11:00:00Z", &["checkout", "-q", "master"]);
    git(
        &r,
        a,
        "2026-12-18T11:00:00Z",
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge track/voice: announcer voice on Metal",
            "track/voice",
        ],
    );
    git(
        &r,
        a,
        "2026-12-18T12:00:00Z",
        &["tag", "-a", "v0.2.0", "-m", "Second on-air build"],
    );
    commit(
        &r,
        a,
        "2026-12-18T13:00:00Z",
        "c.json",
        "contracts: jingle kinds",
    );
    commit(
        &r,
        "dependabot[bot]",
        "2026-12-18T14:00:00Z",
        "deps",
        "Bump serde",
    );
    commit(
        &r,
        "Dave Dunn",
        "2026-12-18T18:00:00Z",
        "late.rs",
        "player: late night fix",
    );
    r
}

#[test]
fn retro_day_and_week_on_a_fixed_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = week_repo(tmp.path());
    let out = dir("retro");
    let home = dir("retro-home");
    let o = out.to_str().unwrap();
    let rp = repo.to_str().unwrap();
    let now = "2026-12-18T17:30:00Z";
    let base = |period: &'static str| {
        vec![
            "retro",
            "--period",
            period,
            "--repo",
            rp,
            "--now",
            now,
            "--out-dir",
            o,
            "--offline",
            "--languages",
            "ru,es",
            "--phrase-chance",
            "1",
        ]
    };
    let day = written(&run(&home, &base("day")));
    assert_eq!(day["kind"], "retro");
    assert_eq!(day["id"], "retro-day-20261218");
    assert_eq!(day["priority"], 30);
    assert_eq!(day["target_seconds"], 30.0);
    assert_eq!(day["covers"]["from"], "2026-12-18T00:00:00Z");
    assert_eq!(day["covers"]["to"], now);
    assert_eq!(day["covers"]["label"], "today");
    assert!(day.get("routine").is_none());
    let t = day["text"].as_str().unwrap();
    assert!(
        t.starts_with("And now, a look back at today on Samurai Radio!"),
        "{t}"
    );
    // Carol's two, Alice's one; the bot and Dave's 18:00 commit are left out.
    assert!(
        t.contains("one merge into the main line, one release, three commits"),
        "{t}"
    );
    assert!(
        t.contains("the voice track came in with announcer voice on Metal"),
        "{t}"
    );
    assert!(t.contains("version 0 point 2 point 0 was released"), "{t}");
    assert!(t.contains("Carol Cruz and Alice Anders"), "{t}");
    for bad in ["Dave", "late night", "dependabot", "Bob", "player"] {
        assert!(!t.contains(bad), "{bad:?} in {t:?}");
    }
    // Phrase chance 1: ends with a vetted team-language phrase on its own paragraph.
    let last = t.rsplit("\n\n").next().unwrap();
    assert!(
        Lang::Ru.phrases().contains(&last) || Lang::Es.phrases().contains(&last),
        "{t}"
    );
    // Created now, so it does not expire before it airs even for a past --now.
    let exp = chrono::DateTime::parse_from_rfc3339(day["expires_at"].as_str().unwrap()).unwrap();
    assert!(exp > chrono::Utc::now());

    let week = written(&run(&home, &base("week")));
    assert_eq!(week["id"], "retro-week-2026-w51");
    assert_eq!(week["covers"]["from"], "2026-12-14T00:00:00Z");
    assert_eq!(week["covers"]["label"], "this week");
    let t = week["text"].as_str().unwrap();
    assert!(t.starts_with("And now, a look back at this week"), "{t}");
    assert!(
        t.contains("two merges into the main line, one release, six commits"),
        "{t}"
    );
    assert!(t.contains("A fine week's work!"), "{t}");
    for who in ["Alice Anders", "Bob Brown", "Carol Cruz"] {
        assert!(t.contains(who), "{who} in {t}");
    }
    assert!(!t.contains("Dave"), "{t}");

    // A quiet day: still a retro, and it says so.
    let quiet = written(&run(
        &home,
        &[
            "retro",
            "--period",
            "day",
            "--repo",
            rp,
            "--now",
            "2026-12-17T17:30:00Z",
            "--out-dir",
            o,
            "--offline",
            "--languages",
            "",
        ],
    ));
    assert_eq!(quiet["id"], "retro-day-20261217");
    assert!(
        quiet["text"].as_str().unwrap().contains("A quiet day"),
        "{quiet}"
    );
    validate(&out);
}
