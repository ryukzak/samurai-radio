//! L2: `eval` (the models side by side) and the hidden `llm-serve` (the local model's process).

use anyhow::{Context, Result};
use chrono::Utc;
use clap::Args;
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
}

/// `llm-serve`: one JSON request per stdin line until --idle-secs pass without one.
pub fn llm_serve(idle_secs: u64) -> Result<()> {
    radio_writer::llm::local::serve(std::time::Duration::from_secs(idle_secs))
}

/// `radio-writer eval`: run the plan, write the report and every run as JSON, print the summary.
pub fn eval_cmd(f: EvalFlags) -> Result<()> {
    let EvalFlags {
        backends,
        seeds,
        only,
        report,
        timeout_secs,
    } = f;
    let report = report.as_path();
    use radio_writer::eval;
    let backends = backends
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(eval::Under::parse)
        .collect::<Result<Vec<_>>>()?;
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
