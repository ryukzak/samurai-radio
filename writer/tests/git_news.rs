//! T2a: local git history -> radio news scripts, on a throwaway repo built here. Offline only.

use chrono::{Duration, Utc};
use radio_writer::gitlog::{GitKind, Repo};
use radio_writer::news::{self, Gen, Origin};
use std::path::Path;
use std::process::Command;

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

/// master with a --no-ff merge of track/player, an unmerged track/voice in its own worktree,
/// one direct commit on master, and an annotated tag.
fn workshop(root: &Path) -> std::path::PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "master"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    git(&repo, &["config", "tag.gpgsign", "false"]);
    commit(&repo, "README", "Initial skeleton");
    git(&repo, &["checkout", "-q", "-b", "track/player"]);
    commit(&repo, "player.rs", "player: mpv seek and volume");
    commit(&repo, "playlist.rs", "player: playlist panel with resume");
    commit(&repo, "CHECKPOINT", "player: P2 checkpoint report");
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
    commit(&repo, "contracts", "contracts: add git source type");
    git(&repo, &["tag", "-a", "v0.1.0", "-m", "First on-air build"]);
    git(&repo, &["branch", "track/voice"]);
    let wt = root.join("wt-voice");
    git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "track/voice"],
    );
    commit(
        &wt,
        "voice.rs",
        "voice: announcer voice deadbeefcafe1234 on Metal",
    );
    // Uncommitted work must never reach the news.
    std::fs::write(wt.join("secret.txt"), "TOP SECRET draft").unwrap();
    repo
}

#[test]
fn finds_every_kind_of_event_and_ranks_the_merge_first() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let now = Utc::now() + Duration::minutes(1);
    let ev = Repo::open(&repo)
        .unwrap()
        .events(now - Duration::days(7), now)
        .unwrap();
    let kinds: Vec<GitKind> = ev.iter().map(|e| e.kind).collect();
    for k in [
        GitKind::Merge,
        GitKind::Tag,
        GitKind::NewBranch,
        GitKind::Worktree,
        GitKind::Commits,
    ] {
        assert!(kinds.contains(&k), "missing {k:?} in {kinds:?}");
    }
    assert_eq!(ev[0].kind, GitKind::Merge);
    assert_eq!(ev[0].subject, "track/player");
    assert_eq!(ev[0].count, 3);
    assert_eq!(ev[1].kind, GitKind::Tag);
    let voice: Vec<_> = ev.iter().filter(|e| e.subject == "track/voice").collect();
    assert!(voice.iter().any(|e| e.kind == GitKind::Worktree));
    assert!(
        voice
            .iter()
            .any(|e| e.kind == GitKind::Commits && e.count == 1)
    );
    assert!(
        ev.iter()
            .all(|e| e.details.iter().all(|d| !d.contains("SECRET")))
    );
    // Nothing in a window that ends before the repo existed.
    assert!(
        Repo::open(&repo)
            .unwrap()
            .events(now - Duration::days(30), now)
            .unwrap()
            .len()
            == ev.len()
    );
    let ids: std::collections::HashSet<_> = ev.iter().map(|e| e.id.clone()).collect();
    assert_eq!(ids.len(), ev.len(), "ids are unique");
}

#[test]
fn ids_are_stable_across_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let now = Utc::now() + Duration::minutes(1);
    let r = Repo::open(&repo).unwrap();
    let a: Vec<String> = r
        .events(now - Duration::days(7), now)
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .collect();
    let b: Vec<String> = r
        .events(now - Duration::days(7), now)
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(a, b);
}

#[test]
fn offline_scripts_are_speakable_and_valid() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let out = tmp.path().join("scripts");
    let g = Gen {
        offline: true,
        ..Default::default()
    };
    let now = Utc::now() + Duration::minutes(1);

    let (intro, o) = news::intro(&g, now);
    assert_eq!(o, Origin::Template);
    let ip = news::write_script(&out, &intro).unwrap();
    assert!(intro.text.contains("Samurai Radio"));

    let (_ev, made) = news::git_news(&g, &repo, now - Duration::days(7), 3, 0, now).unwrap();
    assert_eq!(made.len(), 3);
    let mut all = vec![ip];
    for (s, o, why) in made {
        assert_eq!(why.as_deref(), Some("offline"));
        let m = news::write_fresh(&out, tmp.path(), s, o, why).unwrap();
        assert_eq!(m.fallback_reason.as_deref(), Some("offline"));
        all.push(m.path);
    }
    for p in &all {
        let name = p.file_name().unwrap().to_str().unwrap();
        assert!(name.ends_with(".script.json"));
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        check_script_v1(&v);
        let text = v["text"].as_str().unwrap();
        for bad in ["track/", "deadbeef", "#", "*", "`", "SECRET"] {
            assert!(!text.contains(bad), "{bad:?} in {text:?}");
        }
    }
    let merge: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&all[1]).unwrap()).unwrap();
    assert_eq!(merge["kind"], "breaking");
    assert_eq!(merge["priority"], 90);
    assert_eq!(merge["sources"][0]["type"], "git");
    let intro: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&all[0]).unwrap()).unwrap();
    assert_eq!(
        (&intro["kind"], &intro["routine"]),
        (&"routine".into(), &"intro".into())
    );
    let t = merge["text"].as_str().unwrap();
    assert!(t.starts_with("Flash!"), "{t}");
    assert!(t.to_lowercase().contains("the player track"), "{t}");
    assert!(t.contains("three commits"), "{t}");
    assert!(!t.contains("approved"), "{t}");
    // No temp files left behind.
    assert!(
        std::fs::read_dir(&out).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp"))
    );
}

/// The parts of contracts/script.v1.schema.json a Rust test can check without Python
/// (the Makefile also runs contracts/validate.py over real output).
fn check_script_v1(v: &serde_json::Value) {
    let o = v.as_object().unwrap();
    let allowed = [
        "v",
        "id",
        "kind",
        "priority",
        "created_at",
        "expires_at",
        "target_seconds",
        "text",
        "sources",
        "routine",
        "covers",
        "origin",
        "title",
    ];
    assert!(
        o.keys().all(|k| allowed.contains(&k.as_str())),
        "extra keys: {o:?}"
    );
    assert_eq!(v["v"], 1);
    // T3e: every generated script has a headline of at most 60 characters.
    let title = v["title"].as_str().expect("T3e: a title");
    assert!(
        !title.trim().is_empty() && title.chars().count() <= 60,
        "title {title:?}"
    );
    let id = v["id"].as_str().unwrap();
    assert!(
        id.len() <= 120
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
        "{id}"
    );
    let kind = v["kind"].as_str().unwrap();
    assert!(
        ["routine", "news", "breaking", "retro"].contains(&kind),
        "{kind}"
    );
    assert_eq!(v.get("routine").is_some(), kind == "routine");
    assert_eq!(v.get("covers").is_some(), kind == "retro");
    let pr = v["priority"].as_u64().unwrap();
    assert!(pr <= 100);
    for k in ["created_at", "expires_at"] {
        chrono::DateTime::parse_from_rfc3339(v[k].as_str().unwrap()).unwrap();
    }
    let ts = v["target_seconds"].as_f64().unwrap();
    assert!((3.0..=180.0).contains(&ts));
    let text = v["text"].as_str().unwrap();
    assert!(!text.is_empty() && text.chars().count() <= 4000);
    for s in v["sources"].as_array().unwrap() {
        assert!(
            ["git", "github", "blog", "discord", "calendar", "station"]
                .contains(&s["type"].as_str().unwrap())
        );
    }
}

#[test]
fn kinds_and_priorities_follow_breaking_score() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let now = Utc::now() + Duration::minutes(1);
    let ev = Repo::open(&repo)
        .unwrap()
        .events(now - Duration::days(7), now)
        .unwrap();
    let g = Gen {
        offline: true,
        ..Default::default()
    };
    assert_eq!(g.breaking_score, 85);
    for e in &ev {
        let (s, _) = news::news(&g, e, now);
        let want = if matches!(e.kind, GitKind::Merge | GitKind::Tag) {
            ("breaking", 90)
        } else {
            ("news", 50)
        };
        assert_eq!(
            (s.kind.as_str(), s.priority),
            want,
            "{:?} score {}",
            e.kind,
            e.score
        );
    }
    // Raise the bar above the merge's score: everything is plain news.
    let strict = Gen {
        offline: true,
        breaking_score: 101,
        ..Default::default()
    };
    for e in &ev {
        let (s, _) = news::news(&strict, e, now);
        assert_eq!((s.kind.as_str(), s.priority), ("news", 50));
    }
    // A roundup of small events is news.
    let small: Vec<_> = ev
        .iter()
        .filter(|e| !matches!(e.kind, GitKind::Merge | GitKind::Tag))
        .cloned()
        .collect();
    let (r, _) = news::roundup(&g, &small, now);
    assert_eq!((r.kind.as_str(), r.priority), ("news", 50));
    assert!(r.id.starts_with("git-roundup-"));
}

#[test]
fn intro_greets_the_configured_languages_and_news_carries_the_seeded_phrase() {
    use radio_writer::lang::{self, DayPart, Lang};
    let now = Utc::now();
    // Spanish only, morning: English, the Spanish greeting, English again; no Cyrillic.
    let g = Gen {
        offline: true,
        languages: vec![Lang::Es],
        ..Default::default()
    };
    let (s, _) = news::intro_at(&g, now, DayPart::Morning);
    assert!(
        s.text.starts_with(
            "Good morning, ladies and gentlemen! ¡Buenos días, amigos! This is Samurai Radio"
        ),
        "{}",
        s.text
    );
    assert!(
        !s.text
            .chars()
            .any(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap()))
    );
    // Both, afternoon, in the configured order.
    let g = Gen {
        offline: true,
        languages: vec![Lang::Ru, Lang::Es],
        ..Default::default()
    };
    let (s, _) = news::intro_at(&g, now, DayPart::Afternoon);
    assert!(
        s.text
            .contains("Добрый день, друзья! ¡Buenas tardes, amigos!"),
        "{}",
        s.text
    );

    // News: the phrase decision follows the script id; offline it is a vetted phrase on its own paragraph.
    let tmp = tempfile::tempdir().unwrap();
    let repo = workshop(tmp.path());
    let events = Repo::open(&repo)
        .unwrap()
        .events(now - Duration::days(7), now)
        .unwrap();
    let g = Gen {
        offline: true,
        languages: vec![Lang::Ru, Lang::Es],
        phrase_chance: 0.5,
        ..Default::default()
    };
    let mut with = 0;
    for e in &events {
        let (s, _) = news::news(&g, e, now);
        let (s2, _) = news::news(&g, e, now);
        assert_eq!(s.text, s2.text, "deterministic");
        match lang::pick(&e.id, &g.languages, 0.5) {
            Some(p) => {
                with += 1;
                assert!(s.text.ends_with(&format!("\n\n{}", p.phrase)), "{}", s.text);
                assert!(p.lang.phrases().contains(&p.phrase));
            }
            None => assert!(!s.text.contains("\n\n"), "{}", s.text),
        }
    }
    eprintln!(
        "{with} of {} offline news scripts carry a phrase at chance 0.5",
        events.len()
    );
    // Chance 0: never; chance 1: always.
    let never = Gen {
        phrase_chance: 0.0,
        ..Gen {
            offline: true,
            languages: vec![Lang::Ru],
            ..Default::default()
        }
    };
    let always = Gen {
        phrase_chance: 1.0,
        ..Gen {
            offline: true,
            languages: vec![Lang::Ru],
            ..Default::default()
        }
    };
    for e in &events {
        assert!(!news::news(&never, e, now).0.text.contains("\n\n"));
        let t = news::news(&always, e, now).0.text;
        assert!(Lang::Ru.phrases().iter().any(|p| t.ends_with(p)), "{t}");
    }
}
