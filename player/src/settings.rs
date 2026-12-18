//! Settings v1 (`contracts/settings.v1.schema.json`): the descriptor every
//! track prints with `<binary> settings --schema`, and the values the TUI
//! keeps in `$RADIO_HOME/config/<track>.toml`.
//!
//! The TUI is the only writer of `config/`. A value is written with its
//! key from the descriptor (`a.b` becomes `b` in table `[a]`), atomically
//! (tmp + rename). Keys the descriptor does not know are kept as they are.
//! A missing key, or a value of the wrong type, means the default.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

/// The tracks, in the order the settings screen shows them.
pub const TRACKS: [&str; 3] = ["player", "writer", "voice"];

/// A track's settings descriptor (v1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Descriptor {
    pub v: u32,
    pub track: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Vec<String>>,
    pub settings: Vec<Setting>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub default: Json,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
    pub help: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Number,
    Bool,
    Choice,
    Text,
}

/// One setting's value.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Number(f64),
    Bool(bool),
    /// A choice or a text.
    Text(String),
}

impl SettingValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            SettingValue::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            SettingValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            SettingValue::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn to_json(&self) -> Json {
        match self {
            SettingValue::Number(n) => serde_json::json!(n),
            SettingValue::Bool(b) => Json::Bool(*b),
            SettingValue::Text(t) => Json::String(t.clone()),
        }
    }
}

impl Descriptor {
    /// Parses and checks a descriptor (what the JSON schema says, plus that
    /// each default fits its setting).
    pub fn parse(json: &str) -> Result<Self> {
        let d: Descriptor = serde_json::from_str(json).context("not a settings v1 descriptor")?;
        d.check()?;
        Ok(d)
    }

    pub fn check(&self) -> Result<()> {
        ensure!(self.v == 1, "v must be 1, not {}", self.v);
        ensure!(
            TRACKS.contains(&self.track.as_str()),
            "unknown track `{}`",
            self.track
        );
        ensure!(!self.title.is_empty(), "the title is empty");
        if let Some(p) = &self.preview {
            ensure!(!p.is_empty(), "preview needs a command");
        }
        ensure!(!self.settings.is_empty(), "no settings");
        let mut seen = std::collections::HashSet::new();
        for s in &self.settings {
            ensure!(valid_key(&s.key), "bad key `{}`", s.key);
            ensure!(seen.insert(&s.key), "key `{}` twice", s.key);
            ensure!(!s.label.is_empty(), "{}: empty label", s.key);
            ensure!(!s.help.is_empty(), "{}: empty help", s.key);
            if let Some(step) = s.step {
                ensure!(step > 0., "{}: step must be positive", s.key);
            }
            if let (Some(min), Some(max)) = (s.min, s.max) {
                ensure!(min <= max, "{}: min > max", s.key);
            }
            if let Some(c) = &s.choices {
                ensure!(!c.is_empty(), "{}: no choices", s.key);
            }
            let ok = match s.kind {
                Kind::Number => s.default.is_number(),
                Kind::Bool => s.default.is_boolean(),
                Kind::Text => s.default.is_string(),
                Kind::Choice => {
                    let choices = s.choices.as_deref().unwrap_or_default();
                    ensure!(!choices.is_empty(), "{}: a choice needs choices", s.key);
                    s.default
                        .as_str()
                        .is_some_and(|d| choices.iter().any(|c| c == d))
                }
            };
            ensure!(ok, "{}: the default does not fit the type", s.key);
        }
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.key == key)
    }

    /// The groups, in the order they first appear ("" for no group), each
    /// with its settings' indexes.
    pub fn groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = vec![];
        for (i, s) in self.settings.iter().enumerate() {
            let name = s.group.clone().unwrap_or_default();
            match groups.iter_mut().find(|(g, _)| *g == name) {
                Some((_, list)) => list.push(i),
                None => groups.push((name, vec![i])),
            }
        }
        groups
    }

    /// The settings' indexes in screen order (grouped).
    pub fn screen_order(&self) -> Vec<usize> {
        self.groups().into_iter().flat_map(|(_, l)| l).collect()
    }
}

/// `^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)?$`
fn valid_key(key: &str) -> bool {
    let parts: Vec<&str> = key.split('.').collect();
    parts.len() <= 2
        && parts.iter().all(|p| {
            let mut chars = p.chars();
            chars.next().is_some_and(|c| c.is_ascii_lowercase())
                && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
}

impl Setting {
    pub fn default_value(&self) -> SettingValue {
        match self.kind {
            Kind::Number => SettingValue::Number(self.default.as_f64().unwrap_or(0.)),
            Kind::Bool => SettingValue::Bool(self.default.as_bool().unwrap_or(false)),
            Kind::Choice | Kind::Text => {
                SettingValue::Text(self.default.as_str().unwrap_or_default().to_string())
            }
        }
    }

    /// A value from the file, if it has the right type (numbers are kept
    /// within min/max, a choice must be one of the choices).
    fn read_toml(&self, v: &toml::Value) -> Option<SettingValue> {
        match (self.kind, v) {
            (Kind::Number, toml::Value::Float(f)) if f.is_finite() => {
                Some(SettingValue::Number(self.clamp(*f)))
            }
            (Kind::Number, toml::Value::Integer(i)) => {
                Some(SettingValue::Number(self.clamp(*i as f64)))
            }
            (Kind::Bool, toml::Value::Boolean(b)) => Some(SettingValue::Bool(*b)),
            (Kind::Text, toml::Value::String(s)) => Some(SettingValue::Text(s.clone())),
            (Kind::Choice, toml::Value::String(s))
                if self.choices.iter().flatten().any(|c| c == s) =>
            {
                Some(SettingValue::Text(s.clone()))
            }
            _ => None,
        }
    }

    /// A number as TOML: an integer when the default is an integer and the
    /// value is whole, a float otherwise.
    fn to_toml(&self, v: &SettingValue) -> toml::Value {
        match v {
            SettingValue::Number(n) if self.default.is_i64() && n.fract() == 0. => {
                toml::Value::Integer(*n as i64)
            }
            SettingValue::Number(n) => toml::Value::Float(*n),
            SettingValue::Bool(b) => toml::Value::Boolean(*b),
            SettingValue::Text(t) => toml::Value::String(t.clone()),
        }
    }

    pub fn clamp(&self, n: f64) -> f64 {
        let mut n = n;
        if let Some(min) = self.min {
            n = n.max(min);
        }
        if let Some(max) = self.max {
            n = n.min(max);
        }
        n
    }

    /// The step for ←/→: the descriptor's, else 1/100 of the range, else 1.
    pub fn step(&self) -> f64 {
        self.step.unwrap_or(match (self.min, self.max) {
            (Some(min), Some(max)) if max > min => (max - min) / 100.,
            _ => 1.,
        })
    }

    /// One step up (`dir` > 0) or down, on the grid of steps from `min`,
    /// within min/max.
    pub fn stepped(&self, n: f64, dir: i32) -> f64 {
        let step = self.step();
        let base = self.min.unwrap_or(0.);
        let index = ((n - base) / step).round() + f64::from(dir.signum());
        tidy(self.clamp(base + index * step))
    }

    /// The next (or previous) choice, wrapping.
    pub fn cycled(&self, current: &str, dir: i32) -> String {
        let choices = self.choices.as_deref().unwrap_or_default();
        if choices.is_empty() {
            return current.to_string();
        }
        let at = choices.iter().position(|c| c == current).unwrap_or(0) as i64;
        let len = choices.len() as i64;
        choices[(at + i64::from(dir.signum())).rem_euclid(len) as usize].clone()
    }

    /// "0.35", "300 Hz", "on": the value as the screen shows it.
    pub fn show(&self, v: &SettingValue) -> String {
        let text = match v {
            SettingValue::Number(n) => format_number(*n, self.step()),
            SettingValue::Bool(b) => if *b { "on" } else { "off" }.into(),
            SettingValue::Text(t) => t.clone(),
        };
        match (&self.unit, v) {
            (Some(unit), SettingValue::Number(_)) => format!("{text} {unit}"),
            _ => text,
        }
    }
}

/// Rounds away float noise (0.30000000000000004 → 0.3).
fn tidy(n: f64) -> f64 {
    (n * 1e6).round() / 1e6
}

/// As many decimals as the step has (0.05 → 2, 10 → 0).
pub fn format_number(n: f64, step: f64) -> String {
    let mut decimals = 0;
    let mut s = step;
    while decimals < 6 && (s - s.round()).abs() > 1e-9 {
        s *= 10.;
        decimals += 1;
    }
    format!("{n:.decimals$}")
}

/// `$RADIO_HOME/config/<track>.toml`.
pub fn config_path(track: &str) -> PathBuf {
    crate::home::radio_home()
        .join("config")
        .join(format!("{track}.toml"))
}

/// A track's config file, as a TOML table (unknown keys included).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub path: PathBuf,
    pub table: toml::Table,
}

impl Config {
    /// Reads the file; a missing file is an empty table (all defaults). A
    /// broken file is an error (it is not overwritten blindly).
    pub fn load(path: &Path) -> Result<Self> {
        let table = match std::fs::read_to_string(path) {
            Ok(text) => text
                .parse::<toml::Table>()
                .with_context(|| format!("{} is not valid TOML", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        Ok(Self {
            path: path.to_path_buf(),
            table,
        })
    }

    fn raw(&self, key: &str) -> Option<&toml::Value> {
        match key.split_once('.') {
            Some((table, key)) => self.table.get(table)?.as_table()?.get(key),
            None => self.table.get(key),
        }
    }

    /// The setting's value: the file's if it fits, else the default.
    pub fn value(&self, setting: &Setting) -> SettingValue {
        self.raw(&setting.key)
            .and_then(|v| setting.read_toml(v))
            .unwrap_or_else(|| setting.default_value())
    }

    /// True if the file sets this key (to a fitting value).
    pub fn is_set(&self, setting: &Setting) -> bool {
        self.raw(&setting.key)
            .and_then(|v| setting.read_toml(v))
            .is_some()
    }

    pub fn set(&mut self, setting: &Setting, value: &SettingValue) {
        let value = setting.to_toml(value);
        match setting.key.split_once('.') {
            Some((table, key)) => {
                let entry = self
                    .table
                    .entry(table.to_string())
                    .or_insert_with(|| toml::Value::Table(toml::Table::new()));
                if !entry.is_table() {
                    *entry = toml::Value::Table(toml::Table::new());
                }
                if let toml::Value::Table(t) = entry {
                    t.insert(key.to_string(), value);
                }
            }
            None => {
                self.table.insert(setting.key.clone(), value);
            }
        }
    }

    /// Forgets the key: the default applies again.
    pub fn reset(&mut self, setting: &Setting) {
        match setting.key.split_once('.') {
            Some((table, key)) => {
                if let Some(toml::Value::Table(t)) = self.table.get_mut(table) {
                    t.remove(key);
                    if t.is_empty() {
                        self.table.remove(table);
                    }
                }
            }
            None => {
                self.table.remove(&setting.key);
            }
        }
    }

    /// Writes the file atomically (tmp + rename).
    pub fn save(&self) -> Result<()> {
        let text = toml::to_string(&self.table).context("cannot write TOML")?;
        crate::home::write_atomically(&self.path, text.as_bytes())
            .with_context(|| format!("cannot write {}", self.path.display()))
    }
}

/// The environment variable that names a track's binary.
pub fn bin_env(track: &str) -> String {
    format!("RADIO_{}_BIN", track.to_ascii_uppercase())
}

/// A track's binary: `$RADIO_<TRACK>_BIN`, else `radio-<track>` on PATH,
/// else `<git top level>/<track>/target/release/radio-<track>`.
pub fn find_binary(track: &str) -> Option<PathBuf> {
    locate(track).ok()
}

/// Like [`find_binary`], but says why nothing was found. A
/// `$RADIO_<TRACK>_BIN` that is set but does not name an executable file
/// is an error of its own (it is not silently skipped).
pub fn locate(track: &str) -> Result<PathBuf, String> {
    let env = bin_env(track);
    if let Some(path) = std::env::var_os(&env).filter(|v| !v.is_empty()) {
        let path = PathBuf::from(path);
        if crate::mpv::is_executable(&path) {
            return Ok(path);
        }
        let what = if path.exists() {
            "is not executable"
        } else {
            "does not exist"
        };
        return Err(format!("{env} is set to {}, which {what}", path.display()));
    }
    let name = format!("radio-{track}");
    if let Some(p) = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join(&name))
        .find(|p| crate::mpv::is_executable(p))
    {
        return Ok(p);
    }
    let built = crate::home::git_toplevel()
        .map(|top| top.join(track).join("target/release").join(&name));
    if let Some(p) = built.as_ref().filter(|p| crate::mpv::is_executable(p)) {
        return Ok(p.clone());
    }
    Err(format!(
        "not installed: {name} is not on PATH, {env} is not set{}",
        built
            .map(|p| format!(" and {} is not built", p.display()))
            .unwrap_or_default()
    ))
}

/// How long `<binary> settings --schema` may take.
pub const DESCRIBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs `<bin> settings --schema` and checks what it prints.
pub fn describe(bin: &Path, track: &str) -> Result<Descriptor> {
    let out = run_captured(bin, &["settings", "--schema"], DESCRIBE_TIMEOUT)?;
    let d = Descriptor::parse(&out)?;
    if d.track != track {
        bail!("it describes track `{}`, not `{track}`", d.track);
    }
    Ok(d)
}

/// Runs a command, returns its stdout; fails on a non-zero exit or after
/// `timeout` (the command is killed).
pub fn run_captured(program: &Path, args: &[&str], timeout: Duration) -> Result<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot run {}", program.display()))?;
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
        s
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stderr, &mut s);
        s
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "{} took longer than {} s",
                program.display(),
                timeout.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let out = reader.join().unwrap_or_default();
    let err = err_reader.join().unwrap_or_default();
    if !status.success() {
        let why = err.lines().last().unwrap_or("").trim().to_string();
        bail!("{} failed ({status}) {why}", program.display());
    }
    Ok(out)
}

/// Notices when a file changes (by modification time and size).
#[derive(Debug, Default)]
pub struct FileWatch {
    seen: Option<(SystemTime, u64)>,
}

impl FileWatch {
    pub fn new(path: &Path) -> Self {
        Self { seen: stamp(path) }
    }

    /// True once each time the file differs from the last look.
    pub fn changed(&mut self, path: &Path) -> bool {
        let now = stamp(path);
        let changed = now != self.seen;
        self.seen = now;
        changed
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn voice_fixture() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/settings/voice.settings.json");
        std::fs::read_to_string(path).unwrap()
    }

    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "radio-player-settings-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_voice_fixture_parses_and_groups() {
        let d = Descriptor::parse(&voice_fixture()).unwrap();
        assert_eq!(d.track, "voice");
        assert_eq!(
            d.preview.as_deref(),
            Some(&["radio-voice".to_string(), "preview".into()][..])
        );
        let groups: Vec<_> = d.groups().into_iter().map(|(g, l)| (g, l.len())).collect();
        assert_eq!(groups, [("Delivery".to_string(), 1), ("Timing".into(), 4)]);
        assert_eq!(d.screen_order(), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn bad_descriptors_are_refused() {
        let good = voice_fixture();
        for (from, to) in [
            (r#""v": 1"#, r#""v": 2"#),
            (r#""track": "voice""#, r#""track": "radio""#),
            (r#""key": "speed""#, r#""key": "Speed""#),
            (r#""default": 1.08"#, r#""default": "fast""#),
            (r#""step": 0.02"#, r#""step": 0"#),
            (
                r#""help": "Tempo change with pitch kept.""#,
                r#""help": "x", "extra": 1"#,
            ),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            assert!(Descriptor::parse(&bad).is_err(), "accepted: {to}");
        }
        assert!(Descriptor::parse("{").is_err());
    }

    #[test]
    fn steps_stay_on_the_grid_and_in_range() {
        let d = Descriptor::parse(&voice_fixture()).unwrap();
        let speed = d.get("speed").unwrap();
        assert_eq!(speed.stepped(1.08, 1), 1.1);
        assert_eq!(speed.stepped(1.08, -1), 1.06);
        assert_eq!(speed.stepped(1.3, 1), 1.3);
        assert_eq!(speed.stepped(0.8, -1), 0.8);
        assert_eq!(speed.show(&SettingValue::Number(1.1)), "1.10 x");
        let pause = d.get("sentence_pause").unwrap();
        assert_eq!(pause.stepped(0.25, 1), 0.3);
        assert_eq!(format_number(300., 10.), "300");
        let stings = d.get("stings").unwrap();
        assert_eq!(stings.show(&SettingValue::Bool(true)), "on");
    }

    #[test]
    fn choices_cycle() {
        let s = Setting {
            key: "mode".into(),
            label: "Mode".into(),
            group: None,
            kind: Kind::Choice,
            default: Json::String("b".into()),
            min: None,
            max: None,
            step: None,
            unit: None,
            choices: Some(vec!["a".into(), "b".into(), "c".into()]),
            live: None,
            help: "h".into(),
        };
        assert_eq!(s.cycled("b", 1), "c");
        assert_eq!(s.cycled("c", 1), "a");
        assert_eq!(s.cycled("a", -1), "c");
        assert_eq!(s.cycled("zz", 1), "b");
    }

    #[test]
    fn the_config_file_keeps_unknown_keys_and_takes_defaults() {
        let dir = temp_dir("config");
        let path = dir.join("config/voice.toml");
        let d = Descriptor::parse(&voice_fixture()).unwrap();
        let speed = d.get("speed").unwrap();
        let stings = d.get("stings").unwrap();
        let mut c = Config::load(&path).unwrap();
        assert_eq!(c.value(speed), SettingValue::Number(1.08), "default");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "speed = \"fast\"\nmystery = 42\n[future]\nknob = true\n",
        )
        .unwrap();
        c = Config::load(&path).unwrap();
        assert_eq!(c.value(speed), SettingValue::Number(1.08), "wrong type");
        assert!(!c.is_set(speed));
        c.set(speed, &SettingValue::Number(1.2));
        c.set(stings, &SettingValue::Bool(false));
        c.save().unwrap();
        assert!(!dir.join("config/voice.toml.tmp").exists());
        let back = Config::load(&path).unwrap();
        assert_eq!(back.value(speed), SettingValue::Number(1.2));
        assert_eq!(back.value(stings), SettingValue::Bool(false));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("mystery = 42"), "{text}");
        assert!(text.contains("knob = true"), "{text}");
        // Out of range in the file: kept within min/max.
        std::fs::write(&path, "speed = 9\n").unwrap();
        assert_eq!(
            Config::load(&path).unwrap().value(speed),
            SettingValue::Number(1.3)
        );
        let mut c = Config::load(&path).unwrap();
        c.reset(speed);
        assert_eq!(c.value(speed), SettingValue::Number(1.08));
        std::fs::write(&path, "speed = [").unwrap();
        assert!(Config::load(&path).is_err(), "broken TOML");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dotted_keys_live_in_tables() {
        let dir = temp_dir("dotted");
        let mut d = Descriptor::parse(&voice_fixture()).unwrap();
        d.settings[0].key = "delivery.speed".into();
        d.check().unwrap();
        let s = &d.settings[0];
        let mut c = Config::load(&dir.join("x.toml")).unwrap();
        c.set(s, &SettingValue::Number(0.9));
        c.save().unwrap();
        let text = std::fs::read_to_string(dir.join("x.toml")).unwrap();
        assert!(
            text.contains("[delivery]") && text.contains("speed = 0.9"),
            "{text}"
        );
        assert_eq!(
            Config::load(&dir.join("x.toml")).unwrap().value(s),
            SettingValue::Number(0.9)
        );
        c.reset(s);
        assert!(c.table.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn integer_defaults_are_written_as_integers() {
        let mut s = Descriptor::parse(&voice_fixture()).unwrap().settings[0].clone();
        s.default = serde_json::json!(8);
        assert_eq!(
            s.to_toml(&SettingValue::Number(9.)),
            toml::Value::Integer(9)
        );
        assert_eq!(
            s.to_toml(&SettingValue::Number(9.5)),
            toml::Value::Float(9.5)
        );
    }

    #[test]
    fn a_track_binary_is_described() {
        let dir = temp_dir("describe");
        let fake = dir.join("radio-voice");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/settings/voice.settings.json");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\n[ \"$1 $2\" = \"settings --schema\" ] || exit 3\ncat '{}'\n",
                fixture.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let d = describe(&fake, "voice").unwrap();
        assert_eq!(d.title, "Voice");
        let err = describe(&fake, "writer").unwrap_err().to_string();
        assert!(err.contains("not `writer`"), "{err}");
        std::fs::write(&fake, "#!/bin/sh\nsleep 10\n").unwrap();
        let started = Instant::now();
        assert!(run_captured(&fake, &[], Duration::from_millis(300)).is_err());
        assert!(started.elapsed() < Duration::from_secs(3), "killed");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
