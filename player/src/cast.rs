//! The station's cast (contracts/cast.v1.schema.json, docs/cast-design.md):
//! the `[station]` table of config.toml, read for names on screen. The
//! player never assigns speakers (the writer does); it only shows them and
//! lets the user swap one (`H` on a RUNDOWN row, section 9.3).
//!
//! No `[station]` table, or no `speakers`: the default cast, Buster Hale
//! (voice B, male) and Viola Brandt (voice G, female), both original
//! on-air names.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

/// One `[[station.speakers]]` entry (the fields the player uses; the rest
/// is the writer's and the voice's).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub call: Option<String>,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    pub voice: String,
    pub gender: String,
    #[serde(default)]
    pub style: Option<String>,
    #[serde(default)]
    pub speed: Option<f64>,
}

impl Speaker {
    /// How the other host addresses them: `call`, else the first word of
    /// `name`.
    pub fn call(&self) -> &str {
        self.call
            .as_deref()
            .or_else(|| self.name.split_whitespace().next())
            .unwrap_or(&self.id)
    }
}

#[derive(Default, Deserialize)]
struct StationTable {
    #[serde(default)]
    speakers: Vec<Speaker>,
    #[serde(default)]
    hosts: Option<String>,
    #[serde(default)]
    host: Option<String>,
}

#[derive(Default, Deserialize)]
struct Tables {
    #[serde(default)]
    station: Option<StationTable>,
}

/// The cast: its speakers (the first is the lead) and the station's hosts
/// mode for time with no program on air.
#[derive(Clone, Debug, PartialEq)]
pub struct Cast {
    pub speakers: Vec<Speaker>,
    /// one | alternate (default alternate).
    pub hosts: String,
    /// The station's host (default: the first speaker).
    pub host: Option<String>,
    /// Why `[station]` could not be read (the default cast is used).
    pub error: Option<String>,
}

impl Default for Cast {
    fn default() -> Self {
        Self::builtin()
    }
}

fn speaker(id: &str, name: &str, ru: &str, voice: &str, gender: &str, speed: f64) -> Speaker {
    Speaker {
        id: id.into(),
        name: name.into(),
        call: name.split_whitespace().next().map(str::to_string),
        names: BTreeMap::from([("ru".to_string(), ru.to_string())]),
        voice: voice.into(),
        gender: gender.into(),
        style: None,
        speed: Some(speed),
    }
}

impl Cast {
    /// The default cast (docs/cast-design.md 3.1).
    pub fn builtin() -> Self {
        Self {
            speakers: vec![
                speaker("buster", "Buster Hale", "Бастер Хейл", "C", "male", 1.08),
                speaker("viola", "Viola Brandt", "Виола Брандт", "G", "female", 1.0),
            ],
            hosts: "alternate".into(),
            host: None,
            error: None,
        }
    }

    /// From config.toml text: its `[station]` table, else the default.
    pub fn from_text(text: &str) -> Self {
        match toml::from_str::<Tables>(text) {
            Ok(t) => {
                let st = t.station.unwrap_or_default();
                let mut c = Self::builtin();
                if !st.speakers.is_empty() {
                    c.speakers = st.speakers;
                }
                if let Some(h) = st.hosts {
                    c.hosts = h;
                }
                c.host = st.host;
                c
            }
            Err(e) => Self {
                error: Some(format!("[station]: {e}")),
                ..Self::builtin()
            },
        }
    }

    /// From `config.toml` (the default cast when it is missing).
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(_) => Self::builtin(),
        }
    }

    pub fn get(&self, id: &str) -> Option<&Speaker> {
        self.speakers.iter().find(|s| s.id == id)
    }

    /// The station's host: `host`, else the first speaker.
    pub fn lead(&self) -> Option<&str> {
        self.host
            .as_deref()
            .or_else(|| self.speakers.first().map(|s| s.id.as_str()))
    }

    /// "Viola"; an id not in the cast (removed from config) shows bare.
    pub fn call<'a>(&'a self, id: &'a str) -> &'a str {
        self.get(id).map_or(id, Speaker::call)
    }

    /// "Viola Brandt"; an unknown id shows bare.
    pub fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.get(id).map_or(id, |s| s.name.as_str())
    }

    /// The speaker after `id` in cast order (two speakers: the other one);
    /// an unknown id: the first.
    pub fn next_after(&self, id: &str) -> Option<&str> {
        let n = self.speakers.len();
        if n == 0 {
            return None;
        }
        let i = self
            .speakers
            .iter()
            .position(|s| s.id == id)
            .map_or(0, |i| (i + 1) % n);
        Some(self.speakers[i].id.as_str())
    }

    /// The short duet label: "Bus+Vio" (the first three letters of each
    /// call).
    pub fn duet(&self, lead: &str, cohost: &str) -> String {
        let short = |id: &str| self.call(id).chars().take(3).collect::<String>();
        format!("{}+{}", short(lead), short(cohost))
    }

    /// "Buster & Viola", for the header and the picker.
    pub fn pair(&self) -> String {
        self.speakers
            .iter()
            .map(Speaker::call)
            .collect::<Vec<_>>()
            .join(" & ")
    }

    /// The header's hosts: "Buster & Viola" (alternate), "Viola" (one).
    pub fn on_air_text(&self, hosts: &str, host: Option<&str>) -> String {
        match hosts {
            "alternate" if self.speakers.len() > 1 => self.pair(),
            _ => self.call(host.or(self.lead()).unwrap_or("")).to_string(),
        }
    }

    /// Who speaks under a hosts mode: "Buster", "Buster & Viola take
    /// turns, Buster first", "by daypart".
    pub fn hosts_text(&self, hosts: &str, host: Option<&str>) -> String {
        let host = host.or(self.lead()).unwrap_or("");
        match hosts {
            "alternate" if self.speakers.len() > 1 => {
                format!("{} take turns, {} first", self.pair(), self.call(host))
            }
            "by_daypart" => "by daypart".into(),
            _ => self.call(host).to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cast_without_a_station_table() {
        let c = Cast::from_text("[player]\nair_mode = \"auto\"\n");
        assert_eq!(c, Cast::builtin());
        assert_eq!(c.call("buster"), "Buster");
        assert_eq!(c.name("viola"), "Viola Brandt");
        assert_eq!(c.get("viola").unwrap().gender, "female");
        // Buster's default voice is C (blind round VM1); Viola stays on G.
        assert_eq!(c.get("buster").unwrap().voice, "C");
        assert_eq!(c.get("viola").unwrap().voice, "G");
        assert_eq!(c.lead(), Some("buster"));
        assert_eq!(c.next_after("buster"), Some("viola"));
        assert_eq!(c.next_after("viola"), Some("buster"));
        // A removed speaker shows bare and cycles to the first.
        assert_eq!(c.call("ghost"), "ghost");
        assert_eq!(c.next_after("ghost"), Some("buster"));
        assert_eq!(c.duet("buster", "viola"), "Bus+Vio");
        assert_eq!(c.pair(), "Buster & Viola");
    }

    #[test]
    fn the_fixture_cast_reads() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/config/cast.toml"),
        )
        .unwrap();
        let c = Cast::from_text(&text);
        assert_eq!(c.error, None);
        assert_eq!(c.speakers.len(), 2);
        assert_eq!(c.hosts, "alternate");
        assert_eq!(c.lead(), Some("buster"));
        assert_eq!(c.get("buster").unwrap().voice, "C");
        assert_eq!(c.get("viola").unwrap().names["ru"], "Виола Брандт");
        assert_eq!(
            c.hosts_text("alternate", Some("viola")),
            "Buster & Viola take turns, Viola first"
        );
        assert_eq!(c.hosts_text("one", None), "Buster");
    }

    #[test]
    fn call_defaults_to_the_first_word_and_three_cycle() {
        let c = Cast::from_text(
            r#"
[station]
hosts = "one"
host = "cleo"
[[station.speakers]]
id = "amos"
name = "Amos Wren"
voice = "B"
gender = "male"
[[station.speakers]]
id = "bea"
name = "Bea Quill"
call = "Bee"
voice = "G"
gender = "female"
[[station.speakers]]
id = "cleo"
name = "Cleo Marsh"
voice = "C"
gender = "female"
"#,
        );
        assert_eq!(c.error, None);
        assert_eq!(c.call("amos"), "Amos");
        assert_eq!(c.call("bea"), "Bee");
        assert_eq!(c.lead(), Some("cleo"));
        assert_eq!(c.next_after("amos"), Some("bea"));
        assert_eq!(c.next_after("cleo"), Some("amos"));
    }

    #[test]
    fn a_broken_station_table_falls_back_and_says_so() {
        let c = Cast::from_text("[station]\nspeakers = 3\n");
        assert_eq!(c.speakers, Cast::builtin().speakers);
        assert!(c.error.is_some());
    }
}
