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
