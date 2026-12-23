//! L2: `eval` (the models side by side) and the hidden `llm-serve` (the local model's process).

use anyhow::{Context, Result};
use chrono::Utc;
use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Args)]
pub struct EvalFlags {
    /// Comma separated: claude, local:<model> (qwen3-1.7b, qwen3-4b, or a .gguf path).
    #[arg(long, default_value = "local:qwen3-4b,claude")]
    backends: String,
    /// Runs per case and backend.
    #[arg(long, default_value_t = 3)]
    seeds: u32,
    /// Only the cases whose id contains this.
    #[arg(long)]
    only: Option<String>,
    /// The markdown report (a JSON file of every run is written next to it).
    #[arg(long, default_value = "out/llm-eval.md")]
    report: PathBuf,
    /// Seconds one reply may take (the local model's load included).
    #[arg(long, default_value_t = 90)]
    timeout_secs: u64,
    /// L3: instead of the eval, write the blind A/B kit's scripts into this folder: the ten A/B
    /// cases by each backend, as they would air, one script v1 each (ab-<case>-<backend index>),
    /// and ab-scripts.json listing them.
    #[arg(long)]
    ab_scripts: Option<PathBuf>,
}

/// `llm-serve`: one JSON request per stdin line until --idle-secs pass without one.
pub fn llm_serve(idle_secs: u64, low_free_pct: u32) -> Result<()> {
    radio_writer::llm::local::serve(std::time::Duration::from_secs(idle_secs), low_free_pct)
}

/// `radio-writer eval`: run the plan, write the report and every run as JSON, print the summary.
pub fn eval_cmd(f: EvalFlags) -> Result<()> {
    let EvalFlags {
        backends,
        seeds,
        only,
        report,
        timeout_secs,
        ab_scripts,
    } = f;
    let report = report.as_path();
    use radio_writer::eval;
    let backends = backends
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(eval::Under::parse)
        .collect::<Result<Vec<_>>>()?;
    if let Some(dir) = ab_scripts {
        let cfg = radio_writer::llm::LlmCfg {
            timeout_secs,
            ..Default::default()
        };
        let made = eval::ab_scripts(&backends, &cfg, &dir, seeds.max(1), &|l| eprintln!("{l}"))?;
        let list = dir.join("ab-scripts.json");
        std::fs::write(&list, serde_json::to_string_pretty(&made)?)?;
        println!(
            "{} scripts in {}; list {}",
            made.len(),
            dir.display(),
            list.display()
        );
        return Ok(());
    }
    let plan = eval::Plan {
        backends,
        seeds: seeds.max(1),
        only,
        cfg: radio_writer::llm::LlmCfg {
            timeout_secs,
            ..Default::default()
        },
    };
    let started = Utc::now();
    let t = std::time::Instant::now();
    let runs = eval::run(&plan, &|r, n, total| {
        eprintln!(
            "[{n:>3}/{total}] {:<16} {:<26} seed {} {:>5.1} s  {}{}",
            r.backend,
            r.case,
            r.seed,
            r.secs,
            if r.pass { "pass" } else { "FAIL " },
            if r.pass {
                String::new()
            } else {
                format!(
                    "{}{}",
                    r.checks.failed().join(","),
                    r.why
                        .as_deref()
                        .map(|w| format!(" ({})", radio_writer::util::truncate(w, 90)))
                        .unwrap_or_default()
                )
            }
        );
    })?;
    let writer_peak = radio_writer::llm::local::peak_mb();
    let md = eval::report(&runs, &plan, writer_peak, started);
    if let Some(d) = report.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).with_context(|| format!("create {}", d.display()))?;
    }
    std::fs::write(report, &md).with_context(|| format!("write {}", report.display()))?;
    let json = report.with_extension("json");
    std::fs::write(&json, serde_json::to_string_pretty(&runs)?)?;
    let sums = eval::summarize(&runs, &plan.backends);
    let claude = sums.iter().find(|s| s.backend == "claude");
    println!("{}", eval::table(&sums, writer_peak));
    for s in sums.iter().filter(|s| s.backend != "claude") {
        let (ok, why) = eval::verdict(s, claude);
        println!(
            "{}: {} ({})",
            s.backend,
            if ok { "PASS" } else { "FAIL" },
            why.join("; ")
        );
    }
    println!(
        "{} runs in {:.0} s; report {}; runs {}",
        runs.len(),
        t.elapsed().as_secs_f64(),
        report.display(),
        json.display()
    );
    Ok(())
}

#[derive(Subcommand)]
pub enum ModelsCmd {
    /// Each known model: size, pinned source, present, sha256 (from the stamp; `verify` hashes).
    List,
    /// Hash the model files now (all present ones, or NAME).
    Verify { name: Option<String> },
    /// Download NAME (qwen3-4b, qwen3-1.7b) at its pinned revision and check its sha256.
    Download { name: String },
}

/// `radio-writer models`.
pub fn models_cmd(c: Option<ModelsCmd>) -> Result<()> {
    use radio_writer::llm::models;
    let dir = models::dir();
    match c.unwrap_or(ModelsCmd::List) {
        ModelsCmd::List => {
            println!(
                "models in {} (disk free {}):",
                radio_writer::cfgfile::tilde(&dir),
                models::gib(models::free_bytes(&dir).unwrap_or(0))
            );
            for p in models::PINS {
                println!(
                    "  {:<11} {:<28} {}\n              {}; {}",
                    p.name,
                    models::state(p, false).describe(),
                    p.note,
                    p.size_line(),
                    p.file
                );
            }
            Ok(())
        }
        ModelsCmd::Verify { name } => {
            let mut bad = false;
            for p in models::PINS.iter().filter(|p| {
                name.as_deref()
                    .is_none_or(|n| p.name.eq_ignore_ascii_case(n))
            }) {
                let s = models::state(p, true);
                if s == models::State::Missing && name.is_none() {
                    continue;
                }
                bad |= !s.ok();
                println!("{:<11} {}", p.name, s.describe());
            }
            if bad {
                anyhow::bail!("a model file is not the pinned one");
            }
            Ok(())
        }
        ModelsCmd::Download { name } => {
            let p = models::pin(&name).with_context(|| {
                let known: Vec<&str> = models::PINS.iter().map(|p| p.name).collect();
                format!("unknown model {name:?}: want one of {}", known.join(", "))
            })?;
            models::download(p, &dir, &mut |l| println!("{l}"))?;
            Ok(())
        }
    }
}

/// `radio-writer doctor`: one line per thing the writer needs.
pub fn doctor(home: &std::path::Path) -> Result<()> {
    let mut bad = false;
    let mut line = |ok: bool, what: &str, text: &str| {
        println!(
            "  {:<5} {:<14} {}",
            if ok { "ok" } else { "FAIL" },
            what,
            text
        );
        bad |= !ok;
    };
    println!("radio-writer {} doctor", env!("CARGO_PKG_VERSION"));
    let cfg_path = radio_writer::cfgfile::path(home);
    let s = match radio_writer::cfgfile::load(home) {
        Ok(l) => {
            line(true, "config", &radio_writer::cfgfile::tilde(&cfg_path));
            l.cfg.settings
        }
        Err(e) => {
            line(false, "config", &format!("{}: {e:#}", cfg_path.display()));
            radio_writer::settings::load(home)
        }
    };
    let backend = s.backend();
    let order = radio_writer::llm::order(backend, &s.llm);
    let chain: Vec<String> = order
        .iter()
        .map(|&(b, implicit)| {
            if implicit {
                format!(
                    "{} (if the local model is missing and it is signed in)",
                    b.as_str()
                )
            } else {
                b.as_str().to_string()
            }
        })
        .collect();
    line(
        true,
        "words by",
        &if chain.is_empty() {
            "the templates".to_string()
        } else {
            format!("{} (then the templates)", chain.join(", "))
        },
    );
    let claude_used = order
        .iter()
        .any(|&(b, _)| b == radio_writer::llm::Backend::Claude);
    let claude_needed = order
        .first()
        .is_some_and(|&(b, _)| b == radio_writer::llm::Backend::Claude);
    let bin = std::env::var("RADIO_WRITER_CLAUDE").unwrap_or_else(|_| "claude".into());
    let found = which(&bin);
    line(
        found.is_some() || !claude_needed,
        "claude",
        &match (&found, claude_used) {
            (Some(p), _) => format!("{} (must be signed in)", p.display()),
            (None, true) => format!("{bin} not found: the words fall back"),
            (None, false) => format!("{bin} not found (not used)"),
        },
    );
    if let Some(why) = order
        .iter()
        .any(|&(b, _)| b == radio_writer::llm::Backend::Local)
        .then(|| radio_writer::llm::avail::local_missing(&s.llm))
        .flatten()
    {
        line(true, "fallback", &format!("{why}; the next backend writes"));
    }
    let (ok, t) = radio_writer::llm::models::doctor_line(&s.llm, backend, true);
    line(ok, "local model", &t);
    let fo = super::focus::current(home, chrono::Utc::now());
    line(true, "breaking", &format!("{}: {}", fo.line(), fo.why()));
    match std::fs::read_to_string(radio_writer::status::status_path(home))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    {
        Some(v) => line(
            true,
            "watch",
            &format!(
                "{} {}",
                v["state"].as_str().unwrap_or("?"),
                radio_writer::util::truncate(v["message"].as_str().unwrap_or(""), 80)
            ),
        ),
        None => line(true, "watch", "no status yet (not started)"),
    }
    if bad {
        anyhow::bail!("doctor found a problem");
    }
    Ok(())
}

fn which(bin: &str) -> Option<PathBuf> {
    if bin.contains('/') {
        let p = PathBuf::from(bin);
        return p.exists().then_some(p);
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|d| d.join(bin))
            .find(|p| p.is_file())
    })
}
