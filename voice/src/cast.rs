//! The station cast as the voice needs it (contracts/cast.v1.schema.json, docs/cast-design.md
//! section 8): speaker id -> voice reference NAME and speaking speed. The rest of a speaker
//! (name, gender, style) is the writer's and the player's business.

/// One `[[station.speakers]]` entry, the parts the voice reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Speaker {
    pub id: String,
    /// Reference NAME: voice/ref/station-<voice>.wav + .txt.
    pub voice: String,
    /// Speaking rate; None = the `[voice] speed` setting.
    pub speed: Option<f64>,
}

/// The cast every track ships built in (used when config.toml has no `[station]` speakers).
pub fn default_cast() -> Vec<Speaker> {
    vec![
        Speaker {
            id: "kenta".into(),
            voice: "C".into(),
            speed: Some(1.08),
        },
        Speaker {
            id: "kaede".into(),
            voice: "G".into(),
            speed: Some(1.0),
        },
    ]
}

/// The ids of the first default cast (Buster Hale, Viola Brandt; renamed 2026-12-21) and the
/// default ids that replaced them (kenta, kaede: today Hattori Hanzō, Gogo Yubari). Read, never written.
pub const LEGACY_IDS: [(&str, &str); 2] = [("buster", "kenta"), ("viola", "kaede")];

/// The cast entry of `id`; an old default id the cast does not define reads as the new one
/// (a user's own `buster` stays theirs).
pub fn find<'a>(cast: &'a [Speaker], id: &str) -> Option<&'a Speaker> {
    cast.iter().find(|s| s.id == id).or_else(|| {
        let (_, n) = LEGACY_IDS.iter().find(|(o, _)| *o == id)?;
        cast.iter().find(|s| s.id == *n)
    })
}

/// The id to write for an id read from a script: the cast entry's own id; unknown ids stay.
pub fn canon(cast: &[Speaker], id: &str) -> String {
    find(cast, id).map_or_else(|| id.to_string(), |s| s.id.clone())
}

/// `^[a-z][a-z0-9_-]{0,31}$`
pub fn valid_speaker_id(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(f) if f.is_ascii_lowercase())
        && s.len() <= 32
        && c.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

/// `^[A-Za-z0-9_-]{1,32}$`
pub fn valid_voice_ref(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

pub const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.8..=1.3;

/// The cast from a whole config.toml. No `[station]` or no `speakers`: the default cast. A bad
/// entry is skipped and reported; a bad table, or no usable speaker at all, keeps `last`.
pub fn from_toml(doc: &toml::Table, last: &[Speaker]) -> (Vec<Speaker>, Vec<String>) {
    let mut errors = Vec::new();
    let station = match doc.get("station") {
        None => return (default_cast(), errors),
        Some(toml::Value::Table(t)) => t,
        Some(v) => {
            errors.push(format!(
                "station = {v} must be a table ([station]); keeping the last cast"
            ));
            return (last.to_vec(), errors);
        }
    };
    let list = match station.get("speakers") {
        None => return (default_cast(), errors),
        Some(toml::Value::Array(a)) => a,
        Some(v) => {
            errors.push(format!(
                "[station] speakers = {v} must be [[station.speakers]] tables; keeping the last cast"
            ));
            return (last.to_vec(), errors);
        }
    };
    let mut cast: Vec<Speaker> = Vec::new();
    for (i, v) in list.iter().enumerate() {
        let n = i + 1;
        let Some(t) = v.as_table() else {
            errors.push(format!("[[station.speakers]] #{n} is not a table; skipped"));
            continue;
        };
        let id = t.get("id").and_then(|x| x.as_str()).unwrap_or("");
        if !valid_speaker_id(id) {
            errors.push(format!(
                "[[station.speakers]] #{n}: id {id:?} is not a speaker id; skipped"
            ));
            continue;
        }
        if cast.iter().any(|s| s.id == id) {
            errors.push(format!(
                "[[station.speakers]] #{n}: id {id:?} is used twice; skipped"
            ));
            continue;
        }
        let voice = t.get("voice").and_then(|x| x.as_str()).unwrap_or("");
        if !valid_voice_ref(voice) {
            errors.push(format!(
                "[[station.speakers]] {id}: voice {voice:?} is not a reference name; skipped"
            ));
            continue;
        }
        let speed = match t.get("speed") {
            None => None,
            Some(x) => match x.as_float().or_else(|| x.as_integer().map(|i| i as f64)) {
                Some(s) if SPEED_RANGE.contains(&s) => Some(s),
                _ => {
                    errors.push(format!(
                        "[[station.speakers]] {id}: speed = {x} is not a number in 0.8..1.3; using the [voice] speed"
                    ));
                    None
                }
            },
        };
        cast.push(Speaker {
            id: id.to_string(),
            voice: voice.to_string(),
            speed,
        });
    }
    if cast.is_empty() {
        errors.push("[station] has no usable speaker; keeping the last cast".into());
        return (last.to_vec(), errors);
    }
    (cast, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (Vec<Speaker>, Vec<String>) {
        from_toml(&toml::from_str(text).unwrap(), &[])
    }

    #[test]
    fn no_station_table_is_the_default_cast() {
        assert_eq!(parse("[voice]\nspeed = 1.1\n").0, default_cast());
        assert_eq!(parse("[station]\nhosts = \"one\"\n").0, default_cast());
    }

    #[test]
    fn reads_the_contract_fixture() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../contracts/fixtures/config/cast.toml"),
        )
        .unwrap();
        let (cast, errors) = parse(&text);
        assert!(errors.is_empty(), "{errors:?}");
        // Same ids, voices and speeds as the default cast: kenta reads in C (the VM1 pick), as
        // the contracts fixture says.
        let strip = |c: &[Speaker]| -> Vec<(String, Option<f64>)> {
            c.iter().map(|s| (s.id.clone(), s.speed)).collect()
        };
        assert_eq!(strip(&cast), strip(&default_cast()));
        let voices: Vec<&str> = cast.iter().map(|s| s.voice.as_str()).collect();
        assert_eq!(voices, ["C", "G"]);
        let voices: Vec<String> = default_cast().into_iter().map(|s| s.voice).collect();
        assert_eq!(voices, ["C", "G"]);
    }

    #[test]
    fn bad_entries_are_skipped_and_reported() {
        let (cast, errors) = parse(
            r#"
[[station.speakers]]
id = "ada"
voice = "D"
speed = 1.2
[[station.speakers]]
id = "Bad Id"
voice = "B"
[[station.speakers]]
id = "ada"
voice = "B"
[[station.speakers]]
id = "cy"
voice = "../x"
[[station.speakers]]
id = "dee"
voice = "G"
speed = 3
"#,
        );
        assert_eq!(
            cast,
            vec![
                Speaker {
                    id: "ada".into(),
                    voice: "D".into(),
                    speed: Some(1.2)
                },
                Speaker {
                    id: "dee".into(),
                    voice: "G".into(),
                    speed: None
                },
            ]
        );
        assert_eq!(errors.len(), 4, "{errors:?}");
    }

    #[test]
    fn unusable_station_keeps_the_last_cast() {
        let last = vec![Speaker {
            id: "x".into(),
            voice: "B".into(),
            speed: None,
        }];
        let doc: toml::Table = toml::from_str("station = 3\n").unwrap();
        let (c, e) = from_toml(&doc, &last);
        assert_eq!((c, e.len()), (last.clone(), 1));
        let doc: toml::Table = toml::from_str("[[station.speakers]]\nid = \"q\"\n").unwrap();
        let (c, e) = from_toml(&doc, &last);
        assert_eq!((c, e.len()), (last, 2));
    }

    #[test]
    fn id_and_ref_patterns() {
        for ok in ["kenta", "v", "a1_b-c"] {
            assert!(valid_speaker_id(ok), "{ok}");
        }
        for bad in ["", "Kenta", "1a", "a b", &"a".repeat(33)] {
            assert!(!valid_speaker_id(bad), "{bad}");
        }
        assert!(valid_voice_ref("B") && valid_voice_ref("female_3"));
        assert!(!valid_voice_ref("") && !valid_voice_ref("a/b") && !valid_voice_ref("a.b"));
    }

    #[test]
    fn legacy_ids_read_as_the_new_ones() {
        let c = default_cast();
        assert_eq!(find(&c, "buster").map(|s| s.voice.as_str()), Some("C"));
        assert_eq!(find(&c, "viola").map(|s| s.voice.as_str()), Some("G"));
        assert_eq!(canon(&c, "buster"), "kenta");
        assert_eq!(canon(&c, "viola"), "kaede");
        assert_eq!(canon(&c, "kenta"), "kenta");
        assert_eq!(canon(&c, "zed"), "zed");
        // A user's own buster stays theirs; with no kenta in the cast there is nothing to map.
        let (own, _) = parse(
            "[[station.speakers]]\nid = \"buster\"\nvoice = \"B\"\n[[station.speakers]]\nid = \"ada\"\nvoice = \"D\"\n",
        );
        assert_eq!(find(&own, "buster").map(|s| s.voice.as_str()), Some("B"));
        assert_eq!(canon(&own, "buster"), "buster");
        assert!(find(&own, "viola").is_none());
        assert_eq!(canon(&own, "viola"), "viola");
    }
}
