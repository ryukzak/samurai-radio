//! The studio's child processes: `radio-writer git-news`, `radio-writer
//! intro` and `radio-voice render`. Each runs on its own thread, so the UI
//! never waits. Its stdout and stderr go to `$RADIO_HOME/logs/<tool>.log`;
//! when it ends, a one-line result (or its last stderr line) comes back.
//!
//! Binaries: `$RADIO_WRITER_BIN` / `$RADIO_VOICE_BIN`, then PATH, then
//! `<git top level>/<track>/target/release/radio-<track>`
//! ([`crate::settings::locate`]).

use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use chrono::Local;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum JobKind {
    GitNews,
    Intro,
    /// Rendering this script id.
    Render(String),
}

impl JobKind {
    pub fn tool(&self) -> &'static str {
        match self {
            JobKind::GitNews | JobKind::Intro => "writer",
            JobKind::Render(_) => "voice",
        }
    }

    pub fn name(&self) -> String {
        match self {
            JobKind::GitNews => "git-news".into(),
            JobKind::Intro => "intro".into(),
            JobKind::Render(id) => format!("render {id}"),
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
}

struct Running {
    kind: JobKind,
    started: Instant,
    /// scripts/ before a writer job, to name what it wrote.
    scripts_before: HashSet<String>,
}

/// The message shown when the voice cannot render.
pub const NO_RENDER: &str = "voice: render not available";

pub struct Jobs {
    pub logs: PathBuf,
    pub scripts: PathBuf,
    running: Vec<Running>,
    tx: Sender<(JobKind, bool, String, bool)>,
    rx: Receiver<(JobKind, bool, String, bool)>,
    /// Some(false) once the voice said it cannot render.
    pub render_available: Option<bool>,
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
        Self {
            logs,
            scripts,
            running: vec![],
            tx,
            rx,
            render_available: None,
        }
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
    pub fn summary(&self, now: Instant) -> Vec<String> {
        self.running
            .iter()
            .map(|r| {
                format!(
                    "{} {} s",
                    r.kind.name(),
                    now.saturating_duration_since(r.started).as_secs()
                )
            })
            .collect()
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
        let bin = match crate::settings::locate(kind.tool()) {
            Ok(bin) => bin,
            Err(why) if matches!(kind, JobKind::Render(_)) => {
                return Err(format!("{NO_RENDER} ({why})"));
            }
            Err(why) => return Err(format!("{}: {why}", kind.tool())),
        };
        std::fs::create_dir_all(&self.logs).map_err(|e| format!("logs/: {e}"))?;
        let log_path = self.logs.join(format!("{}.log", kind.tool()));
        let tx = self.tx.clone();
        let probe_render = matches!(kind, JobKind::Render(_)) && self.render_available.is_none();
        let k = kind.clone();
        std::thread::spawn(move || {
            let (ok, line, no_render) = run_one(&bin, &args, &log_path, &k, probe_render);
            let _ = tx.send((k, ok, line, no_render));
        });
        self.running.push(Running {
            scripts_before: names(&self.scripts),
            kind,
            started: Instant::now(),
        });
        Ok(())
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
            let message = if no_render {
                NO_RENDER.to_string()
            } else if !ok {
                format!("{}: {line}", kind.name())
            } else if kind.tool() == "writer" {
                let mut new: Vec<String> = names(&self.scripts)
                    .difference(&r.scripts_before)
                    .map(|n| {
                        n.trim_end_matches(crate::jingles::SCRIPT_SUFFIX)
                            .to_string()
                    })
                    .collect();
                new.sort();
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
            });
        }
        out
    }
}

/// Runs one job to its end. Returns (succeeded, one line, render missing).
fn run_one(
    bin: &Path,
    args: &[String],
    log_path: &Path,
    kind: &JobKind,
    probe_render: bool,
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
    let stdout = open_log()
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return (false, format!("cannot run {}: {e}", bin.display()), false),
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
    match child.wait() {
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

/// `radio-writer intro --out-dir <scripts>`.
pub fn intro_args(scripts: &Path) -> Vec<String> {
    vec![
        "intro".into(),
        "--out-dir".into(),
        scripts.display().to_string(),
    ]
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
