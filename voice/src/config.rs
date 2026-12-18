//! Voice settings: the settings v1 descriptor (`radio-voice settings --schema`) and
//! `$RADIO_HOME/config/voice.toml` (written by the TUI, read here, reloaded on change).

use crate::script::{Family, Kind, Routine, Script};
use crate::stings::Choice;
use crate::voices;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Effective voice settings. Missing keys take the default, bad values are reported and
/// replaced by the default, numbers are clamped to the descriptor's range.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub voice: String,
    /// `auto` (per sentence) or a forced `en` / `ru` / `es` (see `lang::CHOICES`).
    pub language: String,
    pub speed: f64,
    pub intro_silence: f64,
    pub outro_silence: f64,
    /// Outro silence for routine=closing (the end of the broadcast day lingers a little).
    pub closing_outro_silence: f64,
    pub sentence_pause: f64,
    /// Master switch for every sting.
    pub stings: bool,
    pub sting_routine: Choice,
    pub sting_news: Choice,
    pub sting_breaking: Choice,
    pub sting_retro: Choice,
    pub loudness_lufs: f64,
    pub bake_effect: bool,
}

impl Default for Config {
    fn default() -> Self {
        // speed 1.05 and 0.22 s sentence pauses are what the jingles the user liked were made with.
        Config {
            voice: voices::DEFAULT.into(),
            language: "auto".into(),
            speed: 1.05,
            intro_silence: 0.2,
            outro_silence: 0.4,
            closing_outro_silence: 1.0,
            sentence_pause: 0.0,
            stings: true,
            sting_routine: Choice::Chime,
            sting_news: Choice::Chime,
            sting_breaking: Choice::Flash,
            sting_retro: Choice::Chime,
            loudness_lufs: -16.0,
            bake_effect: true,
        }
    }
}

struct NumSpec {
    key: &'static str,
    label: &'static str,
    group: &'static str,
    min: f64,
    max: f64,
    step: f64,
    unit: &'static str,
    help: &'static str,
}

const NUMBERS: &[NumSpec] = &[
    NumSpec {
        key: "speed",
        label: "Talking speed",
        group: "Delivery",
        min: 0.8,
        max: 1.3,
        step: 0.01,
        unit: "x",
        help: "Tempo change with pitch kept, applied to the whole jingle.",
    },
    NumSpec {
        key: "intro_silence",
        label: "Silence before intro",
        group: "Timing",
        min: 0.0,
        max: 3.0,
        step: 0.1,
        unit: "s",
        help: "Gap after the music ducks, before the sting.",
    },
    NumSpec {
        key: "outro_silence",
        label: "Silence after outro",
        group: "Timing",
        min: 0.0,
        max: 3.0,
        step: 0.1,
        unit: "s",
        help: "Gap before the music comes back.",
    },
    NumSpec {
        key: "closing_outro_silence",
        label: "Silence after closing",
        group: "Timing",
        min: 0.0,
        max: 5.0,
        step: 0.1,
        unit: "s",
        help: "Used instead of 'Silence after outro' for the closing jingle at the end of the day.",
    },
    NumSpec {
        key: "sentence_pause",
        label: "Pause between sentences",
        group: "Timing",
        min: 0.0,
        max: 1.5,
        step: 0.02,
        unit: "s",
        help: "Silence between rendered sentences. After '...' it is 0.23 s longer, at a blank line 0.48 s longer.",
    },
    NumSpec {
        key: "loudness_lufs",
        label: "Loudness",
        group: "Sound",
        min: -30.0,
        max: -10.0,
        step: 1.0,
        unit: "LUFS",
        help: "Integrated loudness every jingle is normalised to.",
    },
];

/// Per-kind sting settings: key, label, help.
const STINGS: &[(&str, &str, &str)] = &[
    (
        "sting_routine",
        "Sting: routine",
        "Intro, closing, station ID, weather, time check (and the older station_id).",
    ),
    (
        "sting_news",
        "Sting: news",
        "Fresh news items (and the older roundup and aside, and any kind this voice does not know yet).",
    ),
    ("sting_breaking", "Sting: breaking", "Urgent news."),
    (
        "sting_retro",
        "Sting: retro",
        "A look back at the day or the week.",
    ),
];

impl Config {
    fn sting(&self, key: &str) -> Choice {
        match key {
            "sting_routine" => self.sting_routine,
            "sting_news" => self.sting_news,
            "sting_breaking" => self.sting_breaking,
            "sting_retro" => self.sting_retro,
            _ => unreachable!("unknown sting key {key}"),
        }
    }

    fn sting_slot(&mut self, key: &str) -> &mut Choice {
        match key {
            "sting_routine" => &mut self.sting_routine,
            "sting_news" => &mut self.sting_news,
            "sting_breaking" => &mut self.sting_breaking,
            "sting_retro" => &mut self.sting_retro,
            _ => unreachable!("unknown sting key {key}"),
        }
    }

    /// The sting setting for a script kind (older and unknown kinds follow their family).
    pub fn sting_for(&self, kind: Kind) -> Choice {
        match kind.family() {
            Family::Routine => self.sting_routine,
            Family::News => self.sting_news,
            Family::Breaking => self.sting_breaking,
            Family::Retro => self.sting_retro,
        }
    }

    /// Outro silence for this script: longer for the closing routine.
    pub fn outro_for(&self, s: &Script) -> f64 {
        if s.routine == Some(Routine::Closing) {
            self.closing_outro_silence
        } else {
            self.outro_silence
        }
    }

    pub fn language_mode(&self) -> crate::lang::Mode {
        crate::lang::Mode::parse(&self.language).unwrap_or(crate::lang::Mode::Auto)
    }

    fn number(&self, key: &str) -> f64 {
        match key {
            "speed" => self.speed,
            "intro_silence" => self.intro_silence,
            "outro_silence" => self.outro_silence,
            "closing_outro_silence" => self.closing_outro_silence,
            "sentence_pause" => self.sentence_pause,
            "loudness_lufs" => self.loudness_lufs,
            _ => unreachable!("unknown number key {key}"),
        }
    }

    fn number_mut(&mut self, key: &str) -> &mut f64 {
        match key {
            "speed" => &mut self.speed,
            "intro_silence" => &mut self.intro_silence,
            "outro_silence" => &mut self.outro_silence,
            "closing_outro_silence" => &mut self.closing_outro_silence,
            "sentence_pause" => &mut self.sentence_pause,
            "loudness_lufs" => &mut self.loudness_lufs,
            _ => unreachable!("unknown number key {key}"),
        }
    }

    /// Parse TOML text. Never fails: returns the config plus human warnings for anything ignored.
    pub fn parse(text: &str) -> (Config, Vec<String>) {
        Config::parse_with(text, &voices::available())
    }

    /// `parse` with the `voice` choices given (`voices::available()` scans `voice/ref/`).
    pub fn parse_with(text: &str, voice_choices: &[String]) -> (Config, Vec<String>) {
        let mut c = Config::default();
        let mut warn = Vec::new();
        let table: toml::Table = match toml::from_str(text) {
            Ok(t) => t,
            Err(e) => {
                warn.push(format!(
                    "voice.toml is not valid TOML, using defaults: {}",
                    e.message()
                ));
                return (c, warn);
            }
        };
        if let Some(v) = table.get("voice") {
            match v.as_str() {
                Some(s) if voice_choices.iter().any(|x| x == s) => c.voice = s.to_string(),
                _ => warn.push(format!(
                    "voice = {v} is not one of {voice_choices:?}; using {}",
                    c.voice
                )),
            }
        }
        if let Some(v) = table.get("language") {
            match v.as_str().filter(|s| crate::lang::Mode::parse(s).is_some()) {
                Some(s) => c.language = s.trim().to_lowercase(),
                None => warn.push(format!(
                    "language = {v} is not one of {:?}; using {}",
                    crate::lang::CHOICES,
                    c.language
                )),
            }
        }
        for n in NUMBERS {
            let Some(v) = table.get(n.key) else { continue };
            let x = match v {
                toml::Value::Float(f) => Some(*f),
                toml::Value::Integer(i) => Some(*i as f64),
                _ => None,
            };
            match x {
                Some(x) if x.is_finite() => {
                    let clamped = x.clamp(n.min, n.max);
                    if clamped != x {
                        warn.push(format!(
                            "{} = {x} out of range {}..{}; using {clamped}",
                            n.key, n.min, n.max
                        ));
                    }
                    *c.number_mut(n.key) = clamped;
                }
                _ => warn.push(format!(
                    "{} = {v} is not a number; using {}",
                    n.key,
                    c.number(n.key)
                )),
            }
        }
        for (key, slot) in [
            ("stings", &mut c.stings),
            ("bake_effect", &mut c.bake_effect),
        ] {
            if let Some(v) = table.get(key) {
                match v.as_bool() {
                    Some(b) => *slot = b,
                    None => warn.push(format!("{key} = {v} is not true/false; using {slot}")),
                }
            }
        }
        for (key, _, _) in STINGS {
            let Some(v) = table.get(*key) else { continue };
            match v.as_str().and_then(Choice::parse) {
                Some(ch) => *c.sting_slot(key) = ch,
                None => {
                    let cur = c.sting(key).as_str();
                    warn.push(format!(
                        "{key} = {v} is not one of {:?}; using {cur}",
                        Choice::ALL
                    ))
                }
            }
        }
        (c, warn)
    }

    /// Settings v1 descriptor for the TUI.
    pub fn descriptor() -> Value {
        let d = Config::default();
        let mut settings = vec![json!({
            "key": "voice", "label": "Station voice", "group": "Delivery", "type": "choice",
            "default": d.voice, "choices": voices::available(), "live": false,
            "help": "Which station reference to clone. B is the station voice, D the alternative; any voice/ref/station-<NAME>.wav + .txt pair shows up here as NAME."
        })];
        settings.push(json!({
            "key": "language", "label": "Language", "group": "Delivery", "type": "choice",
            "default": d.language, "choices": crate::lang::CHOICES, "live": false,
            "help": "auto: each sentence in its own language (Cyrillic: Russian; ¡ ¿ ñ or Spanish words: Spanish; else English). en / ru / es: one language for everything. Same station voice in all three."
        }));
        for n in NUMBERS {
            settings.push(json!({
                "key": n.key, "label": n.label, "group": n.group, "type": "number",
                "default": d.number(n.key), "min": n.min, "max": n.max, "step": n.step, "unit": n.unit,
                "live": false, "help": n.help
            }));
        }
        settings.push(json!({
            "key": "stings", "label": "Stings", "group": "Stings", "type": "bool",
            "default": d.stings, "live": false,
            "help": "Master switch. Off: no sting on any jingle, whatever the per-kind settings say."
        }));
        for (key, label, help) in STINGS {
            let default = d.sting(key).as_str();
            settings.push(json!({
                "key": key, "label": label, "group": "Stings", "type": "choice",
                "default": default, "choices": Choice::ALL, "live": false,
                "help": format!("{help} chime: a chime before. flash: a telegraph flash before and a chime after. none: no sting.")
            }));
        }
        settings.push(json!({
            "key": "bake_effect", "label": "Bake radio sound into audio", "group": "Sound", "type": "bool",
            "default": d.bake_effect, "live": false,
            "help": "Off: dry speech, the player adds the 1930s radio sound live. On: the voice applies its fixed am_1930s chain."
        }));
        json!({
            "v": 1, "track": "voice", "title": "Voice",
            "preview": ["radio-voice", "preview"],
            "settings": settings
        })
    }
}

/// Spool root: `$RADIO_HOME`, default `~/.samurai-radio`.
pub fn radio_home() -> PathBuf {
    if let Some(h) = std::env::var_os("RADIO_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(h);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".samurai-radio")
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join("config").join("voice.toml")
}

/// Reloads `voice.toml` when its modification time or size changes.
pub struct Watched {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    pub config: Config,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

impl Watched {
    pub fn new(path: PathBuf) -> Watched {
        let mut w = Watched {
            path,
            stamp: None,
            config: Config::default(),
        };
        w.load();
        w
    }

    fn load(&mut self) {
        self.stamp = stamp(&self.path);
        self.config = match std::fs::read_to_string(&self.path) {
            Ok(text) => {
                let (c, warnings) = Config::parse(&text);
                for w in warnings {
                    crate::log(&format!("config: {w}"));
                }
                c
            }
            Err(_) => Config::default(),
        };
    }

    /// Re-read the file if it changed. Returns true when it did.
    pub fn refresh(&mut self) -> bool {
        if stamp(&self.path) == self.stamp {
            return false;
        }
        let old = self.config.clone();
        self.load();
        if self.config != old {
            crate::log(&format!(
                "config reloaded from {}: {:?}",
                self.path.display(),
                self.config
            ));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        let (c, w) = Config::parse("");
        assert_eq!(c, Config::default());
        assert!(w.is_empty());
    }

    #[test]
    fn values_are_read_clamped_and_bad_ones_reported() {
        let (c, w) = Config::parse(
            "voice = \"D\"\nspeed = 2.0\nintro_silence = 1\nsentence_pause = \"x\"\nstings = false\nbake_effect = true\nloudness_lufs = -18\nunknown = 3\n",
        );
        assert_eq!(c.voice, "D");
        assert_eq!(c.speed, 1.3);
        assert_eq!(c.intro_silence, 1.0);
        assert_eq!(c.sentence_pause, Config::default().sentence_pause);
        assert!(!c.stings);
        assert!(c.bake_effect);
        assert_eq!(c.loudness_lufs, -18.0);
        assert_eq!(w.len(), 2, "{w:?}");
    }

    #[test]
    fn language_is_read_and_bad_values_fall_back() {
        use crate::lang::{Lang, Mode};
        assert_eq!(Config::default().language_mode(), Mode::Auto);
        let (c, w) = Config::parse("language = \"ru\"");
        assert_eq!((c.language_mode(), w.len()), (Mode::Force(Lang::Ru), 0));
        let (c, w) = Config::parse("language = \"ES\"");
        assert_eq!(
            (c.language.as_str(), c.language_mode()),
            ("es", Mode::Force(Lang::Es))
        );
        assert!(w.is_empty());
        let (c, w) = Config::parse("language = \"fr\"");
        assert_eq!((c.language_mode(), w.len()), (Mode::Auto, 1));
        let (c, w) = Config::parse("language = 3");
        assert_eq!((c.language.as_str(), w.len()), ("auto", 1));
    }

    #[test]
    fn unknown_voice_and_broken_toml_fall_back() {
        let (c, w) = Config::parse("voice = \"Z\"");
        assert_eq!(c.voice, "B");
        assert_eq!(w.len(), 1);
        let (c, w) = Config::parse("speed = = 1");
        assert_eq!(c, Config::default());
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn dropped_in_reference_becomes_a_voice_choice() {
        let choices: Vec<String> = ["B", "D", "F1"].iter().map(|s| s.to_string()).collect();
        let (c, w) = Config::parse_with("voice = \"F1\"", &choices);
        assert_eq!((c.voice.as_str(), w.len()), ("F1", 0));
        let (c, w) = Config::parse_with("voice = \"F2\"", &choices);
        assert_eq!((c.voice.as_str(), w.len()), ("B", 1));
    }

    #[test]
    fn descriptor_has_every_key_with_its_default_and_is_not_live() {
        let d = Config::descriptor();
        assert_eq!(d["v"], 1);
        assert_eq!(d["track"], "voice");
        assert_eq!(d["preview"], json!(["radio-voice", "preview"]));
        let keys: Vec<&str> = d["settings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["key"].as_str().unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "voice",
                "language",
                "speed",
                "intro_silence",
                "outro_silence",
                "closing_outro_silence",
                "sentence_pause",
                "loudness_lufs",
                "stings",
                "sting_routine",
                "sting_news",
                "sting_breaking",
                "sting_retro",
                "bake_effect"
            ]
        );
        for s in d["settings"].as_array().unwrap() {
            assert_eq!(s["live"], false);
            // A file with only the defaults parses back to the default config.
            let toml_line = format!("{} = {}", s["key"].as_str().unwrap(), s["default"]);
            assert_eq!(
                Config::parse(&toml_line).0,
                Config::default(),
                "{toml_line}"
            );
        }
        assert_eq!(d["settings"][0]["choices"], json!(["B", "D"]));
        assert_eq!(
            d["settings"][1]["choices"],
            json!(["auto", "en", "ru", "es"])
        );
    }

    #[test]
    fn sting_per_kind_defaults_legacy_and_unknown() {
        let c = Config::default();
        let want = [
            (Kind::Routine, Choice::Chime),
            (Kind::News, Choice::Chime),
            (Kind::Breaking, Choice::Flash),
            (Kind::Retro, Choice::Chime),
            (Kind::StationId, Choice::Chime),
            (Kind::Roundup, Choice::Chime),
            (Kind::Aside, Choice::Chime),
            (Kind::Unknown, Choice::Chime),
        ];
        for (k, ch) in want {
            assert_eq!(c.sting_for(k), ch, "{k:?}");
        }
        let (c, w) = Config::parse(
            "sting_routine = \"none\"\nsting_news = \"flash\"\nsting_breaking = \"chime\"\nsting_retro = \"gong\"\n",
        );
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(c.sting_for(Kind::StationId), Choice::None);
        assert_eq!(c.sting_for(Kind::Routine), Choice::None);
        assert_eq!(c.sting_for(Kind::Aside), Choice::Flash);
        assert_eq!(c.sting_for(Kind::Unknown), Choice::Flash);
        assert_eq!(c.sting_for(Kind::Breaking), Choice::Chime);
        assert_eq!(c.sting_for(Kind::Retro), Choice::Chime);
    }

    #[test]
    fn closing_gets_its_own_outro() {
        let base = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/scripts/fx-006-routine-intro.script.json"),
        )
        .unwrap();
        let c = Config::default();
        let intro = Script::parse(&base).unwrap();
        assert_eq!(c.outro_for(&intro), 0.4);
        let closing = Script::parse(&base.replace("\"intro\"", "\"closing\"")).unwrap();
        assert_eq!(c.outro_for(&closing), 1.0);
        let (c, _) = Config::parse("closing_outro_silence = 2.5");
        assert_eq!(c.outro_for(&closing), 2.5);
    }

    #[test]
    fn watched_reloads_on_change() {
        let dir = std::env::temp_dir().join(format!("rv-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("voice.toml");
        let _ = std::fs::remove_file(&p);
        let mut w = Watched::new(p.clone());
        assert_eq!(w.config, Config::default());
        assert!(!w.refresh());
        std::fs::write(&p, "speed = 1.2\n").unwrap();
        assert!(w.refresh());
        assert_eq!(w.config.speed, 1.2);
        std::fs::write(&p, "speed = 1.1\nstings = false\n").unwrap();
        assert!(w.refresh());
        assert_eq!(w.config.speed, 1.1);
        assert!(!w.config.stings);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
