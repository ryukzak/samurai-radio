//! The writer's language models behind one seam, [`Llm`]: who writes the words.
//!
//! - [`ClaudeCli`]: the signed-in Claude Code CLI (`claude -p ... --output-format json`), with
//!   minimal overhead: custom system prompt, no tools, no MCP, no settings, one turn, no session.
//! - [`Local`]: a local model (mistral.rs, GGUF on Metal, feature `local-llm`), in a short-lived
//!   `radio-writer llm-serve` child process (L2).
//! - [`Fake`]: canned replies, for tests.
//!
//! The template is not an [`Llm`]: it is the no-LLM path ([`crate::news::Gen`] with no backends).
//! `[writer.llm]` in config.toml picks the backend and its fallbacks ([`config`]); with none set
//! the local model writes (L4), falling back to a signed-in Claude CLI, then the templates
//! ([`avail`]).

pub mod avail;
pub mod config;
pub mod local;
pub mod models;

pub use config::{Backend, LlmCfg};
pub use local::Local;

use anyhow::{Context, Result, bail};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The default time a backend gets for one reply (`[writer.llm] timeout_secs`).
pub const TIMEOUT: Duration = Duration::from_secs(90);

/// Where a script's words came from (script v1 `origin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Claude,
    /// A local model (L1).
    Local,
    Template,
}

impl Origin {
    /// L3: the model that wrote words of this origin (script v1 `model`): the local model of
    /// the last local reply; `None` for claude (the CLI's own choice) and the template.
    pub fn model(self) -> Option<String> {
        match self {
            Origin::Local => local::last_model(),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Claude => "claude",
            Origin::Local => "local",
            Origin::Template => "template",
        }
    }
}

/// A language model that writes the station's words: one system prompt and one user prompt in,
/// the model's reply text out (for the Claude CLI: the `.result` of its JSON envelope).
pub trait Llm: Send + Sync {
    /// Short name for logs and progress ("claude", "local", "fake").
    fn name(&self) -> &str;
    /// The `origin` its words get.
    fn origin(&self) -> Origin;
    /// How long one reply may take.
    fn timeout(&self) -> Duration;
    /// One reply. Any failure (cannot start, timeout, cancel, an error reply, a malformed
    /// envelope) is an error; callers fall back to the next backend, then a template. A model
    /// that answered with an error is a [`ClaudeReported`]; an unreadable envelope a [`BadReply`].
    fn complete(&self, system: &str, prompt: &str, cancel: Option<&AtomicBool>) -> Result<String>;
    /// One reply of this JSON shape. Backends that can constrain their output (the local model)
    /// use it; the rest ask in the prompt alone (the default: [`Llm::complete`]).
    fn complete_as(
        &self,
        shape: Reply,
        system: &str,
        prompt: &str,
        cancel: Option<&AtomicBool>,
    ) -> Result<String> {
        let _ = shape;
        self.complete(system, prompt, cancel)
    }
}

/// The longest title a constrained model may write ([`Reply::schema`]).
pub const TITLE_SCHEMA_MAX: usize = 120;

/// The JSON object a prompt asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// `{"text", "title"}`: a jingle's words and headline ([`SYSTEM_PROMPT`]).
    Words,
    /// `{"text", "title", "notes"}`: a polished draft ([`crate::polish`]).
    Polish,
    /// L2: `{"text", "title", "phrase"}`: words that end with a phrase in a team language. The
    /// prompt asks for a `PHRASE:` line at the end of "text"; a constrained local model is given
    /// its own field for it (a small model leaves the line out, or runs it into the last
    /// sentence), and [`split_reply`] turns that field back into the `PHRASE:` line.
    WordsPhrase,
    /// Cast: `{"lines": [{"speaker", "text"}], "title"}`: a two-voice jingle ([`crate::duet`]).
    Lines,
}

impl Reply {
    /// Its JSON schema (for constrained generation).
    pub fn schema(self) -> serde_json::Value {
        if self == Reply::Lines {
            return serde_json::json!({
                "type": "object",
                "properties": {
                    "lines": {"type": "array", "minItems": 2, "maxItems": 4, "items": {
                        "type": "object",
                        "properties": {
                            "speaker": {"type": "string", "minLength": 1, "maxLength": 32},
                            "text": {"type": "string", "minLength": 1}
                        },
                        "required": ["speaker", "text"],
                        "additionalProperties": false
                    }},
                    "title": {"type": "string", "minLength": 1, "maxLength": TITLE_SCHEMA_MAX}
                },
                "required": ["lines", "title"],
                "additionalProperties": false,
                "x-guidance": {"whitespace_flexible": false, "item_separator": ", ", "key_separator": ": "}
            });
        }
        // The title is asked for at most 60 characters, but the schema allows more: a constrained
        // model would be stopped mid-word at the limit ("...and demo cre"), while a longer one
        // is cut on a word boundary by `headline::clean`. The bound only stops a runaway.
        let mut props = serde_json::json!({
            "text": {"type": "string", "minLength": 1},
            "title": {"type": "string", "minLength": 1, "maxLength": TITLE_SCHEMA_MAX}
        });
        let mut required = vec!["text", "title"];
        if self == Reply::Polish {
            props["notes"] = serde_json::json!({"type": "string"});
            required.push("notes");
        }
        if self == Reply::WordsPhrase {
            props["phrase"] =
                serde_json::json!({"type": "string", "minLength": 1, "maxLength": 60});
            required.push("phrase");
        }
        serde_json::json!({
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false,
            // llguidance: no free whitespace between the JSON tokens. With it, a model that
            // wants to stop before a required key pads with whitespace up to max_tokens (seen
            // with the phrase field: "\r  \r  ..."); without it the next key is the only way on.
            "x-guidance": {"whitespace_flexible": false, "item_separator": ", ", "key_separator": ": "}
        })
    }
}

/// The backends in the order they are tried.
pub type Chain = Vec<Arc<dyn Llm>>;

/// The Claude Code CLI at `bin`.
#[derive(Debug, Clone)]
pub struct ClaudeCli {
    pub bin: String,
    pub timeout: Duration,
}

impl ClaudeCli {
    pub fn new(bin: impl Into<String>, timeout: Duration) -> Self {
        ClaudeCli {
            bin: bin.into(),
            timeout,
        }
    }

    /// `$RADIO_WRITER_CLAUDE` (default `claude` on PATH).
    pub fn from_env(timeout: Duration) -> Self {
        let bin = std::env::var("RADIO_WRITER_CLAUDE").unwrap_or_else(|_| "claude".into());
        Self::new(bin, timeout)
    }
}

impl Llm for ClaudeCli {
    fn name(&self) -> &str {
        "claude"
    }
    fn origin(&self) -> Origin {
        Origin::Claude
    }
    fn timeout(&self) -> Duration {
        self.timeout
    }
    /// The CLI runs in its own process group, and on cancel or timeout the whole group is
    /// killed, so no grandchild (node, MCP helpers) outlives the call or keeps its pipes open.
    fn complete(&self, system: &str, prompt: &str, cancel: Option<&AtomicBool>) -> Result<String> {
        let out = run_claude(&self.bin, system, prompt, self.timeout, cancel)?;
        parse_result(&out)
    }
}

/// [`ClaudeCli`] at `bin` with the station's system prompt: one reply's `.result`.
pub fn ask_claude_with(
    bin: &str,
    prompt: &str,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String> {
    ClaudeCli::new(bin, timeout).complete(SYSTEM_PROMPT, prompt, cancel)
}

/// One prompt a [`Fake`] was asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub system: String,
    pub prompt: String,
}

/// Canned replies for tests, in order (the last one repeats); records every prompt.
pub struct Fake {
    pub name: String,
    pub origin: Origin,
    replies: Mutex<Vec<Result<String, String>>>,
    pub asked: Mutex<Vec<Asked>>,
}

impl Fake {
    /// Answers each call with the next of `replies` (`Err`: the call fails with that message).
    pub fn new(replies: Vec<Result<String, String>>) -> Self {
        Fake {
            name: "claude".into(),
            origin: Origin::Claude,
            replies: Mutex::new(replies),
            asked: Mutex::new(vec![]),
        }
    }

    /// Always this reply.
    pub fn always(reply: &str) -> Self {
        Self::new(vec![Ok(reply.into())])
    }

    pub fn named(mut self, name: &str, origin: Origin) -> Self {
        self.name = name.into();
        self.origin = origin;
        self
    }

    /// The prompts asked so far.
    pub fn prompts(&self) -> Vec<Asked> {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Llm for Fake {
    fn name(&self) -> &str {
        &self.name
    }
    fn origin(&self) -> Origin {
        self.origin
    }
    fn timeout(&self) -> Duration {
        TIMEOUT
    }
    fn complete(&self, system: &str, prompt: &str, _: Option<&AtomicBool>) -> Result<String> {
        self.asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Asked {
                system: system.into(),
                prompt: prompt.into(),
            });
        let mut r = self.replies.lock().unwrap_or_else(|e| e.into_inner());
        let next = if r.len() > 1 {
            r.remove(0)
        } else {
            r.first().cloned().unwrap_or_else(|| Err("no reply".into()))
        };
        next.map_err(anyhow::Error::msg)
    }
}

/// The backends of `[writer.llm]` in the order they are tried, before any is checked: `primary`,
/// then each `fallback` (no repeats; a `template` ends the list). With no fallback set, the
/// local model falls back to Claude; the flag marks such an implicit entry (used only when a
/// signed-in Claude CLI is there).
pub fn order(primary: Backend, cfg: &LlmCfg) -> Vec<(Backend, bool)> {
    let mut order = vec![(primary, false)];
    if cfg.fallback.is_empty() && primary == Backend::Local {
        order.push((Backend::Claude, true));
    }
    for b in &cfg.fallback {
        if !order.iter().any(|(x, _)| x == b) {
            order.push((*b, false));
        }
    }
    if let Some(i) = order.iter().position(|(b, _)| *b == Backend::Template) {
        order.truncate(i);
    }
    order
}

/// The models to ask, in order ([`order`]), with what this Mac has: a local model that cannot
/// run is left out, and one line says who writes instead, once per run ([`avail`]). Empty:
/// templates.
pub fn chain(primary: Backend, cfg: &LlmCfg) -> Chain {
    let order = order(primary, cfg);
    let missing = order
        .iter()
        .any(|(b, _)| *b == Backend::Local)
        .then(|| avail::local_missing(cfg))
        .flatten();
    let claude = ClaudeCli::from_env(cfg.timeout());
    let bin = claude.bin.clone();
    let (chain, note) = chain_with(&order, cfg, missing, &|| avail::claude_ready_cached(&bin));
    if let Some(n) = note {
        avail::note_once(&n);
    }
    chain
}

/// [`chain`] with the checks given: `local_missing` (why the local model cannot run, `None`:
/// it can) and `claude_ready` (asked only for an implicit Claude fallback the local model's
/// absence makes the writer, so the note can say who writes). Returns the chain and the note.
pub fn chain_with(
    order: &[(Backend, bool)],
    cfg: &LlmCfg,
    local_missing: Option<String>,
    claude_ready: &dyn Fn() -> bool,
) -> (Chain, Option<String>) {
    let mut chain: Chain = vec![];
    let mut skipped: Option<&str> = None;
    for &(b, implicit) in order {
        match b {
            Backend::Local => match &local_missing {
                Some(why) => skipped = Some(why),
                None => {
                    let mut l = Local::new(cfg.clone());
                    l.guard = true;
                    chain.push(Arc::new(l));
                }
            },
            // The implicit fallback after a local model that is out: ask now, so the note can
            // say who writes; after a local model that is in: only if it fails, on that call.
            Backend::Claude if implicit && skipped.is_some() => {
                if claude_ready() {
                    chain.push(Arc::new(ClaudeCli::from_env(cfg.timeout())));
                }
            }
            Backend::Claude if implicit => {
                chain.push(Arc::new(ClaudeIfReady(ClaudeCli::from_env(cfg.timeout()))));
            }
            Backend::Claude => chain.push(Arc::new(ClaudeCli::from_env(cfg.timeout()))),
            Backend::Template => break,
        }
    }
    let note = skipped.map(|why| {
        let who = match chain.first() {
            Some(m) if m.name() == "claude" => "using Claude".to_string(),
            Some(m) => format!("using {}", m.name()),
            None if order.iter().any(|&(b, i)| b == Backend::Claude && i) => {
                "using the templates (no signed-in Claude CLI)".to_string()
            }
            None => "using the templates".to_string(),
        };
        format!("{why}; {who}")
    });
    (chain, note)
}

/// The implicit Claude fallback of the local model: a [`ClaudeCli`] that first checks, once per
/// process, that the CLI is there and signed in ([`avail::claude_ready_cached`]); if not, it
/// fails at once and the templates write.
pub struct ClaudeIfReady(pub ClaudeCli);

impl Llm for ClaudeIfReady {
    fn name(&self) -> &str {
        "claude"
    }
    fn origin(&self) -> Origin {
        Origin::Claude
    }
    fn timeout(&self) -> Duration {
        self.0.timeout
    }
    fn complete(&self, system: &str, prompt: &str, cancel: Option<&AtomicBool>) -> Result<String> {
        if !avail::claude_ready_cached(&self.0.bin) {
            bail!("no signed-in Claude CLI ({}) to fall back to", self.0.bin);
        }
        self.0.complete(system, prompt, cancel)
    }
}

/// The house style and the system prompt live in [`crate::prompts`].
pub use crate::prompts::{HOUSE_STYLE, SYSTEM_PROMPT};

/// T3e: split a reply into (words, headline). The reply is `{"text", "title"}` (```json fences
/// or prose around it tolerated); a reply that is not such an object is all words, no headline
/// (the older plain-text format: the caller derives the headline). A `"phrase"` field
/// ([`Reply::WordsPhrase`]) comes back as the words' last line, `PHRASE: ...`.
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
        let text = match v.get("phrase").and_then(|x| x.as_str()).map(str::trim) {
            // The phrase may also end the text (with or without its marker): said once.
            Some(p) if !p.is_empty() => {
                let t = text.trim_end();
                let t = t.strip_suffix(p).unwrap_or(t).trim_end();
                let t = t.strip_suffix("PHRASE:").unwrap_or(t).trim_end();
                format!("{t}\nPHRASE: {p}")
            }
            _ => text.to_string(),
        };
        return (text, title);
    }
    (raw.to_string(), None)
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
        // The CLI's JSON envelope says why (a rate limit, an API error): report that (W-1).
        if let Some(e) = envelope_error(&stdout) {
            return Err(e.into());
        }
        bail!(
            "claude exited with {status}: {}",
            crate::util::truncate(
                first_line(&stderr).or(first_line(&stdout)).unwrap_or(""),
                200
            )
        );
    }
    Ok(stdout)
}

/// Claude ran and reported an error (a rate limit, an API error): Claude is there, it said no.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeReported {
    /// `api_error_status`, e.g. 429.
    pub status: Option<u64>,
    /// `.result`, on one line, shortened.
    pub message: String,
}

impl ClaudeReported {
    pub fn rate_limited(&self) -> bool {
        self.status == Some(429)
    }
}

impl std::fmt::Display for ClaudeReported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            Some(429) => write!(f, "claude is rate limited (429): {}", self.message),
            Some(s) => write!(f, "claude reported an error ({s}): {}", self.message),
            None => write!(f, "claude reported an error: {}", self.message),
        }
    }
}

impl std::error::Error for ClaudeReported {}

/// The error inside a `claude --output-format json` envelope (`is_error`, or a failed run that
/// still printed one), or None if `out` is not such an envelope.
pub fn envelope_error(out: &str) -> Option<ClaudeReported> {
    let v: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    let status = v.get("api_error_status").and_then(|x| x.as_u64());
    let result = v.get("result").and_then(|r| r.as_str());
    if v.get("is_error").and_then(|x| x.as_bool()) != Some(true) && status.is_none() {
        return None;
    }
    Some(ClaudeReported {
        status,
        message: crate::util::truncate(&crate::util::one_line(result.unwrap_or("?")), 160),
    })
}

fn first_line(s: &str) -> Option<&str> {
    s.lines().map(str::trim).find(|l| !l.is_empty())
}

/// The CLI's JSON envelope could not be read: not JSON, or no `.result` (polish: exit 5).
#[derive(Debug, Clone, PartialEq)]
pub enum BadReply {
    /// `error`: the parser's message; `raw`: the output, for the person.
    NotJson {
        error: String,
        raw: String,
    },
    NoResult,
}

impl std::fmt::Display for BadReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BadReply::NotJson { error, .. } => write!(f, "claude output is not JSON: {error}"),
            BadReply::NoResult => write!(f, "claude output has no .result"),
        }
    }
}

impl std::error::Error for BadReply {}

/// `.result` of `claude --output-format json`, refusing `is_error` replies (a
/// [`ClaudeReported`]); an envelope that is not JSON or has no `.result` is a [`BadReply`].
pub fn parse_result(json: &str) -> Result<String> {
    let v: serde_json::Value = match serde_json::from_str(json.trim()) {
        Ok(v) => v,
        Err(e) => {
            return Err(BadReply::NotJson {
                error: e.to_string(),
                raw: json.to_string(),
            }
            .into());
        }
    };
    if let Some(e) = envelope_error(json) {
        return Err(e.into());
    }
    match v.get("result").and_then(|r| r.as_str()) {
        Some(r) => Ok(r.to_string()),
        None => Err(BadReply::NoResult.into()),
    }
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

    /// W-1: a failed run's envelope gives the reason, not the raw JSON.
    #[test]
    fn a_rate_limit_envelope_says_why_in_one_short_line() {
        let out = r#"{"type":"result","is_error":true,"api_error_status":429,"result":"You've hit your 5-hour limit · resets 5:40pm","session_id":"x","usage":{}}"#;
        let e = envelope_error(out).unwrap();
        assert!(e.rate_limited());
        assert_eq!(
            e.to_string(),
            "claude is rate limited (429): You've hit your 5-hour limit · resets 5:40pm"
        );
        let err = parse_result(out).unwrap_err();
        assert!(err.downcast_ref::<ClaudeReported>().is_some());
        assert!(!err.to_string().contains("session_id"));
        assert!(envelope_error(r#"{"is_error":false,"result":"Flash!"}"#).is_none());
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
        // L2: the phrase field becomes the PHRASE line.
        assert_eq!(
            split_reply(
                "{\"text\": \"Flash! Hi.\", \"title\": \"Hi\", \"phrase\": \"Удачи, друзья!\"}"
            )
            .0,
            "Flash! Hi.\nPHRASE: Удачи, друзья!"
        );
        assert_eq!(
            split_reply("{\"text\": \"Flash! Hi. Удачи, друзья!\", \"title\": \"Hi\", \"phrase\": \"Удачи, друзья!\"}").0,
            "Flash! Hi.\nPHRASE: Удачи, друзья!"
        );
        let s = Reply::WordsPhrase.schema();
        assert_eq!(
            s["required"],
            serde_json::json!(["text", "title", "phrase"])
        );
    }

    fn names(c: &Chain) -> Vec<&str> {
        c.iter().map(|m| m.name()).collect()
    }

    /// L4: the order before any check: an unset fallback gives the local model a Claude fallback.
    #[test]
    fn order_of_the_backends() {
        use Backend::*;
        let cfg = |f: Vec<Backend>| LlmCfg {
            fallback: f,
            ..Default::default()
        };
        assert_eq!(order(Local, &cfg(vec![])), [(Local, false), (Claude, true)]);
        assert_eq!(order(Claude, &cfg(vec![])), [(Claude, false)]);
        assert_eq!(order(Template, &cfg(vec![])), []);
        assert_eq!(order(Local, &cfg(vec![Template])), [(Local, false)]);
        assert_eq!(
            order(Local, &cfg(vec![Claude])),
            [(Local, false), (Claude, false)]
        );
        assert_eq!(
            order(Claude, &cfg(vec![Local])),
            [(Claude, false), (Local, false)]
        );
        // A template ends the list.
        assert_eq!(order(Local, &cfg(vec![Template, Claude])), [(Local, false)]);
    }

    /// L4: unset -> local (then Claude); a missing model -> Claude when signed in, else the
    /// templates, with one line that says where the model goes and how to get it.
    #[test]
    fn missing_model_falls_back_to_claude_then_templates() {
        use Backend::*;
        let cfg = LlmCfg::default();
        let o = order(config::resolve(None, None, None), &cfg);
        let yes = || true;
        let no = || false;
        let never = || -> bool { panic!("claude asked while the local model is there") };
        // The model is there: local, then a Claude that checks itself only if it is needed.
        let (c, note) = chain_with(&o, &cfg, None, &never);
        assert_eq!(names(&c), ["local", "claude"]);
        assert_eq!(note, None);
        // Missing, Claude signed in.
        let why = "local model missing: ~/.samurai-radio/models/llm/Qwen3-4B-Instruct-2507-Q4_K_M.gguf (get it, 2.33 GiB: radio-writer models download qwen3-4b)";
        let (c, note) = chain_with(&o, &cfg, Some(why.into()), &yes);
        assert_eq!(names(&c), ["claude"]);
        assert_eq!(note.unwrap(), format!("{why}; using Claude"));
        // Missing, no signed-in Claude: the templates.
        let (c, note) = chain_with(&o, &cfg, Some(why.into()), &no);
        assert!(c.is_empty());
        assert_eq!(
            note.unwrap(),
            format!("{why}; using the templates (no signed-in Claude CLI)")
        );
        // An explicit fallback list is kept as it is: claude without the check, or none.
        let f = |b: Vec<Backend>| LlmCfg {
            fallback: b,
            ..Default::default()
        };
        let (c, note) = chain_with(
            &order(Local, &f(vec![Claude])),
            &cfg,
            Some("x".into()),
            &never,
        );
        assert_eq!(names(&c), ["claude"]);
        assert_eq!(note.unwrap(), "x; using Claude");
        let (c, note) = chain_with(
            &order(Local, &f(vec![Template])),
            &cfg,
            Some("x".into()),
            &never,
        );
        assert!(c.is_empty());
        assert_eq!(note.unwrap(), "x; using the templates");
        // backend = claude / template, use_claude = true / false: no local model in sight.
        for (b, want) in [
            (config::resolve(Some(Claude), None, None), vec!["claude"]),
            (config::resolve(Some(Template), None, None), vec![]),
            (config::resolve(None, Some(true), None), vec!["claude"]),
            (config::resolve(None, Some(false), None), vec![]),
        ] {
            let (c, note) = chain_with(&order(b, &cfg), &cfg, Some("x".into()), &never);
            assert_eq!(names(&c), want, "{b:?}");
            assert_eq!(note, None);
        }
    }

    /// The same fallback end to end with a fake PATH: a fake signed-in `claude` on it, then none.
    #[test]
    fn missing_model_with_a_fake_path() {
        let d = tempfile::tempdir().unwrap();
        let path = Some(d.path().as_os_str());
        let cfg = LlmCfg {
            model: d.path().join("absent.gguf").display().to_string(),
            ..Default::default()
        };
        let o = order(Backend::Local, &cfg);
        let missing = avail::local_missing(&cfg);
        assert!(missing.is_some());
        let (c, note) = chain_with(&o, &cfg, missing.clone(), &|| {
            avail::claude_ready("claude", path)
        });
        assert!(c.is_empty());
        assert!(
            note.unwrap()
                .ends_with("; using the templates (no signed-in Claude CLI)")
        );
        let fake = d.path().join("claude");
        std::fs::write(&fake, "#!/bin/sh\necho '{\"loggedIn\": true}'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (c, note) = chain_with(&o, &cfg, missing, &|| avail::claude_ready("claude", path));
        assert_eq!(names(&c), ["claude"]);
        assert!(note.unwrap().ends_with("; using Claude"));
    }

    #[test]
    fn missing_binary_is_an_error_not_a_panic() {
        // The binary is passed in: no set_var, which would race the other unit tests (any
        // of them spawning a process copies the environment).
        let c = ClaudeCli::new("/nonexistent/claude", Duration::from_secs(1));
        assert!(c.complete(SYSTEM_PROMPT, "hi", None).is_err());
    }
}
