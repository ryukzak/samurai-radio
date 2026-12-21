//! Worker status v1 (contracts/status.v1.schema.json): `$RADIO_HOME/status/writer.status.json`,
//! rewritten (tmp + rename) at least every 30 s and on every state change.

use crate::util::write_atomic;
use anyhow::Result;
use chrono::{SecondsFormat, Utc};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Starting,
    Idle,
    Working,
    Error,
    Stopped,
}

#[derive(Serialize)]
struct Doc<'a> {
    v: u32,
    track: &'static str,
    state: State,
    message: &'a str,
    updated_at: String,
    pid: u32,
    counters: &'a BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<&'a str>,
    /// Where breaking news comes from now (contracts/status.v1 `breaking_focus`, additive).
    #[serde(skip_serializing_if = "Option::is_none")]
    breaking_focus: Option<&'a serde_json::Value>,
}

pub fn status_path(home: &Path) -> PathBuf {
    home.join("status").join("writer.status.json")
}

pub fn write(
    home: &Path,
    state: State,
    message: &str,
    counters: &BTreeMap<String, f64>,
    current: Option<&str>,
    breaking_focus: Option<&serde_json::Value>,
) -> Result<()> {
    let d = Doc {
        v: 1,
        track: "writer",
        state,
        message,
        updated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        pid: std::process::id(),
        counters,
        current,
        breaking_focus,
    };
    let mut j = serde_json::to_string(&d)?;
    j.push('\n');
    write_atomic(&status_path(home), j.as_bytes())
}
