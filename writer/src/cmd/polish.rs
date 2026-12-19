//! `polish`: a hand-written draft in the station's style (prints it; writes nothing).

use super::read_text;
use anyhow::{Context, Result};
use clap::Args;
use radio_writer::progress;
use std::path::{Path, PathBuf};

#[derive(Args)]
#[command(group(clap::ArgGroup::new("draft").required(true).args(["text_file", "text", "json_in"])))]
pub struct PolishFlags {
    /// The jingle kind (script v1): routine, news, breaking, retro (default with --json-in: the
    /// script's kind).
    #[arg(long, value_parser = radio_writer::polish::KINDS, required_unless_present = "json_in")]
    kind: Option<String>,
    /// For --kind routine: intro, closing, station_id, weather, time_check, reminder.
    #[arg(long, value_parser = radio_writer::polish::ROUTINES)]
    routine: Option<String>,
    /// The draft from a file ("-" = stdin).
    #[arg(long)]
    text_file: Option<PathBuf>,
    /// The draft itself.
    #[arg(long)]
    text: Option<String>,
    /// Polish the text of an existing script file (its kind, routine and target_seconds are
    /// the defaults). The file is not changed.
    #[arg(long)]
    json_in: Option<PathBuf>,
    /// What to change, in the person's words ("make it funnier").
    #[arg(long)]
    instruction: Option<String>,
    /// Length to fit, seconds (default: the kind's usual length, or the script's).
    #[arg(long)]
    target_seconds: Option<f64>,
    /// Team languages whose phrases are kept and spelled right (comma separated: ru, es;
    /// default: the `languages` setting).
    #[arg(long, alias = "languages")]
    language: Option<String>,
    /// Progress as JSON lines on stdout, then {"event":"done","text","notes","seconds",...} or
    /// {"event":"error","code":"no_claude|rate_limited|claude_error|malformed|cancelled",...}. Without it: one JSON object.
    #[arg(long = "json-progress", alias = "json")]
    pub json_progress: bool,
}

pub fn polish_cmd(home: &Path, f: PolishFlags) -> Result<()> {
    use radio_writer::polish::{self, PolishError, Request};
    progress::stage("collect", "the draft");
    let script: Option<serde_json::Value> = match &f.json_in {
        Some(p) => Some(
            serde_json::from_str(
                &std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?,
            )
            .with_context(|| format!("{} is not a script JSON", p.display()))?,
        ),
        None => None,
    };
    let field = |k: &str| {
        script
            .as_ref()
            .and_then(|s| s[k].as_str())
            .map(String::from)
    };
    let draft = match (&f.text, &f.text_file, &script) {
        (Some(t), _, _) => t.clone(),
        (_, Some(p), _) => read_text(p)?,
        _ => field("text").context("the script has no \"text\"")?,
    };
    if draft.trim().is_empty() {
        anyhow::bail!("the draft is empty");
    }
    let kind = f
        .kind
        .or_else(|| field("kind"))
        .unwrap_or_else(|| "news".into());
    let routine = f.routine.or_else(|| field("routine"));
    let target = f
        .target_seconds
        .or_else(|| script.as_ref().and_then(|s| s["target_seconds"].as_f64()))
        .unwrap_or_else(|| polish::default_target(&kind, routine.as_deref()))
        .clamp(3.0, 180.0);
    let settings = radio_writer::settings::load(home);
    let fail = |e: PolishError| -> ! {
        let code = match &e {
            PolishError::NoClaude(_) => "no_claude",
            PolishError::Claude(c) if c.rate_limited() => "rate_limited",
            PolishError::Claude(_) => "claude_error",
            PolishError::Malformed(_) => "malformed",
        };
        progress::fail(code, &e.to_string(), e.exit_code())
    };
    if let Some(why) = settings.template_reason() {
        fail(PolishError::NoClaude(format!(
            "{why} in {}",
            radio_writer::cfgfile::path(home).display()
        )));
    }
    let languages = match &f.language {
        Some(l) => radio_writer::lang::parse_languages(l).0,
        None => settings.languages.clone(),
    };
    let written_at = field("created_at")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| t.with_timezone(&chrono::Utc));
    let req = Request {
        kind,
        routine,
        draft,
        instruction: f.instruction,
        target_seconds: target,
        languages,
        clock: radio_writer::when::Clock::local(chrono::Utc::now(), settings.relative_hours),
        written_at,
        recent: radio_writer::watch::recent_aired(home, radio_writer::watch::RECENT_AIRED),
    };
    let cancel = progress::cancel_flag();
    let r = polish::polish(&settings.llms(), &req, Some(&cancel));
    progress::check_cancel();
    match r {
        Ok(p) => {
            if progress::json() {
                let mut v = serde_json::to_value(&p)?;
                v["origin"] = serde_json::json!(p.origin);
                if let Some(m) = &p.model {
                    v["model"] = serde_json::json!(m);
                }
                v["target_seconds"] = serde_json::json!(target);
                progress::done(v);
            } else {
                println!("{}", serde_json::to_string(&p)?);
            }
            Ok(())
        }
        Err(e) => fail(e),
    }
}
