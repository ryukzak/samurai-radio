//! Cast (docs/cast-design.md, contracts/cast.v1.schema.json): the station's named speakers
//! (`[station]` of config.toml, the default cast built in), the persona block of every prompt,
//! and the gendered phrases of the templates (ru / es self-references, the co-host, hand-offs
//! and takes).
//!
//! The default on-air names are the user's chosen stage names; the VOICES stay original
//! (never a cloned real person's or character's voice), and the `style` text is the only
//! persona input.

use crate::lang::Lang;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gender {
    Male,
    Female,
}

impl Gender {
    pub fn as_str(self) -> &'static str {
        match self {
            Gender::Male => "male",
            Gender::Female => "female",
        }
    }
    /// he / she
    pub fn he(self) -> &'static str {
        match self {
            Gender::Male => "he",
            Gender::Female => "she",
        }
    }
    /// his / her
    pub fn his(self) -> &'static str {
        match self {
            Gender::Male => "his",
            Gender::Female => "her",
        }
    }
    /// The form of a gendered word: `m` for a man, `f` for a woman.
    pub fn pick<'a>(self, m: &'a str, f: &'a str) -> &'a str {
        match self {
            Gender::Male => m,
            Gender::Female => f,
        }
    }
}

/// One `[[station.speakers]]` entry, defaults applied.
#[derive(Debug, Clone, PartialEq)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    /// How the other host addresses them on air (default: the first word of `name`).
    pub call: String,
    /// The name inside another language's phrases (`ru` = Cyrillic for the TTS).
    pub names: BTreeMap<String, String>,
    /// Voice reference NAME (voice/ref/station-<NAME>).
    pub voice: String,
    pub gender: Gender,
    pub style: Option<String>,
    pub speed: Option<f64>,
}

impl Speaker {
    /// The name as spoken and as written into prompts and scripts ([`spoken_name`]).
    pub fn spoken(&self) -> String {
        spoken_name(&self.name)
    }
    /// The full name as spoken in `lang`'s phrases (absent: `name`), [`spoken_name`].
    pub fn name_in(&self, lang: Lang) -> String {
        spoken_name(self.names.get(lang.code()).unwrap_or(&self.name))
    }
    /// The call name as spoken and as written into prompts and scripts ([`spoken_name`]).
    pub fn spoken_call(&self) -> String {
        spoken_name(&self.call)
    }
    /// The call name in `lang`, spoken: the word of the language's name that stands where the
    /// call stands in `name` ("Hattori Hanzō" called "Hanzō" -> "Хандзо"), else its first word.
    pub fn call_in(&self, lang: Lang) -> String {
        match self.names.get(lang.code()) {
            Some(n) => {
                let words: Vec<&str> = n.split_whitespace().collect();
                let at = self
                    .name
                    .split_whitespace()
                    .position(|w| w == self.call)
                    .filter(|i| *i < words.len())
                    .unwrap_or(0);
                spoken_name(words.get(at).copied().unwrap_or(n))
            }
            None => self.spoken_call(),
        }
    }
}

/// The `[station]` table, defaults applied.
#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    /// In order; the first is the lead. Never empty.
    pub speakers: Vec<Speaker>,
    /// `one` | `alternate`: who speaks when no program is on air.
    pub hosts: String,
    /// The lead for `one`, the first speaker of the day for `alternate`.
    pub host: String,
    /// Duet occasions: sign_on, sign_off, retro, roundup.
    pub duets: Vec<String>,
    pub handoff: bool,
    pub handoff_max_gap_minutes: u32,
    pub handoff_max_per_hour: u32,
}

pub const OCCASIONS: [&str; 4] = ["sign_on", "sign_off", "retro", "roundup"];

fn default_speakers() -> Vec<Speaker> {
    vec![
        Speaker {
            id: "kenta".into(),
            name: "Hattori Hanzō".into(),
            call: "Hanzō".into(),
            names: [("ru".to_string(), "Хаттори Хандзо".to_string())].into(),
            voice: "C".into(),
            gender: Gender::Male,
            style: Some(
                "Excited, high-energy newsreel barker, a grinning showman; quick patter, big \
                 exclamations, loves a drumroll. A samurai-style stage name on a 1930s-style radio \
                 show."
                    .into(),
            ),
            speed: Some(1.08),
        },
        Speaker {
            id: "kaede".into(),
            name: "Gogo Yubari".into(),
            call: "Gogo".into(),
            names: [("ru".to_string(), "Гого Юбари".to_string())].into(),
            voice: "G".into(),
            gender: Gender::Female,
            style: Some(
                "Warm, husky late-evening voice with dry humor; teases Hanzō gently, never shouts. \
                 A samurai-style stage name on a 1930s-style radio show."
                    .into(),
            ),
            speed: Some(1.0),
        },
    ]
}

/// The ids of the first default cast (Buster Hale, Viola Brandt; renamed 2026-12-21) and the
/// default ids that replaced them. Read anywhere an id is read, never written.
pub const LEGACY_IDS: [(&str, &str); 2] = [("buster", "kenta"), ("viola", "kaede")];

/// The default id an old default id stands for (`buster` -> `kenta`).
pub fn legacy_alias(id: &str) -> Option<&'static str> {
    LEGACY_IDS.iter().find(|(o, _)| *o == id).map(|(_, n)| *n)
}

/// The name as spoken: Latin macron vowels (romanized Japanese) folded to plain ones ("Hattori Hanzō"
/// -> "Hattori Hanzo"), so the TTS reads a plain spelling. Every name the writer puts into a
/// prompt or a script goes through this; the screen keeps the written name.
pub fn spoken_name(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ā' => 'a',
            'ē' => 'e',
            'ī' => 'i',
            'ō' => 'o',
            'ū' => 'u',
            'Ā' => 'A',
            'Ē' => 'E',
            'Ī' => 'I',
            'Ō' => 'O',
            'Ū' => 'U',
            c => c,
        })
        .collect()
}

impl Default for Station {
    /// The default cast: Hattori Hanzō (C, male) and Gogo Yubari (G, female).
    fn default() -> Self {
        Station {
            speakers: default_speakers(),
            hosts: "alternate".into(),
            host: "kenta".into(),
            duets: OCCASIONS.iter().map(|s| s.to_string()).collect(),
            handoff: true,
            handoff_max_gap_minutes: 20,
            handoff_max_per_hour: 2,
        }
    }
}

fn id_ok(s: &str) -> bool {
    let mut c = s.chars();
    (1..=32).contains(&s.len())
        && c.next().is_some_and(|x| x.is_ascii_lowercase())
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_' || x == '-')
}

fn voice_ok(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.chars()
            .all(|x| x.is_ascii_alphanumeric() || x == '_' || x == '-')
}

fn str_of<'a>(t: &'a toml::Table, k: &str, at: &str) -> Result<Option<&'a str>, String> {
    match t.get(k) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("{at}.{k}: want a string")),
    }
}

fn int_of(t: &toml::Table, k: &str, lo: i64, hi: i64) -> Result<Option<u32>, String> {
    match t.get(k) {
        None => Ok(None),
        Some(toml::Value::Integer(i)) if (lo..=hi).contains(i) => Ok(Some(*i as u32)),
        Some(_) => Err(format!("station.{k}: want a whole number {lo} to {hi}")),
    }
}

fn speaker_of(v: &toml::Value, n: usize) -> Result<Speaker, String> {
    let at = format!("station.speakers #{n}");
    let t = v.as_table().ok_or(format!("{at}: want a table"))?;
    for k in t.keys() {
        if ![
            "id", "name", "call", "names", "voice", "gender", "style", "speed",
        ]
        .contains(&k.as_str())
        {
            return Err(format!("{at}: unknown key {k}"));
        }
    }
    let need = |k: &str| -> Result<String, String> {
        str_of(t, k, &at)?
            .map(String::from)
            .ok_or(format!("{at}: {k} is required"))
    };
    let id = need("id")?;
    if !id_ok(&id) {
        return Err(format!(
            "{at}: id {id:?}: want lower case letters, digits, _ or - (e.g. kenta)"
        ));
    }
    let name = need("name")?;
    if name.trim().is_empty() || name.chars().count() > 40 {
        return Err(format!("{at}: name: 1 to 40 characters"));
    }
    let voice = need("voice")?;
    if !voice_ok(&voice) {
        return Err(format!(
            "{at}: voice {voice:?}: want a reference NAME like C or G"
        ));
    }
    let gender = match need("gender")?.as_str() {
        "male" => Gender::Male,
        "female" => Gender::Female,
        g => return Err(format!("{at}: gender {g:?}: want male or female")),
    };
    let call = match str_of(t, "call", &at)? {
        Some(c) if !c.trim().is_empty() && c.chars().count() <= 20 => c.to_string(),
        Some(_) => return Err(format!("{at}: call: 1 to 20 characters")),
        None => name.split_whitespace().next().unwrap_or(&name).to_string(),
    };
    let mut names = BTreeMap::new();
    if let Some(v) = t.get("names") {
        let nt = v.as_table().ok_or(format!("{at}.names: want a table"))?;
        for (k, v) in nt {
            let s = v.as_str().ok_or(format!("{at}.names.{k}: want a string"))?;
            if k.len() != 2 || !k.chars().all(|c| c.is_ascii_lowercase()) {
                return Err(format!("{at}.names: {k:?} is not a language code"));
            }
            names.insert(k.clone(), s.to_string());
        }
    }
    let style = str_of(t, "style", &at)?.map(String::from);
    if style.as_ref().is_some_and(|s| s.chars().count() > 300) {
        return Err(format!("{at}: style: at most 300 characters"));
    }
    let speed = match t.get("speed") {
        None => None,
        Some(v) => {
            let x = v
                .as_float()
                .or(v.as_integer().map(|i| i as f64))
                .ok_or(format!("{at}.speed: want a number"))?;
            if !(0.8..=1.3).contains(&x) {
                return Err(format!("{at}.speed = {x}: want 0.8 to 1.3"));
            }
            Some(x)
        }
    };
    Ok(Speaker {
        id,
        name,
        call,
        names,
        voice,
        gender,
        style,
        speed,
    })
}

impl Station {
    /// The `[station]` table (cast.v1). Errors name the bad key.
    pub fn from_table(t: &toml::Table) -> Result<Station, String> {
        let known = [
            "speakers",
            "hosts",
            "host",
            "duets",
            "handoff",
            "handoff_max_gap_minutes",
            "handoff_max_per_hour",
        ];
        if let Some(k) = t.keys().find(|k| !known.contains(&k.as_str())) {
            return Err(format!("station.{k}: unknown key"));
        }
        let mut st = Station::default();
        if let Some(v) = t.get("speakers") {
            let a = v
                .as_array()
                .ok_or("station.speakers: want [[station.speakers]] tables")?;
            if a.is_empty() || a.len() > 8 {
                return Err("station.speakers: 1 to 8 speakers".into());
            }
            let sp: Vec<Speaker> = a
                .iter()
                .enumerate()
                .map(|(i, v)| speaker_of(v, i + 1))
                .collect::<Result<_, _>>()?;
            for (i, s) in sp.iter().enumerate() {
                if sp[..i].iter().any(|o| o.id == s.id) {
                    return Err(format!("station.speakers: id {:?} twice", s.id));
                }
                if sp[..i].iter().any(|o| o.name == s.name) {
                    return Err(format!("station.speakers: name {:?} twice", s.name));
                }
            }
            st.host = sp[0].id.clone();
            st.speakers = sp;
        }
        if let Some(h) = str_of(t, "hosts", "station")? {
            if !["one", "alternate"].contains(&h) {
                return Err(format!("station.hosts = {h:?}: want one or alternate"));
            }
            st.hosts = h.into();
        }
        if let Some(h) = str_of(t, "host", "station")? {
            match st.speaker(h) {
                Some(sp) => st.host = sp.id.clone(),
                None => return Err(format!("station.host = {h:?}: not a speaker id")),
            }
        }
        if let Some(v) = t.get("duets") {
            let a = v.as_array().ok_or("station.duets: want a list")?;
            let mut d = vec![];
            for x in a {
                let s = x.as_str().unwrap_or("");
                if !OCCASIONS.contains(&s) {
                    return Err(format!("station.duets: {x}: want {}", OCCASIONS.join(", ")));
                }
                if !d.iter().any(|y: &String| y == s) {
                    d.push(s.to_string());
                }
            }
            st.duets = d;
        }
        if let Some(v) = t.get("handoff") {
            st.handoff = v.as_bool().ok_or("station.handoff: want true or false")?;
        }
        if let Some(n) = int_of(t, "handoff_max_gap_minutes", 1, 60)? {
            st.handoff_max_gap_minutes = n;
        }
        if let Some(n) = int_of(t, "handoff_max_per_hour", 0, 10)? {
            st.handoff_max_per_hour = n;
        }
        if st.speakers.len() < 2 {
            // One voice: no duets, no hand-offs.
            st.duets.clear();
            st.handoff = false;
        }
        Ok(st)
    }

    /// The `[station]` of a config.toml text; absent = the default cast.
    pub fn parse(text: &str) -> Result<Station, String> {
        let doc: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| format!("config.toml does not parse: {}", e.message()))?;
        match doc.get("station") {
            None => Ok(Station::default()),
            Some(toml::Value::Table(t)) => Station::from_table(t),
            Some(_) => Err("config.toml: [station] must be a table".into()),
        }
    }

    /// `$RADIO_HOME/config.toml`'s `[station]`; a missing file is the default cast, a bad table
    /// is an error (the caller says so and uses the default cast).
    pub fn load(home: &Path) -> Result<Station> {
        let p = crate::cfgfile::path(home);
        match std::fs::read_to_string(&p) {
            Ok(t) => Station::parse(&t).map_err(anyhow::Error::msg),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Station::default()),
            Err(e) => Err(e).with_context(|| format!("read {}", p.display())),
        }
    }

    /// [`Station::load`], a bad table reported on stderr and replaced by the default cast.
    pub fn load_or_default(home: &Path) -> Station {
        Station::load(home).unwrap_or_else(|e| {
            eprintln!("cast: [station]: {e:#}; using the default cast");
            Station::default()
        })
    }

    /// The speaker of `id`; an old default id (`buster`, `viola`) that this cast does not
    /// define reads as the default id that replaced it ([`LEGACY_IDS`]).
    pub fn speaker(&self, id: &str) -> Option<&Speaker> {
        self.speakers.iter().find(|s| s.id == id).or_else(|| {
            let n = legacy_alias(id)?;
            self.speakers.iter().find(|s| s.id == n)
        })
    }

    /// The id to write for an id read from a file: the speaker's own id (an old default id
    /// becomes the new one); an id not in the cast stays as it is.
    pub fn canon(&self, id: &str) -> String {
        self.speaker(id)
            .map(|s| s.id.clone())
            .unwrap_or_else(|| id.to_string())
    }

    /// The station host (a known id, else the first speaker).
    pub fn host(&self) -> &Speaker {
        self.speaker(&self.host).unwrap_or(&self.speakers[0])
    }

    /// The cast member after `id` in cast order (two speakers: the other one). An unknown id:
    /// the first speaker.
    pub fn next_after(&self, id: &str) -> &Speaker {
        let id = self.canon(id);
        match self.speakers.iter().position(|s| s.id == id) {
            Some(i) => &self.speakers[(i + 1) % self.speakers.len()],
            None => &self.speakers[0],
        }
    }

    pub fn duet_on(&self, occasion: &str) -> bool {
        self.speakers.len() >= 2 && self.duets.iter().any(|d| d == occasion)
    }

    /// A speaker's voice reference, if the id is known.
    pub fn voice_of(&self, id: &str) -> Option<String> {
        self.speaker(id).map(|s| s.voice.clone())
    }
}

// ---------------------------------------------------------------- persona block

/// The persona block of a prompt (design section 5): who writes, the co-hosts, the grammar of
/// the team languages, and the naming rule.
pub fn persona(st: &Station, sp: &Speaker, langs: &[Lang]) -> String {
    let others: Vec<&Speaker> = st.speakers.iter().filter(|s| s.id != sp.id).collect();
    let g = sp.gender;
    let mut o = format!(
        "You are writing for {}, a {} 1930s mid-Atlantic radio announcer on Samurai Radio.\n",
        sp.spoken().to_uppercase(),
        g.as_str()
    );
    if let Some(s) = &sp.style {
        o.push_str(&format!("Persona: {}\n", spoken_name(s)));
    }
    o.push_str(&format!(
        "Write in {} voice, first person. {} refers to {}self as \"{}\" / \"your announcer, {}\".\n",
        g.his(),
        cap(g.he()),
        g.pick("him", "her"),
        sp.spoken(),
        sp.spoken_call()
    ));
    for c in &others {
        o.push_str(&format!(
            "{} co-host is {} ({}), called \"{}\"; about {}: {}/{}.\n",
            cap(g.his()),
            c.spoken().to_uppercase(),
            c.gender.as_str(),
            c.spoken_call(),
            c.spoken_call(),
            c.gender.he(),
            c.gender.his()
        ));
    }
    let co = others.first().copied();
    for l in langs {
        o.push_str(&grammar_line(*l, sp, co));
        o.push('\n');
    }
    for c in others.iter().filter(|c| honorific_ok(c)) {
        o.push_str(&format!(
            "Now and then (not every time) you may playfully address {} with the Japanese \
             honorific: \"{}-san\".\n",
            c.spoken_call(),
            c.spoken_call()
        ));
    }
    o.push_str("Never imitate any real person or character. Keep the facts verbatim.\n");
    o
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The grammar note for one team language.
fn grammar_line(l: Lang, sp: &Speaker, co: Option<&Speaker>) -> String {
    let g = sp.gender;
    match l {
        Lang::Ru => {
            let mut s = format!(
                "Grammar: in Russian phrases use {} forms for {} ({}, {}); only inside a Russian \
                 phrase write {} name as \"{}\" (in English sentences always \"{}\")",
                g.pick("masculine", "feminine"),
                g.pick("him", "her"),
                ru_glad(g),
                g.pick("я был готов", "я была готова"),
                g.his(),
                sp.name_in(l),
                sp.spoken()
            );
            if let Some(c) = co {
                s.push_str(&format!(
                    "; {} for {} ({})",
                    c.gender.pick("masculine", "feminine"),
                    c.spoken_call(),
                    colleague(Lang::Ru, c)
                ));
            }
            s.push('.');
            s
        }
        Lang::Es => {
            let mut s = format!(
                "Grammar: in Spanish phrases use {} forms for {} ({}, {})",
                g.pick("masculine", "feminine"),
                g.pick("him", "her"),
                g.pick("encantado", "encantada"),
                g.pick("listo", "lista")
            );
            if let Some(c) = co {
                s.push_str(&format!(
                    "; {} for {} ({})",
                    c.gender.pick("masculine", "feminine"),
                    c.spoken_call(),
                    colleague(Lang::Es, c)
                ));
            }
            s.push('.');
            s
        }
    }
}

// ---------------------------------------------------------------- gendered phrases

/// "я рад" / "я рада".
pub fn ru_glad(g: Gender) -> &'static str {
    g.pick("я рад", "я рада")
}

/// "Glad to be with you" in a team language, in the speaker's grammatical gender.
pub fn glad(l: Lang, g: Gender) -> String {
    match l {
        Lang::Ru => format!("Я {} быть с вами!", g.pick("рад", "рада")),
        Lang::Es => format!(
            "¡{} de estar con ustedes!",
            g.pick("Encantado", "Encantada")
        ),
    }
}

/// The speaker's own hello in a team language: name and a gendered self-reference.
pub fn hello(l: Lang, sp: &Speaker) -> String {
    let g = sp.gender;
    match l {
        Lang::Ru => format!(
            "{} в эфире, {} вас слышать!",
            sp.name_in(l),
            g.pick("рад", "рада")
        ),
        Lang::Es => format!(
            "¡{} al micrófono, {} de estar con ustedes!",
            sp.name_in(l),
            g.pick("encantado", "encantada")
        ),
    }
}

/// "my colleague Gogo" / "моя коллега Гого" / "mi compañera Gogo": the co-host's gender.
pub fn colleague(l: Lang, co: &Speaker) -> String {
    let g = co.gender;
    match l {
        Lang::Ru => format!("{} {}", g.pick("мой коллега", "моя коллега"), co.call_in(l)),
        Lang::Es => format!(
            "{} {}",
            g.pick("mi compañero", "mi compañera"),
            co.call_in(l)
        ),
    }
}

/// "My colleague is ready" in a team language: both genders agree with the co-host.
pub fn colleague_ready(l: Lang, co: &Speaker) -> String {
    let g = co.gender;
    match l {
        Lang::Ru => format!(
            "{} уже {}!",
            cap(&colleague(l, co)),
            g.pick("готов", "готова")
        ),
        Lang::Es => format!(
            "¡{} ya está {}!",
            cap(&colleague(l, co)),
            g.pick("listo", "lista")
        ),
    }
}

/// The built-in hosts (Hanzō, Gogo), as built in: their samurai-style names take the playful
/// "-san" now and then. A user's own cast never gets it.
pub fn honorific_ok(sp: &Speaker) -> bool {
    default_speakers()
        .iter()
        .any(|d| d.id == sp.id && d.call == sp.call)
}

/// How a hand-off addresses `to`: about one time in three (the same for the same `seed`) a
/// built-in host is "Gogo-san"; otherwise the call name.
pub fn address(to: &Speaker, seed: &str) -> String {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(format!("honorific:{seed}").as_bytes());
    if honorific_ok(to) && h[0] % 3 == 0 {
        format!("{}-san", to.spoken_call())
    } else {
        to.spoken_call()
    }
}

/// The hand-off sentence (the jingle's last), English on air. `seed` (the target slot id)
/// picks the playful honorific now and then ([`address`]).
pub fn handoff_en(to: &Speaker, what: Option<&str>, seed: &str) -> String {
    let who = address(to, seed);
    match what {
        Some(w) => format!("And now, over to {who} with {w}!"),
        None => format!("And now, over to {who}!"),
    }
}

/// The hand-off in a team language (vocative: no case endings to get wrong).
pub fn handoff_in(l: Lang, to: &Speaker) -> String {
    match l {
        Lang::Ru => format!("{}, тебе слово!", to.call_in(l)),
        Lang::Es => format!("¡Y ahora, con ustedes, {}!", to.call_in(l)),
    }
}

/// The take: "Thank you, Hanzo!".
pub fn take_en(from: &Speaker) -> String {
    format!("Thank you, {}!", from.spoken_call())
}

pub fn take_in(l: Lang, from: &Speaker) -> String {
    match l {
        Lang::Ru => format!("Спасибо, {}!", from.call_in(l)),
        Lang::Es => format!("¡Gracias, {}!", from.call_in(l)),
    }
}

/// What the next slot is about, for "over to Gogo with ...".
pub fn handoff_what(kind: &str, routine: Option<&str>) -> Option<&'static str> {
    match (kind, routine) {
        ("routine", Some("time_check")) => Some("the time"),
        ("routine", Some("weather")) => Some("the repo weather"),
        ("routine", Some("station_id")) => None,
        ("routine", Some("tease")) => Some("what's on later"),
        ("routine", Some("meeting_before")) => Some("a reminder"),
        ("routine", Some("sign_off")) => Some("the sign-off"),
        ("news" | "breaking", _) => Some("the news"),
        ("retro", _) => Some("the retro"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cast_and_call_default() {
        let st = Station::parse("[writer]\nuse_claude = false\n").unwrap();
        assert_eq!(st, Station::default());
        assert_eq!(st.speakers[0].name, "Hattori Hanzō");
        assert_eq!(st.speakers[0].voice, "C");
        assert_eq!(st.speakers[1].voice, "G");
        assert_eq!(st.speakers[1].gender, Gender::Female);
        let st = Station::parse(
            "[[station.speakers]]\nid = \"ann\"\nname = \"Ann Quill\"\nvoice = \"G\"\ngender = \"female\"\n\
             [[station.speakers]]\nid = \"rex\"\nname = \"Rex Dunmore\"\nvoice = \"B\"\ngender = \"male\"\n",
        )
        .unwrap();
        assert_eq!(st.speakers[0].call, "Ann");
        assert_eq!(st.host, "ann");
        assert_eq!(st.next_after("ann").id, "rex");
        assert_eq!(st.next_after("rex").id, "ann");
        assert_eq!(st.next_after("gone").id, "ann");
    }

    #[test]
    fn bad_tables_are_errors() {
        for (t, want) in [
            ("[station]\nhost = \"nobody\"\n", "not a speaker id"),
            (
                "[station]\nhosts = \"by_daypart\"\n",
                "want one or alternate",
            ),
            ("[station]\nduets = [\"lunch\"]\n", "station.duets"),
            ("[station]\nfoo = 1\n", "unknown key"),
            (
                "[[station.speakers]]\nid = \"a\"\nname = \"A B\"\nvoice = \"B\"\ngender = \"x\"\n",
                "gender",
            ),
            (
                "[[station.speakers]]\nid = \"a\"\nname = \"A B\"\nvoice = \"B\"\ngender = \"male\"\n\
                 [[station.speakers]]\nid = \"a\"\nname = \"C D\"\nvoice = \"G\"\ngender = \"male\"\n",
                "twice",
            ),
            (
                "[[station.speakers]]\nid = \"Bad\"\nname = \"A B\"\nvoice = \"B\"\ngender = \"male\"\n",
                "lower case",
            ),
        ] {
            let e = Station::parse(t).unwrap_err();
            assert!(e.contains(want), "{t}: {e}");
        }
    }

    #[test]
    fn one_speaker_means_no_duets_no_handoffs() {
        let st = Station::parse(
            "[[station.speakers]]\nid = \"solo\"\nname = \"Solo Ames\"\nvoice = \"B\"\ngender = \"male\"\n",
        )
        .unwrap();
        assert!(st.duets.is_empty() && !st.handoff);
        assert!(!st.duet_on("sign_on"));
    }

    #[test]
    fn fixture_cast_toml_parses() {
        let t = include_str!("../../contracts/fixtures/config/cast.toml");
        let st = Station::parse(t).unwrap();
        assert_eq!(st.speakers.len(), 2);
        assert_eq!(st.speakers[1].name_in(Lang::Ru), "Каэдэ Югурэ");
        assert_eq!(st.speakers[1].call_in(Lang::Ru), "Каэдэ");
        assert_eq!(st.speakers[0].speed, Some(1.08));
    }

    /// Both genders in both languages (design section 11, templates).
    #[test]
    fn gendered_phrases_ru_es() {
        let st = Station::default();
        let (b, v) = (&st.speakers[0], &st.speakers[1]);
        assert_eq!(glad(Lang::Ru, b.gender), "Я рад быть с вами!");
        assert_eq!(glad(Lang::Ru, v.gender), "Я рада быть с вами!");
        assert_eq!(glad(Lang::Es, b.gender), "¡Encantado de estar con ustedes!");
        assert_eq!(glad(Lang::Es, v.gender), "¡Encantada de estar con ustedes!");
        assert_eq!(
            hello(Lang::Ru, b),
            "Хаттори Хандзо в эфире, рад вас слышать!"
        );
        assert_eq!(hello(Lang::Ru, v), "Гого Юбари в эфире, рада вас слышать!");
        assert_eq!(
            hello(Lang::Es, v),
            "¡Gogo Yubari al micrófono, encantada de estar con ustedes!"
        );
        assert_eq!(colleague(Lang::Ru, v), "моя коллега Гого");
        assert_eq!(colleague(Lang::Ru, b), "мой коллега Хандзо");
        assert_eq!(colleague(Lang::Es, v), "mi compañera Gogo");
        assert_eq!(colleague(Lang::Es, b), "mi compañero Hanzo");
        assert_eq!(colleague_ready(Lang::Ru, v), "Моя коллега Гого уже готова!");
        assert_eq!(
            colleague_ready(Lang::Es, b),
            "¡Mi compañero Hanzo ya está listo!"
        );
        assert_eq!(handoff_in(Lang::Ru, v), "Гого, тебе слово!");
        assert_eq!(take_in(Lang::Ru, b), "Спасибо, Хандзо!");
        assert_eq!(take_in(Lang::Es, b), "¡Gracias, Hanzo!");
        let seeds: Vec<String> = (0..60).map(|i| format!("s{i:02}")).collect();
        let plain = seeds.iter().find(|s| address(v, s) == "Gogo").unwrap();
        let san = seeds.iter().find(|s| address(v, s) == "Gogo-san").unwrap();
        assert_eq!(
            handoff_en(v, Some("the time"), plain),
            "And now, over to Gogo with the time!"
        );
        assert_eq!(handoff_en(v, None, san), "And now, over to Gogo-san!");
    }

    /// The playful honorific: now and then (not every time), the same for the same seed, and
    /// only for the built-in hosts.
    #[test]
    fn honorific_now_and_then() {
        let st = Station::default();
        let k = &st.speakers[0];
        let n = (0..300)
            .filter(|i| address(k, &format!("slot-{i}")).ends_with("-san"))
            .count();
        assert!((50..=150).contains(&n), "{n} of 300");
        assert_eq!(address(k, "slot-7"), address(k, "slot-7"));
        let own = Station::parse(
            "[[station.speakers]]\nid = \"ann\"\nname = \"Ann Quill\"\nvoice = \"G\"\ngender = \"female\"\n",
        )
        .unwrap();
        assert!((0..100).all(|i| address(&own.speakers[0], &format!("s{i}")) == "Ann"));
        // A user's own "kenta" with another call name: no honorific either.
        let mut other = k.clone();
        other.call = "Ken".into();
        assert!(!honorific_ok(&other));
        let p = persona(&st, k, &[]);
        assert!(p.contains("\"Gogo-san\""), "{p}");
        assert!(!persona(&own, &own.speakers[0], &[]).contains("-san"));
    }

    /// The written name keeps its macron; every spoken form is plain.
    #[test]
    fn spoken_names_are_plain() {
        let st = Station::default();
        let k = &st.speakers[0];
        assert_eq!(k.name, "Hattori Hanzō");
        assert_eq!(k.call, "Hanzō");
        assert_eq!(k.spoken(), "Hattori Hanzo");
        assert_eq!(k.spoken_call(), "Hanzo");
        assert_eq!(k.name_in(Lang::Es), "Hattori Hanzo");
        assert_eq!(k.call_in(Lang::Es), "Hanzo");
        assert_eq!(k.name_in(Lang::Ru), "Хаттори Хандзо");
        assert_eq!(k.call_in(Lang::Ru), "Хандзо");
        assert_eq!(take_en(k), "Thank you, Hanzo!");
        assert_eq!(spoken_name("Ōno Āki Ītō Ēma"), "Ono Aki Ito Ema");
        let p = persona(&st, k, &[Lang::Es]);
        assert!(
            p.starts_with("You are writing for HATTORI HANZO, a male"),
            "{p}"
        );
        assert!(!p.contains('ō') && !p.contains('Ō'), "{p}");
        let p = persona(&st, &st.speakers[1], &[Lang::Ru, Lang::Es]);
        assert!(!p.contains('ō') && !p.contains('Ō'), "{p}");
        assert!(p.contains("\"Hanzo-san\""), "{p}");
    }

    /// The first default cast's ids read as the new ones (never written); a cast that defines
    /// them keeps its own.
    #[test]
    fn legacy_ids_are_aliases() {
        let st = Station::default();
        assert_eq!(st.speaker("buster").unwrap().id, "kenta");
        assert_eq!(st.speaker("viola").unwrap().id, "kaede");
        assert_eq!(st.canon("buster"), "kenta");
        assert_eq!(st.canon("viola"), "kaede");
        assert_eq!(st.canon("kaede"), "kaede");
        assert_eq!(st.canon("gone"), "gone");
        assert_eq!(st.voice_of("viola").as_deref(), Some("G"));
        assert_eq!(st.next_after("buster").id, "kaede");
        assert_eq!(st.next_after("viola").id, "kenta");
        // [station] host = "viola" with the default speakers: stored as kaede.
        let st = Station::parse("[station]\nhost = \"viola\"\n").unwrap();
        assert_eq!(st.host, "kaede");
        assert_eq!(st.host().name, "Gogo Yubari");
        // A user's own Buster and Viola keep their names, and "viola" is theirs.
        let own = Station::parse(
            "[station]\nhost = \"viola\"\n\
             [[station.speakers]]\nid = \"buster\"\nname = \"Buster Hale\"\nvoice = \"C\"\ngender = \"male\"\n\
             [[station.speakers]]\nid = \"viola\"\nname = \"Viola Brandt\"\nvoice = \"G\"\ngender = \"female\"\n",
        )
        .unwrap();
        assert_eq!(own.host, "viola");
        assert_eq!(own.speaker("viola").unwrap().name, "Viola Brandt");
        assert_eq!(own.canon("buster"), "buster");
        // Their cast has no kenta: an alias has nothing to point at.
        assert!(own.speaker("kenta").is_none());
        assert_eq!(own.canon("kenta"), "kenta");
    }

    #[test]
    fn persona_blocks() {
        let st = Station::default();
        let p = persona(&st, &st.speakers[0], &[Lang::Ru, Lang::Es]);
        assert!(p.starts_with("You are writing for HATTORI HANZO, a male"));
        assert!(p.contains("я рад"));
        assert!(p.contains("encantado"));
        assert!(p.contains("моя коллега Гого"));
        let p = persona(&st, &st.speakers[1], &[Lang::Ru, Lang::Es]);
        assert!(p.contains("a female 1930s"));
        assert!(p.contains("я рада") && p.contains("encantada"));
        assert!(p.contains("мой коллега Хандзо") && p.contains("mi compañero Hanzo"));
        assert!(p.contains("refers to herself"));
    }
}
