//! Cast (docs/cast-design.md, contracts/cast.v1.schema.json): the station's named speakers
//! (`[station]` of config.toml, the default cast built in), the persona block of every prompt,
//! and the gendered phrases of the templates (ru / es self-references, the co-host, hand-offs
//! and takes).
//!
//! On-air names are ORIGINAL names (never a real or famous person's or a character's); the
//! `style` text is the only persona input.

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
    /// The full name as written in `lang`'s phrases (absent: `name`).
    pub fn name_in(&self, lang: Lang) -> &str {
        self.names
            .get(lang.code())
            .map(String::as_str)
            .unwrap_or(&self.name)
    }
    /// The call name in `lang`: the first word of the language's name when there is one.
    pub fn call_in(&self, lang: Lang) -> String {
        match self.names.get(lang.code()) {
            Some(n) => n.split_whitespace().next().unwrap_or(n).to_string(),
            None => self.call.clone(),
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
            id: "buster".into(),
            name: "Buster Hale".into(),
            call: "Buster".into(),
            names: [("ru".to_string(), "Бастер Хейл".to_string())].into(),
            voice: "C".into(),
            gender: Gender::Male,
            style: Some(
                "Excited, high-energy newsreel barker; quick patter, big exclamations, loves a drumroll."
                    .into(),
            ),
            speed: Some(1.08),
        },
        Speaker {
            id: "viola".into(),
            name: "Viola Brandt".into(),
            call: "Viola".into(),
            names: [("ru".to_string(), "Виола Брандт".to_string())].into(),
            voice: "G".into(),
            gender: Gender::Female,
            style: Some(
                "Warm, husky late-evening voice with dry humor; teases Buster gently, never shouts."
                    .into(),
            ),
            speed: Some(1.0),
        },
    ]
}

impl Default for Station {
    /// The default cast: Buster Hale (C, male) and Viola Brandt (G, female).
    fn default() -> Self {
        Station {
            speakers: default_speakers(),
            hosts: "alternate".into(),
            host: "buster".into(),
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
            "{at}: id {id:?}: want lower case letters, digits, _ or - (e.g. buster)"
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
            if st.speaker(h).is_none() {
                return Err(format!("station.host = {h:?}: not a speaker id"));
            }
            st.host = h.into();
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

    pub fn speaker(&self, id: &str) -> Option<&Speaker> {
        self.speakers.iter().find(|s| s.id == id)
    }

    /// The station host (a known id, else the first speaker).
    pub fn host(&self) -> &Speaker {
        self.speaker(&self.host).unwrap_or(&self.speakers[0])
    }

    /// The cast member after `id` in cast order (two speakers: the other one). An unknown id:
    /// the first speaker.
    pub fn next_after(&self, id: &str) -> &Speaker {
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
        sp.name.to_uppercase(),
        g.as_str()
    );
    if let Some(s) = &sp.style {
        o.push_str(&format!("Persona: {s}\n"));
    }
    o.push_str(&format!(
        "Write in {} voice, first person. {} refers to {}self as \"{}\" / \"your announcer, {}\".\n",
        g.his(),
        cap(g.he()),
        g.pick("him", "her"),
        sp.name,
        sp.call
    ));
    for c in &others {
        o.push_str(&format!(
            "{} co-host is {} ({}), called \"{}\"; about {}: {}/{}.\n",
            cap(g.his()),
            c.name.to_uppercase(),
            c.gender.as_str(),
            c.call,
            c.call,
            c.gender.he(),
            c.gender.his()
        ));
    }
    let co = others.first().copied();
    for l in langs {
        o.push_str(&grammar_line(*l, sp, co));
        o.push('\n');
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
                sp.name
            );
            if let Some(c) = co {
                s.push_str(&format!(
                    "; {} for {} ({})",
                    c.gender.pick("masculine", "feminine"),
                    c.call,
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
                    c.call,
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

/// "my colleague Viola" / "моя коллега Виола" / "mi compañera Viola": the co-host's gender.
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

/// The hand-off sentence (the jingle's last), English on air.
pub fn handoff_en(to: &Speaker, what: Option<&str>) -> String {
    match what {
        Some(w) => format!("And now, over to {} with {w}!", to.call),
        None => format!("And now, over to {}!", to.call),
    }
}

/// The hand-off in a team language (vocative: no case endings to get wrong).
pub fn handoff_in(l: Lang, to: &Speaker) -> String {
    match l {
        Lang::Ru => format!("{}, тебе слово!", to.call_in(l)),
        Lang::Es => format!("¡Y ahora, con ustedes, {}!", to.call_in(l)),
    }
}

/// The take: "Thank you, Buster!".
pub fn take_en(from: &Speaker) -> String {
    format!("Thank you, {}!", from.call)
}

pub fn take_in(l: Lang, from: &Speaker) -> String {
    match l {
        Lang::Ru => format!("Спасибо, {}!", from.call_in(l)),
        Lang::Es => format!("¡Gracias, {}!", from.call_in(l)),
    }
}

/// What the next slot is about, for "over to Viola with ...".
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
        assert_eq!(st.speakers[0].name, "Buster Hale");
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
        assert_eq!(st.speakers[1].name_in(Lang::Ru), "Виола Брандт");
        assert_eq!(st.speakers[1].call_in(Lang::Ru), "Виола");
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
        assert_eq!(hello(Lang::Ru, b), "Бастер Хейл в эфире, рад вас слышать!");
        assert_eq!(
            hello(Lang::Ru, v),
            "Виола Брандт в эфире, рада вас слышать!"
        );
        assert_eq!(
            hello(Lang::Es, v),
            "¡Viola Brandt al micrófono, encantada de estar con ustedes!"
        );
        assert_eq!(colleague(Lang::Ru, v), "моя коллега Виола");
        assert_eq!(colleague(Lang::Ru, b), "мой коллега Бастер");
        assert_eq!(colleague(Lang::Es, v), "mi compañera Viola");
        assert_eq!(colleague(Lang::Es, b), "mi compañero Buster");
        assert_eq!(
            colleague_ready(Lang::Ru, v),
            "Моя коллега Виола уже готова!"
        );
        assert_eq!(
            colleague_ready(Lang::Es, b),
            "¡Mi compañero Buster ya está listo!"
        );
        assert_eq!(handoff_in(Lang::Ru, v), "Виола, тебе слово!");
        assert_eq!(take_in(Lang::Ru, b), "Спасибо, Бастер!");
        assert_eq!(take_in(Lang::Es, b), "¡Gracias, Buster!");
        assert_eq!(
            handoff_en(v, Some("the time")),
            "And now, over to Viola with the time!"
        );
    }

    #[test]
    fn persona_blocks() {
        let st = Station::default();
        let p = persona(&st, &st.speakers[0], &[Lang::Ru, Lang::Es]);
        assert!(p.starts_with("You are writing for BUSTER HALE, a male"));
        assert!(p.contains("я рад"));
        assert!(p.contains("encantado"));
        assert!(p.contains("моя коллега Виола"));
        let p = persona(&st, &st.speakers[1], &[Lang::Ru, Lang::Es]);
        assert!(p.contains("a female 1930s"));
        assert!(p.contains("я рада") && p.contains("encantada"));
        assert!(p.contains("мой коллега Бастер") && p.contains("mi compañero Buster"));
        assert!(p.contains("refers to herself"));
    }
}
