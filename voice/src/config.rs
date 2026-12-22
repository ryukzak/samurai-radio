//! Voice settings: the settings v1 descriptor (`radio-voice settings --schema`) and the
//! reading of the `[voice]` table of `config.toml` (the file itself: `cfgfile`).

use crate::script::{Family, Kind, Routine, Script};
use crate::stings::Choice;
use crate::voices;
use serde_json::{Value, json};

/// Effective voice settings: the `[voice]` table of `$RADIO_HOME/config.toml`.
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
    /// The `[station]` cast (speaker id -> reference and speed); the default cast when absent.
    pub cast: Vec<crate::cast::Speaker>,
    /// When the watch worker lets the model go: `auto` / `idle` / `guard` / `never`.
    pub model_release: String,
    /// Seconds without a script before the model is dropped; None = by the machine (`auto`).
    pub idle_unload_secs: Option<f64>,
    /// Footprint (GB) above which the model is dropped after a render; None = by the machine.
    pub max_memory_gb: Option<f64>,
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
            cast: crate::cast::default_cast(),
            model_release: "auto".into(),
            idle_unload_secs: None,
            max_memory_gb: None,
        }
    }
}

/// The memory settings: key, label, min, max, step, unit, help.
const MEMORY_NUMBERS: &[(&str, &str, f64, f64, f64, &str, &str)] = &[
    (
        "idle_unload_secs",
        "Unload voice model after",
        0.0,
        3600.0,
        10.0,
        "s",
        "The voice worker drops the TTS model after this many seconds with no script waiting, and loads it again (about 2 s) for the next one. 0: right after each render. Not set: by this Mac's RAM (16 GB or less: 60 s; up to 32 GB: 300 s; more: never). Set, it also turns the idle unload on in auto.",
    ),
    (
        "max_memory_gb",
        "Voice memory limit",
        1.0,
        128.0,
        0.5,
        "GB",
        "After a render, the voice worker drops the TTS model at once when it uses more memory than this (the next script reloads it). Not set: by this Mac's RAM (16 GB or less: 4 GB; up to 32 GB: 8 GB; more: 12 GB).",
    ),
];

/// What a read of the settings found besides the values.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    /// Unknown keys (ignored).
    pub warnings: Vec<String>,
    /// Bad values (each kept its last good value).
    pub errors: Vec<String>,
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

    /// The model-release policy on a machine with `ram_gb` of RAM.
    pub fn memory_policy(&self, ram_gb: f64) -> crate::memory::Policy {
        crate::memory::resolve(
            crate::memory::Release::parse(&self.model_release)
                .unwrap_or(crate::memory::Release::Auto),
            ram_gb,
            self.idle_unload_secs,
            self.max_memory_gb,
        )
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

    /// Read the keys of the `[voice]` table. An absent key takes the default; a value of the
    /// wrong type, out of range or not one of the choices is an error and keeps `last`'s value
    /// (the last good one); an unknown key is a warning.
    pub fn from_table(table: &toml::Table, last: &Config) -> (Config, Report) {
        Config::from_table_with(table, last, &voices::available())
    }

    /// `from_table` with the `voice` choices given (`voices::available()` scans the reference
    /// folder: every `station-<NAME>.wav` + `.txt` pair there is a choice).
    pub fn from_table_with(
        table: &toml::Table,
        last: &Config,
        voice_choices: &[String],
    ) -> (Config, Report) {
        let mut c = Config::default();
        let mut r = Report::default();
        let known = |k: &str| {
            [
                "voice",
                "language",
                "stings",
                "bake_effect",
                "model_release",
            ]
            .contains(&k)
                || NUMBERS.iter().any(|n| n.key == k)
                || MEMORY_NUMBERS.iter().any(|n| n.0 == k)
                || STINGS.iter().any(|(s, _, _)| *s == k)
        };
        for k in table.keys().filter(|k| !known(k)) {
            r.warnings
                .push(format!("[voice] {k}: unknown key, ignored"));
        }
        if let Some(v) = table.get("voice") {
            match v.as_str() {
                Some(s) if voice_choices.iter().any(|x| x == s) => c.voice = s.to_string(),
                _ => {
                    c.voice = last.voice.clone();
                    r.errors.push(format!(
                        "[voice] voice = {v} is not one of {voice_choices:?}; keeping {}",
                        c.voice
                    ))
                }
            }
        }
        if let Some(v) = table.get("language") {
            match v.as_str().filter(|s| crate::lang::Mode::parse(s).is_some()) {
                Some(s) => c.language = s.trim().to_lowercase(),
                None => {
                    c.language = last.language.clone();
                    r.errors.push(format!(
                        "[voice] language = {v} is not one of {:?}; keeping {}",
                        crate::lang::CHOICES,
                        c.language
                    ))
                }
            }
        }
        for n in NUMBERS {
            let Some(v) = table.get(n.key) else { continue };
            let x = match v {
                toml::Value::Float(f) => Some(*f),
                toml::Value::Integer(i) => Some(*i as f64),
                _ => None,
            };
            let keep = last.number(n.key);
            match x {
                Some(x) if x.is_finite() && (n.min..=n.max).contains(&x) => {
                    *c.number_mut(n.key) = x
                }
                Some(x) if x.is_finite() => {
                    *c.number_mut(n.key) = keep;
                    r.errors.push(format!(
                        "[voice] {} = {x} is out of range {}..{}; keeping {keep}",
                        n.key, n.min, n.max
                    ))
                }
                _ => {
                    *c.number_mut(n.key) = keep;
                    r.errors.push(format!(
                        "[voice] {} = {v} is not a number; keeping {keep}",
                        n.key
                    ))
                }
            }
        }
        if let Some(v) = table.get("model_release") {
            match v
                .as_str()
                .filter(|s| crate::memory::Release::parse(s).is_some())
            {
                Some(s) => c.model_release = s.trim().to_lowercase(),
                None => {
                    c.model_release = last.model_release.clone();
                    r.errors.push(format!(
                        "[voice] model_release = {v} is not one of {:?}; keeping {}",
                        crate::memory::Release::CHOICES,
                        c.model_release
                    ))
                }
            }
        }
        for (key, _, min, max, _, _, _) in MEMORY_NUMBERS {
            let Some(v) = table.get(*key) else { continue };
            let x = match v {
                toml::Value::Float(f) if f.is_finite() => Some(*f),
                toml::Value::Integer(i) => Some(*i as f64),
                _ => None,
            };
            let slot = match *key {
                "idle_unload_secs" => &mut c.idle_unload_secs,
                _ => &mut c.max_memory_gb,
            };
            let keep = match *key {
                "idle_unload_secs" => last.idle_unload_secs,
                _ => last.max_memory_gb,
            };
            match x {
                Some(x) if (*min..=*max).contains(&x) => *slot = Some(x),
                _ => {
                    *slot = keep;
                    let keeping =
                        keep.map_or("the machine's default".to_string(), |k| k.to_string());
                    r.errors.push(match x {
                        Some(x) => format!(
                            "[voice] {key} = {x} is out of range {min}..{max}; keeping {keeping}"
                        ),
                        None => format!("[voice] {key} = {v} is not a number; keeping {keeping}"),
                    })
                }
            }
        }
        for (key, slot, keep) in [
            ("stings", &mut c.stings, last.stings),
            ("bake_effect", &mut c.bake_effect, last.bake_effect),
        ] {
            if let Some(v) = table.get(key) {
                match v.as_bool() {
                    Some(b) => *slot = b,
                    None => {
                        *slot = keep;
                        r.errors.push(format!(
                            "[voice] {key} = {v} is not true/false; keeping {keep}"
                        ))
                    }
                }
            }
        }
        for (key, _, _) in STINGS {
            let Some(v) = table.get(*key) else { continue };
            match v.as_str().and_then(Choice::parse) {
                Some(ch) => *c.sting_slot(key) = ch,
                None => {
                    let keep = last.sting(key);
                    *c.sting_slot(key) = keep;
                    r.errors.push(format!(
                        "[voice] {key} = {v} is not one of {:?}; keeping {}",
                        Choice::ALL,
                        keep.as_str()
                    ))
                }
            }
        }
        (c, r)
    }

    /// Read the `[voice]` table of a whole `config.toml`. `Err` when the file does not parse
    /// (or `voice` is not a table): then every last good value stays.
    pub fn from_config_toml(text: &str, last: &Config) -> Result<(Config, Report), String> {
        let doc: toml::Table = toml::from_str(text).map_err(|e| {
            let msg = e.message().trim().to_string();
            match e.span() {
                Some(sp) => format!("line {}: {msg}", text[..sp.start].matches('\n').count() + 1),
                None => msg,
            }
        })?;
        let (mut c, mut r) = match doc.get("voice") {
            None => (Config::default(), Report::default()),
            Some(toml::Value::Table(t)) => Config::from_table(t, last),
            Some(v) => return Err(format!("voice = {v} must be a table ([voice])")),
        };
        let (cast, errors) = crate::cast::from_toml(&doc, &last.cast);
        c.cast = cast;
        r.errors.extend(errors);
        Ok((c, r))
    }

    /// Settings v1 descriptor for the TUI.
    pub fn descriptor() -> Value {
        let d = Config::default();
        let mut settings = vec![json!({
            "key": "voice", "label": "Station voice", "group": "Delivery", "type": "choice",
            "default": d.voice, "choices": voices::available(), "live": false,
            "help": "Which station reference to clone: C (station voice, Hanzō), G (second station voice, female, Gogo), B (former station voice), D (alternative), or any other station-<NAME> pair in voice/ref/."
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
        // The memory defaults are what auto picks on this machine.
        let auto = d.memory_policy(crate::memory::ram_gb_or_default());
        settings.push(json!({
            "key": "model_release", "label": "Release voice model", "group": "Memory", "type": "choice",
            "default": d.model_release, "choices": crate::memory::Release::CHOICES, "live": false,
            "help": "When the voice worker lets the TTS model go, so memory does not run out (it reloads in about 2 s for the next script). auto: by this Mac's RAM (16 GB or less: after 60 s idle and above 4 GB; up to 32 GB: after 300 s idle and above 8 GB; more: above 12 GB only). idle: only after the idle time. guard: only above the memory limit. never: keep it loaded."
        }));
        for (key, label, min, max, step, unit, help) in MEMORY_NUMBERS {
            let default = match *key {
                "idle_unload_secs" => json!(
                    auto.idle
                        .map_or(crate::memory::IDLE_FALLBACK_SECS, |d| d.as_secs())
                ),
                _ => json!(
                    auto.limit_bytes
                        .map_or(crate::memory::LIMIT_FALLBACK_GB, |b| b as f64
                            / crate::memory::GB)
                ),
            };
            settings.push(json!({
                "key": key, "label": label, "group": "Memory", "type": "number",
                "default": default, "min": min, "max": max, "step": step, "unit": unit,
                "live": false, "help": help
            }));
        }
        json!({
            "v": 1, "track": "voice", "title": "Voice",
            "preview": ["radio-voice", "preview"],
            "settings": settings
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Flat `[voice]` keys over the defaults; warnings and errors together.
    fn parse(text: &str) -> (Config, Vec<String>) {
        let t: toml::Table = toml::from_str(text).unwrap();
        let (c, r) = Config::from_table(&t, &Config::default());
        (c, [r.warnings, r.errors].concat())
    }

    #[test]
    fn empty_file_gives_defaults() {
        let (c, w) = parse("");
        assert_eq!(c, Config::default());
        assert!(w.is_empty());
    }

    #[test]
    fn values_are_read_and_bad_ones_reported_keeping_last_good() {
        let (c, w) = parse(
            "voice = \"D\"\nspeed = 2.0\nintro_silence = 1\nsentence_pause = \"x\"\nstings = false\nbake_effect = true\nloudness_lufs = -18\nunknown = 3\n",
        );
        assert_eq!(c.voice, "D");
        assert_eq!(c.speed, Config::default().speed);
        assert_eq!(c.intro_silence, 1.0);
        assert_eq!(c.sentence_pause, Config::default().sentence_pause);
        assert!(!c.stings);
        assert!(c.bake_effect);
        assert_eq!(c.loudness_lufs, -18.0);
        assert_eq!(w.len(), 3, "{w:?}");
        // The kept value is the last good one, not the default.
        let last = Config {
            speed: 1.2,
            voice: "D".into(),
            ..Config::default()
        };
        let t: toml::Table = toml::from_str("speed = 9\nvoice = \"Z\"\nmystery = 1").unwrap();
        let (c, r) = Config::from_table(&t, &last);
        assert_eq!((c.speed, c.voice.as_str()), (1.2, "D"));
        assert_eq!(r.errors.len(), 2, "{r:?}");
        assert_eq!(r.warnings, ["[voice] mystery: unknown key, ignored"]);
    }

    #[test]
    fn language_is_read_and_bad_values_fall_back() {
        use crate::lang::{Lang, Mode};
        assert_eq!(Config::default().language_mode(), Mode::Auto);
        let (c, w) = parse("language = \"ru\"");
        assert_eq!((c.language_mode(), w.len()), (Mode::Force(Lang::Ru), 0));
        let (c, w) = parse("language = \"ES\"");
        assert_eq!(
            (c.language.as_str(), c.language_mode()),
            ("es", Mode::Force(Lang::Es))
        );
        assert!(w.is_empty());
        let (c, w) = parse("language = \"fr\"");
        assert_eq!((c.language_mode(), w.len()), (Mode::Auto, 1));
        let (c, w) = parse("language = 3");
        assert_eq!((c.language.as_str(), w.len()), ("auto", 1));
    }

    #[test]
    fn unknown_voice_and_broken_toml_fall_back() {
        let (c, w) = parse("voice = \"Z\"");
        assert_eq!(c.voice, "C");
        assert_eq!(w.len(), 1);
        let e = Config::from_config_toml("[voice]\nspeed = = 1", &Config::default()).unwrap_err();
        assert!(e.starts_with("line 2:"), "{e}");
        let (c, r) = Config::from_config_toml(
            "[player]\nhiss = 0.5\n[voice]\nspeed = 1.2\n",
            &Config::default(),
        )
        .unwrap();
        assert_eq!((c.speed, r), (1.2, Report::default()));
        let (c, _) =
            Config::from_config_toml("[player]\nhiss = 0.5\n", &Config::default()).unwrap();
        assert_eq!(c, Config::default());
        assert!(Config::from_config_toml("voice = 3", &Config::default()).is_err());
    }

    #[test]
    fn dropped_in_reference_becomes_a_voice_choice() {
        let choices: Vec<String> = ["C", "B", "D", "F1"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let t: toml::Table = toml::from_str("voice = \"F1\"").unwrap();
        let (c, r) = Config::from_table_with(&t, &Config::default(), &choices);
        assert_eq!((c.voice.as_str(), r), ("F1", Report::default()));
        let t: toml::Table = toml::from_str("voice = \"F2\"").unwrap();
        let (c, r) = Config::from_table_with(&t, &Config::default(), &choices);
        assert_eq!((c.voice.as_str(), r.errors.len()), ("C", 1));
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
                "bake_effect",
                "model_release",
                "idle_unload_secs",
                "max_memory_gb"
            ]
        );
        for s in d["settings"].as_array().unwrap() {
            assert_eq!(s["live"], false);
            if ["idle_unload_secs", "max_memory_gb"].contains(&s["key"].as_str().unwrap()) {
                // Written, the machine default becomes a set value with the same effect.
                let toml_line = format!("{} = {}", s["key"].as_str().unwrap(), s["default"]);
                let c = parse(&toml_line).0;
                let ram = crate::memory::ram_gb_or_default();
                assert_eq!(
                    c.memory_policy(ram),
                    Config::default().memory_policy(ram),
                    "{toml_line}"
                );
                continue;
            }
            // A file with only the defaults parses back to the default config.
            let toml_line = format!("{} = {}", s["key"].as_str().unwrap(), s["default"]);
            assert_eq!(parse(&toml_line).0, Config::default(), "{toml_line}");
        }
        assert_eq!(d["settings"][0]["choices"], json!(["C", "B", "D", "G"]));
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
        let (c, w) = parse(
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
    fn memory_settings_are_read_and_bad_ones_keep_the_last_good() {
        use crate::memory::GB;
        use std::time::Duration;
        let (c, w) = parse("");
        assert_eq!(
            (
                c.model_release.as_str(),
                c.idle_unload_secs,
                c.max_memory_gb
            ),
            ("auto", None, None)
        );
        assert!(w.is_empty());
        let p = c.memory_policy(16.0);
        assert_eq!(
            (p.idle, p.limit_bytes),
            (Some(Duration::from_secs(60)), Some((4.0 * GB) as u64))
        );
        let (c, w) =
            parse("model_release = \"Guard\"\nidle_unload_secs = 0\nmax_memory_gb = 6.5\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(
            (
                c.model_release.as_str(),
                c.idle_unload_secs,
                c.max_memory_gb
            ),
            ("guard", Some(0.0), Some(6.5))
        );
        let p = c.memory_policy(16.0);
        assert_eq!((p.idle, p.limit_bytes), (None, Some((6.5 * GB) as u64)));
        let (c, w) = parse("model_release = \"never\"");
        assert!(w.is_empty());
        assert_eq!(c.memory_policy(16.0).limit_bytes, None);
        let last = Config {
            model_release: "idle".into(),
            idle_unload_secs: Some(30.0),
            ..Config::default()
        };
        let t: toml::Table = toml::from_str(
            "model_release = \"later\"\nidle_unload_secs = -1\nmax_memory_gb = \"lots\"",
        )
        .unwrap();
        let (c, r) = Config::from_table(&t, &last);
        assert_eq!(
            (
                c.model_release.as_str(),
                c.idle_unload_secs,
                c.max_memory_gb
            ),
            ("idle", Some(30.0), None)
        );
        assert_eq!(r.errors.len(), 3, "{r:?}");
        assert!(r.warnings.is_empty());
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
        let (c, _) = parse("closing_outro_silence = 2.5");
        assert_eq!(c.outro_for(&closing), 2.5);
    }
}
