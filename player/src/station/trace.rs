//! A trace golden for the airing state machine (R9 safety net): scripted
//! runs through every airing path (air now, scheduled, after track, between
//! episodes, the break-in with pause / seek / skip in each phase, merge
//! news, quit mid-jingle, previews, failures, settings changes, the hotfix
//! wait-and-air), each step's outs, the phase, and at the end the history,
//! the schedule, aired/ and the log. Compared with
//! `tests/golden/station-trace.txt`; `STATION_TRACE_UPDATE=1` rewrites it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::app::tests::episodes;
use crate::schedule::When;
use crate::segments::tests::{at, fixtures};
use crate::settings::tests::temp_dir;

/// Rewrites every RFC 3339 time in `text` to UTC ("…Z"), so a trace or a
/// history written in the machine's local time compares the same on a Mac
/// in CET and on CI in UTC.
pub(crate) fn utc_stamps(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'scan: while !rest.is_empty() {
        // A time starts with a 4-digit year and "-MM-DDT".
        if rest.len() >= 20
            && rest.as_bytes()[..4].iter().all(u8::is_ascii_digit)
            && &rest[4..5] == "-"
            && rest.as_bytes().get(10) == Some(&b'T')
        {
            for len in (20..=35).rev() {
                if let Some(t) = rest
                    .get(..len)
                    .and_then(|cand| chrono::DateTime::parse_from_rfc3339(cand).ok())
                {
                    out.push_str(
                        &t.with_timezone(&chrono::Utc)
                            .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                    );
                    rest = &rest[len..];
                    continue 'scan;
                }
            }
        }
        let c = rest.chars().next().expect("not empty");
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[test]
fn utc_stamps_normalizes_offsets() {
    assert_eq!(
        utc_stamps(r#"{"at":"2026-12-18T13:00:00+01:00","x":"2026-12-18T12:00:00Z"} 2026x"#),
        r#"{"at":"2026-12-18T12:00:00Z","x":"2026-12-18T12:00:00Z"} 2026x"#
    );
}

const NOW: &str = "2026-12-18T12:00:00Z";

struct T {
    s: Station,
    t0: Instant,
    dir: PathBuf,
    text: String,
}

impl T {
    /// A station on fixture segments (copied into `segments/`) and the
    /// station id in the library; `auto` picks the air mode, `on` the
    /// break-in.
    fn new(name: &str, segs: &[&str], auto: bool, on: bool) -> Self {
        let dir = temp_dir(&format!("trace-{name}"));
        let seg_dir = dir.join("segments");
        let lib = seg_dir.join("library");
        std::fs::create_dir_all(&lib).unwrap();
        for id in segs {
            for ext in ["segment.json", "m4a"] {
                std::fs::copy(
                    fixtures().join(format!("{id}.{ext}")),
                    seg_dir.join(format!("{id}.{ext}")),
                )
                .unwrap();
            }
        }
        for ext in ["segment.json", "m4a"] {
            std::fs::copy(
                fixtures().join(format!("fx-003-station-id.{ext}")),
                lib.join(format!("fx-003-station-id.{ext}")),
            )
            .unwrap();
        }
        let t0 = Instant::now();
        let mut settings = PlayerSettings {
            min_gap_minutes: 0.,
            air_mode: if auto { AirMode::Auto } else { AirMode::Manual },
            ..PlayerSettings::default()
        };
        settings.transition.on = on;
        let spool = Spool {
            segments: seg_dir,
            aired: dir.join("aired"),
        };
        let mut s = Station::new(
            App::new(episodes(3), 0, String::new(), 80),
            settings,
            spool,
            t0,
        );
        let mut out = s.start(0., t0);
        out.extend(s.music_event(&Event::Paused(false)));
        out.extend(s.music_event(&Event::Playing));
        let mut t = Self {
            s,
            t0,
            dir,
            text: String::new(),
        };
        writeln!(t.text, "== {name} (auto {auto}, break-in {on})").unwrap();
        t.record("start", &out);
        t
    }

    fn ms(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    fn mask(&self, s: &str) -> String {
        s.replace(&self.dir.display().to_string(), "<dir>")
            .replace(&fixtures().display().to_string(), "<fx>")
    }

    fn phase(&self) -> String {
        match &self.s.air {
            Air::Idle => "idle".into(),
            Air::Ducking { item, .. } => format!("ducking {}", item.id),
            Air::Airing { item, .. } => format!("airing {}", item.id),
            Air::Restoring { .. } => "restoring".into(),
        }
    }

    fn record(&mut self, label: &str, out: &[Out]) {
        let between = if self.s.between_tracks() {
            " between"
        } else {
            ""
        };
        let hold = self
            .s
            .hold
            .as_deref()
            .map(|h| format!(" hold={h:?}"))
            .unwrap_or_default();
        let line = format!("-- {label} [{}{between}{hold}]", self.phase());
        let line = self.mask(&line);
        writeln!(self.text, "{line}").unwrap();
        for o in out {
            let o = match o {
                Out::Log(v) => format!("log {}", serde_json::to_string(v).unwrap()),
                o => format!("{o:?}"),
            };
            let o = self.mask(&o);
            writeln!(self.text, "   {o}").unwrap();
        }
    }

    fn tick(&mut self, ms: u64, utc: &str) {
        let out = self.s.tick(self.ms(ms), at(utc));
        self.record(&format!("tick {ms}"), &out);
    }

    /// Ticks every 100 ms from `from` to `to`, one record for the lot.
    fn run(&mut self, from: u64, to: u64, utc: &str) {
        let mut out = vec![];
        let mut t = from;
        while t <= to {
            out.extend(self.s.tick(self.ms(t), at(utc)));
            t += 100;
        }
        self.record(&format!("run {from}..{to}"), &out);
    }

    fn seg(&mut self, ms: u64, e: Event) {
        let out = self.s.segment_event(&e, self.ms(ms));
        self.record(&format!("segment {e:?} @{ms}"), &out);
    }

    fn music(&mut self, e: Event) {
        let out = self.s.music_event(&e);
        self.record(&format!("music {e:?}"), &out);
    }

    fn key(&mut self, ms: u64, k: Key) {
        let out = self.s.key(k, Some(100.), 10, self.ms(ms));
        self.record(&format!("key {k:?} @{ms}"), &out);
    }

    fn air_now(&mut self, ms: u64, key: &str, utc: &str) {
        let j = jingles::find(&self.s.dirs, key).expect(key);
        let out = self.s.air_now(&j, self.ms(ms), at(utc));
        self.record(&format!("air_now {key} @{ms}"), &out);
    }

    fn add(&mut self, key: &str, when: When) -> u64 {
        let j = jingles::find(&self.s.dirs, key).expect(key);
        self.s
            .schedule
            .add(&j.key, &j.title, &j.kind, when, "trace", at(NOW))
            .n
    }

    fn other(&mut self, label: &str, out: Vec<Out>) {
        self.record(label, &out);
    }

    /// The end state, then the folder goes.
    fn end(mut self) -> String {
        let mut text = std::mem::take(&mut self.text);
        writeln!(text, "history:").unwrap();
        for p in &self.s.history {
            let mut v = serde_json::to_value(p).unwrap();
            match v["type"].as_str() {
                Some("music") => v["started"] = json!("-"),
                Some("pause") => {
                    v["at"] = json!("-");
                    v["seconds"] = json!("-");
                }
                _ => {}
            }
            writeln!(text, "   {v}").unwrap();
        }
        writeln!(text, "schedule:").unwrap();
        for e in &self.s.schedule.entries {
            let when = match &e.when {
                When::At { at }
                    if *at > crate::segments::tests::at(NOW) + chrono::TimeDelta::hours(1) =>
                {
                    "at <now>".to_string()
                }
                w => format!("{w:?}"),
            };
            writeln!(
                text,
                "   {} {} {:?} {when} {:?}",
                e.n, e.jingle, e.title, e.said
            )
            .unwrap();
        }
        writeln!(text, "aired:").unwrap();
        let mut files: Vec<_> = std::fs::read_dir(self.dir.join("aired"))
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        for f in files {
            let body: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            writeln!(text, "   {name} {body}").unwrap();
        }
        writeln!(text, "log:").unwrap();
        for (_, l) in &self.s.log_lines {
            writeln!(text, "   {}", self.mask(l)).unwrap();
        }
        text.push('\n');
        std::fs::remove_dir_all(&self.dir).unwrap();
        text
    }
}

/// A text-only jingle (a script, no segment yet).
fn text_only(s: &Station, text: &str) -> Jingle {
    let (id, _) = jingles::write_script(&s.dirs, "aside", text, at(NOW)).unwrap();
    jingles::find(&s.dirs, &format!("script:{id}")).unwrap()
}

/// The voice finished `j`: its segment and audio appear.
fn voice_done(s: &Station, j: &Jingle) {
    let seg_dir = &s.spool.segments;
    let mut seg: Value = serde_json::from_slice(
        &std::fs::read(fixtures().join("fx-003-station-id.segment.json")).unwrap(),
    )
    .unwrap();
    seg["id"] = json!(j.id);
    seg["script_id"] = json!(j.id);
    seg["audio"] = json!(format!("{}.m4a", j.id));
    std::fs::copy(
        fixtures().join("fx-003-station-id.m4a"),
        seg_dir.join(format!("{}.m4a", j.id)),
    )
    .unwrap();
    std::fs::write(
        seg_dir.join(format!("{}.segment.json", j.id)),
        seg.to_string(),
    )
    .unwrap();
}

/// A merge news segment (air_asap) made from fx-002.
fn merge_news(dir: &Path, id: &str) {
    let mut seg: Value = serde_json::from_slice(
        &std::fs::read(fixtures().join("fx-002-roundup.segment.json")).unwrap(),
    )
    .unwrap();
    seg["id"] = json!(id);
    seg["script_id"] = json!(id);
    seg["priority"] = json!(95);
    seg["audio"] = json!(format!("{id}.m4a"));
    seg["air_asap"] = json!(true);
    std::fs::copy(
        fixtures().join("fx-002-roundup.m4a"),
        dir.join(format!("segments/{id}.m4a")),
    )
    .unwrap();
    std::fs::write(
        dir.join(format!("segments/{id}.segment.json")),
        seg.to_string(),
    )
    .unwrap();
}

/// Auto mode: priority order, a finished one, a failed one, an mpv exit
/// on a preview.
fn auto_plain() -> String {
    let mut t = T::new(
        "auto-plain",
        &["fx-003-station-id", "fx-001-breaking", "fx-004-expired"],
        true,
        false,
    );
    t.tick(0, NOW);
    t.run(100, 800, NOW);
    t.seg(900, Event::Duration(9.5));
    t.seg(1000, Event::Position(2.));
    t.seg(5000, Event::Position(5.));
    t.seg(9000, Event::Ended(crate::mpv::End::Finished));
    t.run(9100, 10_000, NOW);
    t.run(10_100, 11_200, NOW);
    t.seg(11_300, Event::Position(0.2));
    t.seg(11_400, Event::Ended(crate::mpv::End::Failed("boom".into())));
    t.run(11_500, 12_500, NOW);
    let out = t.s.preview(
        "voice",
        fixtures().join("fx-003-station-id.m4a"),
        true,
        t.ms(13_000),
    );
    t.other("preview", out);
    t.run(13_100, 14_000, NOW);
    t.seg(14_100, Event::Exited(None));
    t.run(14_200, 15_000, NOW);
    let out = t.s.preview(
        "music",
        fixtures().join("fx-003-station-id.m4a"),
        false,
        t.ms(15_100),
    );
    t.other("preview 2", out);
    t.run(15_200, 16_000, NOW);
    t.seg(16_100, Event::Exited(Some("killed".into())));
    t.run(16_200, 17_000, NOW);
    t.end()
}

/// Auto mode with the break-in: seek, pause and resume on air, a skip,
/// pause in the static tail, settings changes on air.
fn auto_break_in() -> String {
    let mut t = T::new(
        "auto-break-in",
        &["fx-003-station-id", "fx-001-breaking"],
        true,
        true,
    );
    t.tick(0, NOW);
    // A seek while the break-in rises: the music moves.
    t.key(500, Key::Forward);
    t.run(100, 2100, NOW);
    t.seg(2200, Event::Duration(9.5));
    t.seg(2300, Event::Position(1.));
    t.key(2400, Key::Forward);
    t.key(2500, Key::Back);
    let out = t.s.segment_seek(4.);
    t.other("segment_seek 4", out);
    let out = t.s.seek_jingle_to(99.);
    t.other("seek_jingle_to 99", out);
    t.seg(2600, Event::Position(3.));
    let mut settings = t.s.settings.clone();
    settings.duck_level = 0.3;
    settings.radio.hiss += 0.1;
    settings.radio.low_cut += 50.;
    let out = t.s.set_settings(settings, t.ms(2700));
    t.other("set_settings duck 0.3, radio hiss and low cut", out);
    t.run(2800, 3200, NOW);
    t.key(3300, Key::PlayPause);
    t.run(3400, 4200, NOW);
    t.music(Event::Paused(true));
    t.key(4300, Key::PlayPause);
    t.music(Event::Paused(false));
    t.run(4400, 5200, NOW);
    t.seg(5300, Event::Position(4.5));
    let out = t.s.skip_jingle(t.ms(5400));
    t.other("skip", out);
    let out = t.s.skip_jingle(t.ms(5450));
    t.other("skip again", out);
    t.run(5500, 6000, NOW);
    // Pause in the static tail, then resume.
    t.key(6100, Key::PlayPause);
    t.run(6200, 7000, NOW);
    t.music(Event::Paused(true));
    t.key(7100, Key::PlayPause);
    t.music(Event::Paused(false));
    t.run(7200, 9000, NOW);
    // The next one airs (past the gap); skip while it ducks is nothing.
    let later = "2026-12-18T12:00:30Z";
    t.run(9100, 9300, later);
    let out = t.s.skip_jingle(t.ms(9350));
    t.other("skip while ducking", out);
    t.key(9400, Key::Forward);
    t.run(9500, 11_500, later);
    // Pause and resume on air, then seek in the static tail.
    t.key(11_550, Key::PlayPause);
    t.run(11_600, 12_500, later);
    t.music(Event::Paused(true));
    t.key(12_600, Key::PlayPause);
    t.music(Event::Paused(false));
    t.run(12_700, 13_500, later);
    t.seg(13_600, Event::Position(2.));
    t.seg(13_700, Event::Ended(crate::mpv::End::Finished));
    t.run(13_800, 14_000, later);
    t.key(14_050, Key::Forward);
    t.run(14_100, 16_000, later);
    t.end()
}

/// Manual mode: air now, refusals, a pause while it ducks (dropped), a
/// timed row paused while it ducks (it airs later).
fn manual_air_now(on: bool) -> String {
    let mut t = T::new(
        if on { "air-now-on" } else { "air-now-off" },
        &["fx-001-breaking"],
        false,
        on,
    );
    t.run(0, 1000, NOW);
    t.air_now(1100, "seg:fx-001-breaking", NOW);
    t.air_now(1150, "lib:fx-003-station-id", NOW);
    t.run(1200, 3500, NOW);
    t.air_now(3600, "lib:fx-003-station-id", NOW);
    t.seg(3700, Event::Position(3.));
    t.seg(5000, Event::Ended(crate::mpv::End::Finished));
    t.air_now(5100, "lib:fx-003-station-id", NOW);
    t.run(5200, 8000, NOW);
    // Air now, then space while it ducks: dropped.
    t.air_now(8100, "lib:fx-003-station-id", NOW);
    t.run(8200, 8500, NOW);
    t.key(8600, Key::PlayPause);
    t.run(8700, 9800, NOW);
    t.music(Event::Paused(true));
    t.key(9900, Key::PlayPause);
    t.music(Event::Paused(false));
    t.run(10_000, 11_000, NOW);
    // A timed row: space while it ducks keeps it; it airs after.
    let due = "2026-12-18T12:01:00Z";
    t.add("lib:fx-003-station-id", When::At { at: at(due) });
    t.run(11_100, 11_500, due);
    t.key(11_600, Key::PlayPause);
    t.run(11_700, 12_800, due);
    t.music(Event::Paused(true));
    t.run(12_900, 13_500, due);
    t.key(13_600, Key::PlayPause);
    t.music(Event::Paused(false));
    t.run(13_700, 17_000, due);
    t.seg(17_100, Event::Ended(crate::mpv::End::Finished));
    t.run(17_200, 20_000, due);
    t.end()
}

/// Timed rows: one aired, settings changed while it ducks and on air; a
/// quit mid-jingle requeues it; a quit while one ducks.
fn scheduled_and_quit() -> String {
    let mut t = T::new("scheduled", &["fx-001-breaking"], false, false);
    let due = "2026-12-18T12:02:00Z";
    t.add("lib:fx-003-station-id", When::At { at: at(due) });
    t.tick(0, NOW);
    t.tick(1100, due);
    let mut settings = t.s.settings.clone();
    settings.duck_level = 0.4;
    let out = t.s.set_settings(settings, t.ms(1200));
    t.other("set_settings duck 0.4 while ducking", out);
    t.run(1300, 2200, due);
    let mut settings = t.s.settings.clone();
    settings.duck_level = 0.2;
    let out = t.s.set_settings(settings, t.ms(2300));
    t.other("set_settings duck 0.2 on air", out);
    t.seg(2400, Event::Position(1.));
    t.seg(5000, Event::Ended(crate::mpv::End::Finished));
    t.run(5100, 6500, due);
    t.add("seg:fx-001-breaking", When::At { at: at(due) });
    t.run(6600, 7600, due);
    t.seg(7700, Event::Position(2.));
    let out = t.s.shutdown(t.ms(7800));
    t.other("shutdown on air", out);
    // Quit while the next one ducks: nothing to record.
    t.add("lib:fx-003-station-id", When::At { at: at(due) });
    t.run(7900, 9300, due);
    let out = t.s.shutdown(t.ms(9400));
    t.other("shutdown on air at 0 s", out);
    t.run(9500, 11_000, due);
    t.add("seg:fx-001-breaking", When::At { at: at(due) });
    t.run(11_100, 11_100, due);
    let out = t.s.shutdown(t.ms(11_200));
    t.other("shutdown while ducking", out);
    t.end()
}

/// After this track: two jingles, a text-only one, then the next episode;
/// the listener skips to the next episode during a second break.
fn between(on: bool) -> String {
    let mut t = T::new(
        if on { "between-on" } else { "between-off" },
        &["fx-001-breaking"],
        false,
        on,
    );
    t.add("lib:fx-003-station-id", When::AfterTrack);
    let j = text_only(&t.s, "Still being voiced.");
    t.s.schedule.add(
        &j.key,
        &j.title,
        &j.kind,
        When::AfterTrack,
        "trace",
        at(NOW),
    );
    t.add("seg:fx-001-breaking", When::AfterTrack);
    t.music(Event::Duration(3847.));
    t.music(Event::Position(3600.));
    t.music(Event::Ended(crate::mpv::End::Finished));
    t.air_now(50, "seg:fx-001-breaking", NOW);
    t.run(100, 2500, NOW);
    t.seg(2600, Event::Ended(crate::mpv::End::Finished));
    t.run(2700, 5000, NOW);
    t.seg(5100, Event::Position(1.));
    t.seg(5200, Event::Ended(crate::mpv::End::Finished));
    t.run(5300, 8000, NOW);
    t.music(Event::Playing);
    // The text-only one is voiced now; a second break, cut by Next.
    voice_done(&t.s, &j);
    t.add("lib:fx-003-station-id", When::AfterTrack);
    t.music(Event::Duration(3000.));
    t.music(Event::Position(2999.));
    t.music(Event::Ended(crate::mpv::End::Finished));
    t.run(8100, 8300, NOW);
    t.key(8400, Key::Next);
    t.run(8500, 11_000, NOW);
    t.seg(11_100, Event::Ended(crate::mpv::End::Finished));
    t.run(11_200, 14_000, NOW);
    t.end()
}

/// Merge news: scheduled 5 s on, aired as "asap"; a second one cut short
/// by a quit is requeued.
fn merge_news_paths() -> String {
    let mut t = T::new("asap", &["fx-001-breaking"], false, true);
    merge_news(&t.dir, "git-merge-abc");
    t.tick(0, NOW);
    let due = "2026-12-18T12:00:05Z";
    t.run(1100, 3500, due);
    t.seg(3600, Event::Position(10.));
    t.seg(20_000, Event::Ended(crate::mpv::End::Finished));
    t.run(20_100, 23_000, due);
    // Air now on the same jingle afterwards is "direct".
    t.air_now(23_100, "seg:git-merge-abc", due);
    t.run(23_200, 25_500, due);
    t.seg(25_600, Event::Ended(crate::mpv::End::Finished));
    t.run(25_700, 28_000, due);
    merge_news(&t.dir, "git-merge-def");
    t.run(28_100, 29_500, due);
    let due2 = "2026-12-18T12:00:40Z";
    t.run(29_600, 32_000, due2);
    t.seg(32_100, Event::Position(4.));
    let out = t.s.shutdown(t.ms(32_200));
    t.other("shutdown on air", out);
    t.end()
}

/// The hotfix: due and air-now rows that are not voiced wait with the
/// music untouched, then air once voiced; auto mode too.
fn hotfix(auto: bool) -> String {
    let mut t = T::new(if auto { "hotfix-auto" } else { "hotfix" }, &[], auto, true);
    let a = text_only(&t.s, "First aside.");
    t.s.schedule.add(
        &a.key,
        &a.title,
        &a.kind,
        When::At { at: at(NOW) },
        "now",
        at(NOW),
    );
    t.run(0, 3000, NOW);
    let b = text_only(&t.s, "Second aside.");
    let out = t.s.air_now(&b, t.ms(3100), at(NOW));
    t.other("air_now b (not voiced)", out);
    let out = t.s.air_now(&b, t.ms(3150), at(NOW));
    t.other("air_now b again", out);
    t.run(3200, 5000, NOW);
    voice_done(&t.s, &a);
    t.run(5100, 8000, NOW);
    t.seg(8100, Event::Ended(crate::mpv::End::Finished));
    t.run(8200, 11_000, NOW);
    voice_done(&t.s, &b);
    t.run(11_100, 14_000, NOW);
    t.seg(14_100, Event::Ended(crate::mpv::End::Finished));
    t.run(14_200, 17_000, NOW);
    t.end()
}

/// A restart: the fade-out, then a new station back paused and one back
/// with the banner.
fn restart() -> String {
    let mut t = T::new("restart", &[], false, true);
    let out =
        t.s.fade_out_for_restart("abcdef0123", t.ms(0), Duration::from_secs(1));
    t.other("fade_out_for_restart", out);
    t.run(100, 1200, NOW);
    let out =
        t.s.back_after_update_paused("back after abcdef0".into(), t.ms(1300));
    t.other("back_after_update_paused", out);
    let out = t.s.start(0., t.ms(1300));
    t.other("start", out);
    t.key(1400, Key::PlayPause);
    t.music(Event::Paused(false));
    t.run(1500, 2500, NOW);
    let out = t.s.back_after_update(
        "back after abcdef0".into(),
        t.ms(2600),
        Duration::from_secs(1),
    );
    t.other("back_after_update", out);
    t.run(2700, 3800, NOW);
    t.end()
}

#[test]
fn the_airing_trace_is_unchanged() {
    let text = [
        auto_plain(),
        auto_break_in(),
        manual_air_now(false),
        manual_air_now(true),
        scheduled_and_quit(),
        between(false),
        between(true),
        merge_news_paths(),
        hotfix(false),
        hotfix(true),
        restart(),
    ]
    .concat();
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/station-trace.txt");
    if std::env::var_os("STATION_TRACE_UPDATE").is_some() {
        std::fs::write(&golden, &text).unwrap();
    }
    let want = std::fs::read_to_string(&golden).unwrap_or_default();
    if utc_stamps(&text) != utc_stamps(&want) {
        let got = std::env::temp_dir().join("station-trace.got.txt");
        std::fs::write(&got, &text).unwrap();
        panic!(
            "the airing trace changed: diff {} {}",
            golden.display(),
            got.display()
        );
    }
}
