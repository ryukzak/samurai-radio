//! L1: the `local` backend, an in-process model on this Mac (mistral.rs, GGUF on Metal).
//!
//! - **Which model:** `[writer.llm] model`: empty or a known name = a file in
//!   `$RADIO_HOME/models/llm/` (downloaded by `scripts/fetch_llm.sh`); a path to a `.gguf` = that
//!   file. The model directory follows `$RADIO_HOME` (not `--home`): models are big and shared.
//! - **The reply's shape is valid by construction:** generation is constrained to the JSON schema
//!   [`Reply::schema`] (`{"text", "title"}`, plus
//!   `notes` for polish; llguidance), so the reply always parses.
//! - **Lazy:** loaded on the first reply, kept in one process-wide slot, and dropped after
//!   `idle_unload_secs` without a reply (0 = right after each reply).
//! - Built only with the `local-llm` cargo feature on macOS; elsewhere (and in CI without it)
//!   every call is an error "built without local-llm", so the next backend or the template takes
//!   over.
//!
//! `RADIO_WRITER_LLM_STATS=1`: one stderr line per load and per reply (load time, tokens,
//! tokens per second), for the L1 measurements.

use super::{Llm, LlmCfg, Origin, Reply};
use anyhow::Result;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// The recommended model's name and file.
pub const DEFAULT_MODEL: &str = "qwen3-1.7b";

/// Known model names and their files in `$RADIO_HOME/models/llm/`.
pub const MODELS: &[(&str, &str)] = &[("qwen3-1.7b", "Qwen3-1.7B-Q8_0.gguf")];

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

/// The in-process local model (L1).
#[derive(Debug, Clone)]
pub struct Local {
    pub cfg: LlmCfg,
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
        imp::complete(&self.cfg, shape, system, prompt, cancel)
    }
}

#[cfg(all(feature = "local-llm", target_os = "macos"))]
fn stats_on() -> bool {
    std::env::var("RADIO_WRITER_LLM_STATS").is_ok_and(|v| !v.is_empty() && v != "0")
}

#[cfg(not(all(feature = "local-llm", target_os = "macos")))]
mod imp {
    use super::*;

    pub fn complete(
        _: &LlmCfg,
        _: Reply,
        _: &str,
        _: &str,
        _: Option<&AtomicBool>,
    ) -> Result<String> {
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
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Instant;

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

    /// The peak resident memory so far, in MB (getrusage; bytes on macOS).
    fn peak_mb() -> u64 {
        // SAFETY: getrusage fills the struct it is given.
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
        u.ru_maxrss as u64 / 1_048_576
    }

    /// The resident memory now, in MB (stats only: asks `ps`).
    fn rss_mb() -> u64 {
        std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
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

    fn load(path: &std::path::Path) -> Result<(Arc<Model>, Arc<tokio::runtime::Runtime>)> {
        if !path.is_file() {
            bail!(
                "the local model file is missing: {} (run writer/scripts/fetch_llm.sh)",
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
        let model = rt
            .block_on(
                GgufModelBuilder::new(dir, vec![file])
                    .with_token_source(TokenSource::None)
                    .with_max_num_seqs(1)
                    .with_prefix_cache_n(None)
                    .build(),
            )
            .map_err(|e| anyhow!("load {}: {e}", path.display()))?;
        if stats_on() {
            eprintln!(
                "local-llm: loaded {} in {:.2} s (RSS {} MB, peak {} MB)",
                path.display(),
                t.elapsed().as_secs_f64(),
                rss_mb(),
                peak_mb()
            );
        }
        Ok((Arc::new(model), Arc::new(rt)))
    }

    /// The model for `cfg`, loading it (or a different file) when needed.
    fn get(cfg: &LlmCfg) -> Result<(Arc<Model>, Arc<tokio::runtime::Runtime>)> {
        let path = model_path(&cfg.model).map_err(anyhow::Error::msg)?;
        let mut s = slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(x) = s.as_mut()
            && x.path == path
        {
            x.last_used = Instant::now();
            x.idle = Duration::from_secs(cfg.idle_unload_secs);
            return Ok((x.model.clone(), x.rt.clone()));
        }
        // A different file: free the old one first (RAM is shared with the TTS).
        let old = s.take();
        drop(old);
        let (model, rt) = load(&path)?;
        *s = Some(Slot {
            path,
            model: model.clone(),
            rt: rt.clone(),
            last_used: Instant::now(),
            idle: Duration::from_secs(cfg.idle_unload_secs),
        });
        drop(s);
        start_reaper();
        Ok((model, rt))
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
        shape: Reply,
        system: &str,
        prompt: &str,
        cancel: Option<&AtomicBool>,
    ) -> Result<String> {
        let (model, rt) = get(cfg)?;
        let req = RequestBuilder::new()
            .add_message(TextMessageRole::System, system)
            .add_message(TextMessageRole::User, prompt)
            .enable_thinking(false)
            .set_constraint(Constraint::JsonSchema(shape.schema()))
            .set_sampler_max_len(cfg.max_tokens as usize)
            // Qwen3's <|endoftext|> and <|im_end|>: the schema ends the object with <|endoftext|>,
            // which the chat template does not list as a stop token.
            .set_sampler_stop_toks(StopTokens::Ids(vec![151643, 151645]))
            .set_sampler_temperature(cfg.temperature)
            .set_sampler_topp(0.8)
            .set_sampler_topk(20);
        let timeout = cfg.timeout();
        let start = Instant::now();
        let r = rt.block_on(async {
            let ask = model.send_chat_request(req);
            tokio::pin!(ask);
            loop {
                tokio::select! {
                    r = &mut ask => break r.map_err(|e| anyhow!("local model: {e}")),
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {
                        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                            break Err(anyhow!("cancelled (worker stopping)"));
                        }
                        if start.elapsed() > timeout {
                            break Err(anyhow!("the local model timed out after {} s", timeout.as_secs()));
                        }
                    }
                }
            }
        });
        drop(model);
        touch(cfg);
        let resp = r?;
        let u = &resp.usage;
        if stats_on() {
            eprintln!(
                "local-llm: reply {} prompt + {} completion tokens in {:.2} s ({:.1} tok/s generate, {:.0} tok/s prompt; RSS {} MB, peak {} MB)",
                u.prompt_tokens,
                u.completion_tokens,
                start.elapsed().as_secs_f64(),
                u.avg_compl_tok_per_sec,
                u.avg_prompt_tok_per_sec,
                rss_mb(),
                peak_mb()
            );
        }
        let text = resp
            .choices
            .first()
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
        if text.trim().is_empty() {
            bail!("the local model gave an empty reply");
        }
        Ok(text)
    }
}

/// Whether a local model is in memory now (tests, `doctor`).
pub fn loaded() -> bool {
    imp::loaded()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_and_paths() {
        let p = model_path("").unwrap();
        assert!(p.ends_with("models/llm/Qwen3-1.7B-Q8_0.gguf"), "{p:?}");
        assert_eq!(model_path("Qwen3-1.7B").unwrap(), p);
        assert_eq!(model_path("/x/y.gguf").unwrap(), PathBuf::from("/x/y.gguf"));
        assert!(model_path("gpt-9").unwrap_err().contains("qwen3-1.7b"));
    }

    #[test]
    fn the_schemas_ask_for_text_and_title() {
        let s = Reply::Words.schema();
        assert_eq!(s["required"], serde_json::json!(["text", "title"]));
        assert_eq!(s["properties"]["title"]["maxLength"], 60);
        let p = Reply::Polish.schema();
        assert_eq!(p["required"], serde_json::json!(["text", "title", "notes"]));
    }

    #[cfg(not(all(feature = "local-llm", target_os = "macos")))]
    #[test]
    fn without_the_feature_it_is_an_error() {
        let l = Local {
            cfg: LlmCfg::default(),
        };
        let e = l.complete("s", "p", None).unwrap_err().to_string();
        assert!(e.contains("local-llm"), "{e}");
    }
}
