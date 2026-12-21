//! The player's own settings: its descriptor (printed by
//! `radio-player settings --schema`) and the typed values read from
//! `[player]` in `$RADIO_HOME/config.toml`.

use serde_json::json;

use crate::config::Config;
use crate::effect::RadioSound;
use crate::settings::Descriptor;
use crate::transition::Transition;

/// Group names, as the settings screen shows them.
pub const RADIO_SOUND: &str = "Radio sound";
pub const ON_AIR: &str = "On air";
pub const TRANSITION: &str = "Transition";
pub const PLAYBACK: &str = "Playback";
pub const STUDIO: &str = "Studio";
pub const SCREEN: &str = "Screen";

/// The default for the `jingle_age_relative_hours` player setting.
pub const AGE_RELATIVE_HOURS: f64 = 4.;

/// The player's descriptor (settings v1).
pub fn descriptor() -> Descriptor {
    let number = |key: &str,
                  label: &str,
                  group: &str,
                  default: f64,
                  (min, max, step): (f64, f64, f64),
                  unit: Option<&str>,
                  live: bool,
                  help: &str| {
        let mut s = json!({
            "key": key, "label": label, "group": group, "type": "number",
            "default": default, "min": min, "max": max, "step": step,
            "live": live, "help": help,
        });
        if let Some(unit) = unit {
            s["unit"] = json!(unit);
        }
        s
    };
    let whole = |s: serde_json::Value| {
        // Whole-number settings get integer defaults (written as integers).
        let mut s = s;
        let d = s["default"].as_f64().unwrap_or(0.);
        s["default"] = json!(d as i64);
        s
    };
    let settings = vec![
        number(
            "hiss",
            "Hiss",
            RADIO_SOUND,
            0.35,
            (0., 1., 0.05),
            None,
            true,
            "Pink tube-radio hiss under the voice (400 Hz to 5 kHz).",
        ),
        number(
            "crackle",
            "Crackle",
            RADIO_SOUND,
            0.35,
            (0., 1., 0.05),
            None,
            true,
            "Random dust pops, like a worn transcription disc.",
        ),
        number(
            "hum",
            "Hum",
            RADIO_SOUND,
            0.2,
            (0., 1., 0.05),
            None,
            true,
            "A faint 60 Hz mains hum.",
        ),
        whole(number(
            "low_cut",
            "Band low cut",
            RADIO_SOUND,
            300.,
            (200., 500., 10.),
            Some("Hz"),
            true,
            "Voice below this is cut (two stacked high-passes). Higher sounds thinner.",
        )),
        whole(number(
            "high_cut",
            "Band high cut",
            RADIO_SOUND,
            3400.,
            (2500., 5000., 100.),
            Some("Hz"),
            true,
            "Voice above this is cut (two stacked low-passes). Lower sounds more muffled.",
        )),
        number(
            "saturation",
            "Saturation",
            RADIO_SOUND,
            0.5,
            (0., 1., 0.05),
            None,
            true,
            "Tube drive and grit: soft clipping plus a little bit-crush.",
        ),
        number(
            "echo",
            "Echo",
            RADIO_SOUND,
            0.5,
            (0., 1., 0.05),
            None,
            true,
            "Small boxy room: two short reflections (23 and 37 ms).",
        ),
        number(
            "wow",
            "Wow and flutter",
            RADIO_SOUND,
            0.3,
            (0., 1., 0.05),
            None,
            true,
            "Slow pitch wobble (0.6 Hz). 0 turns it off if it sounds seasick.",
        ),
        json!({
            "key": "air_mode", "label": "Air mode", "group": ON_AIR, "type": "choice",
            "default": "manual", "choices": ["manual", "auto"], "live": true,
            "help": "manual: nothing airs unless you play it (enter) or schedule it (t). auto: ready segments in segments/ air on their own, within the min gap and the hourly cap.",
        }),
        whole(number(
            "min_gap_minutes",
            "Min gap between jingles",
            ON_AIR,
            5.,
            (0., 60., 1.),
            Some("min"),
            false,
            "No jingle airs sooner than this after the last one ended.",
        )),
        whole(number(
            "max_per_hour",
            "Max jingles per hour",
            ON_AIR,
            8.,
            (1., 30., 1.),
            None,
            false,
            "Counted over the last 60 minutes from aired/.",
        )),
        json!({
            "key": "breaking_skips_gap", "label": "Breaking news skips the minimum gap",
            "group": ON_AIR, "type": "bool", "default": true, "live": true,
            "help": "A breaking segment airs without waiting out the min gap (it still counts toward the hourly cap).",
        }),
        number(
            "jingle_gain_db",
            "Jingle loudness",
            ON_AIR,
            6.,
            (0., 12., 1.),
            Some("dB"),
            true,
            "Extra loudness for jingles over the music, with a limiter so peaks do not distort (0 = as rendered).",
        ),
        number(
            "music_level",
            "Mixer: music",
            ON_AIR,
            100.,
            (0., 100., 5.),
            Some("%"),
            true,
            "The music's share of the volume (the mixer's MUSIC slider in the header).",
        ),
        number(
            "jingle_level",
            "Mixer: jingles",
            ON_AIR,
            100.,
            (0., 100., 5.),
            Some("%"),
            true,
            "The jingles' share of the volume (the mixer's JINGLES slider in the header).",
        ),
        whole(number(
            "asap_delay_seconds",
            "Merge news delay",
            ON_AIR,
            5.,
            (0., 60., 1.),
            Some("s"),
            true,
            "News about a merge (make station) goes on the timeline this long after it is voiced, then airs with the break-in, even in manual mode. Move or remove the row like any other.",
        )),
        whole(number(
            "duck_level",
            "Music under a jingle",
            ON_AIR,
            15.,
            (0., 60., 5.),
            Some("%"),
            true,
            "How loud the music stays under a jingle, in % of its loudness (15 % is about -16 dB).",
        )),
        number(
            "fade_seconds",
            "Fade time",
            PLAYBACK,
            0.7,
            (0., 3., 0.1),
            Some("s"),
            false,
            "Space fades out this long before pausing, and back in on resume. Ducking uses it too when the radio break-in is off.",
        ),
        json!({
            "key": "news_repo", "label": "News repo", "group": STUDIO, "type": "text",
            "default": "", "live": true,
            "help": "The git repo g reads for news (radio-writer git-news --repo). Empty: the git top level of the folder the player was started in.",
        }),
        whole(number(
            "jingle_age_relative_hours",
            "Jingle age: relative for",
            STUDIO,
            AGE_RELATIVE_HOURS,
            (0., 48., 1.),
            Some("h"),
            true,
            "When a jingle was written or voiced shows as \"25 min ago\" for this long, then as the clock time (\"14:05\", \"yesterday 18:30\", \"Tue 09:10\"). 0: always the clock time. \"~\" marks a time taken from the file (older segments).",
        )),
        json!({
            "key": "transition", "label": "Radio break-in", "group": TRANSITION, "type": "bool",
            "default": true, "live": true,
            "help": "On: static rises under the music, the music ducks, the voice cuts in, then a static tail and the music returns. Off: a plain duck (fade time).",
        }),
        number(
            "static_in_seconds",
            "Static in",
            TRANSITION,
            1.2,
            (0., 5., 0.1),
            Some("s"),
            true,
            "How long the static rises under the music before it takes over.",
        ),
        number(
            "overlap_seconds",
            "Cross (music ducks)",
            TRANSITION,
            0.8,
            (0., 5., 0.1),
            Some("s"),
            true,
            "With the static at its peak, the music ducks this long before the voice starts.",
        ),
        number(
            "static_peak",
            "Static peak",
            TRANSITION,
            0.5,
            (0., 1., 0.05),
            None,
            true,
            "How loud the static gets at its peak (0 to 1 of the full bed).",
        ),
        number(
            "static_under_voice",
            "Static under the voice",
            TRANSITION,
            0.,
            (0., 1., 0.05),
            None,
            true,
            "A static bed left under the voice. 0: baked jingles carry their own noise and the live effect adds its own.",
        ),
        number(
            "static_out_seconds",
            "Static tail",
            TRANSITION,
            0.6,
            (0., 5., 0.1),
            Some("s"),
            true,
            "Static alone after the voice ends, before the music comes back.",
        ),
        number(
            "music_return_seconds",
            "Music return",
            TRANSITION,
            1.5,
            (0.1, 6., 0.1),
            Some("s"),
            true,
            "The music comes back up to full this long while the static fades away.",
        ),
        json!({
            "key": "tuning_sweep", "label": "Tuning whistle", "group": TRANSITION, "type": "bool",
            "default": false, "live": true,
            "help": "A gliding heterodyne whistle in the static tail, like a dial being turned.",
        }),
        json!({
            "key": "mouse", "label": "Mouse", "group": SCREEN, "type": "bool",
            "default": true, "live": true,
            "help": "Click, double-click, right-click, drag and scroll in the terminal. Off: the terminal's own text selection works again; every key still works.",
        }),
    ];
    let d: Descriptor = serde_json::from_value(json!({
        "v": 1,
        "track": "player",
        "title": "Player",
        "settings": settings,
    }))
    .expect("the player's descriptor is well-formed");
    d.check().expect("the player's descriptor is valid");
    d
}

/// The player's settings, typed.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSettings {
    pub radio: RadioSound,
    pub min_gap_minutes: f64,
    pub max_per_hour: u32,
    /// Breaking segments ignore `min_gap_minutes` (not `max_per_hour`).
    pub breaking_skips_gap: bool,
    /// The music's level under a jingle, 0–1.
    pub duck_level: f64,
    /// Extra jingle loudness in dB (a limiter keeps the peaks clean).
    pub jingle_gain_db: f64,
    /// The mixer: the music's and the jingles' share of the volume, 0–1.
    pub music_level: f64,
    pub jingle_level: f64,
    pub fade_seconds: f64,
    /// Merge news (air_asap) is scheduled this long after it is voiced.
    pub asap_delay_seconds: f64,
    pub air_mode: AirMode,
    /// The repo for git news; empty means the start folder's git top level.
    pub news_repo: String,
    /// Mouse capture in the TUI.
    pub mouse: bool,
    /// Jingle ages read "25 min ago" under this many hours, then the
    /// clock time.
    pub jingle_age_relative_hours: f64,
    /// The radio break-in (PFX).
    pub transition: Transition,
}

/// Whether ready segments air on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AirMode {
    /// Nothing airs unless the user plays or schedules it (the default).
    Manual,
    /// Ready segments in segments/ air on their own (P3 behaviour).
    Auto,
}

impl AirMode {
    pub fn label(self) -> &'static str {
        match self {
            AirMode::Manual => "MANUAL",
            AirMode::Auto => "AUTO",
        }
    }
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self::from_config(
            &descriptor(),
            &Config {
                path: Default::default(),
                track: "player".into(),
                table: Default::default(),
            },
        )
    }
}

impl PlayerSettings {
    pub fn from_config(d: &Descriptor, c: &Config) -> Self {
        let n = |key: &str| {
            d.get(key)
                .and_then(|s| c.value(s).as_f64())
                .unwrap_or_default()
        };
        let text = |key: &str| {
            d.get(key)
                .and_then(|s| c.value(s).as_str().map(str::to_string))
                .unwrap_or_default()
        };
        let flag = |key: &str, default: bool| {
            d.get(key)
                .and_then(|s| c.value(s).as_bool())
                .unwrap_or(default)
        };
        Self {
            radio: RadioSound {
                hiss: n("hiss"),
                crackle: n("crackle"),
                hum: n("hum"),
                low_cut: n("low_cut"),
                high_cut: n("high_cut"),
                saturation: n("saturation"),
                echo: n("echo"),
                wow: n("wow"),
            },
            min_gap_minutes: n("min_gap_minutes"),
            max_per_hour: n("max_per_hour").round().max(1.) as u32,
            breaking_skips_gap: d
                .get("breaking_skips_gap")
                .and_then(|s| c.value(s).as_bool())
                .unwrap_or(true),
            duck_level: n("duck_level") / 100.,
            jingle_gain_db: n("jingle_gain_db"),
            music_level: n("music_level") / 100.,
            jingle_level: n("jingle_level") / 100.,
            fade_seconds: n("fade_seconds"),
            asap_delay_seconds: n("asap_delay_seconds"),
            air_mode: match text("air_mode").as_str() {
                "auto" => AirMode::Auto,
                _ => AirMode::Manual,
            },
            news_repo: text("news_repo").trim().to_string(),
            mouse: flag("mouse", true),
            jingle_age_relative_hours: n("jingle_age_relative_hours"),
            transition: Transition {
                on: flag("transition", true),
                static_in: n("static_in_seconds"),
                overlap: n("overlap_seconds"),
                static_peak: n("static_peak"),
                static_under_voice: n("static_under_voice"),
                static_out: n("static_out_seconds"),
                music_return: n("music_return_seconds"),
                tuning_sweep: flag("tuning_sweep", false),
            },
        }
    }

    /// Reads `[player]` of config.toml (defaults if it is missing or
    /// broken).
    pub fn load() -> Self {
        Config::load(&crate::config::path(), "player")
            .map(|c| Self::from_config(&descriptor(), &c))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_round_trips_and_has_the_radio_group() {
        let d = descriptor();
        let json = serde_json::to_string_pretty(&d).unwrap();
        assert_eq!(Descriptor::parse(&json).unwrap(), d);
        let groups: Vec<String> = d.groups().into_iter().map(|(g, _)| g).collect();
        assert_eq!(
            groups,
            [RADIO_SOUND, ON_AIR, PLAYBACK, STUDIO, TRANSITION, SCREEN]
        );
        let radio: Vec<&str> = d
            .settings
            .iter()
            .filter(|s| s.group.as_deref() == Some(RADIO_SOUND))
            .map(|s| s.key.as_str())
            .collect();
        assert_eq!(
            radio,
            [
                "hiss",
                "crackle",
                "hum",
                "low_cut",
                "high_cut",
                "saturation",
                "echo",
                "wow"
            ]
        );
        assert!(
            d.settings
                .iter()
                .filter(|s| s.group.as_deref() == Some(RADIO_SOUND))
                .all(|s| s.live == Some(true))
        );
        let low = d.get("low_cut").unwrap();
        assert_eq!((low.min, low.max), (Some(200.), Some(500.)));
        let high = d.get("high_cut").unwrap();
        assert_eq!((high.min, high.max), (Some(2500.), Some(5000.)));
        assert!(
            json.contains(r#""default": 300,"#),
            "integers stay integers"
        );
    }

    #[test]
    fn defaults_and_file_values() {
        let s = PlayerSettings::default();
        assert_eq!(s.radio.low_cut, 300.);
        assert_eq!(s.duck_level, 0.15);
        assert_eq!(s.max_per_hour, 8);
        assert_eq!(
            s.asap_delay_seconds, 5.,
            "merge news 3 s after it is voiced"
        );
        assert_eq!(s.air_mode, AirMode::Manual, "manual first");
        assert_eq!(s.news_repo, "");
        assert_eq!(
            (s.radio.hiss, s.radio.crackle),
            (0.35, 0.35),
            "quieter noise"
        );
        assert!(
            s.breaking_skips_gap,
            "breaking news skips the gap by default"
        );
        assert!(s.mouse, "the mouse is on by default");
        assert_eq!(s.jingle_age_relative_hours, 4., "ages relative for 4 h");
        assert_eq!(s.transition, Transition::default(), "the break-in, on");
        let mut table = toml::Table::new();
        table.insert("hiss".into(), toml::Value::Float(0.9));
        table.insert("duck_level".into(), toml::Value::Integer(40));
        table.insert("low_cut".into(), toml::Value::Integer(9000));
        table.insert("breaking_skips_gap".into(), toml::Value::Boolean(false));
        table.insert("transition".into(), toml::Value::Boolean(false));
        table.insert("static_in_seconds".into(), toml::Value::Float(2.5));
        table.insert("tuning_sweep".into(), toml::Value::Boolean(true));
        table.insert("jingle_age_relative_hours".into(), toml::Value::Integer(12));
        let c = Config {
            path: Default::default(),
            track: "player".into(),
            table,
        };
        let s = PlayerSettings::from_config(&descriptor(), &c);
        assert_eq!(s.radio.hiss, 0.9);
        assert_eq!(s.duck_level, 0.4);
        assert_eq!(s.radio.low_cut, 500., "kept in range");
        assert!(!s.breaking_skips_gap);
        assert!(!s.transition.on && s.transition.tuning_sweep);
        assert_eq!(s.transition.static_in, 2.5);
        assert_eq!(s.jingle_age_relative_hours, 12.);
    }
}
