//! L1/L2: the `local` backend, a model on this Mac (mistral.rs, GGUF on Metal).
//!
//! - **Which model:** `[writer.llm] model`: empty or a known name = a file in
//!   `$RADIO_HOME/models/llm/` (downloaded by `radio-writer models download`); a path to a `.gguf` = that
//!   file. The model directory follows `$RADIO_HOME` (not `--home`): models are big and shared.
//! - **In a short-lived child process (L2):** the writer runs `radio-writer llm-serve`, which
//!   loads the model on its first request and exits after `idle_unload_secs` without one (0:
//!   right after each reply), so the OS gets all of the model's memory back (in-process, about
//!   1.85 GB stayed resident after an unload). The writer itself never maps the model. One child
//!   at a time; requests are serialized (one reply at a time, in arrival order).
//! - **In-process** when the running binary is not `radio-writer` (the library's tests) or with
//!   `RADIO_WRITER_LLM_INPROC=1`; that is also what the child does.
//! - **The reply's shape is valid by construction:** generation is constrained to the JSON schema
//!   [`Reply::schema`] (`{"text", "title"}`, plus `notes` for polish; llguidance), so the reply
//!   always parses. A reply cut at `max_tokens` is an error, not half a bulletin.
//! - **Timeout and cancel cover everything:** waiting for the model slot, starting the child,
//!   loading the model and generating. On a timeout or cancel the child is killed.
//! - Built only with the `local-llm` cargo feature on macOS; elsewhere (and in CI without it)
//!   every call is an error "built without local-llm", so the next backend or the template takes
//!   over.
//!
//! `RADIO_WRITER_LLM_STATS=1`: one stderr line per load and per reply (load time, tokens,
//! tokens per second, memory), for the measurements; `=2` also prints the raw reply.

use super::{Llm, LlmCfg, Origin, Reply};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Whether this build has the local model (feature `local-llm` on macOS).
pub const BUILT: bool = imp::BUILT;

/// The recommended model (L2 eval: Qwen3-4B passes the pass bar, 1.7B does not).
pub const DEFAULT_MODEL: &str = "qwen3-4b";

/// Known model names and their files in `$RADIO_HOME/models/llm/` (`radio-writer models download NAME`).
pub const MODELS: &[(&str, &str)] = &[
    ("qwen3-1.7b", "Qwen3-1.7B-Q8_0.gguf"),
    ("qwen3-4b", "Qwen3-4B-Instruct-2507-Q4_K_M.gguf"),
];

/// The model file `[writer.llm] model` names.
pub fn model_path(model: &str) -> Result<PathBuf, String> {
    let m = model.trim();
    if m.ends_with(".gguf") || m.contains('/') {
        return Ok(crate::settings::expand_home(m));
    }
    let name = if m.is_empty() { DEFAULT_MODEL } else { m };
    let file = MODELS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, f)| *f)
        .ok_or_else(|| {
            let known: Vec<&str> = MODELS.iter().map(|(n, _)| *n).collect();
            format!(
                "unknown local model {name:?}: want one of {} or a path to a .gguf",
                known.join(", ")
            )
        })?;
    Ok(crate::paths::default_radio_home()
        .join("models")
        .join("llm")
        .join(file))
}

/// The model's name as scripts record it (script v1 `model`): the lower-case file stem, e.g.
/// `qwen3-4b-instruct-2507-q4_k_m`; the configured name when it is not a known one.
pub fn model_label(model: &str) -> String {
    match model_path(model) {
        Ok(p) => p
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| model.trim().to_lowercase()),
        Err(_) => model.trim().to_lowercase(),
    }
}

static LAST_MODEL: Mutex<Option<String>> = Mutex::new(None);

/// The model of the last local reply in this process ([`model_label`]): what a script written
/// with `origin: local` records as its `model`.
pub fn last_model() -> Option<String> {
    LAST_MODEL.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Where the model runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Mode {
    /// A child `llm-serve` of this binary when it is `radio-writer` (and
    /// `RADIO_WRITER_LLM_INPROC` is not set), else in this process.
    #[default]
    Auto,
    /// In this process (the child itself; tests).
    InProcess,
    /// A child `<this binary> llm-serve`.
    Child(PathBuf),
}

/// The local model backend.
#[derive(Debug, Clone)]
pub struct Local {
    pub cfg: LlmCfg,
    pub mode: Mode,
    /// L4: in the station's chain ([`super::chain`]): off for the rest of the run once the
    /// model cannot start or times out ([`super::avail`]). Off for `eval` and tests.
    pub guard: bool,
}

impl Local {
    pub fn new(cfg: LlmCfg) -> Self {
        Local {
            cfg,
            mode: Mode::Auto,
            guard: false,
        }
    }

    /// The child binary for this call, or `None`: in-process.
    fn child_bin(&self) -> Option<PathBuf> {
        match &self.mode {
            Mode::InProcess => None,
            Mode::Child(p) => Some(p.clone()),
            Mode::Auto => {
                if std::env::var("RADIO_WRITER_LLM_INPROC").is_ok_and(|v| !v.is_empty() && v != "0")
                {
                    return None;
                }
                let exe = std::env::current_exe().ok()?;
                (exe.file_name()? == "radio-writer").then_some(exe)
            }
        }
    }
}

impl Llm for Local {
    fn name(&self) -> &str {
        "local"
    }
    fn origin(&self) -> Origin {
        Origin::Local
    }
    fn timeout(&self) -> Duration {
        self.cfg.timeout()
    }
    fn complete(&self, system: &str, prompt: &str, cancel: Option<&AtomicBool>) -> Result<String> {
        self.complete_as(Reply::Words, system, prompt, cancel)
    }
    fn complete_as(
        &self,
        shape: Reply,
        system: &str,
        prompt: &str,
        cancel: Option<&AtomicBool>,
    ) -> Result<String> {
        if self.guard
            && let Some(why) = super::avail::local_down()
        {
            anyhow::bail!("{why}");
        }
        let r = self.ask(shape, system, prompt, cancel);
        if self.guard
            && let Err(e) = &r
        {
            super::avail::after_local_error(e);
        }
        r
    }
}

impl Local {
    fn ask(
        &self,
        shape: Reply,
        system: &str,
        prompt: &str,
        cancel: Option<&AtomicBool>,
    ) -> Result<String> {
        *LAST_MODEL.lock().unwrap_or_else(|e| e.into_inner()) = Some(model_label(&self.cfg.model));
        let ask = Ask {
            shape: match shape {
                Reply::Words => "words".into(),
                Reply::Polish => "polish".into(),
                Reply::WordsPhrase => "words_phrase".into(),
                Reply::Lines => "lines".into(),
            },
            system: system.into(),
            prompt: prompt.into(),
            model: self.cfg.model.clone(),
            max_tokens: self.cfg.max_tokens,
            temperature: self.cfg.temperature,
        };
        // One local model per machine: watch and the commands the player starts take turns
        // (held until the reply, and the unload when idle_unload_secs = 0, are done).
        let _turn = take_turn(lock_path().as_deref(), self.cfg.timeout(), cancel)?;
        match self.child_bin() {
            Some(bin) if imp::BUILT => child::complete(&bin, &self.cfg, &ask, cancel),
            _ => imp::complete(&self.cfg, &ask, cancel).map(|(text, stats)| {
                set_last(stats);
                text
            }),
        }
    }
}

static LOCK_HOME: OnceLock<PathBuf> = OnceLock::new();

/// The spool root whose `state/writer/llm.lock` makes the local-model requests of every
/// writer process on this Mac take turns (the binary sets it from `--home`; unset: no lock).
pub fn set_lock_home(home: &Path) {
    let _ = LOCK_HOME.set(home.to_path_buf());
}

fn lock_path() -> Option<PathBuf> {
    LOCK_HOME
        .get()
        .map(|h| crate::watch::state_dir(h).join("llm.lock"))
}

/// Wait for the machine's local-model turn (a cross-process flock on `path`); the wait counts
/// against `timeout` and stops on `cancel`. No path, or a lock file that cannot be opened: no
/// turn to wait for.
pub fn take_turn(
    path: Option<&Path>,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<Option<crate::slots::day::Flock>> {
    let Some(p) = path else { return Ok(None) };
    let start = std::time::Instant::now();
    loop {
        match crate::slots::day::Flock::try_take(p) {
            Ok(Some(l)) => return Ok(Some(l)),
            Ok(None) => {}
            Err(_) => return Ok(None),
        }
        if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst)) {
            anyhow::bail!("cancelled (worker stopping)");
        }
        if start.elapsed() > timeout {
            anyhow::bail!(
                "the local model is busy in another writer process (waited {} s)",
                timeout.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One request to the model (also the `llm-serve` wire format: one JSON line).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ask {
    /// "words", "words_phrase" or "polish" ([`Reply`]).
    pub shape: String,
    pub system: String,
    pub prompt: String,
    pub model: String,
    pub max_tokens: u32,
    pub temperature: f64,
}

impl Ask {
    #[cfg_attr(not(all(feature = "local-llm", target_os = "macos")), allow(dead_code))]
    fn reply(&self) -> Reply {
        match self.shape.as_str() {
            "polish" => Reply::Polish,
            "words_phrase" => Reply::WordsPhrase,
            "lines" => Reply::Lines,
            _ => Reply::Words,
        }
    }
}

/// Measurements of one reply.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Stats {
    /// Seconds the model took to load for this reply (`None`: it was loaded already).
    pub load_secs: Option<f64>,
    /// Seconds from the request to the reply, load included (in the child for `llm-serve`).
    pub secs: f64,
    pub prompt_tokens: usize,
    pub completion_tokens: usize,
    /// Generation speed, tokens per second.
    pub tok_per_sec: f64,
    /// Resident memory of the process that ran the model, after the reply, MB.
    pub rss_mb: u64,
    /// Its peak resident memory so far, MB.
    pub peak_mb: u64,
    /// The child's pid (`None`: in-process).
    pub pid: Option<u32>,
    /// Seconds spent starting the child (`None`: in-process or already running).
    pub spawn_secs: Option<f64>,
}

static LAST: Mutex<Option<Stats>> = Mutex::new(None);

fn set_last(s: Stats) {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
}

/// The measurements of the last local reply in this process (eval, demos).
pub fn last_stats() -> Option<Stats> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg_attr(not(all(feature = "local-llm", target_os = "macos")), allow(dead_code))]
fn stats_on() -> bool {
    std::env::var("RADIO_WRITER_LLM_STATS").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The peak resident memory of this process so far, MB (getrusage; bytes on macOS).
pub fn peak_mb() -> u64 {
    // SAFETY: getrusage fills the struct it is given.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let b = u.ru_maxrss as u64;
    if cfg!(target_os = "macos") {
        b / 1_048_576
    } else {
        b / 1024
    }
}

/// The resident memory of a process now, MB (asks `ps`; 0 when it is gone).
pub fn rss_mb_of(pid: u32) -> u64 {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map_or(0, |kb| kb / 1024)
}

/// The writer side of `llm-serve`: one child at a time, kept in a process-wide slot.
mod child {
    use super::*;
    use anyhow::{Context, anyhow, bail};
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::time::Instant;

    pub(super) struct Server {
        child: Child,
        stdin: ChildStdin,
        lines: Receiver<String>,
        bin: PathBuf,
        idle: u64,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    pub(super) static SERVER: Mutex<Option<Server>> = Mutex::new(None);

    /// Whether a child is running now (one that exited after its idle time is reaped here).
    pub(super) fn alive() -> bool {
        let mut s = SERVER.lock().unwrap_or_else(|e| e.into_inner());
        if s.as_mut()
            .is_some_and(|x| !matches!(x.child.try_wait(), Ok(None)))
        {
            *s = None;
        }
        s.is_some()
    }

    fn spawn(bin: &PathBuf, idle: u64, low: u32) -> Result<Server> {
        let mut child = Command::new(bin)
            .args(["llm-serve", "--idle-secs", &idle.max(1).to_string()])
            .args(["--exit-below-free-pct", &low.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("start {} llm-serve", bin.display()))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let out = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("llm-serve-reader".into())
            .spawn(move || {
                for l in BufReader::new(out).lines() {
                    let Ok(l) = l else { break };
                    if tx.send(l).is_err() {
                        break;
                    }
                }
            })
            .context("start the llm-serve reader")?;
        Ok(Server {
            child,
            stdin,
            lines: rx,
            bin: bin.clone(),
            idle,
        })
    }

    #[derive(Deserialize)]
    struct Answer {
        ok: bool,
        #[serde(default)]
        text: String,
        #[serde(default)]
        error: String,
        #[serde(default)]
        stats: Stats,
    }

    pub(super) fn complete(
        bin: &PathBuf,
        cfg: &LlmCfg,
        ask: &Ask,
        cancel: Option<&AtomicBool>,
    ) -> Result<String> {
        let timeout = cfg.timeout();
        let start = Instant::now();
        let check = |what: &str| -> Result<()> {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                bail!("cancelled (worker stopping)");
            }
            if start.elapsed() > timeout {
                bail!(
                    "the local model timed out after {} s ({what})",
                    timeout.as_secs()
                );
            }
            Ok(())
        };
        // One reply at a time: wait for the slot (the wait counts against the timeout).
        let mut slot = loop {
            match SERVER.try_lock() {
                Ok(g) => break g,
                Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    check("waiting for the model")?;
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        // A child that exited (idle), or that runs another binary or idle time: replace it.
        if slot.as_mut().is_some_and(|s| {
            s.bin != *bin
                || s.idle != cfg.idle_unload_secs
                || !matches!(s.child.try_wait(), Ok(None))
        }) {
            *slot = None;
        }
        let line = serde_json::to_string(ask)? + "\n";
        let mut spawn_secs = None;
        // Twice: a child can exit (idle) between the check above and the write.
        for attempt in 0..2 {
            if slot.is_none() {
                log_idle_choice(cfg.idle_unload_secs);
                let t = Instant::now();
                *slot = Some(spawn(bin, cfg.idle_unload_secs, cfg.unload_below_free_pct)?);
                spawn_secs = Some(t.elapsed().as_secs_f64());
            }
            let s = slot.as_mut().expect("spawned");
            if s.stdin
                .write_all(line.as_bytes())
                .and_then(|_| s.stdin.flush())
                .is_ok()
            {
                break;
            }
            *slot = None;
            if attempt == 1 {
                bail!("the local model process does not take requests");
            }
        }
        let s = slot.as_mut().expect("running");
        let pid = s.child.id();
        let got = loop {
            match s.lines.recv_timeout(Duration::from_millis(100)) {
                Ok(l) => break l,
                Err(RecvTimeoutError::Timeout) => {
                    if let Err(e) = check("load and reply") {
                        *slot = None; // kills the child: its memory goes back at once
                        return Err(e);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let st = s.child.wait().ok();
                    *slot = None;
                    bail!(
                        "the local model process exited{}",
                        st.map(|x| format!(" ({x})")).unwrap_or_default()
                    );
                }
            }
        };
        if cfg.idle_unload_secs == 0 {
            *slot = None; // 0 = gone right after each reply
        }
        drop(slot);
        let a: Answer = serde_json::from_str(&got)
            .map_err(|e| anyhow!("llm-serve sent a bad line ({e}): {got:?}"))?;
        let mut stats = a.stats;
        stats.pid = Some(pid);
        stats.spawn_secs = spawn_secs;
        stats.secs = start.elapsed().as_secs_f64();
        set_last(stats);
        if !a.ok {
            bail!("{}", a.error);
        }
        Ok(a.text)
    }
}

/// `radio-writer llm-serve`: the model's process. Reads one JSON [`Ask`] per stdin line, answers
/// one JSON line `{"ok", "text" | "error", "stats"}` on stdout, and exits after `idle` without a
/// request (or when stdin closes: the writer went away). The model loads on the first request.
pub fn serve(idle: Duration, low_free_pct: u32) -> Result<()> {
    use std::io::{BufRead, Write};
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines() {
            let Ok(l) = l else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let mut out = std::io::stdout().lock();
    let mut last = std::time::Instant::now();
    loop {
        // L3: wake every second while idle: exit after `idle`, or at once when the Mac runs
        // low on memory (the voice is rendering): the model loads again in a few seconds from
        // the page cache, swapping costs far more.
        let wait = idle
            .saturating_sub(last.elapsed())
            .min(Duration::from_secs(1));
        let line = match rx.recv_timeout(wait) {
            Ok(l) => l,
            Err(RecvTimeoutError::Timeout) => {
                if last.elapsed() >= idle {
                    if stats_on() {
                        eprintln!("local-llm: llm-serve exits (idle {} s)", idle.as_secs());
                    }
                    return Ok(());
                }
                if low_free_pct > 0
                    && let Some(free) = memory_free_pct()
                    && free < low_free_pct
                {
                    if stats_on() {
                        eprintln!(
                            "local-llm: llm-serve exits (memory free {free}% < {low_free_pct}%, idle {} s)",
                            last.elapsed().as_secs()
                        );
                    }
                    return Ok(());
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Ask>(&line) {
            Err(e) => serde_json::json!({"ok": false, "error": format!("bad request: {e}")}),
            Ok(ask) => {
                // The writer enforces the real timeout (it kills this process); the model stays
                // for this process's whole life.
                let cfg = LlmCfg {
                    model: ask.model.clone(),
                    max_tokens: ask.max_tokens,
                    temperature: ask.temperature,
                    timeout_secs: 3600,
                    idle_unload_secs: u64::MAX / 4,
                    ..LlmCfg::default()
                };
                match imp::complete(&cfg, &ask, None) {
                    Ok((text, stats)) => {
                        serde_json::json!({"ok": true, "text": text, "stats": stats})
                    }
                    Err(e) => serde_json::json!({"ok": false, "error": format!("{e:#}")}),
                }
            }
        };
        writeln!(out, "{answer}")?;
        out.flush()?;
        last = std::time::Instant::now();
    }
}

/// The machine's RAM in GB (`sysctl hw.memsize`); `None` when it cannot be read.
pub fn ram_gb() -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        let mut v: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        // SAFETY: sysctlbyname writes at most `len` bytes into `v`; the name is NUL-terminated.
        let r = unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut v as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0 && v > 0).then(|| v as f64 / (1024.0 * 1024.0 * 1024.0))
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// `idle_unload_secs` when the config does not set it, by the machine's RAM: 16 GB or less = 0
/// (the model leaves right after each reply: with the voice model it would not fit), more =
/// 300 s.
pub fn auto_idle_unload_secs(ram_gb: f64) -> u64 {
    if ram_gb <= 16.5 { 0 } else { 300 }
}

/// [`auto_idle_unload_secs`] for this machine (16 GB, the cautious one, when unknown).
pub fn default_idle_unload_secs() -> u64 {
    auto_idle_unload_secs(ram_gb().unwrap_or(16.0))
}

/// Say once per process how long the local model stays after a reply, and why.
#[cfg_attr(not(all(feature = "local-llm", target_os = "macos")), allow(dead_code))]
fn log_idle_choice(idle: u64) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let ram = ram_gb().unwrap_or(16.0);
        let auto = auto_idle_unload_secs(ram);
        let what = match idle {
            0 => "unloads right after each reply".to_string(),
            s => format!("unloads after {s} s idle"),
        };
        let why = if idle == auto {
            format!("auto for a {ram:.0} GB machine")
        } else {
            format!("[writer.llm] idle_unload_secs; auto for this {ram:.0} GB machine is {auto} s")
        };
        eprintln!("local-llm: the model {what} ({why})");
    });
}

/// The system's free memory, percent (macOS `kern.memorystatus_level`, what `memory_pressure`
/// prints as "memory free percentage"); `None` elsewhere.
pub fn memory_free_pct() -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let mut v: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>();
        // SAFETY: sysctlbyname writes at most `len` bytes into `v`; the name is NUL-terminated.
        let r = unsafe {
            libc::sysctlbyname(
                c"kern.memorystatus_level".as_ptr(),
                (&mut v as *mut libc::c_int).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0).then_some(v.max(0) as u32)
    }
    #[cfg(not(target_os = "macos"))]
    None
}

#[cfg(not(all(feature = "local-llm", target_os = "macos")))]
mod imp {
    use super::*;

    pub const BUILT: bool = false;

    pub fn complete(_: &LlmCfg, _: &Ask, _: Option<&AtomicBool>) -> Result<(String, Stats)> {
        anyhow::bail!("the local model is not in this build (built without the local-llm feature)")
    }

    /// Nothing is ever loaded.
    pub fn loaded() -> bool {
        false
    }
}

#[cfg(all(feature = "local-llm", target_os = "macos"))]
mod imp {
    use super::*;
    use anyhow::{Context, anyhow, bail};
    use mistralrs::{
        Constraint, GgufModelBuilder, Model, RequestBuilder, StopTokens, TextMessageRole,
        TokenSource,
    };
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, OnceLock};
    use std::time::Instant;

    pub const BUILT: bool = true;

    /// The loaded model, its file, and when it last answered.
    struct Slot {
        path: PathBuf,
        model: Arc<Model>,
        rt: Arc<tokio::runtime::Runtime>,
        last_used: Instant,
        idle: Duration,
    }

    fn slot() -> &'static Mutex<Option<Slot>> {
        static SLOT: OnceLock<Mutex<Option<Slot>>> = OnceLock::new();
        SLOT.get_or_init(|| Mutex::new(None))
    }

    /// Held for a whole reply (load and generation): one reply at a time in this process, and
    /// the idle reaper never drops the model under a running reply.
    static RUN: Mutex<()> = Mutex::new(());

    pub fn loaded() -> bool {
        slot().lock().map(|s| s.is_some()).unwrap_or(false)
    }

    /// One thread, started with the first load: drops the model once it has been idle for its
    /// `idle_unload_secs`.
    fn start_reaper() {
        static STARTED: OnceLock<()> = OnceLock::new();
        STARTED.get_or_init(|| {
            std::thread::Builder::new()
                .name("local-llm-unload".into())
                .spawn(|| {
                    loop {
                        std::thread::sleep(Duration::from_secs(1));
                        // A reply is running: not idle.
                        let Ok(_busy) = RUN.try_lock() else { continue };
                        let mut s = slot().lock().unwrap_or_else(|e| e.into_inner());
                        if s.as_ref().is_some_and(|x| x.last_used.elapsed() >= x.idle) {
                            let old = s.take();
                            drop(s);
                            drop(old);
                            if stats_on() {
                                eprintln!("local-llm: unloaded (idle)");
                            }
                        }
                    }
                })
                .ok();
        });
    }

    /// Runs `fut` on `rt`, polling `cancel` and the deadline every 100 ms.
    fn bounded<T>(
        rt: &tokio::runtime::Runtime,
        fut: impl std::future::Future<Output = Result<T>>,
        cancel: Option<&AtomicBool>,
        start: Instant,
        timeout: Duration,
        what: &str,
    ) -> Result<T> {
        rt.block_on(async {
            tokio::pin!(fut);
            loop {
                tokio::select! {
                    r = &mut fut => break r,
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {
                        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                            break Err(anyhow!("cancelled (worker stopping)"));
                        }
                        if start.elapsed() > timeout {
                            break Err(anyhow!("the local model timed out after {} s ({what})", timeout.as_secs()));
                        }
                    }
                }
            }
        })
    }

    fn load(
        path: &std::path::Path,
        cancel: Option<&AtomicBool>,
        start: Instant,
        timeout: Duration,
    ) -> Result<(Arc<Model>, Arc<tokio::runtime::Runtime>)> {
        if !path.is_file() {
            bail!(
                "the local model file is missing: {} (run: radio-writer models download)",
                path.display()
            );
        }
        let dir = path
            .parent()
            .ok_or_else(|| anyhow!("bad model path"))?
            .to_string_lossy()
            .to_string();
        let file = path
            .file_name()
            .ok_or_else(|| anyhow!("bad model path"))?
            .to_string_lossy()
            .to_string();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .context("start the local model's runtime")?;
        let t = Instant::now();
        let model = bounded(
            &rt,
            async {
                GgufModelBuilder::new(dir, vec![file])
                    .with_token_source(TokenSource::None)
                    .with_max_num_seqs(1)
                    .with_prefix_cache_n(None)
                    .build()
                    .await
                    .map_err(|e| anyhow!("load {}: {e}", path.display()))
            },
            cancel,
            start,
            timeout,
            "loading the model",
        )?;
        if stats_on() {
            eprintln!(
                "local-llm: loaded {} in {:.2} s (RSS {} MB, peak {} MB)",
                path.display(),
                t.elapsed().as_secs_f64(),
                rss_mb_of(std::process::id()),
                peak_mb()
            );
        }
        Ok((Arc::new(model), Arc::new(rt)))
    }

    type Loaded = (Arc<Model>, Arc<tokio::runtime::Runtime>, Option<f64>);

    /// The model for `cfg` (and its load time when it loaded now), loading it (or a different
    /// file) when needed.
    fn get(cfg: &LlmCfg, cancel: Option<&AtomicBool>, start: Instant) -> Result<Loaded> {
        let path = model_path(&cfg.model).map_err(anyhow::Error::msg)?;
        let mut s = slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(x) = s.as_mut()
            && x.path == path
        {
            x.last_used = Instant::now();
            x.idle = Duration::from_secs(cfg.idle_unload_secs);
            return Ok((x.model.clone(), x.rt.clone(), None));
        }
        // A different file: free the old one first (RAM is shared with the TTS).
        let old = s.take();
        drop(old);
        let t = Instant::now();
        let (model, rt) = load(&path, cancel, start, cfg.timeout())?;
        let load_secs = t.elapsed().as_secs_f64();
        *s = Some(Slot {
            path,
            model: model.clone(),
            rt: rt.clone(),
            last_used: Instant::now(),
            idle: Duration::from_secs(cfg.idle_unload_secs),
        });
        drop(s);
        start_reaper();
        Ok((model, rt, Some(load_secs)))
    }

    fn touch(cfg: &LlmCfg) {
        let mut s = slot().lock().unwrap_or_else(|e| e.into_inner());
        if cfg.idle_unload_secs == 0 {
            let old = s.take();
            drop(s);
            drop(old);
        } else if let Some(x) = s.as_mut() {
            x.last_used = Instant::now();
        }
    }

    pub fn complete(
        cfg: &LlmCfg,
        ask: &Ask,
        cancel: Option<&AtomicBool>,
    ) -> Result<(String, Stats)> {
        let start = Instant::now();
        let timeout = cfg.timeout();
        // One reply at a time (the wait counts against the timeout).
        let _run = loop {
            match RUN.try_lock() {
                Ok(g) => break g,
                Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                        bail!("cancelled (worker stopping)");
                    }
                    if start.elapsed() > timeout {
                        bail!(
                            "the local model timed out after {} s (waiting for the model)",
                            timeout.as_secs()
                        );
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        let r = reply(cfg, ask, cancel, start);
        touch(cfg);
        r
    }

    fn reply(
        cfg: &LlmCfg,
        ask: &Ask,
        cancel: Option<&AtomicBool>,
        start: Instant,
    ) -> Result<(String, Stats)> {
        let shape = ask.reply();
        let (model, rt, load_secs) = get(cfg, cancel, start)?;
        let req = RequestBuilder::new()
            .add_message(TextMessageRole::System, &ask.system)
            .add_message(TextMessageRole::User, &ask.prompt)
            .enable_thinking(false)
            .set_constraint(Constraint::JsonSchema(shape.schema()))
            .set_sampler_max_len(cfg.max_tokens as usize)
            // Qwen3's <|endoftext|> and <|im_end|>: the schema ends the object with <|endoftext|>,
            // which the chat template does not list as a stop token.
            .set_sampler_stop_toks(StopTokens::Ids(vec![151643, 151645]))
            .set_sampler_temperature(cfg.temperature)
            .set_sampler_topp(0.8)
            .set_sampler_topk(20);
        let t = Instant::now();
        let resp = bounded(
            &rt,
            async {
                model
                    .send_chat_request(req)
                    .await
                    .map_err(|e| anyhow!("local model: {e}"))
            },
            cancel,
            start,
            cfg.timeout(),
            "generating",
        )?;
        drop(model);
        let u = &resp.usage;
        let stats = Stats {
            load_secs,
            secs: start.elapsed().as_secs_f64(),
            prompt_tokens: u.prompt_tokens,
            completion_tokens: u.completion_tokens,
            tok_per_sec: u.avg_compl_tok_per_sec as f64,
            rss_mb: rss_mb_of(std::process::id()),
            peak_mb: peak_mb(),
            pid: None,
            spawn_secs: None,
        };
        if stats_on() {
            eprintln!(
                "local-llm: reply {} prompt + {} completion tokens in {:.2} s ({:.1} tok/s generate, {:.0} tok/s prompt; RSS {} MB, peak {} MB)",
                u.prompt_tokens,
                u.completion_tokens,
                t.elapsed().as_secs_f64(),
                u.avg_compl_tok_per_sec,
                u.avg_prompt_tok_per_sec,
                stats.rss_mb,
                stats.peak_mb
            );
        }
        let choice = resp.choices.first();
        let text = choice
            .and_then(|c| c.message.content.clone())
            .unwrap_or_default();
        if stats_on() {
            let ok = serde_json::from_str::<serde_json::Value>(text.trim()).is_ok_and(|v| {
                v.as_object().is_some_and(|o| {
                    shape.schema()["required"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|k| k.as_str())
                        .all(|k| o.get(k).is_some_and(|x| x.is_string()))
                })
            });
            eprintln!("local-llm: json {}", if ok { "ok" } else { "BAD" });
        }
        if std::env::var("RADIO_WRITER_LLM_STATS").is_ok_and(|v| v == "2") {
            eprintln!("local-llm: raw reply {text:?}");
        }
        if choice.is_some_and(|c| c.finish_reason == "length") {
            bail!(
                "the local model's reply was cut at max_tokens = {}",
                cfg.max_tokens
            );
        }
        if text.trim().is_empty() {
            bail!("the local model gave an empty reply");
        }
        Ok((text, stats))
    }
}

/// Stop the `llm-serve` child now, if one runs (its memory goes back at once).
pub fn stop() {
    let old = child::SERVER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    drop(old);
}

/// Whether a local model is in memory now: a running `llm-serve` child, or one loaded in this
/// process (tests, `doctor`).
pub fn loaded() -> bool {
    child::alive() || imp::loaded()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that ask a `Local` take turns: [`last_model`] is process-wide.
    static ASKING: Mutex<()> = Mutex::new(());

    #[test]
    fn memory_free_is_read_on_macos() {
        if cfg!(target_os = "macos") {
            let f = memory_free_pct().expect("kern.memorystatus_level");
            assert!((1..=100).contains(&f), "{f}");
        }
    }

    /// Review fix: one local model per machine: a second writer process waits for its turn
    /// (the wait counts against the timeout), then gets it.
    #[test]
    fn writer_processes_take_turns_with_the_local_model() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("state/writer/llm.lock");
        let held = take_turn(Some(&p), Duration::from_secs(1), None)
            .unwrap()
            .unwrap();
        let e = take_turn(Some(&p), Duration::from_millis(200), None)
            .err()
            .unwrap();
        assert!(
            format!("{e}").contains("busy in another writer process"),
            "{e}"
        );
        let stop = AtomicBool::new(true);
        let e = take_turn(Some(&p), Duration::from_secs(5), Some(&stop))
            .err()
            .unwrap();
        assert!(format!("{e}").contains("cancelled"), "{e}");
        let p2 = p.clone();
        let waiter = std::thread::spawn(move || {
            take_turn(Some(&p2), Duration::from_secs(5), None)
                .unwrap()
                .is_some()
        });
        std::thread::sleep(Duration::from_millis(150));
        drop(held);
        assert!(waiter.join().unwrap());
        assert!(take_turn(None, Duration::ZERO, None).unwrap().is_none());
    }

    #[test]
    fn model_names_and_paths() {
        let p = model_path("").unwrap();
        assert!(
            p.ends_with("models/llm/Qwen3-4B-Instruct-2507-Q4_K_M.gguf"),
            "{p:?}"
        );
        assert_eq!(model_path("Qwen3-4B").unwrap(), p);
        assert!(
            model_path("qwen3-1.7b")
                .unwrap()
                .ends_with("models/llm/Qwen3-1.7B-Q8_0.gguf")
        );
        assert_eq!(model_path("/x/y.gguf").unwrap(), PathBuf::from("/x/y.gguf"));
        assert!(model_path("gpt-9").unwrap_err().contains("qwen3-1.7b"));
    }

    /// L3: local words carry the model's name (script v1 `model`), and `origin: local`.
    #[test]
    fn local_words_name_their_model() {
        let _turn = ASKING.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(model_label(""), "qwen3-4b-instruct-2507-q4_k_m");
        assert_eq!(model_label("qwen3-1.7b"), "qwen3-1.7b-q8_0");
        assert_eq!(model_label("/x/My-Model.gguf"), "my-model");
        let l = Local {
            cfg: LlmCfg {
                model: "/nonexistent/test-model.gguf".into(),
                ..Default::default()
            },
            mode: Mode::InProcess,
            guard: false,
        };
        assert!(l.complete("s", "p", None).is_err());
        assert_eq!(Origin::Local.model().as_deref(), Some("test-model"));
        assert_eq!(Origin::Claude.model(), None);
        let mut s = crate::script::Script::new(
            "x",
            "news",
            50,
            chrono::Utc::now(),
            chrono::Duration::hours(1),
            20.0,
            "Words.".into(),
            vec![],
        );
        crate::script::label(&mut s, Origin::Local, None);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            (v["origin"].as_str(), v["model"].as_str()),
            (Some("local"), Some("test-model"))
        );
        crate::script::label(&mut s, Origin::Template, Some("x"));
        assert!(serde_json::to_value(&s).unwrap().get("model").is_none());
    }

    #[test]
    fn the_schemas_ask_for_text_and_title() {
        let s = Reply::Words.schema();
        assert_eq!(s["required"], serde_json::json!(["text", "title"]));
        let p = Reply::Polish.schema();
        assert_eq!(p["required"], serde_json::json!(["text", "title", "notes"]));
    }

    /// The unit-test binary is not radio-writer: in-process by default.
    #[test]
    fn tests_run_the_model_in_process() {
        let _turn = ASKING.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(Local::new(LlmCfg::default()).child_bin(), None);
        let l = Local {
            cfg: LlmCfg::default(),
            mode: Mode::Child("/x/radio-writer".into()),
            guard: false,
        };
        assert_eq!(l.child_bin(), Some(PathBuf::from("/x/radio-writer")));
    }

    /// A child binary that does not exist is an error, not a panic or a hang.
    #[cfg(all(feature = "local-llm", target_os = "macos"))]
    #[test]
    fn a_missing_child_binary_is_an_error() {
        let _turn = ASKING.lock().unwrap_or_else(|e| e.into_inner());
        let l = Local {
            cfg: LlmCfg::default(),
            mode: Mode::Child("/nonexistent/radio-writer".into()),
            guard: false,
        };
        let e = format!("{:#}", l.complete("s", "p", None).unwrap_err());
        assert!(e.contains("llm-serve"), "{e}");
    }

    #[cfg(not(all(feature = "local-llm", target_os = "macos")))]
    #[test]
    fn without_the_feature_it_is_an_error() {
        let _turn = ASKING.lock().unwrap_or_else(|e| e.into_inner());
        let l = Local::new(LlmCfg::default());
        let e = l.complete("s", "p", None).unwrap_err().to_string();
        assert!(e.contains("local-llm"), "{e}");
    }
}
