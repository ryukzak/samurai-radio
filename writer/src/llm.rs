//! Text generation through the signed-in Claude Code CLI (`claude -p ... --output-format json`).
//! Minimal overhead: custom system prompt, no tools, no MCP, no settings, one turn, no session.

use anyhow::{Context, Result, bail};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const TIMEOUT: Duration = Duration::from_secs(90);

/// The station's house style: who the announcer is (shared by every prompt, `polish` too).
pub const HOUSE_STYLE: &str = "You write copy for Samurai Radio, a small station whose announcer \
is an original 1930s mid-Atlantic AM radio newsreader: brisk, warm, a little theatrical, period \
phrasing (\"Flash!\", \"ladies and gentlemen\", \"this just in\").";

pub const SYSTEM_PROMPT: &str = concat!(
    "You write copy for Samurai Radio, a small station whose announcer \
is an original 1930s mid-Atlantic AM radio newsreader: brisk, warm, a little theatrical, period \
phrasing (\"Flash!\", \"ladies and gentlemen\", \"this just in\").",
    " Reply with ONLY a JSON object, no \
markdown fences, no prose around it: {\"text\": \"...\", \"title\": \"...\"}. \"text\": the words to \
be read aloud: plain English sentences, no markdown, no lists, no emoji, no quotes around the \
text, no stage directions, no commit hashes, no URLs, no file paths. Use \"...\" for a short \
pause. \"title\": a short headline for the station's display, at most 60 characters, plain text, \
no quotes, no emoji, newspaper-headline style in the station's voice (for example \"Writer desk \
learns to put fresh news first\" or \"Red skies over codegen: 3 tests down\"); when the facts \
credit a person, the headline may name them by first name (\"Ivan ships the voice workshop\"). \
Never invent facts beyond the ones given, in either field; you may leave details out."
);

/// T3e: split a reply into (words, headline). The reply is `{"text", "title"}` (```json fences
/// or prose around it tolerated); a reply that is not such an object is all words, no headline
/// (the older plain-text format: the caller derives the headline).
pub fn split_reply(raw: &str) -> (String, Option<String>) {
    let t = raw.trim();
    if let (Some(a), Some(b)) = (t.find('{'), t.rfind('}'))
        && a < b
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t[a..=b])
        && let Some(text) = v.get("text").and_then(|x| x.as_str())
    {
        let title = v
            .get("title")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(String::from);
        return (text.to_string(), title);
    }
    (raw.to_string(), None)
}

/// Run `claude -p <prompt>` and return `.result`. Any failure (missing binary, timeout,
/// non-zero exit, `is_error`, bad JSON) is an error; callers fall back to a template.
pub fn ask_claude(prompt: &str, timeout: Duration) -> Result<String> {
    ask_claude_cancellable(prompt, timeout, None)
}

/// [`ask_claude`] that also gives up (killing `claude`) as soon as `cancel` becomes true,
/// so a worker stops promptly on SIGTERM.
pub fn ask_claude_cancellable(
    prompt: &str,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String> {
    let bin = std::env::var("RADIO_WRITER_CLAUDE").unwrap_or_else(|_| "claude".into());
    ask_claude_with(&bin, prompt, timeout, cancel)
}

/// Kill the whole process group led by `child` (claude and anything it started), then reap it.
fn kill_group(child: &mut Child) {
    let pgid = child.id() as libc::pid_t;
    // SAFETY: plain kill(2) on the group this process created for the child.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// [`ask_claude_cancellable`] with an explicit binary. The CLI runs in its own process group,
/// and on cancel or timeout the whole group is killed, so no grandchild (node, MCP helpers)
/// outlives the call or keeps its pipes open.
pub fn ask_claude_with(
    bin: &str,
    prompt: &str,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String> {
    parse_result(&run_claude(bin, SYSTEM_PROMPT, prompt, timeout, cancel)?)
}

/// Run `claude -p <prompt> --output-format json` with this system prompt and return its raw
/// stdout (the JSON envelope; see [`parse_result`]). Errors: the binary cannot start, timeout,
/// cancel, non-zero exit.
pub fn run_claude(
    bin: &str,
    system: &str,
    prompt: &str,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String> {
    let mut child = Command::new(bin)
        .args([
            "-p",
            prompt,
            "--output-format",
            "json",
            "--system-prompt",
            system,
        ])
        .args([
            "--tools",
            "",
            "--max-turns",
            "1",
            "--no-session-persistence",
        ])
        .args([
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--setting-sources",
            "",
        ])
        // Run outside any project so no CLAUDE.md is picked up.
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(|| format!("start {bin} (is Claude Code installed and signed in?)"))?;
    let pgid = child.id() as libc::pid_t;
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            kill_group(&mut child);
            bail!("cancelled (worker stopping)");
        }
        if start.elapsed() > timeout {
            kill_group(&mut child);
            bail!("claude timed out after {} s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    // Leftover group members (if any) would keep the pipes open: end them too. The group id
    // cannot be reused while any member is alive, so this never hits an unrelated process.
    // SAFETY: plain kill(2) on our child's group.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
    let stdout = t_out.join().unwrap_or_default();
    let stderr = t_err.join().unwrap_or_default();
    if !status.success() {
        bail!(
            "claude exited with {status}: {}",
            first_line(&stderr).or(first_line(&stdout)).unwrap_or("")
        );
    }
    Ok(stdout)
}

fn first_line(s: &str) -> Option<&str> {
    s.lines().map(str::trim).find(|l| !l.is_empty())
}

/// `.result` of `claude --output-format json`, refusing `is_error` replies.
pub fn parse_result(json: &str) -> Result<String> {
    let v: serde_json::Value =
        serde_json::from_str(json.trim()).context("claude output is not JSON")?;
    if v.get("is_error").and_then(|x| x.as_bool()) == Some(true) {
        bail!(
            "claude reported an error: {}",
            v.get("result").and_then(|r| r.as_str()).unwrap_or("?")
        );
    }
    v.get("result")
        .and_then(|r| r.as_str())
        .map(String::from)
        .context("claude output has no .result")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_result() {
        assert_eq!(
            parse_result(r#"{"type":"result","is_error":false,"result":"Flash!"}"#).unwrap(),
            "Flash!"
        );
        assert!(parse_result(r#"{"is_error":true,"result":"Not logged in"}"#).is_err());
        assert!(parse_result("nope").is_err());
    }

    #[test]
    fn reply_with_and_without_title() {
        assert_eq!(
            split_reply("{\"text\": \"Flash! Hello.\", \"title\": \"Hello wins\"}"),
            ("Flash! Hello.".into(), Some("Hello wins".into()))
        );
        assert_eq!(
            split_reply("```json\n{\"text\": \"Hi.\\nPHRASE: Ura!\"}\n```"),
            ("Hi.\nPHRASE: Ura!".into(), None)
        );
        // The older plain-text reply: all words, no headline.
        assert_eq!(
            split_reply("Flash! The {player} track landed."),
            ("Flash! The {player} track landed.".into(), None)
        );
        assert_eq!(split_reply("{\"title\": \"x\"}").1, None);
    }

    #[test]
    fn house_style_leads_the_system_prompt() {
        assert!(SYSTEM_PROMPT.starts_with(HOUSE_STYLE));
    }

    #[test]
    fn missing_binary_is_an_error_not_a_panic() {
        // SAFETY: single-threaded use of this env var within this test binary.
        unsafe { std::env::set_var("RADIO_WRITER_CLAUDE", "/nonexistent/claude") };
        assert!(ask_claude("hi", Duration::from_secs(1)).is_err());
        unsafe { std::env::remove_var("RADIO_WRITER_CLAUDE") };
    }
}
