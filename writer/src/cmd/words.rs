//! The generating commands' shared flags ([`WordsFlags`]), their generator, and the report of
//! what they wrote.

use clap::Args;
use radio_writer::news::{self, Gen};
use radio_writer::progress;
use radio_writer::settings::WatchSettings;
use radio_writer::watch;
use std::path::Path;

/// The words of the one-shot commands. Defaults: the [writer] settings of
/// $RADIO_HOME/config.toml (use_claude, languages, phrase_chance, breaking_score, relative_hours,
/// and for git-news target_seconds, since_days, min_score), and the last aired transcripts.
#[derive(Args)]
pub struct WordsFlags {
    /// Length to aim for, seconds (git-news default: the target_seconds setting; retro 30;
    /// routines have their own lengths and ignore it).
    #[arg(long)]
    pub target_seconds: Option<f64>,
    /// Machine-readable progress on stdout: JSON lines {"event":"progress","stage":...}, then
    /// one {"event":"done",...} or {"event":"error",...}. Human logs stay on stderr.
    #[arg(long = "json-progress", alias = "json")]
    pub json_progress: bool,
    /// Comma separated language codes (ru, es); "" = English only.
    #[arg(long)]
    pub languages: Option<String>,
    /// Chance (0-1) that a news script ends with a phrase in a team language.
    #[arg(long)]
    pub phrase_chance: Option<f64>,
}

impl WordsFlags {
    /// The generator ([`Gen::from_settings`]) with these flags applied, and the settings.
    /// `news`: git-news, whose default length is the target_seconds setting.
    pub fn words_gen(
        &self,
        home: &Path,
        offline: bool,
        news: bool,
        out_dir: &Path,
    ) -> (Gen, WatchSettings) {
        let s = radio_writer::settings::load(home);
        let mut g = Gen::from_settings(&s, offline);
        if let Some(l) = &self.languages {
            let (v, unknown) = radio_writer::lang::parse_languages(l);
            if !unknown.is_empty() {
                eprintln!("ignored unknown language code(s): {}", unknown.join(", "));
            }
            g.languages = v;
        }
        if !g.offline {
            g.recent = watch::recent_words(home, Some(out_dir), watch::RECENT_AIRED);
        }
        g.cancel = Some(progress::cancel_flag());
        g.target_seconds = self
            .target_seconds
            .or(news.then_some(s.target_seconds))
            .map(|t| t.clamp(3.0, 180.0));
        g.phrase_chance = self
            .phrase_chance
            .unwrap_or(s.phrase_chance)
            .clamp(0.0, 1.0);
        (g, s)
    }
}

/// Human summary of written scripts (stderr), their paths on stdout (plain mode), or the
/// `done` line (JSON mode).
pub fn report(made: &[news::Made], mut extra: serde_json::Value) {
    for m in made {
        eprintln!("written ({}): {}", words_label(m), m.path.display());
        if let Some(t) = &m.title {
            eprintln!("  title: {t}");
        }
        if !progress::json() {
            println!("{}", m.path.display());
        }
    }
    let first = made.first();
    let mut v = serde_json::json!({
        "script": first.map(|m| m.path.display().to_string()),
        "id": first.map(|m| m.id.clone()),
        "title": first.and_then(|m| m.title.clone()),
        "origin": first.map(|m| m.origin),
        "fallback_reason": first.and_then(|m| m.fallback_reason.clone()),
        "scripts": made,
    });
    if let (Some(o), Some(x)) = (v.as_object_mut(), extra.as_object_mut()) {
        o.append(x);
    }
    progress::done(v);
}

fn words_label(m: &news::Made) -> String {
    match &m.fallback_reason {
        None => format!("words by {}", m.origin),
        Some(r) => format!("TEMPLATE words: {r}"),
    }
}

/// The phrase note of a script id ("ru phrase", "no phrase").
pub fn phrase_note(g: &Gen, id: &str) -> String {
    match g.phrase_for(id) {
        Some(pk) => format!("{} phrase", pk.lang.code()),
        None => "no phrase".into(),
    }
}
