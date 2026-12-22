//! The studio's child processes: `radio-writer git-news`, `radio-writer
//! routine <name>`, `radio-writer retro --period day|week` (also run to
//! regenerate a script) and `radio-voice render`. Each runs on its own thread, so the UI
//! never waits. Its stdout and stderr go to `$RADIO_HOME/logs/<tool>.log`;
//! when it ends, a one-line result (or its last stderr line) comes back.
//!
//! Binaries: `$RADIO_WRITER_BIN` / `$RADIO_VOICE_BIN`, then PATH, then
//! `<git top level>/<track>/target/release/radio-<track>`
//! ([`crate::settings::locate`]).
//!
//! Every child runs in its own process group. When the studio goes away
//! ([`Jobs::shutdown`], also on drop) each group gets SIGTERM, then SIGKILL,
//! so no writer or voice keeps running (or writes files) after the player
//! quits.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Local;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum JobKind {
    GitNews,
    /// `routine <name>` (the contract value: station_id, time_check, ...).
    Routine(String),
    /// `retro --period <day|week>`.
    Retro(String),
    /// Writing this script id again.
    Regenerate(String),
    /// Rendering this script id.
    Render(String),
    /// `plan --slot <id>` (true: `--regenerate`): the writer fills a slot.
    Plan(String, bool),
}

impl JobKind {
    pub fn tool(&self) -> &'static str {
        match self {
            JobKind::Render(_) => "voice",
            _ => "writer",
        }
    }

    pub fn name(&self) -> String {
        match self {
            JobKind::GitNews => "git-news".into(),
            JobKind::Routine(r) => format!("routine {}", r.replace('_', " ")),
            JobKind::Retro(p) => format!("retro {p}"),
            JobKind::Regenerate(id) => format!("regenerate {id}"),
            JobKind::Render(id) => format!("render {id}"),
            JobKind::Plan(id, false) => format!("fill {id}"),
            JobKind::Plan(id, true) => format!("regenerate {id}"),
        }
    }
}

/// A job that ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub kind: JobKind,
    pub ok: bool,
    /// One line for the panel.
    pub message: String,
    pub seconds: f64,
    /// `radio-voice` has no `render` command (voice V2 adds it).
    pub no_render: bool,
    /// The tool does not know this command (an older writer): the message
    /// says "writer: command not available".
    pub unavailable: bool,
    /// The scripts a writer job wrote (in its out dir), oldest name first.
    pub new_scripts: Vec<PathBuf>,
}

struct Running {
    kind: JobKind,
    started: Instant,
    /// The writer's out dir, and its scripts before the job, to name what
    /// it wrote.
    out_dir: PathBuf,
    scripts_before: HashSet<String>,
}

/// The message shown when the voice cannot render.
pub const NO_RENDER: &str = "voice: render not available";

/// True for a command-line tool's "no such command" answer (clap: exit 2
/// with "unrecognized subcommand", "invalid value", "unexpected argument").
pub fn is_unavailable(line: &str) -> bool {
    let l = line.to_lowercase();
    [
        "unrecognized subcommand",
        "invalid value",
        "unexpected argument",
        "unknown command",
    ]
    .iter()
    .any(|w| l.contains(w))
}

/// The `--out-dir` among a job's arguments.
fn out_dir_of(args: &[String]) -> Option<PathBuf> {
    args.iter()
        .position(|a| a == "--out-dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
}

pub struct Jobs {
    pub logs: PathBuf,
    pub scripts: PathBuf,
    running: Vec<Running>,
    tx: Sender<(JobKind, bool, String, bool)>,
    rx: Receiver<(JobKind, bool, String, bool)>,
    /// The writer's `plan --json-progress` events, as they arrive.
    progress_tx: Sender<serde_json::Value>,
    progress_rx: Receiver<serde_json::Value>,
    /// Some(false) once the voice said it cannot render.
    pub render_available: Option<bool>,
    /// The binary per tool ("writer", "voice") when set (tests and demos
    /// point these at the stand-ins); else it is looked up.
    pub bins: HashMap<&'static str, PathBuf>,
    children: Arc<Mutex<Children>>,
}

/// The children alive now (pid = process group id), shared with the job
/// threads. Once `stopping`, no thread starts a new child.
#[derive(Default)]
struct Children {
    pids: HashMap<JobKind, u32>,
    stopping: bool,
    /// Writer jobs holding until the voice is done recording.
    waiting: std::collections::HashSet<JobKind>,
}

/// How long a writer job holds for the voice at most (then it runs anyway).
pub const VOICE_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(180);

/// The voice is recording now: `status/voice.status.json` (next to `logs/`)
/// says `working` and is fresh. The writer's model and the voice's are not
/// loaded together (16 GB machines freeze), so writer jobs wait for this.
pub fn voice_busy(logs: &Path) -> bool {
    let Some(home) = logs.parent() else {
        return false;
    };
    let Ok(b) = std::fs::read(home.join("status").join("voice.status.json")) else {
        return false;
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) else {
        return false;
    };
    let fresh = v["updated_at"]
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .is_some_and(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() < 90);
    fresh && v["state"].as_str() == Some("working")
}

fn signal_groups(pids: &[u32], sig: libc::c_int) {
    for &pid in pids {
        // SAFETY: kill(2) with a negative pid signals that process group.
        unsafe {
            libc::kill(-(pid as libc::pid_t), sig);
        }
    }
}

fn names(dir: &Path) -> HashSet<String> {
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(crate::jingles::SCRIPT_SUFFIX))
                .collect()
        })
        .unwrap_or_default()
}

impl Jobs {
    pub fn new(logs: PathBuf, scripts: PathBuf) -> Self {
        let (tx, rx) = channel();
        let (progress_tx, progress_rx) = channel();
        Self {
            logs,
            scripts,
            running: vec![],
            tx,
            rx,
            progress_tx,
            progress_rx,
            render_available: None,
            bins: HashMap::new(),
            children: Arc::default(),
        }
    }

    /// Stops every running child (its whole process group): SIGTERM, up
    /// to 2 s for it to end, then SIGKILL. Later `start`s refuse.
    pub fn shutdown(&mut self) {
        let pids: Vec<u32> = {
            let mut c = self.children.lock().unwrap_or_else(|e| e.into_inner());
            c.stopping = true;
            c.pids.values().copied().collect()
        };
        if pids.is_empty() {
            return;
        }
        signal_groups(&pids, libc::SIGTERM);
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let left = self
                .children
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pids
                .len();
            if left == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // The group may outlive its leader (a shell's `sleep`): always
        // finish it off.
        signal_groups(&pids, libc::SIGKILL);
    }

    pub fn default_dirs() -> Self {
        let home = crate::home::radio_home();
        Self::new(home.join("logs"), home.join("scripts"))
    }

    pub fn running(&self, kind: &JobKind) -> bool {
        self.running.iter().any(|r| &r.kind == kind)
    }

    pub fn any_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// Script ids being written again, and since when.
    pub fn regenerating(&self) -> HashMap<String, Instant> {
        self.running
            .iter()
            .filter_map(|r| match &r.kind {
                JobKind::Regenerate(id) => Some((id.clone(), r.started)),
                _ => None,
            })
            .collect()
    }

    /// Script ids being rendered, and since when.
    pub fn rendering(&self) -> HashMap<String, Instant> {
        self.running
            .iter()
            .filter_map(|r| match &r.kind {
                JobKind::Render(id) => Some((id.clone(), r.started)),
                _ => None,
            })
            .collect()
    }

    /// What runs now, for the panel: "git-news 4 s".
    /// The running jobs with how long each has run.
    pub fn running_for(&self, now: Instant) -> Vec<(JobKind, std::time::Duration)> {
        self.running
            .iter()
            .map(|r| (r.kind.clone(), now.saturating_duration_since(r.started)))
            .collect()
    }

    pub fn summary(&self, now: Instant) -> Vec<String> {
        let waiting = self
            .children
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .waiting
            .clone();
        self.running
            .iter()
            .map(|r| {
                let held = if waiting.contains(&r.kind) {
                    " (waits for the voice)"
                } else {
                    ""
                };
                format!(
                    "{} {} s{held}",
                    r.kind.name(),
                    now.saturating_duration_since(r.started).as_secs()
                )
            })
            .collect()
    }

    /// This job is holding for the voice to finish recording.
    pub fn waits_for_voice(&self, kind: &JobKind) -> bool {
        self.children
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .waiting
            .contains(kind)
    }

    /// Starts `radio-<tool> args...` for `kind`. Err: a one-line reason
    /// (the binary is missing, or it is already running).
    pub fn start(&mut self, kind: JobKind, args: Vec<String>) -> Result<(), String> {
        if self.running(&kind) {
            return Err(format!("{} is already running", kind.name()));
        }
        if matches!(kind, JobKind::Render(_)) && self.render_available == Some(false) {
            return Err(NO_RENDER.into());
        }
        let found = match self.bins.get(kind.tool()) {
            Some(bin) => Ok(bin.clone()),
            None => crate::settings::locate(kind.tool()),
        };
        let bin = match found {
            Ok(bin) => bin,
            Err(why) if matches!(kind, JobKind::Render(_)) => {
                return Err(format!("{NO_RENDER} ({why})"));
            }
            Err(why) => return Err(format!("{}: {why}", kind.tool())),
        };
        self.start_bin(kind, bin, args)
    }

    /// Starts `bin args...` for `kind` (the binary already found).
    pub fn start_bin(
        &mut self,
        kind: JobKind,
        bin: PathBuf,
        args: Vec<String>,
    ) -> Result<(), String> {
        std::fs::create_dir_all(&self.logs).map_err(|e| format!("logs/: {e}"))?;
        let log_path = self.logs.join(format!("{}.log", kind.tool()));
        let tx = self.tx.clone();
        let probe_render = matches!(kind, JobKind::Render(_)) && self.render_available.is_none();
        if self
            .children
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stopping
        {
            return Err("the studio is shutting down".into());
        }
        let k = kind.clone();
        let out_dir = out_dir_of(&args).unwrap_or_else(|| self.scripts.clone());
        let children = Arc::clone(&self.children);
        let progress = matches!(kind, JobKind::Plan(..)).then(|| self.progress_tx.clone());
        let hold = (kind.tool() == "writer").then(|| self.logs.clone());
        std::thread::spawn(move || {
            // A writer job waits while the voice records (never both models at once).
            if let Some(logs) = hold {
                let since = Instant::now();
                while voice_busy(&logs) && since.elapsed() < VOICE_WAIT_MAX {
                    {
                        let mut c = children.lock().unwrap_or_else(|e| e.into_inner());
                        if c.stopping {
                            break;
                        }
                        c.waiting.insert(k.clone());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                children
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .waiting
                    .remove(&k);
            }
            let (ok, line, no_render) = run_one(
                &bin,
                &args,
                &log_path,
                &k,
                probe_render,
                &children,
                progress,
            );
            let _ = tx.send((k, ok, line, no_render));
        });
        self.running.push(Running {
            scripts_before: names(&out_dir),
            out_dir,
            kind,
            started: Instant::now(),
        });
        Ok(())
    }

    /// The writer's progress events (`slot`, `error`, ...) since the last
    /// look, in order. Each is also in `logs/writer.log`.
    pub fn progress(&mut self) -> Vec<serde_json::Value> {
        self.progress_rx.try_iter().collect()
    }

    /// Jobs that ended since the last look.
    pub fn poll(&mut self, now: Instant) -> Vec<Done> {
        let mut out = vec![];
        while let Ok((kind, ok, line, no_render)) = self.rx.try_recv() {
            let Some(i) = self.running.iter().position(|r| r.kind == kind) else {
                continue;
            };
            let r = self.running.remove(i);
            let seconds = now.saturating_duration_since(r.started).as_secs_f64();
            if no_render {
                self.render_available = Some(false);
            } else if matches!(kind, JobKind::Render(_)) {
                self.render_available = Some(true);
            }
            let unavailable = !ok && !no_render && is_unavailable(&line);
            let mut new: Vec<String> = if ok && kind.tool() == "writer" {
                names(&r.out_dir)
                    .difference(&r.scripts_before)
                    .cloned()
                    .collect()
            } else {
                vec![]
            };
            new.sort();
            let new_scripts: Vec<PathBuf> = new.iter().map(|n| r.out_dir.join(n)).collect();
            let new: Vec<String> = new
                .iter()
                .map(|n| {
                    n.trim_end_matches(crate::jingles::SCRIPT_SUFFIX)
                        .to_string()
                })
                .collect();
            let message = if no_render {
                NO_RENDER.to_string()
            } else if unavailable {
                format!("{}: command not available ({})", kind.tool(), kind.name())
            } else if !ok {
                format!("{}: {line}", kind.name())
            } else if kind.tool() == "writer" {
                if new.is_empty() {
                    format!("{}: no new script ({:.0} s)", kind.name(), seconds)
                } else {
                    format!(
                        "{}: wrote {} ({:.0} s)",
                        kind.name(),
                        new.join(", "),
                        seconds
                    )
                }
            } else {
                format!("{}: voiced ({:.0} s)", kind.name(), seconds)
            };
            out.push(Done {
                kind,
                ok: ok && !no_render,
                message,
                seconds,
                no_render,
                unavailable,
                new_scripts,
            });
        }
        out
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Runs one job to its end. Returns (succeeded, one line, render missing).
/// With `progress`, its stdout is read line by line (still copied to the
/// log) and every JSON object line is sent there.
fn run_one(
    bin: &Path,
    args: &[String],
    log_path: &Path,
    kind: &JobKind,
    probe_render: bool,
    children: &Mutex<Children>,
    progress: Option<Sender<serde_json::Value>>,
) -> (bool, String, bool) {
    let open_log = || {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
    };
    let Ok(mut log) = open_log() else {
        return (false, format!("cannot open {}", log_path.display()), false);
    };
    let _ = writeln!(
        log,
        "--- {} {} {}",
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        bin.display(),
        args.join(" ")
    );
    if probe_render {
        // `render --help` fails on a voice without the render command.
        let probe = Command::new(bin)
            .args(["render", "--help"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !probe.is_ok_and(|s| s.success()) {
            let _ = writeln!(log, "{NO_RENDER}: `render --help` failed");
            return (false, NO_RENDER.into(), true);
        }
    }
    let stdout = if progress.is_some() {
        Stdio::piped()
    } else {
        open_log()
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null())
    };
    // Spawn under the lock, so shutdown either sees this child or stops
    // it from starting.
    let mut child = {
        let mut c = children.lock().unwrap_or_else(|e| e.into_inner());
        if c.stopping {
            return (false, "stopped: the player quit".into(), false);
        }
        let child = Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn();
        match child {
            Ok(child) => {
                c.pids.insert(kind.clone(), child.id());
                child
            }
            Err(e) => return (false, format!("cannot run {}: {e}", bin.display()), false),
        }
    };
    let reader = match (child.stdout.take(), progress) {
        (Some(out), Some(tx)) => {
            let mut copy = open_log().ok();
            Some(std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(f) = copy.as_mut() {
                        let _ = writeln!(f, "{line}");
                    }
                    if let Ok(v @ serde_json::Value::Object(_)) = serde_json::from_str(&line) {
                        let _ = tx.send(v);
                    }
                }
            }))
        }
        _ => None,
    };
    let mut last = String::new();
    if let Some(err) = child.stderr.take() {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            let _ = writeln!(log, "{line}");
            if !line.trim().is_empty() {
                last = line.trim().to_string();
            }
        }
    }
    if let Some(r) = reader {
        let _ = r.join();
    }
    let waited = child.wait();
    children
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pids
        .remove(kind);
    match waited {
        Ok(status) if status.success() => (true, last, false),
        Ok(status) => {
            let _ = writeln!(log, "--- {} exited: {status}", kind.name());
            let why = if last.is_empty() {
                format!("failed ({status})")
            } else {
                last
            };
            (false, why, false)
        }
        Err(e) => (false, format!("{e}"), false),
    }
}

/// `radio-writer git-news --repo <repo> --max 1 --out-dir <scripts>`.
pub fn git_news_args(repo: &Path, scripts: &Path) -> Vec<String> {
    vec![
        "git-news".into(),
        "--repo".into(),
        repo.display().to_string(),
        "--max".into(),
        "1".into(),
        "--out-dir".into(),
        scripts.display().to_string(),
    ]
}

/// `radio-writer routine <name> --out-dir <dir>` (name as the contract
/// says it: station_id is passed as station-id).
pub fn routine_args(routine: &str, out: &Path) -> Vec<String> {
    vec![
        "routine".into(),
        crate::kind::routine_arg(routine),
        "--out-dir".into(),
        out.display().to_string(),
    ]
}

/// `radio-writer retro --period <day|week> [--repo <repo>] --out-dir <dir>`.
pub fn retro_args(period: &str, repo: Option<&Path>, out: &Path) -> Vec<String> {
    let mut v = vec!["retro".into(), "--period".into(), period.into()];
    if let Some(repo) = repo {
        v.push("--repo".into());
        v.push(repo.display().to_string());
    }
    v.push("--out-dir".into());
    v.push(out.display().to_string());
    v
}

/// `radio-writer plan --slot <id> --json-progress [--regenerate]`.
pub fn plan_args(slot: &str, regenerate: bool) -> Vec<String> {
    let mut v: Vec<String> = vec![
        "plan".into(),
        "--slot".into(),
        slot.into(),
        "--json-progress".into(),
    ];
    if regenerate {
        v.push("--regenerate".into());
    }
    v
}

/// `radio-voice render <script> --out-dir <segments>`.
pub fn render_args(script: &Path, segments: &Path) -> Vec<String> {
    vec![
        "render".into(),
        script.display().to_string(),
        "--out-dir".into(),
        segments.display().to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitting_stops_the_children_and_their_children() {
        let dir = crate::settings::tests::temp_dir("jobs-quit");
        let bin = dir.join("slow-voice");
        let out = dir.join("wrote");
        std::fs::write(
            &bin,
            format!("#!/bin/sh\nsleep 1.5\ntouch '{}'\n", out.display()),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let mut jobs = Jobs::new(dir.join("logs"), dir.join("scripts"));
        jobs.render_available = Some(true);
        jobs.start_bin(JobKind::Render("x".into()), bin, vec![])
            .unwrap();
        // Wait until the child runs.
        let until = Instant::now() + Duration::from_secs(5);
        while jobs.children.lock().unwrap().pids.is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let pid = *jobs.children.lock().unwrap().pids.values().next().unwrap();
        let t = Instant::now();
        drop(jobs);
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        // No one is left in its process group (the shell's sleep included).
        let alive = || unsafe { libc::kill(-(pid as libc::pid_t), 0) } == 0;
        let until = Instant::now() + Duration::from_millis(500);
        while alive() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!alive(), "process group {pid} still alive");
        std::thread::sleep(Duration::from_secs(2));
        assert!(!out.exists(), "the child wrote after the player quit");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plan_jobs_progress_events_arrive_and_are_logged() {
        let dir = crate::settings::tests::temp_dir("jobs-progress");
        let bin = dir.join("stub-writer");
        std::fs::write(
            &bin,
            "#!/bin/sh\necho '{\"v\":1,\"event\":\"slot\",\"id\":\"a\",\"state\":\"writing\"}'\necho 'not json'\necho 'human' >&2\necho '{\"v\":1,\"event\":\"done\"}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let mut jobs = Jobs::new(dir.join("logs"), dir.join("scripts"));
        jobs.start_bin(JobKind::Plan("a".into(), false), bin, vec![])
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let mut done = vec![];
        while done.is_empty() && Instant::now() < until {
            done = jobs.poll(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(done[0].ok, "{done:?}");
        let events: Vec<String> = jobs
            .progress()
            .iter()
            .map(|v| v["event"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(events, ["slot", "done"]);
        let log = std::fs::read_to_string(dir.join("logs/writer.log")).unwrap();
        for l in ["\"state\":\"writing\"", "not json", "human"] {
            assert!(log.contains(l), "{l} not in\n{log}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_job_that_ends_on_its_own_is_reported() {
        let dir = crate::settings::tests::temp_dir("jobs-ok");
        let mut jobs = Jobs::new(dir.join("logs"), dir.join("scripts"));
        jobs.render_available = Some(true);
        jobs.start_bin(
            JobKind::Render("y".into()),
            "/bin/echo".into(),
            vec!["hi".into()],
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let mut done = vec![];
        while done.is_empty() && Instant::now() < until {
            done = jobs.poll(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(done[0].ok, "{done:?}");
        assert!(jobs.children.lock().unwrap().pids.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod voice_wait_tests {
    use super::*;

    #[test]
    fn the_voice_is_busy_only_when_its_fresh_status_says_working() {
        let home = std::env::temp_dir().join(format!("voice-busy-{}", std::process::id()));
        let logs = home.join("logs");
        std::fs::create_dir_all(home.join("status")).unwrap();
        let put = |state: &str, at: chrono::DateTime<chrono::Utc>| {
            std::fs::write(
                home.join("status/voice.status.json"),
                format!(
                    r#"{{"v":1,"track":"voice","state":"{state}","updated_at":"{}"}}"#,
                    at.to_rfc3339()
                ),
            )
            .unwrap();
        };
        assert!(!voice_busy(&logs), "no status: not busy");
        let now = chrono::Utc::now();
        put("working", now);
        assert!(voice_busy(&logs));
        put("idle", now);
        assert!(!voice_busy(&logs));
        put("working", now - chrono::TimeDelta::minutes(5));
        assert!(!voice_busy(&logs), "stale: not busy");
        std::fs::remove_dir_all(home).unwrap();
    }
}
