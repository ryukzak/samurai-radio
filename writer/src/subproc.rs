//! Every `git` / `gh` subprocess of the writer goes through [`output`]: a timeout (a hung
//! credential helper, a slow network or a huge repo never stalls `watch`), no prompts
//! (`GH_PROMPT_DISABLED=1`, `GIT_TERMINAL_PROMPT=0`, stdin closed), stdout and stderr read while
//! the child runs (a full pipe never deadlocks it), and [`stderr_line`]: one redacted line of
//! the child's stderr for an error message (tokens, credentials in URLs and emails masked).

use regex::Regex;
use std::io::{self, Read};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

/// Local git commands (log, for-each-ref, rev-parse).
pub const GIT: Duration = Duration::from_secs(60);
/// gh calls (network).
pub const GH: Duration = Duration::from_secs(30);

/// Run `cmd` to the end, or kill it after `timeout` (an `ErrorKind::TimedOut` error).
pub fn output(cmd: &mut Command, timeout: Duration) -> io::Result<Output> {
    cmd.env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let what = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let reader = |p: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut b);
            }
            b
        })
    };
    let so = reader(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let se = reader(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    let status = match rx.recv_timeout(timeout) {
        Ok(st) => st?,
        Err(_) => {
            // SAFETY: kill(2) on the pid of our own child, not reaped yet (the waiter thread
            // reaps it only after it exits).
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
            let _ = rx.recv_timeout(Duration::from_secs(2));
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{what} timed out after {}s", timeout.as_secs()),
            ));
        }
    };
    Ok(Output {
        status,
        stdout: so.join().unwrap_or_default(),
        stderr: se.join().unwrap_or_default(),
    })
}

fn email_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap())
}

fn url_cred_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\b([a-z][a-z0-9+.-]*://)[^/\s@]+@").unwrap())
}

fn auth_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(bearer|token|authorization:)\s+[A-Za-z0-9._~+/=-]{8,}").unwrap()
    })
}

/// Mask what an error line must not carry: GitHub tokens, `Bearer`/`token` values,
/// `user:pass@` in URLs, email addresses.
pub fn redact(s: &str) -> String {
    let s = crate::gh::redact(s);
    let s = url_cred_re().replace_all(&s, "${1}<redacted>@");
    let s = auth_re().replace_all(&s, "$1 <redacted>");
    email_re().replace_all(&s, "<email>").into_owned()
}

/// The child's stderr as one redacted line, for an error message.
pub fn stderr_line(o: &Output) -> String {
    crate::util::one_line(&redact(&String::from_utf8_lossy(&o.stderr)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_hung_child_is_killed_at_the_timeout() {
        let t = Instant::now();
        let e = output(
            Command::new("sh").args(["-c", "sleep 30"]),
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn big_output_and_no_prompts() {
        let o = output(
            Command::new("sh").args([
                "-c",
                "head -c 300000 /dev/zero; echo \"$GIT_TERMINAL_PROMPT$GH_PROMPT_DISABLED\" >&2; read x && echo stdin-open >&2; exit 3",
            ]),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(o.stdout.len(), 300_000, "a full pipe does not deadlock");
        assert_eq!(String::from_utf8_lossy(&o.stderr).trim(), "01");
        assert_eq!(o.status.code(), Some(3));
    }

    #[test]
    fn redacts_tokens_credentials_and_emails() {
        let s = "fatal: https://bob:ghp_abcdefghijklmnop1234@github.com/x/y.git by ann@example.com; Authorization: token abcdefgh12345678 Bearer xyzxyzxyz123";
        let r = redact(s);
        for bad in [
            "ghp_",
            "bob:",
            "ann@example.com",
            "abcdefgh12345678",
            "xyzxyzxyz123",
        ] {
            assert!(!r.contains(bad), "{bad} in {r}");
        }
        assert!(r.contains("github.com/x/y.git"), "{r}");
    }
}
