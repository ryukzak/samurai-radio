//! Claude's PHRASE line is checked before it is used. Fake CLI, never the real one.
//!
//! `news::news` finds claude through `$RADIO_WRITER_CLAUDE`, so this test sets the variable:
//! it is the only test in this binary on purpose. A test running beside it that spawns a
//! process copies the environment and would race the `set_var` (tests/llm.rs had that race).

/// Claude's own phrase is used when it passes the checks; otherwise the vetted one. Fake CLI.
#[test]
fn claude_phrase_is_checked() {
    use radio_writer::gitlog::{GitEvent, GitKind};
    use radio_writer::lang::{self, Lang};
    use radio_writer::news::{self, Gen, Origin};
    let tmp = tempfile::tempdir().unwrap();
    let reply = tmp.path().join("reply.json");
    let fake = tmp.path().join("claude");
    std::fs::write(&fake, format!("#!/bin/sh\ncat {}\n", reply.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: the only test in this binary (see the module doc): no other thread reads or
    // copies the environment (a spawn in a parallel test would) while it changes.
    unsafe { std::env::set_var("RADIO_WRITER_CLAUDE", &fake) };

    let now = chrono::Utc::now();
    // An id that gets a Russian phrase at chance 1 with only Russian configured.
    let e = GitEvent {
        id: "git-merge-0123456789abcdef".into(),
        kind: GitKind::Merge,
        subject: "track/voice".into(),
        title: "Merge track/voice".into(),
        details: vec![],
        count: 3,
        ts: now,
        score: 90,
        commits: vec![],
        people: vec![],
        pr: None,
    };
    let g = Gen {
        languages: vec![Lang::Ru],
        phrase_chance: 1.0,
        ..Default::default()
    };
    let pick = lang::pick(&e.id, &g.languages, 1.0).unwrap();
    let body = "Flash! The voice track joined the main line. Back to the music!";
    let say = |phrase: &str| {
        let r = serde_json::json!({"type": "result", "is_error": false, "result": format!("{body}\nPHRASE: {phrase}")});
        std::fs::write(&reply, r.to_string()).unwrap();
        news::news(&g, &e, now)
    };
    let (s, o) = say("Так держать, друзья!");
    assert_eq!(o, Origin::Claude);
    assert_eq!(s.text, format!("{body}\n\nТак держать, друзья!"));
    // English, too long, or news in Russian: the vetted phrase instead.
    for bad in [
        "Keep it up, team!",
        "Сегодня голос слит в главную ветку проекта!",
    ] {
        let (s, o) = say(bad);
        assert_eq!(o, Origin::Claude);
        assert_eq!(s.text, format!("{body}\n\n{}", pick.phrase), "{bad}");
    }
    unsafe { std::env::remove_var("RADIO_WRITER_CLAUDE") };
}
