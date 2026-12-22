//! `$RADIO_HOME/state/slots-YYYY-MM-DD.json` (slots v1 `$defs/day_file`) and its one write path:
//! `flock(LOCK_EX)` on `slots-YYYY-MM-DD.json.lock`, re-read, change, bump `rev`, set each
//! changed slot's `updated_at`, write `<name>.<pid>.<n>.tmp` + rename, unlock. Nothing changed =
//! nothing written (no `rev` bump), so a second identical run leaves the file byte-identical.

use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const EMPTY: &str = "empty";
pub const PLANNED: &str = "planned";
pub const WRITING: &str = "writing";
pub const VOICING: &str = "voicing";
pub const READY: &str = "ready";
pub const AIRED: &str = "aired";
pub const SKIPPED: &str = "skipped";
pub const MISSED: &str = "missed";

/// One slot. Enum-like fields stay strings so a value written by a newer player survives a
/// read-modify-write by this writer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub id: String,
    pub at: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    pub hardness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aired_at: Option<String>,
    /// Programs (docs/rundown-design.md P5): the program and daypart the slot was made with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daypart: Option<String>,
    /// meeting_before / meeting_after: their meeting block; held slots: the block holding them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// Talk length: the writer's estimate, then the segment's real duration (player).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// Cast (docs/cast-design.md 4): who reads it (the duet lead), set by the assignment pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// Cast: a duet's second speaker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cohost: Option<String>,
    /// Cast: the user chose the speaker (player key H); the writer never changes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_pinned: Option<bool>,
    /// Cast: this slot's script passes the microphone to that later slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_to: Option<String>,
    /// Fields this writer does not know (a newer contract): kept on every rewrite.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn parse(t: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(t)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

impl Slot {
    /// An empty slot (no routine, soft, not locked).
    pub fn new(id: String, at: DateTime<Utc>, kind: &str, origin: &str) -> Slot {
        Slot {
            id,
            at: ts(at),
            kind: kind.into(),
            routine: None,
            hardness: "soft".into(),
            window_minutes: None,
            policy: None,
            origin: origin.into(),
            label: None,
            state: EMPTY.into(),
            script_id: None,
            segment_id: None,
            headline: None,
            brief: None,
            locked: false,
            reason: None,
            note: None,
            source_ids: vec![],
            event_uid: None,
            anchor: None,
            updated_at: None,
            aired_at: None,
            program: None,
            daypart: None,
            block_id: None,
            seconds: None,
            speaker: None,
            cohost: None,
            speaker_pinned: None,
            handoff_to: None,
            extra: Default::default(),
        }
    }

    pub fn at_utc(&self) -> Option<DateTime<Utc>> {
        parse(&self.at)
    }

    pub fn aired_utc(&self) -> Option<DateTime<Utc>> {
        self.aired_at.as_deref().and_then(parse)
    }

    /// Soft: the window length (absent = 15); hard: 0.
    pub fn window(&self) -> chrono::Duration {
        if self.hardness == "hard" {
            chrono::Duration::zero()
        } else {
            chrono::Duration::minutes(self.window_minutes.unwrap_or(15) as i64)
        }
    }

    /// The policy, defaults applied (a user slot with a brief is always written).
    pub fn policy(&self) -> String {
        if self.brief.is_some() {
            return "always".into();
        }
        self.policy
            .clone()
            .unwrap_or_else(|| super::clock::default_policy(&self.kind))
    }

    /// Back to empty: the writer's fields cleared (an un-skip, or a dead run's leftover).
    pub fn clear(&mut self) {
        self.state = EMPTY.into();
        self.script_id = None;
        self.headline = None;
        self.reason = None;
        self.note = None;
        self.source_ids.clear();
        self.handoff_to = None;
    }

    /// "14:15" in the local time zone.
    pub fn local_hm(&self) -> String {
        self.at_utc()
            .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
            .unwrap_or_else(|| self.at.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayFile {
    pub v: u32,
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_hash: Option<String>,
    /// The program on air (docs/rundown-design.md P5); absent = the [schedule] clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<DayProgram>,
    /// Meeting and quiet blocks, sorted by `starts_at`, then id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<Block>,
    pub slots: Vec<Slot>,
    /// Fields this writer does not know: kept on every rewrite.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// The day file's `program` (slots v1 `$defs/day_program`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayProgram {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub started_at: String,
    pub ends_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
    pub started_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub hash: String,
    #[serde(default)]
    pub dayparts: Vec<DayPart>,
    /// Cast: the resolved hosts mode and program host (for the header).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The user's news grid for the rest of this run (0: no news), over every part's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_every: Option<u32>,
    /// The user's host for the rest of this run (hosts = one with it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_override: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayPart {
    pub name: String,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Cast: the daypart's hosts mode (one | alternate), with program hosts = by_daypart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl DayProgram {
    pub fn started(&self) -> Option<DateTime<Utc>> {
        parse(&self.started_at)
    }
    pub fn ends(&self) -> Option<DateTime<Utc>> {
        parse(&self.ends_at)
    }
    pub fn stopped(&self) -> Option<DateTime<Utc>> {
        self.stopped_at.as_deref().and_then(parse)
    }
    /// Where it stops making jingles: `stopped_at`, else `ends_at`.
    pub fn effective_end(&self) -> Option<DateTime<Utc>> {
        match (self.stopped(), self.ends()) {
            (Some(s), Some(e)) => Some(s.min(e)),
            (s, e) => s.or(e),
        }
    }
    /// On air at `t`: started, not stopped, not over.
    pub fn on_air(&self, t: DateTime<Utc>) -> bool {
        self.started().is_some_and(|s| s <= t) && self.effective_end().is_some_and(|e| t < e)
    }
}

/// A meeting or quiet block (slots v1 `$defs/block`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub starts_at: String,
    pub ends_at: String,
    pub action: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_hidden: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daypart: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Block {
    pub fn start(&self) -> Option<DateTime<Utc>> {
        parse(&self.starts_at)
    }
    pub fn end(&self) -> Option<DateTime<Utc>> {
        parse(&self.ends_at)
    }
    /// Upcoming or active: it holds jingles.
    pub fn live(&self) -> bool {
        matches!(self.state.as_str(), "upcoming" | "active")
    }
}

impl DayFile {
    /// Sorted by `at` (as an instant), then id.
    pub fn sort(&mut self) {
        self.slots
            .sort_by(|a, b| a.at_utc().cmp(&b.at_utc()).then(a.id.cmp(&b.id)));
        self.blocks
            .sort_by(|a, b| a.start().cmp(&b.start()).then(a.id.cmp(&b.id)));
    }

    pub fn block(&self, id: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn slot(&self, id: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.id == id)
    }

    pub fn slot_index(&self, id: &str) -> Option<usize> {
        self.slots.iter().position(|s| s.id == id)
    }

    pub fn slot_mut(&mut self, id: &str) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|s| s.id == id)
    }

    pub fn to_json(&self) -> String {
        let mut j = serde_json::to_string_pretty(self).expect("serialize day file");
        j.push('\n');
        j
    }
}

pub fn path(home: &Path, date: NaiveDate) -> PathBuf {
    home.join("state")
        .join(format!("slots-{}.json", date.format("%Y-%m-%d")))
}

/// The day file as it is now (no lock: readers never lock).
pub fn read(home: &Path, date: NaiveDate) -> Result<Option<DayFile>> {
    let p = path(home, date);
    match std::fs::read_to_string(&p) {
        Ok(t) => Ok(Some(
            serde_json::from_str(&t).with_context(|| format!("parse {}", p.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {}", p.display())),
    }
}

/// An exclusive `flock` on a file, released on drop.
pub struct Flock(std::fs::File);

impl Flock {
    /// Wait for the lock.
    pub fn take(p: &Path) -> Result<Flock> {
        let f = open_lock(p)?;
        // SAFETY: flock on a file descriptor we own.
        let r = unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&f), libc::LOCK_EX) };
        if r != 0 {
            return Err(std::io::Error::last_os_error()).context(format!("flock {}", p.display()));
        }
        Ok(Flock(f))
    }

    /// The lock if free now, else `None` (another process holds it).
    pub fn try_take(p: &Path) -> Result<Option<Flock>> {
        let f = open_lock(p)?;
        // SAFETY: as above.
        let r = unsafe {
            libc::flock(
                std::os::fd::AsRawFd::as_raw_fd(&f),
                libc::LOCK_EX | libc::LOCK_NB,
            )
        };
        if r == 0 {
            return Ok(Some(Flock(f)));
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
            Ok(None)
        } else {
            Err(e).context(format!("flock {}", p.display()))
        }
    }
}

fn open_lock(p: &Path) -> Result<std::fs::File> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).with_context(|| format!("create {}", d.display()))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(p)
        .with_context(|| format!("open {}", p.display()))
}

impl Drop for Flock {
    fn drop(&mut self) {
        // SAFETY: as above; closing the file would release it too.
        unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&self.0), libc::LOCK_UN) };
    }
}

static TMP_N: AtomicU64 = AtomicU64::new(0);

fn write(p: &Path, day: &DayFile) -> Result<()> {
    let n = TMP_N.fetch_add(1, Ordering::SeqCst);
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let tmp = p.with_file_name(format!("{name}.{}.{n}.tmp", std::process::id()));
    std::fs::write(&tmp, day.to_json()).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, p).with_context(|| format!("rename to {}", p.display()))?;
    Ok(())
}

/// The locked read-modify-write. `fresh` makes the file when it is missing; `f` changes it.
/// Every slot that `f` changed gets `updated_at = now`; anything changed bumps `rev` and
/// writes. Returns the file as it is after, and whether it was written.
pub fn update(
    home: &Path,
    date: NaiveDate,
    now: DateTime<Utc>,
    fresh: impl FnOnce() -> DayFile,
    f: impl FnOnce(&mut DayFile),
) -> Result<(DayFile, bool)> {
    let p = path(home, date);
    let mut lock_name = p.as_os_str().to_owned();
    lock_name.push(".lock");
    let _lock = Flock::take(Path::new(&lock_name))?;
    let before = read(home, date)?;
    let created = before.is_none();
    let mut day = before.clone().unwrap_or_else(fresh);
    let base = day.clone();
    f(&mut day);
    day.sort();
    if !created && day == base {
        return Ok((day, false));
    }
    let stamp = ts(now);
    for s in day.slots.iter_mut() {
        let old = base.slots.iter().find(|b| b.id == s.id);
        if old.is_none_or(|o| o != s) && (old.is_some() || s.origin != "clock") {
            s.updated_at = Some(stamp.clone());
        }
    }
    for b in day.blocks.iter_mut() {
        let old = base.blocks.iter().find(|x| x.id == b.id);
        if old.is_none_or(|o| o != b) {
            b.updated_at = Some(stamp.clone());
        }
    }
    day.rev = before.as_ref().map(|b| b.rev).unwrap_or(0).max(day.rev) + 1;
    write(&p, &day)?;
    Ok((day, true))
}
