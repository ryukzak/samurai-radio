//! Jingle kinds (contracts/README.md "Jingle kinds (v1, additive)").
//!
//! A script or segment says `kind`: `routine`, `news`, `breaking`,
//! `retro`, or one of the older values (`roundup` and `aside` mean news,
//! `station_id` means routine with `routine: station_id`). A value the
//! player does not know (a future kind) is kept as [`Kind::Other`]: the
//! file is shown, never rejected. Routine jingles may say which piece of
//! station furniture they are (`routine`), retro ones the period they
//! look back on (`covers`), reminders the calendar event (`event`).

use chrono::{DateTime, Local, Utc};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Routine,
    News,
    Breaking,
    Retro,
    /// A kind this player does not know yet.
    Other,
}

impl Kind {
    /// The kind for a `kind` value (legacy values mapped).
    pub fn parse(raw: &str) -> Self {
        match raw {
            "routine" | "station_id" => Kind::Routine,
            "news" | "roundup" | "aside" => Kind::News,
            "breaking" => Kind::Breaking,
            "retro" => Kind::Retro,
            _ => Kind::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Routine => "routine",
            Kind::News => "news",
            Kind::Breaking => "breaking",
            Kind::Retro => "retro",
            Kind::Other => "other",
        }
    }

    /// The studio's kind filter, in the order `f` cycles it.
    pub const FILTER: [Option<Kind>; 5] = [
        None,
        Some(Kind::Routine),
        Some(Kind::News),
        Some(Kind::Breaking),
        Some(Kind::Retro),
    ];
}

/// The period a retro jingle covers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Covers {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub label: Option<String>,
}

/// The calendar event a reminder is about.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventInfo {
    pub starts_at: Option<DateTime<Utc>>,
    pub title: Option<String>,
    pub calendar: Option<String>,
}

/// Everything about a jingle's kind, read from its script or segment.
#[derive(Clone, Debug, PartialEq)]
pub struct KindInfo {
    /// The value in the file.
    pub raw: String,
    pub kind: Kind,
    /// For routine: intro, closing, station_id, weather, time_check,
    /// reminder (legacy station_id gives station_id).
    pub routine: Option<String>,
    pub covers: Option<Covers>,
    pub event: Option<EventInfo>,
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl KindInfo {
    /// A bare kind value (no routine, covers or event).
    pub fn of(raw: &str) -> Self {
        let kind = Kind::parse(raw);
        Self {
            raw: raw.to_string(),
            kind,
            routine: (raw == "station_id").then(|| "station_id".to_string()),
            covers: None,
            event: None,
        }
    }

    /// From a script or segment JSON: `kind`, `routine`, `covers`,
    /// `event`. A missing kind reads as news (as the voice does).
    pub fn from_json(v: &Value) -> Self {
        let mut info = Self::of(v["kind"].as_str().unwrap_or("news"));
        if let Some(r) = text(&v["routine"]) {
            info.routine = Some(r);
        }
        if v["covers"].is_object() {
            let c = &v["covers"];
            info.covers = Some(Covers {
                from: time(&c["from"]),
                to: time(&c["to"]),
                label: text(&c["label"]),
            });
        }
        if v["event"].is_object() {
            let e = &v["event"];
            info.event = Some(EventInfo {
                starts_at: time(&e["starts_at"]),
                title: text(&e["title"]),
                calendar: text(&e["calendar"]),
            });
        }
        info
    }

    pub fn is_reminder(&self) -> bool {
        self.kind == Kind::Routine && self.routine.as_deref() == Some("reminder")
    }

    /// The routine's name for people: "station id", "time check".
    pub fn routine_name(&self) -> Option<String> {
        self.routine.as_ref().map(|r| r.replace('_', " "))
    }

    /// The badge: "ROUTINE·intro", "NEWS", "BREAKING", "RETRO·today",
    /// "REMINDER 10:25" (the event's local time), "OTHER·<kind>".
    pub fn badge(&self) -> String {
        match self.kind {
            Kind::Routine if self.is_reminder() => {
                match self.event.as_ref().and_then(|e| e.starts_at) {
                    Some(t) => format!("REMINDER {}", t.with_timezone(&Local).format("%H:%M")),
                    None => "REMINDER".into(),
                }
            }
            Kind::Routine => match self.routine_name() {
                Some(r) => format!("ROUTINE·{r}"),
                None => "ROUTINE".into(),
            },
            Kind::News => "NEWS".into(),
            Kind::Breaking => "BREAKING".into(),
            Kind::Retro => match self.covers.as_ref().and_then(|c| c.label.clone()) {
                Some(l) => format!("RETRO·{l}"),
                None => "RETRO".into(),
            },
            Kind::Other => format!("OTHER·{}", self.raw),
        }
    }

    /// The `kind` an aired v1 record may carry (its schema still lists the
    /// four older values): breaking, roundup (news, retro, other),
    /// station_id (routine).
    pub fn aired_kind(&self) -> &'static str {
        match self.kind {
            Kind::Breaking => "breaking",
            Kind::Routine => "station_id",
            Kind::News if self.raw == "aside" => "aside",
            _ => "roundup",
        }
    }
}

/// Hand-written kinds, in the write dialog's order.
pub const WRITE_KINDS: [&str; 4] = ["news", "breaking", "routine", "retro"];

/// The routines the writer can write (`radio-writer routine <name>`), with
/// their contract value.
pub const ROUTINES: [(&str, &str); 5] = [
    ("intro", "intro"),
    ("closing", "closing"),
    ("station id", "station_id"),
    ("time check", "time_check"),
    ("weather", "weather"),
];

/// `station_id` → `station-id` (the writer's command-line spelling).
pub fn routine_arg(routine: &str) -> String {
    routine.replace('_', "-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn scripts() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/scripts")
    }

    #[test]
    fn every_fixture_script_parses_with_its_badge() {
        let mut got = vec![];
        let mut names: Vec<_> = std::fs::read_dir(scripts())
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        for path in names {
            let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let k = KindInfo::from_json(&v);
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            got.push((name, k.kind, k.badge(), k.aired_kind()));
        }
        for (name, kind, badge, aired) in &got {
            println!(
                "  {name:<34} {:<9} {badge:<18} aired kind {aired}",
                kind.as_str()
            );
        }
        let find = |n: &str| got.iter().find(|g| g.0.starts_with(n)).unwrap().clone();
        assert_eq!(find("fx-001").1, Kind::Breaking);
        assert_eq!(find("fx-002").2, "NEWS", "roundup = news");
        assert_eq!(find("fx-003").2, "ROUTINE·station id", "legacy station_id");
        assert_eq!(find("fx-003").3, "station_id");
        assert_eq!(find("fx-006").2, "ROUTINE·intro");
        assert_eq!(find("fx-007").2, "NEWS");
        assert_eq!(find("fx-008").2, "RETRO·today");
        assert_eq!(find("fx-008").3, "roundup");
        let reminder = find("fx-009");
        assert!(reminder.2.starts_with("REMINDER "), "{reminder:?}");
        let want = DateTime::parse_from_rfc3339("2026-12-18T10:30:00Z")
            .unwrap()
            .with_timezone(&Local)
            .format("%H:%M")
            .to_string();
        assert_eq!(reminder.2, format!("REMINDER {want}"));
        assert_eq!(find("fx-010").2, "NEWS");
        // A desk v2 script (draft, origin, replaces, air_hint): still breaking.
        assert_eq!(find("fx-011").1, Kind::Breaking);
        assert_eq!(got.len(), 11);
    }

    #[test]
    fn legacy_and_unknown_kinds() {
        assert_eq!(KindInfo::of("aside").kind, Kind::News);
        assert_eq!(KindInfo::of("aside").aired_kind(), "aside");
        assert_eq!(KindInfo::of("roundup").badge(), "NEWS");
        let future = KindInfo::from_json(&json!({"kind": "horoscope"}));
        assert_eq!(future.kind, Kind::Other);
        assert_eq!(future.badge(), "OTHER·horoscope");
        assert_eq!(future.aired_kind(), "roundup");
        let week = KindInfo::from_json(
            &json!({"kind": "retro", "covers": {"from": "2026-12-14T00:00:00Z", "to": "2026-12-18T17:00:00Z", "label": "this week"}}),
        );
        assert_eq!(week.badge(), "RETRO·this week");
        assert_eq!(routine_arg("time_check"), "time-check");
    }
}
