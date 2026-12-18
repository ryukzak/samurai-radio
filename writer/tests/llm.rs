//! The claude call runs in its own process group: a timeout kills claude and its grandchildren.
//! Offline: a fake `claude` shell script, never the real CLI.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[test]
fn timeout_kills_the_whole_group() {
    let tmp = tempfile::tempdir().unwrap();
    let pids = tmp.path().join("pids");
    let fake = tmp.path().join("claude");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\nsleep 300 &\necho $! > {}\nsleep 300\n",
            pids.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

    let t0 = Instant::now();
    let r = radio_writer::llm::ask_claude_with(
        fake.to_str().unwrap(),
        "hi",
        Duration::from_secs(1),
        None,
    );
    assert!(r.unwrap_err().to_string().contains("timed out"));
    assert!(t0.elapsed() < Duration::from_secs(4), "{:?}", t0.elapsed());
    let pid = std::fs::read_to_string(Path::new(&pids)).unwrap();
    let start = Instant::now();
    while alive(&pid) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "grandchild {pid} survived the timeout"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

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
    // SAFETY: the only test in this binary that reads the env var.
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
