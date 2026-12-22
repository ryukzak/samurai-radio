//! `[writer.llm]` in `$RADIO_HOME/config.toml`: who writes the words. Self-documenting like the
//! rest of `[writer]` (the descriptor entries below, keys `llm.<name>`, give each key its comment
//! and the TUI its form). Absent keys = defaults; a wrong type or range = a bad file (the last
//! good settings stay); unknown keys = warnings.
//!
//! L4: with no `backend` set the words come from the local model. The old `[writer] use_claude`
//! switch, when written in the file, still picks: `true` = claude, `false` = templates; a
//! `backend` set here wins over it. Resolution order: `[writer.llm] backend`, then
//! `[writer] use_claude`, then `$RADIO_WRITER_BACKEND` (a default for scripts and tests), then
//! `local`.

use serde_json::{Value, json};
use std::time::Duration;

/// Who writes the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The signed-in Claude Code CLI.
    Claude,
    /// An in-process local model (L1).
    Local,
    /// No model: the built-in templates.
    Template,
}

pub const BACKENDS: [&str; 3] = ["claude", "local", "template"];

impl Backend {
    pub fn as_str(self) -> &'static str {
        match self {
            Backend::Claude => "claude",
            Backend::Local => "local",
            Backend::Template => "template",
        }
    }

    pub fn parse(s: &str) -> Option<Backend> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude" => Some(Backend::Claude),
            "local" => Some(Backend::Local),
            "template" | "templates" => Some(Backend::Template),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LlmCfg {
    /// `None`: not set (see [`resolve`]: the old `use_claude`, else local).
    pub backend: Option<Backend>,
    /// Tried in order after the backend fails (an error, a timeout, an unusable reply); the
    /// template comes last anyway, and a `template` in the list ends it there. Empty: the local
    /// model falls back to a signed-in Claude CLI, claude straight to the templates.
    pub fallback: Vec<Backend>,
    /// The local model (empty: the recommended one). Not used by claude.
    pub model: String,
    /// Seconds one reply may take.
    pub timeout_secs: u64,
    /// Local model: most tokens in one reply.
    pub max_tokens: u32,
    /// Local model: sampling temperature.
    pub temperature: f64,
    /// Local model: freed from memory after this many idle seconds. Default by the machine's
    /// RAM ([`super::local::auto_idle_unload_secs`]: 0 on 16 GB, else 300).
    pub idle_unload_secs: u64,
    /// L3: local model: freed at once, when idle, while the Mac has less than this percent of
    /// memory free (the voice rendering); 0 = never.
    pub unload_below_free_pct: u32,
}

impl Default for LlmCfg {
    fn default() -> Self {
        LlmCfg {
            backend: None,
            fallback: vec![],
            model: String::new(),
            timeout_secs: super::TIMEOUT.as_secs(),
            max_tokens: 400,
            temperature: 0.7,
            idle_unload_secs: super::local::default_idle_unload_secs(),
            unload_below_free_pct: 30,
        }
    }
}

impl LlmCfg {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_secs)
    }

    /// The backend in effect ([`resolve`]): `backend` when set, else the old `use_claude` when
    /// written in the file, else `$RADIO_WRITER_BACKEND`, else local.
    pub fn effective(&self, use_claude: Option<bool>) -> Backend {
        resolve(self.backend, use_claude, env_default())
    }

    /// Why the words are templates by configuration (`None`: a model writes them). The old
    /// switch keeps its old reason.
    pub fn template_reason(&self, use_claude: Option<bool>) -> Option<String> {
        template_reason(self.backend, use_claude, env_default())
    }
}

/// The env var that names the backend when the config names none (scripts, demos, tests).
pub const ENV_BACKEND: &str = "RADIO_WRITER_BACKEND";

/// `$RADIO_WRITER_BACKEND`, when it names a backend.
pub fn env_default() -> Option<Backend> {
    std::env::var(ENV_BACKEND)
        .ok()
        .and_then(|v| Backend::parse(&v))
}

/// L4: who writes the words. `[writer.llm] backend` when set; else the old `[writer] use_claude`
/// when the file has it (`true` = claude, `false` = templates); else `env` (the
/// `$RADIO_WRITER_BACKEND` default); else the local model.
pub fn resolve(
    backend: Option<Backend>,
    use_claude: Option<bool>,
    env: Option<Backend>,
) -> Backend {
    match (backend, use_claude, env) {
        (Some(b), _, _) => b,
        (None, Some(true), _) => Backend::Claude,
        (None, Some(false), _) => Backend::Template,
        (None, None, Some(e)) => e,
        (None, None, None) => Backend::Local,
    }
}

/// Why [`resolve`] picked the templates (`None`: a model writes the words).
pub fn template_reason(
    backend: Option<Backend>,
    use_claude: Option<bool>,
    env: Option<Backend>,
) -> Option<String> {
    if resolve(backend, use_claude, env) != Backend::Template {
        return None;
    }
    Some(match (backend, use_claude) {
        (Some(_), _) => "llm backend = template".into(),
        (None, Some(false)) => "use_claude = false".into(),
        _ => format!("{ENV_BACKEND} = template"),
    })
}

#[derive(Clone, Copy)]
enum Kind {
    Backend,
    Backends,
    Text,
    Num(f64, f64),
}

/// Every key with its hard range.
const KEYS: &[(&str, Kind)] = &[
    ("backend", Kind::Backend),
    ("fallback", Kind::Backends),
    ("model", Kind::Text),
    ("timeout_secs", Kind::Num(1.0, 3600.0)),
    ("max_tokens", Kind::Num(16.0, 8192.0)),
    ("temperature", Kind::Num(0.0, 2.0)),
    ("idle_unload_secs", Kind::Num(0.0, 86_400.0)),
    ("unload_below_free_pct", Kind::Num(0.0, 95.0)),
];

/// A list: a TOML list of strings, or one comma separated string (what the TUI form writes).
fn list(v: &toml::Value) -> Option<Vec<String>> {
    let v: Vec<String> = match v {
        toml::Value::String(s) => s.split(',').map(|x| x.trim().to_string()).collect(),
        toml::Value::Array(a) if a.iter().all(toml::Value::is_str) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(|x| x.trim().to_string())
            .collect(),
        _ => return None,
    };
    Some(v.into_iter().filter(|x| !x.is_empty()).collect())
}

fn num(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Integer(i) => Some(*i as f64),
        toml::Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

/// `[writer.llm]` from its TOML value. `Err` = a bad file; warnings for unknown keys.
pub fn from_value(v: &toml::Value, warnings: &mut Vec<String>) -> Result<LlmCfg, String> {
    let Some(t) = v.as_table() else {
        return Err("writer.llm: want a table".into());
    };
    let mut c = LlmCfg::default();
    for (k, v) in t {
        let Some((_, kind)) = KEYS.iter().find(|(n, _)| n == k) else {
            warnings.push(format!("writer.llm.{k}: unknown key, ignored"));
            continue;
        };
        let want = BACKENDS.join(", ");
        match kind {
            Kind::Backend => {
                let s = v.as_str().ok_or_else(|| {
                    format!("writer.llm.{k}: want a string, got {}", v.type_str())
                })?;
                c.backend = Some(
                    Backend::parse(s)
                        .ok_or_else(|| format!("writer.llm.{k} = {s:?}: want one of {want}"))?,
                );
            }
            Kind::Backends => {
                let l = list(v).ok_or_else(|| {
                    format!(
                        "writer.llm.{k}: want a list of strings (or one comma separated string), got {}",
                        v.type_str()
                    )
                })?;
                c.fallback = l
                    .iter()
                    .map(|s| {
                        Backend::parse(s)
                            .ok_or_else(|| format!("writer.llm.{k}: {s:?} is not one of {want}"))
                    })
                    .collect::<Result<_, _>>()?;
            }
            Kind::Text => {
                c.model = v
                    .as_str()
                    .ok_or_else(|| format!("writer.llm.{k}: want a string, got {}", v.type_str()))?
                    .trim()
                    .to_string();
            }
            Kind::Num(lo, hi) => {
                let n = num(v).ok_or_else(|| {
                    format!("writer.llm.{k}: want a number, got {}", v.type_str())
                })?;
                if n < *lo || n > *hi {
                    return Err(format!("writer.llm.{k} = {n}: out of range ({lo} to {hi})"));
                }
                match k.as_str() {
                    "timeout_secs" => c.timeout_secs = n.round() as u64,
                    "max_tokens" => c.max_tokens = n.round() as u32,
                    "temperature" => c.temperature = n,
                    "unload_below_free_pct" => c.unload_below_free_pct = n.round() as u32,
                    _ => c.idle_unload_secs = n.round() as u64,
                }
            }
        }
    }
    Ok(c)
}

/// The descriptor entries (settings v1), keys `llm.<name>`: the TUI writes them into
/// `[writer.llm]`. The fallback list is `text` (comma separated) for the form.
pub fn descriptor_entries() -> Vec<Value> {
    let d = LlmCfg::default();
    let g = "Words";
    vec![
        json!({ "key": "llm.backend", "label": "Words by", "group": g, "type": "choice", "default": "local",
            "choices": BACKENDS, "live": false, "help": "Who writes the words: local = a model on this Mac (the default; get it, 2.33 GiB: radio-writer models download qwen3-4b; missing, the words fall back to a signed-in Claude CLI, else the templates); claude = the signed-in Claude Code CLI; template = the built-in templates (no model, no network). Set here, it wins over the old [writer] use_claude switch." }),
        json!({ "key": "llm.fallback", "label": "Then try", "group": g, "type": "text", "default": "",
            "live": false, "help": "Comma separated backends tried in order when the first one fails (an error, a timeout, an unusable reply), e.g. claude. The templates come last anyway; template in the list stops there. Empty = the local model falls back to a signed-in Claude CLI, Claude straight to the templates." }),
        json!({ "key": "llm.model", "label": "Local model", "group": g, "type": "text", "default": d.model,
            "live": false, "help": "The local backend's model: a name in $RADIO_HOME/models/llm/ (qwen3-4b, the recommended one; qwen3-1.7b needs less memory), or a path to a .gguf. Empty = the recommended one. Claude ignores it." }),
        json!({ "key": "llm.timeout_secs", "label": "Reply timeout", "group": g, "type": "number", "default": d.timeout_secs,
            "min": 10, "max": 600, "step": 10, "unit": "s", "live": false, "help": "How long one reply may take; then the next backend (or the template) writes the words." }),
        json!({ "key": "llm.max_tokens", "label": "Local reply length", "group": g, "type": "number", "default": d.max_tokens,
            "min": 64, "max": 2048, "step": 32, "unit": "tokens", "live": false, "help": "Local backend: most tokens in one reply. Claude ignores it." }),
        json!({ "key": "llm.temperature", "label": "Local temperature", "group": g, "type": "number", "default": d.temperature,
            "min": 0, "max": 1.5, "step": 0.05, "live": false, "help": "Local backend: higher = more varied words, lower = steadier. Claude ignores it." }),
        json!({ "key": "llm.idle_unload_secs", "label": "Unload local model after", "group": g, "type": "number", "default": d.idle_unload_secs,
            "min": 0, "max": 3600, "step": 30, "unit": "s", "live": false, "help": "Local backend: the model leaves memory after this many idle seconds (0 = right after each reply). Not set: by this Mac's RAM (16 GB or less: 0, more: 300 s). Claude ignores it." }),
        json!({ "key": "llm.unload_below_free_pct", "label": "Unload local model when memory free under", "group": g, "type": "number", "default": d.unload_below_free_pct,
            "min": 0, "max": 90, "step": 5, "unit": "%", "live": false, "help": "Local backend: an idle model leaves memory at once when the Mac has less than this percent of memory free (the voice rendering), and loads again (a few seconds) for the next reply. 0 = only the idle timer. Claude ignores it." }),
    ]
}

/// A TOML value for a descriptor default; the fallback list as a list.
fn toml_default(key: &str, d: &Value) -> String {
    if key == "fallback" {
        let items: Vec<toml::Value> = list(&toml::Value::String(d.as_str().unwrap_or("").into()))
            .unwrap_or_default()
            .into_iter()
            .map(toml::Value::String)
            .collect();
        return toml::Value::Array(items).to_string();
    }
    match d {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => toml::Value::String(s.clone()).to_string(),
        other => other.to_string(),
    }
}

pub const SECTION_COMMENT: &str = "# Who writes the words: a local model (the default), the Claude CLI, or the built-in\n\
# templates, with fallbacks tried in order.\n";

/// The self-documented `[writer.llm]` table: every key commented out at its default.
pub fn section_text() -> String {
    let mut s = String::from(SECTION_COMMENT);
    s.push_str("[writer.llm]\n");
    for d in descriptor_entries() {
        let key = d["key"].as_str().unwrap_or("");
        let k = key.trim_start_matches("llm.");
        s.push_str(&crate::cfgfile::key_comment(&d));
        s.push('\n');
        s.push_str(&format!("# {k} = {}\n", toml_default(k, &d["default"])));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> (Result<LlmCfg, String>, Vec<String>) {
        let t: toml::Table = s.parse().unwrap();
        let mut w = vec![];
        let r = from_value(&toml::Value::Table(t), &mut w);
        (r, w)
    }

    #[test]
    fn defaults_and_overrides() {
        let (c, w) = parse("");
        assert_eq!(c.unwrap(), LlmCfg::default());
        assert!(w.is_empty());
        // Idle unload by RAM, unless the file sets it (0 is kept as 0, 600 as 600).
        use super::super::local::{auto_idle_unload_secs, default_idle_unload_secs, ram_gb};
        assert_eq!(auto_idle_unload_secs(8.0), 0);
        assert_eq!(auto_idle_unload_secs(16.0), 0);
        assert_eq!(auto_idle_unload_secs(32.0), 300);
        assert_eq!(auto_idle_unload_secs(64.0), 300);
        assert_eq!(
            LlmCfg::default().idle_unload_secs,
            auto_idle_unload_secs(ram_gb().unwrap_or(16.0))
        );
        assert_eq!(
            LlmCfg::default().idle_unload_secs,
            default_idle_unload_secs()
        );
        assert_eq!(
            parse("idle_unload_secs = 600").0.unwrap().idle_unload_secs,
            600
        );
        assert_eq!(parse("idle_unload_secs = 0").0.unwrap().idle_unload_secs, 0);
        let (c, w) = parse(
            "backend = \"local\"\nfallback = \"claude, template\"\nmodel = \"qwen3-4b\"\ntimeout_secs = 30\nmax_tokens = 300\ntemperature = 0.5\nidle_unload_secs = 60\nfoo = 1",
        );
        let c = c.unwrap();
        assert_eq!(c.backend, Some(Backend::Local));
        assert_eq!(c.fallback, [Backend::Claude, Backend::Template]);
        assert_eq!(c.model, "qwen3-4b");
        assert_eq!(
            (c.timeout_secs, c.max_tokens, c.idle_unload_secs),
            (30, 300, 60)
        );
        assert_eq!(c.temperature, 0.5);
        assert_eq!(w, ["writer.llm.foo: unknown key, ignored"]);
        assert_eq!(
            parse("fallback = [\"claude\"]").0.unwrap().fallback,
            [Backend::Claude]
        );
        assert!(parse("backend = \"gpt\"").0.is_err());
        assert!(parse("backend = 1").0.is_err());
        assert!(parse("fallback = [\"x\"]").0.is_err());
        assert!(parse("timeout_secs = 0").0.is_err());
        assert!(parse("temperature = 5").0.is_err());
    }

    /// L4: the resolution table. Unset = local; backend wins; the old switch, when written,
    /// still picks (true = claude, false = templates); the env default comes after both.
    #[test]
    fn resolution_table() {
        use Backend::*;
        let r = resolve;
        assert_eq!(r(None, None, None), Local, "unset -> local");
        assert_eq!(r(Some(Claude), None, None), Claude);
        assert_eq!(r(Some(Template), None, None), Template);
        assert_eq!(r(Some(Local), None, None), Local);
        assert_eq!(r(None, Some(true), None), Claude, "use_claude = true");
        assert_eq!(r(None, Some(false), None), Template, "use_claude = false");
        // [writer.llm] backend wins over the old switch.
        assert_eq!(r(Some(Claude), Some(false), None), Claude);
        assert_eq!(r(Some(Local), Some(true), None), Local);
        assert_eq!(r(Some(Template), Some(true), None), Template);
        // $RADIO_WRITER_BACKEND only when the file names none.
        assert_eq!(r(None, None, Some(Claude)), Claude);
        assert_eq!(r(None, Some(false), Some(Claude)), Template);
        assert_eq!(r(Some(Local), None, Some(Claude)), Local);
        // The reasons.
        assert_eq!(template_reason(None, None, None), None);
        assert_eq!(
            template_reason(None, Some(false), None).unwrap(),
            "use_claude = false"
        );
        assert_eq!(template_reason(None, Some(true), None), None);
        assert_eq!(
            template_reason(Some(Template), Some(true), None).unwrap(),
            "llm backend = template"
        );
        assert_eq!(
            template_reason(None, None, Some(Template)).unwrap(),
            "RADIO_WRITER_BACKEND = template"
        );
    }

    #[test]
    fn section_is_documented_and_parses_to_defaults() {
        let s = section_text();
        assert!(s.contains("# backend = \"local\""), "{s}");
        assert!(s.contains("# fallback = []"), "{s}");
        assert!(s.contains("# Words by: "));
        let t: toml::Table = s.parse().unwrap();
        let c = from_value(&t["writer"]["llm"], &mut vec![]).unwrap();
        assert_eq!(c, LlmCfg::default());
        for d in descriptor_entries() {
            let k = d["key"].as_str().unwrap().trim_start_matches("llm.");
            let text = format!("{k} = {}", toml_default(k, &d["default"]));
            assert!(parse(&text).0.is_ok(), "{text}");
        }
    }
}
