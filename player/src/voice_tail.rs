//! The voice's story lines for the LOG: `$RADIO_HOME/logs/voice-watch.log`
//! (the voice worker's stderr, written by the voice track) is read a bit
//! at a time, only its new bytes, and each jingle's render / wrote /
//! FAILED / expired line becomes one short line ("slot-…-1255-user-9:
//! recording · Hanzō", "…: done · 0:20 (took 56 s)", "…: failed · why").
//! Everything else there (model loads, per-sentence progress) is left out.
//!
//! Dates: the file's lines carry only `HH:MM:SS`. A batch of lines is
//! dated backwards from a known end (the file's mtime on the first read,
//! now afterwards): the last line is on the end's day unless its time is
//! later than the end's (then the day before), and each earlier line goes
//! one day back whenever its time is later than the line after it. A gap
//! of a whole day or more between two lines cannot be seen; such old lines
//! are dated too late (at worst they show as newer than they are).
//!
//! Truncation (the file shorter than what was read) and rotation (another
//! file at the path) start again from the top; lines already logged are
//! not logged twice (the same time and text).

use std::collections::HashSet;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;

use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeDelta, TimeZone as _};

use crate::cast::Cast;

/// The most of the file read at the first look (its end).
const FIRST_READ_MAX: u64 = 4 << 20;

pub struct VoiceTail {
    pub path: PathBuf,
    /// Bytes read so far (up to the last whole line); None before the first look.
    offset: Option<u64>,
    inode: u64,
    /// (unix time, text) of the lines logged, so none is logged twice.
    seen: HashSet<(i64, String)>,
}

impl VoiceTail {
    /// Tails `path`; `logged` are the voice lines the log already holds.
    pub fn new(path: PathBuf, logged: impl IntoIterator<Item = (DateTime<Local>, String)>) -> Self {
        Self {
            path,
            offset: None,
            inode: 0,
            seen: logged
                .into_iter()
                .map(|(at, t)| (at.timestamp(), t))
                .collect(),
        }
    }

    /// The story lines written since the last look, oldest first. The first
    /// look reads the file's last lines (`since` and later: the log's 48 h).
    pub fn poll(
        &mut self,
        now: DateTime<Local>,
        since: DateTime<Local>,
        cast: &Cast,
    ) -> Vec<(DateTime<Local>, String)> {
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return vec![];
        };
        let Ok(meta) = f.metadata() else {
            return vec![];
        };
        let len = meta.len();
        let first = self.offset.is_none();
        let mut from = match self.offset {
            Some(o) if meta.ino() == self.inode && o <= len => o,
            Some(_) => 0,
            None => len.saturating_sub(FIRST_READ_MAX),
        };
        self.inode = meta.ino();
        if from == len {
            self.offset = Some(len);
            return vec![];
        }
        if f.seek(SeekFrom::Start(from)).is_err() {
            return vec![];
        }
        let mut bytes = vec![];
        if f.take(len - from).read_to_end(&mut bytes).is_err() {
            return vec![];
        }
        // Only whole lines; the rest waits for its newline.
        let Some(end) = bytes.iter().rposition(|&b| b == b'\n') else {
            self.offset = Some(from);
            return vec![];
        };
        let mut body = &bytes[..=end];
        if first && from > 0 {
            // Cut into a line: skip its rest.
            let cut = body.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
            body = &body[cut..];
        }
        from += end as u64 + 1;
        self.offset = Some(from);
        let text = String::from_utf8_lossy(body);
        let end_at = if first {
            meta.modified()
                .map(|t| DateTime::<Local>::from(t).naive_local())
                .unwrap_or_else(|_| now.naive_local())
        } else {
            now.naive_local()
        };
        let mut out = vec![];
        for (at, line) in date_lines(&text, end_at) {
            let Some(story) = story(line, cast) else {
                continue;
            };
            let Some(at) = Local.from_local_datetime(&at).earliest() else {
                continue;
            };
            if at < since || !self.seen.insert((at.timestamp(), story.clone())) {
                continue;
            }
            out.push((at, story));
        }
        out
    }
}

/// The time-stamped lines of `text` ("HH:MM:SS voice: …"), dated backwards
/// from `end` (see the module notes), oldest first, without the stamp.
pub fn date_lines(text: &str, end: NaiveDateTime) -> Vec<(NaiveDateTime, &str)> {
    let stamped: Vec<(NaiveTime, &str)> = text
        .lines()
        .filter_map(|l| {
            let (t, rest) = l.split_once(' ')?;
            if t.len() != 8 {
                return None;
            }
            Some((NaiveTime::parse_from_str(t, "%H:%M:%S").ok()?, rest))
        })
        .collect();
    let mut day = end.date();
    let mut after = end.time();
    let mut out: Vec<(NaiveDateTime, &str)> = stamped
        .into_iter()
        .rev()
        .map(|(t, rest)| {
            if t > after {
                day -= TimeDelta::days(1);
            }
            after = t;
            (day.and_time(t), rest)
        })
        .collect();
    out.reverse();
    out
}

/// The story of one voice line (its stamp cut off), or None for the rest.
/// Script ids stay raw (the LOG names them as the rundown does).
pub fn story(line: &str, cast: &Cast) -> Option<String> {
    let line = line.strip_prefix("voice: ")?;
    if let Some(rest) = line.strip_prefix("render ") {
        // render <id> (kind breaking, sting flash, priority 90, voice of speaker kenta, 0 queued after it)
        let (id, args) = rest.split_once(" (")?;
        let args = args.trim_end_matches(')');
        let mut who = String::new();
        let mut queued = 0;
        for a in args.split(", ") {
            if let Some(v) = a.strip_prefix("voice ") {
                who = if let Some(sp) = v.strip_prefix("of speaker ") {
                    cast.call(sp).to_string()
                } else if v.starts_with("duet") {
                    "duet".into()
                } else {
                    format!("voice {v}")
                };
            } else if let Some(n) = a.strip_suffix(" queued after it") {
                queued = n.trim().parse().unwrap_or(0);
            }
        }
        let mut s = format!("{id}: recording");
        if !who.is_empty() {
            s.push_str(&format!(" · {who}"));
        }
        if queued > 0 {
            s.push_str(&format!(" · {queued} waiting"));
        }
        return Some(s);
    }
    if let Some(rest) = line.strip_prefix("wrote ") {
        // wrote <dir>/<id>.segment.json (20.1 s audio, …) in 56.1 s[; note: …]
        let (path, rest) = rest.split_once(" (")?;
        let file = path.rsplit('/').next()?;
        let id = file.strip_suffix(".segment.json").unwrap_or(file);
        let audio: f64 = rest.split(" s audio").next()?.trim().parse().ok()?;
        let took = rest
            .rsplit_once(") in ")
            .and_then(|(_, t)| t.split(" s").next()?.trim().parse::<f64>().ok());
        let mut s = format!("{id}: done · {}", m_ss(audio));
        if let Some(t) = took {
            s.push_str(&format!(" (took {t:.0} s)"));
        }
        return Some(s);
    }
    if let Some(rest) = line.strip_prefix("FAILED ") {
        let (id, why) = rest.split_once(": ").unwrap_or((rest, ""));
        let why = why
            .trim_end_matches(" (skipped until the script changes)")
            .trim();
        // A retryable failure: "... (tried again in N min, attempt K)".
        let (why, retry) = match why.rsplit_once(" (tried again in ") {
            Some((w, tail)) if tail.ends_with(')') => {
                let when = tail.split(',').next().unwrap_or("").trim();
                (w.trim(), Some(format!("retry in {when}")))
            }
            _ => (why, None),
        };
        let why: String = why.chars().take(100).collect();
        let mut line = if why.is_empty() {
            format!("{id}: failed")
        } else {
            format!("{id}: failed · {why}")
        };
        if let Some(r) = retry {
            line.push_str(&format!(" · {r}"));
        }
        return Some(line);
    }
    if let Some(rest) = line.strip_prefix("skip ") {
        if let Some(err) = rest.strip_prefix("invalid script: ") {
            let err: String = err.chars().take(100).collect();
            return Some(format!("skipped an invalid script · {err}"));
        }
        let (id, why) = rest.split_once(": ")?;
        return Some(format!(
            "{id}: skipped · {}",
            why.trim_end_matches(", never rendered")
        ));
    }
    None
}

/// "0:20": seconds as minutes and seconds.
fn m_ss(s: f64) -> String {
    let s = s.round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    const LOG: &str = "\
12:44:32 voice: signal 15: stopped
device: Metal
12:44:34 voice: model 0.6b-base loaded in 1.9 s
12:55:03 voice: render slot-20261222-1255-user-9 (kind breaking, sting flash, priority 90, voice of speaker kenta, 0 queued after it)
  [1/6] [en]   4.0s audio in  15.4s (rtf 3.86) \"Hattori Hanzo: Samurai Radio just updated!\"
12:55:59 voice: wrote /h/segments/slot-20261222-1255-user-9.segment.json (20.1 s audio, -16.2 LUFS, effect none (baked)) in 56.1 s
12:56:00 voice: render station-intro-1fe3 (kind routine, sting chime, priority 50, voice duet of 2 lines, 2 queued after it)
12:56:10 voice: FAILED station-intro-1fe3: ffmpeg failed (exit status: 255):  (skipped until the script changes)
12:56:11 voice: skip slot-20261222-0900-news: expired, never rendered
";

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("voice-tail-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn texts(v: &[(DateTime<Local>, String)]) -> Vec<&str> {
        v.iter().map(|l| l.1.as_str()).collect()
    }

    #[test]
    fn render_wrote_and_fail_become_story_lines() {
        let cast = Cast::builtin();
        let got: Vec<String> = LOG
            .lines()
            .filter_map(|l| story(l.split_once(' ')?.1, &cast))
            .collect();
        let hanzo = cast.call("kenta");
        assert_eq!(
            got,
            [
                format!("slot-20261222-1255-user-9: recording · {hanzo}"),
                "slot-20261222-1255-user-9: done · 0:20 (took 56 s)".into(),
                "station-intro-1fe3: recording · duet · 2 waiting".into(),
                "station-intro-1fe3: failed · ffmpeg failed (exit status: 255):".into(),
                "slot-20261222-0900-news: skipped · expired".into(),
            ]
        );
    }

    #[test]
    fn a_retryable_failure_says_when_it_is_tried_again() {
        let cast = Cast::builtin();
        assert_eq!(
            story(
                "voice: FAILED slot-a: model load failed: out of memory (tried again in 5 min, attempt 2)",
                &cast
            )
            .as_deref(),
            Some("slot-a: failed · model load failed: out of memory · retry in 5 min")
        );
    }

    #[test]
    fn lines_are_dated_backwards_across_midnight() {
        let end = NaiveDate::from_ymd_opt(2026, 12, 22)
            .unwrap()
            .and_hms_opt(0, 10, 0)
            .unwrap();
        let got = date_lines("23:58:00 a\nno stamp\n00:01:00 b\n00:05:00 c\n", end);
        let days: Vec<String> = got
            .iter()
            .map(|(at, l)| format!("{} {l}", at.format("%d %H:%M")))
            .collect();
        assert_eq!(days, ["21 23:58 a", "22 00:01 b", "22 00:05 c"]);
        // A last line later than the end: the day before.
        let got = date_lines("23:59:00 z\n", end);
        assert_eq!(got[0].0.format("%d").to_string(), "21");
    }

    #[test]
    fn only_new_bytes_are_read_and_truncation_starts_again() {
        let d = dir("tail");
        let path = d.join("voice-watch.log");
        let cast = Cast::builtin();
        let now = Local::now();
        let since = now - TimeDelta::hours(48);
        // Times relative to now, so the test runs at any hour.
        let at = |secs_ago: i64| {
            (now - TimeDelta::seconds(secs_ago))
                .format("%H:%M:%S")
                .to_string()
        };
        let line = |secs_ago: i64, rest: &str| format!("{} voice: {rest}\n", at(secs_ago));
        std::fs::write(
            &path,
            format!(
                "{}{}",
                line(
                    50,
                    "render slot-a (kind news, voice of speaker kenta, 0 queued after it)"
                ),
                "  [1/2] partial progress\n"
            ),
        )
        .unwrap();
        let mut tail = VoiceTail::new(path.clone(), vec![]);
        let first = tail.poll(now, since, &cast);
        assert_eq!(
            texts(&first),
            [format!("slot-a: recording · {}", cast.call("kenta"))]
        );
        assert!(tail.poll(now, since, &cast).is_empty(), "nothing new");
        // Half a line: waits for its newline.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        use std::io::Write as _;
        write!(
            f,
            "{} voice: wrote /s/slot-a.segment.json (9.0 s audio",
            at(10)
        )
        .unwrap();
        assert!(tail.poll(now, since, &cast).is_empty(), "no newline yet");
        writeln!(f, ", -16 LUFS) in 40.0 s").unwrap();
        assert_eq!(
            texts(&tail.poll(now, since, &cast)),
            ["slot-a: done · 0:09 (took 40 s)"]
        );
        // Truncated and written again: read from the top, nothing twice.
        std::fs::write(
            &path,
            format!(
                "{}{}",
                line(
                    50,
                    "render slot-a (kind news, voice of speaker kenta, 0 queued after it)"
                ),
                line(5, "FAILED slot-b: no model")
            ),
        )
        .unwrap();
        assert_eq!(
            texts(&tail.poll(now, since, &cast)),
            ["slot-b: failed · no model"]
        );
        // A restart: the lines already logged are not logged again.
        let logged = vec![(first[0].0, first[0].1.clone())];
        let mut again = VoiceTail::new(path.clone(), logged);
        assert_eq!(
            texts(&again.poll(now, since, &cast)),
            ["slot-b: failed · no model"]
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
