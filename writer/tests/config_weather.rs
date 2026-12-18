//! T3b: one config.toml, live (writer part), and the weather in the repos. Offline: never calls
//! claude, gh or the network; homes are throwaway dirs under target/test-t3b.

use radio_writer::cfgfile::{self, ConfigWatch, RepoEntry};
use radio_writer::settings::WatchSettings;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_radio-writer");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-t3b")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn data(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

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

fn git(dir: &Path, when: &str, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Alice Anders")
        .env("GIT_AUTHOR_EMAIL", "a@example.invalid")
        .env("GIT_COMMITTER_NAME", "Alice Anders")
        .env("GIT_COMMITTER_EMAIL", "a@example.invalid")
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

fn commit(dir: &Path, when: &str, file: &str, msg: &str) {
    std::fs::write(dir.join(file), msg).unwrap();
    git(dir, when, &["add", file]);
    git(dir, when, &["commit", "-q", "-m", msg]);
}

fn init(r: &Path, when: &str, origin: Option<&str>) {
    std::fs::create_dir_all(r).unwrap();
    git(r, when, &["init", "-q", "-b", "main"]);
    git(r, when, &["config", "commit.gpgsign", "false"]);
    if let Some(o) = origin {
        git(r, when, &["remote", "add", "origin", o]);
    }
}

// ---------------------------------------------------------------- migration

/// An old-style home: writer.toml (the T1 wizard), config/writer.toml (the TUI), and the other
/// tracks' config/<track>.toml.
fn old_home(name: &str) -> (PathBuf, PathBuf) {
    let home = dir(name);
    let clone = home.join("src/hyper-fhir-studio");
    init(
        &clone,
        "2026-12-18T10:00:00Z",
        Some("git@github.com:HealthSamurai/hyper-fhir-studio.git"),
    );
    let lone = home.join("src/scratch");
    init(&lone, "2026-12-18T10:00:00Z", None);
    std::fs::copy(data("tests/data/writer.toml"), home.join("writer.toml")).unwrap();
    std::fs::create_dir_all(home.join("config")).unwrap();
    std::fs::write(
        home.join("config/writer.toml"),
        format!(
            "repos = \"{}, {}\"\nmax_per_hour = 4\nuse_claude = true\nlanguages = \"es\"\nphrase_chance = \"lots\"\n",
            clone.display(),
            lone.display()
        ),
    )
    .unwrap();
    std::fs::write(
        home.join("config/player.toml"),
        "hiss = 0.55\nduck_level = 20\n",
    )
    .unwrap();
    std::fs::write(home.join("config/voice.toml"), "speed = 1.1\n").unwrap();
    (home, clone)
}

#[test]
fn migration_from_the_old_files_is_self_documented() {
    let (home, clone) = old_home("migrate");
    let out = run(&home, &["config"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("created"), "{stdout}");
    let text = std::fs::read_to_string(home.join("config.toml")).unwrap();
    eprintln!("{text}");
    assert!(text.starts_with("# Samurai Radio settings: one table per program."));

    // Every [writer] setting is listed, under its own comment; changed ones live, the rest as
    // commented-out defaults. A bad old value (phrase_chance = "lots") is not carried over.
    let d: Value = serde_json::from_slice(&run(&home, &["settings", "--schema"]).stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    for s in d["settings"].as_array().unwrap() {
        let k = s["key"].as_str().unwrap();
        // CAL: `calendar.<name>` keys are listed in their [writer.calendar] table.
        let (from, k) = match k.rsplit_once('.') {
            Some((_, n)) => (
                lines
                    .iter()
                    .position(|l| *l == "[writer.calendar]")
                    .expect("[writer.calendar]"),
                n,
            ),
            None => (0, k),
        };
        let i = from
            + lines[from..]
                .iter()
                .position(|l| {
                    l.starts_with(&format!("{k} = ")) || l.starts_with(&format!("# {k} = "))
                })
                .unwrap_or_else(|| panic!("{k} missing"));
        let c = lines[i - 1];
        assert!(
            c.starts_with(&format!("# {}: ", s["label"].as_str().unwrap()))
                && c.contains("default "),
            "{k}: comment {c:?}"
        );
        let live = matches!(k, "max_per_hour" | "languages");
        assert_eq!(lines[i].starts_with(k), live, "{k}: {}", lines[i]);
    }
    assert!(text.contains("max_per_hour = 4\n"));
    assert!(text.contains("languages = \"es\"\n"));
    assert!(text.contains("# phrase_chance = 0.25\n"));

    // github.repos + the old paths -> [[writer.repos]]; the clone whose origin is a listed repo
    // joins its entry, the other folder is its own entry.
    let (c, warnings) = cfgfile::parse(&text, &WatchSettings::default()).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(c.repos.len(), 8, "{:?}", c.repos);
    let studio = c
        .repos
        .iter()
        .find(|r| r.github.as_deref() == Some("HealthSamurai/hyper-fhir-studio"))
        .unwrap();
    assert_eq!(studio.paths, [clone.display().to_string()]);
    assert_eq!(c.repos[7].github, None);
    assert!(c.repos[7].paths[0].ends_with("src/scratch"));
    assert_eq!(c.settings.max_per_hour, 4);
    // The other tables of writer.toml are under [writer.sources].
    assert_eq!(c.sources.github.orgs, ["HealthSamurai"]);
    assert_eq!(c.sources.github.per_page, 30);
    assert!(c.sources.github.repos.is_empty(), "repos moved out");
    assert!(text.contains("[writer.sources.filters]"));
    // The other tracks' tables are copied as they were; their files stay (they own them).
    let t: toml::Table = text.parse().unwrap();
    assert_eq!(t["player"]["hiss"].as_float(), Some(0.55));
    assert_eq!(t["voice"]["speed"].as_float(), Some(1.1));
    assert!(home.join("config/player.toml").exists());
    assert!(home.join("config/voice.toml").exists());
    // The writer's old files are renamed.
    assert!(!home.join("writer.toml").exists());
    assert!(home.join("writer.toml.migrated").exists());
    assert!(home.join("config/writer.toml.migrated").exists());

    // A second start reads the file and changes nothing.
    let out = run(&home, &["config"]);
    assert!(!String::from_utf8_lossy(&out.stdout).contains("created"));
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        text
    );
}

#[test]
fn an_existing_config_toml_is_never_overwritten() {
    let home = dir("existing");
    let fixture =
        std::fs::read_to_string(data("../contracts/fixtures/config/config.toml")).unwrap();
    std::fs::write(home.join("config.toml"), &fixture).unwrap();
    std::fs::copy(data("tests/data/writer.toml"), home.join("writer.toml")).unwrap();
    let out = run(&home, &["config"]);
    assert!(out.status.success());
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        fixture
    );
    assert!(home.join("writer.toml").exists(), "old file left alone");
}

#[test]
fn a_file_without_writer_gets_the_writer_section_appended() {
    let (home, _) = old_home("complete");
    let player_made = "# made by the player\n[player]\nhiss = 0.4\n";
    std::fs::write(home.join("config.toml"), player_made).unwrap();
    assert!(cfgfile::ensure(&home).unwrap().is_some());
    let text = std::fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(text.starts_with(player_made), "{text}");
    let (c, _) = cfgfile::parse(&text, &WatchSettings::default()).unwrap();
    assert_eq!(c.settings.max_per_hour, 4);
    assert_eq!(c.repos.len(), 8);
    assert!(cfgfile::ensure(&home).unwrap().is_none(), "only once");
}

#[test]
fn concurrent_first_starts_create_the_file_once() {
    for round in 0..5 {
        let (home, _) = old_home(&format!("race-{round}"));
        let notes: Vec<Option<String>> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..8)
                .map(|_| s.spawn(|| cfgfile::ensure(&home).unwrap()))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(notes.iter().filter(|n| n.is_some()).count(), 1, "{notes:?}");
        let text = std::fs::read_to_string(home.join("config.toml")).unwrap();
        cfgfile::parse(&text, &WatchSettings::default()).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(&home)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}

#[test]
fn a_fresh_home_gets_a_file_of_commented_defaults() {
    let home = dir("fresh");
    assert!(cfgfile::ensure(&home).unwrap().is_some());
    let text = std::fs::read_to_string(home.join("config.toml")).unwrap();
    let (c, w) = cfgfile::parse(&text, &WatchSettings::default()).unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(c.settings, WatchSettings::default());
    assert!(c.repos.is_empty());
    assert!(text.contains("[player]\n") && text.contains("[voice]\n"));
    assert!(text.contains("# [[writer.repos]]\n# github = \"owner/name\""));
    // Every live key line (none here) or commented default sits under its comment.
    assert!(!text.lines().any(|l| l.starts_with("interval_seconds")));
    assert!(text.contains("# interval_seconds = 60\n"));
}

// ---------------------------------------------------------------- live reload

fn poll_until(
    cw: &mut ConfigWatch,
    limit: Duration,
) -> Option<(cfgfile::WriterConfig, String, Duration)> {
    let t = Instant::now();
    while t.elapsed() < limit {
        if let Some((c, n)) = cw.poll() {
            return Some((c, n, t.elapsed()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

#[test]
fn reload_within_a_second_in_place_or_renamed_and_bad_edits_keep_the_last_good_values() {
    let home = dir("reload");
    let p = home.join("config.toml");
    std::fs::write(&p, "[player]\nhiss = 0.5\n\n[writer]\nmax_per_hour = 5\n").unwrap();
    let mut cw = ConfigWatch::new(&home, WatchSettings::default());
    let (c, note) = cw.poll().unwrap();
    assert_eq!(c.settings.max_per_hour, 5);
    assert!(note.starts_with("config.toml: reloaded "), "{note}");
    assert!(cw.poll().is_none(), "no change, no reload");

    // An editor that writes in place (same size, even).
    std::fs::write(&p, "[player]\nhiss = 0.5\n\n[writer]\nmax_per_hour = 7\n").unwrap();
    let (c, _, took) = poll_until(&mut cw, Duration::from_secs(3)).expect("in-place edit seen");
    assert_eq!(c.settings.max_per_hour, 7);
    assert!(took <= Duration::from_millis(1300), "{took:?}");

    // An editor that saves a temp file and renames it over.
    std::fs::write(
        home.join("config.toml.swp"),
        "[writer]\nmax_per_hour = 9\nuse_claude = false\n",
    )
    .unwrap();
    std::fs::rename(home.join("config.toml.swp"), &p).unwrap();
    let (c, _, took) = poll_until(&mut cw, Duration::from_secs(3)).expect("rename seen");
    assert_eq!((c.settings.max_per_hour, c.settings.use_claude), (9, false));
    assert!(took <= Duration::from_millis(1300), "{took:?}");

    // A bad edit: reported, the last good values stay.
    for bad in [
        "[writer]\nmax_per_hour = \"many\"\n",
        "[writer]\nmax_per_hour = 9\nphrase_chance = 7\n",
        "[writer\nmax_per_hour = 1\n",
        "[writer]\n[[writer.repos]]\ngithub = \"not a repo\"\n",
    ] {
        std::fs::write(&p, bad).unwrap();
        let (c, note, _) = poll_until(&mut cw, Duration::from_secs(3)).expect("bad edit seen");
        assert_eq!(
            (c.settings.max_per_hour, c.settings.use_claude),
            (9, false),
            "{bad}"
        );
        assert!(note.contains("keeping the last good settings"), "{note}");
        assert!(cw.error.is_some());
    }
    // Fixed again: applied, error gone; an unknown key is only a warning.
    std::fs::write(&p, "[writer]\nmax_per_hour = 2\nfuture_key = 1\n").unwrap();
    let (c, note, _) = poll_until(&mut cw, Duration::from_secs(3)).unwrap();
    assert_eq!(c.settings.max_per_hour, 2);
    assert!(cw.error.is_none());
    assert!(
        note.contains("warning: writer.future_key: unknown key"),
        "{note}"
    );
}

// ---------------------------------------------------------------- wizard save

#[test]
fn wizard_save_changes_only_writer_sources_and_repos() {
    let home = dir("wizard");
    let fixture =
        std::fs::read_to_string(data("../contracts/fixtures/config/config.toml")).unwrap();
    std::fs::write(home.join("config.toml"), &fixture).unwrap();
    let before = cfgfile::load(&home).unwrap().cfg;

    // A local clone under the src dir whose origin is one of the chosen repos.
    let src = home.join("src");
    init(
        &src.join("codegen"),
        "2026-12-18T10:00:00Z",
        Some("https://github.com/atomic-ehr/codegen.git"),
    );
    init(
        &src.join("other"),
        "2026-12-18T10:00:00Z",
        Some("https://github.com/someone/else.git"),
    );
    let scanned = cfgfile::scan_clones(&src);
    assert_eq!(scanned.len(), 2, "{scanned:?}");
    let chosen = vec![
        "HealthSamurai/sansara".to_string(),
        "atomic-ehr/codegen".to_string(),
        "HealthSamurai/fhirtone".to_string(),
    ];
    let clones = radio_writer::setup::new_clones(&before.repos, &chosen, &scanned);
    assert_eq!(clones.len(), 1);
    assert_eq!(clones[0].1, "atomic-ehr/codegen");
    let entries = radio_writer::setup::plan_repos(&before.repos, &chosen, &clones);
    let mut sources = before.collectors();
    sources.github.orgs = vec!["HealthSamurai".into(), "atomic-ehr".into()];
    sources.blog.enabled = false;
    let n = cfgfile::save_sources(&home, &sources, &entries).unwrap();
    assert!(n >= 3, "{n}");
    let text = std::fs::read_to_string(home.join("config.toml")).unwrap();
    eprintln!("{text}");

    // [player] and [voice], with their comments, are byte for byte the same.
    let section = |t: &str, name: &str| -> String {
        let start = t.find(&format!("[{name}]")).unwrap();
        let rest = &t[start..];
        let end = rest[1..].find("\n[").map(|i| i + 1).unwrap_or(rest.len());
        rest[..end].to_string()
    };
    assert_eq!(section(&text, "player"), section(&fixture, "player"));
    assert_eq!(section(&text, "voice"), section(&fixture, "voice"));
    // Hand-written comments in [writer] survive.
    for c in [
        "# Team languages: comma separated ru, es;",
        "# The repos the news comes from, one entry each.",
        "paths = [\"~/src/sansara\", \"~/src/sansara-*\"]   # every local clone; globs allowed",
        "# Orgs to watch for brand-new repos (the repos above are listed separately).",
    ] {
        assert!(text.contains(c), "{c:?} lost:\n{text}");
    }
    let after = cfgfile::load(&home).unwrap().cfg;
    assert_eq!(after.settings, before.settings);
    assert_eq!(after.sources.github.orgs, ["HealthSamurai", "atomic-ehr"]);
    assert!(!after.sources.blog.enabled);
    let names: Vec<Option<&str>> = after.repos.iter().map(|r| r.github.as_deref()).collect();
    assert_eq!(
        names,
        [
            Some("HealthSamurai/sansara"),
            Some("atomic-ehr/codegen"),
            None,
            Some("HealthSamurai/fhirtone")
        ],
        "samurai-radio is not chosen: its clones stay for local news"
    );
    assert_eq!(after.repos[1].paths.len(), 1);
    assert!(after.repos[1].paths[0].ends_with("src/codegen"));
    // Saving the same again changes nothing.
    assert_eq!(cfgfile::save_sources(&home, &sources, &entries).unwrap(), 0);
}

// ---------------------------------------------------------------- repo weather

/// sansara: two clones (the second matched by a glob) with seven commits in the window, a merge
/// of PR #41 (GitHub also reports it merged: one story) and a revert. wtf: nothing since
/// yesterday.
fn weather_home() -> (PathBuf, PathBuf) {
    let root = dir("weather");
    let s = root.join("src/sansara");
    init(
        &s,
        "2026-12-18T09:00:00Z",
        Some("https://github.com/HealthSamurai/sansara.git"),
    );
    commit(&s, "2026-12-18T09:00:00Z", "README", "Initial skeleton");
    commit(
        &s,
        "2026-12-18T11:30:00Z",
        "a.rs",
        "sansara: fhir search paging",
    );
    commit(
        &s,
        "2026-12-18T11:45:00Z",
        "b.rs",
        "sansara: faster indexes",
    );
    git(
        &s,
        "2026-12-18T12:00:00Z",
        &["checkout", "-q", "-b", "feature"],
    );
    commit(&s, "2026-12-18T12:05:00Z", "c.rs", "feature: one");
    commit(&s, "2026-12-18T12:10:00Z", "d.rs", "feature: two");
    commit(&s, "2026-12-18T12:15:00Z", "e.rs", "feature: three");
    git(&s, "2026-12-18T13:00:00Z", &["checkout", "-q", "main"]);
    git(
        &s,
        "2026-12-18T13:00:00Z",
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge pull request #41 from hs/feature",
            "feature",
        ],
    );
    commit(&s, "2026-12-18T13:30:00Z", "f.rs", "sansara: risky cache");
    git(&s, "2026-12-18T14:00:00Z", &["revert", "--no-edit", "HEAD"]);
    // A second clone and a folder that is not a repo, both matched by the glob.
    let s2 = root.join("src/sansara-2");
    let out = Command::new("git")
        .args(["clone", "-q"])
        .arg(&s)
        .arg(&s2)
        .output()
        .unwrap();
    assert!(out.status.success());
    std::fs::create_dir_all(root.join("src/sansara-notes")).unwrap();
    let w = root.join("src/wtf");
    init(&w, "2026-12-17T10:00:00Z", None);
    commit(&w, "2026-12-17T10:00:00Z", "x", "wtf: yesterday");

    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let src = root.join("src");
    std::fs::write(
        home.join("config.toml"),
        format!(
            "[writer]\nweather_window_hours = 6\n\n[[writer.repos]]\ngithub = \"HealthSamurai/sansara\"\npaths = [\"{0}/sansara\", \"{0}/sansara-*\"]\n\n[[writer.repos]]\ngithub = \"atomic-ehr/codegen\"\n\n[[writer.repos]]\npaths = \"{0}/wtf\"\n",
            src.display()
        ),
    )
    .unwrap();
    (home, src)
}

#[test]
fn repo_weather_from_ci_fixtures_and_a_git_repo() {
    let (home, src) = weather_home();
    let e = RepoEntry {
        github: None,
        paths: vec![
            format!("{}/sansara", src.display()),
            format!("{}/sansara-*", src.display()),
        ],
    };
    assert_eq!(
        e.local_paths().len(),
        2,
        "two clones, the notes folder is not a repo"
    );

    let out_dir = dir("weather-out");
    let out = run(
        &home,
        &[
            "routine",
            "weather",
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--offline",
            "--now",
            "2026-12-18T17:00:00Z",
            "--weather-fixtures",
            data("tests/data/repo-weather").to_str().unwrap(),
        ],
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    eprintln!("{err}");
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(
        (&v["kind"], &v["routine"]),
        (&"routine".into(), &"weather".into())
    );
    assert_eq!(v["id"], "routine-weather-20261218-17");
    assert_eq!(v["priority"], 20);
    assert_eq!(
        v["text"],
        "And now the weather in the repos! A storm front over codegen: two red builds since eleven \
         o'clock. A front is moving in: six pull requests open. Sunny skies over sansara, eleven \
         green builds and a gentle breeze of commits. Pressure is rising with two merges. \
         Lightning on the horizon: one revert! Calm seas at the wtf harbour. That's the \
         weather in the repos on Samurai Radio. Back to the music!"
    );
    let src_titles: Vec<&str> = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        src_titles,
        [
            "codegen weather: sky: storm, 1 green builds, 2 red builds, still failing: CI, 0 commits, 6 pull requests open, 0 opened",
            "sansara weather: sky: sunny, 11 green builds, 0 red builds, 7 commits, 2 merged, 2 pull requests open, 1 opened, 1 reverts",
            "wtf weather: sky: calm, no CI reports, 0 commits",
            "words: template (offline)",
        ]
    );
    assert_eq!(v["sources"][2]["type"], "git");
    // A different window: two hours back. The codegen reds (12:10, 14:30) and the sansara
    // commits are out of it: codegen is calm now, sansara has three green builds and PR #42.
    let out = run(
        &home,
        &[
            "routine",
            "weather",
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--offline",
            "--now",
            "2026-12-18T17:00:00Z",
            "--window-hours",
            "2",
            "--weather-fixtures",
            data("tests/data/repo-weather").to_str().unwrap(),
        ],
    );
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let t = v["text"].as_str().unwrap();
    assert!(
        t.contains("Sunny skies over sansara, three green builds."),
        "{t}"
    );
    assert!(t.contains("rising with one merge"), "{t}"); // W-6: merges, not pull requests
    assert!(
        t.contains("Calm seas at the codegen and wtf harbours"),
        "{t}"
    );
}

#[test]
fn no_repos_and_no_git_repo_exits_3() {
    let home = dir("weather-none");
    let out = Command::new(BIN)
        .arg("--home")
        .arg(&home)
        .args(["routine", "weather", "--out-dir"])
        .arg(home.join("out"))
        .args(["--offline"])
        .current_dir(std::env::temp_dir())
        .env("RADIO_WRITER_CLAUDE", "/nonexistent/claude")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
