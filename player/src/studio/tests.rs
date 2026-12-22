//! [`Studio::act`] called directly, one test per [`Action`] (R7's net
//! before the split): the ok flag, the message (also said in the LOG),
//! the headless JSON line and what changed on disk or in the schedule.
//! Silent and offline: the writer and the voice are the stand-ins in
//! `demo/fake-bin`, no mpv runs.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::KeyCode;
use serde_json::{Value, json};

use super::*;
use crate::app::App;
use crate::app::tests::episodes;
use crate::mpv::Event;
use crate::player_settings::{AirMode, PlayerSettings};
use crate::schedule;
use crate::segments::tests::{at, fixtures};
use crate::settings::tests::temp_dir;
use crate::station::Spool;

const NOW: &str = "2026-12-18T12:00:00Z";
const LIB: &str = "lib:fx-003-station-id";

struct Rig {
    studio: Studio,
    station: Station,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.studio.jobs.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fake(tool: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("demo/fake-bin")
        .join(tool)
}

/// A station in manual mode with music playing, fx-003 in the library and
/// fx-001 waiting in segments/; a studio on the same home with the
/// stand-in writer and voice.
fn rig(name: &str, repo: Option<PathBuf>) -> Rig {
    let dir = temp_dir(&format!("studio-act-{name}"));
    let seg = dir.join("segments");
    let lib = seg.join("library");
    std::fs::create_dir_all(&lib).unwrap();
    for ext in ["segment.json", "m4a"] {
        std::fs::copy(
            fixtures().join(format!("fx-003-station-id.{ext}")),
            lib.join(format!("fx-003-station-id.{ext}")),
        )
        .unwrap();
        std::fs::copy(
            fixtures().join(format!("fx-001-breaking.{ext}")),
            seg.join(format!("fx-001-breaking.{ext}")),
        )
        .unwrap();
    }
    let t0 = Instant::now();
    let settings = PlayerSettings {
        min_gap_minutes: 0.,
        air_mode: AirMode::Manual,
        ..PlayerSettings::default()
    };
    let spool = Spool {
        segments: seg,
        aired: dir.join("aired"),
    };
    let mut station = Station::new(
        App::new(episodes(3), 0, String::new(), 80),
        settings,
        spool,
        t0,
    );
    station.settings.transition.on = false;
    station.start(0., t0);
    station.music_event(&Event::Paused(false));
    station.music_event(&Event::Playing);
    let mut jobs = Jobs::new(dir.join("logs"), station.dirs.scripts.clone());
    jobs.bins.insert("writer", fake("radio-writer"));
    jobs.bins.insert("voice", fake("radio-voice"));
    let studio = Studio::new(station.dirs.clone(), jobs, repo);
    Rig {
        studio,
        station,
        dir,
    }
}

impl Rig {
    /// `act` now; checks the LOG got the message unless `said_by_station`.
    fn act(&mut self, action: Action) -> (Vec<Out>, Value) {
        let (outs, log) = self
            .studio
            .act(action, &mut self.station, Instant::now(), at(NOW));
        assert_eq!(log["event"], "studio", "{log}");
        (outs, log)
    }

    fn last_said(&self) -> String {
        self.station
            .log_lines
            .back()
            .map(|(_, t)| t.clone())
            .unwrap_or_default()
    }

    /// A text-only script of `kind` written through the studio; its key.
    fn script(&mut self, kind: &str, text: &str) -> String {
        let (_, log) = self.act(Action::Write {
            kind: kind.into(),
            text: text.into(),
            slot: None,
        });
        assert_eq!(log["ok"], true, "{log}");
        match &self.studio.selected {
            Some(Sel::Jingle(key)) => key.clone(),
            other => panic!("nothing selected: {other:?}"),
        }
    }

    /// Ticks until no job runs (at most 10 s); the tick logs.
    fn settle(&mut self) -> Vec<Value> {
        let t0 = Instant::now();
        let mut logs = vec![];
        loop {
            logs.extend(self.studio.tick(&mut self.station, Instant::now()));
            let writing = [
                JobKind::GitNews,
                JobKind::Routine("intro".into()),
                JobKind::Routine("station_id".into()),
                JobKind::Retro("week".into()),
            ];
            if self.studio.jobs.rendering().is_empty()
                && self.studio.jobs.regenerating().is_empty()
                && !writing.iter().any(|k| self.studio.jobs.running(k))
            {
                return logs;
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "jobs never ended");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

fn message(log: &Value) -> &str {
    log["message"].as_str().unwrap()
}

#[test]
fn act_git_news_without_a_repo_says_so() {
    let mut r = rig("git-news-norepo", None);
    let (outs, log) = r.act(Action::GitNews);
    assert!(outs.is_empty());
    assert_eq!(
        log,
        json!({"event": "studio", "ok": false,
            "message": "git-news: no repo (start the player in a git repo or set News repo in settings)",
            "action": {"do": "git-news"}})
    );
    assert_eq!(r.last_said(), message(&log));
}

#[test]
fn act_git_news_with_a_repo_starts_the_writer() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut r = rig("git-news", Some(repo.clone()));
    let (_, log) = r.act(Action::GitNews);
    assert_eq!(log["ok"], true, "{log}");
    assert_eq!(
        message(&log),
        format!("git-news: reading {}...", repo.display())
    );
    assert!(r.studio.jobs.running(&JobKind::GitNews));
    // Again while it runs: refused by the job runner.
    let (_, again) = r.act(Action::GitNews);
    assert_eq!(
        again,
        json!({"event": "studio", "ok": false, "message": "git-news is already running",
            "action": {"do": "git-news"}})
    );
}

#[test]
fn act_intro_writes_a_script_into_scripts() {
    let mut r = rig("intro", None);
    let (_, log) = r.act(Action::Intro);
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": "routine intro: writing…",
            "action": {"do": "intro"}})
    );
    let before = r.studio.list.len();
    let logs = r.settle();
    assert!(
        logs.iter()
            .any(|l| l["event"] == "job_done" && l["ok"] == true && l["job"] == "routine intro"),
        "{logs:?}"
    );
    assert_eq!(r.studio.list.len(), before + 1);
    assert!(r.studio.pending.is_empty());
}

#[test]
fn act_generate_at_a_slot_waits_in_a_row_then_lands_scheduled_and_voiced() {
    let mut r = rig("generate-slot", None);
    let slot = Slot::of(When::AfterTrack);
    let (_, log) = r.act(Action::Generate {
        what: Gen::Routine("station_id".into()),
        slot: Some(slot.clone()),
    });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true,
            "message": "routine station id: writing (after this track)…",
            "action": {"do": "generate", "job": "routine station id", "at": "after this track"}})
    );
    assert_eq!(r.studio.pending.len(), 1);
    let p = &r.studio.pending[0];
    assert_eq!((p.id, p.place().as_str()), (1, "after this track"));
    assert!(p.dir.ends_with("state/gen/1") && p.dir.is_dir());
    let logs = r.settle();
    assert!(
        logs.iter()
            .any(|l| l["event"] == "landed" && l["when"] == "after this track"),
        "{logs:?}"
    );
    assert!(r.studio.pending.is_empty());
    assert!(!r.dir.join("state/gen/1").exists());
    assert_eq!(r.station.schedule.entries.len(), 1);
    let entry = &r.station.schedule.entries[0];
    assert_eq!(r.studio.selected, Some(Sel::Entry(entry.n)));
    // It was voiced too (the stand-in voice).
    assert!(r.studio.find(&entry.jingle).is_some_and(|j| j.voiced()));
}

#[test]
fn act_generate_without_a_slot_has_a_selected_row_that_turns_into_the_jingle() {
    let mut r = rig("generate", None);
    let (_, log) = r.act(Action::Generate {
        what: Gen::Retro("week".into()),
        slot: None,
    });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": "retro week: writing…",
            "action": {"do": "generate", "job": "retro week", "at": null}})
    );
    // Its row is there at once, picked, in the list's first jingle place.
    assert_eq!(r.studio.pending.len(), 1);
    let id = r.studio.pending[0].id;
    assert_eq!(r.studio.selected, Some(Sel::Pending(id)));
    assert_eq!(r.studio.rows(&r.station)[0], Sel::Pending(id));
    assert!(
        r.studio.pending[0]
            .state(Instant::now())
            .contains("writing… 0 s")
    );
    r.settle();
    assert!(r.studio.pending.is_empty());
    assert!(!r.dir.join("state/gen/1").exists());
    // The selection is on the written jingle, in the same row.
    let Some(Sel::Jingle(key)) = r.studio.selected.clone() else {
        panic!("{:?}", r.studio.selected)
    };
    assert!(key.starts_with("script:retro-week-"), "{key}");
    assert_eq!(r.studio.rows(&r.station)[0], Sel::Jingle(key));
}

#[test]
fn act_drop_pending_removes_the_row_and_its_dir_once() {
    let mut r = rig("drop-pending", None);
    let slot = Slot::of(When::AfterTrack);
    r.act(Action::Generate {
        what: Gen::News,
        slot: Some(slot),
    });
    // No repo: git news cannot start, no row (its empty state/gen/1/ is
    // left behind today; the next write reuses and clears it).
    assert!(r.studio.pending.is_empty());
    r.act(Action::Generate {
        what: Gen::Routine("intro".into()),
        slot: Some(Slot::of(When::AfterTrack)),
    });
    assert_eq!(r.studio.pending.len(), 1);
    let (_, log) = r.act(Action::DropPending { id: 1 });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true,
            "message": "routine intro for after this track: removed",
            "action": {"do": "drop_pending", "id": 1}})
    );
    assert!(r.studio.pending.is_empty());
    assert!(!r.dir.join("state/gen/1").exists());
    let (_, again) = r.act(Action::DropPending { id: 1 });
    assert_eq!(again["ok"], false);
    assert_eq!(message(&again), "that write is gone");
    // The dropped write's script never lands.
    let logs = r.settle();
    assert!(!logs.iter().any(|l| l["event"] == "landed"), "{logs:?}");
    assert!(r.station.schedule.entries.is_empty());
}

#[test]
fn act_write_without_a_slot_is_text_only_and_selected() {
    let mut r = rig("write", None);
    let (outs, log) = r.act(Action::Write {
        kind: "aside".into(),
        text: "Hello there.".into(),
        slot: None,
    });
    assert!(outs.is_empty());
    assert_eq!(log["ok"], true, "{log}");
    assert_eq!(
        log["action"],
        json!({"do": "write", "kind": "aside", "text": "Hello there.", "at": null})
    );
    let Some(Sel::Jingle(key)) = r.studio.selected.clone() else {
        panic!("not selected");
    };
    let id = key.strip_prefix("script:").unwrap();
    assert_eq!(
        message(&log),
        format!("wrote {id} (text only: press v to voice it)")
    );
    assert!(
        r.station
            .dirs
            .scripts
            .join(format!("{id}{}", jingles::SCRIPT_SUFFIX))
            .is_file()
    );
    let j = r.studio.find(&key).unwrap();
    assert!(!j.voiced());
    assert_eq!(j.text, "Hello there.");
    assert!(log.get("then").is_none());
}

#[test]
fn act_write_at_a_slot_lands_in_the_schedule_and_voices() {
    let mut r = rig("write-slot", None);
    let slot = Slot::of(When::AfterTrack);
    let (_, log) = r.act(Action::Write {
        kind: "aside".into(),
        text: "Right after this.".into(),
        slot: Some(slot),
    });
    assert_eq!(log["ok"], true, "{log}");
    assert_eq!(log["action"]["at"], "after this track");
    let then = log["then"].as_array().unwrap();
    assert_eq!(then.len(), 1, "{log}");
    assert_eq!(then[0]["event"], "landed");
    assert_eq!(then[0]["voicing"], "voicing…");
    assert_eq!(r.station.schedule.entries.len(), 1);
    let e = &r.station.schedule.entries[0];
    assert_eq!(e.said, "after this track");
    assert_eq!(r.studio.selected, Some(Sel::Entry(e.n)));
    assert!(r.last_said().starts_with("scheduled "), "{}", r.last_said());
    let key = e.jingle.clone();
    r.settle();
    assert!(r.studio.find(&key).is_some_and(|j| j.voiced()));
}

#[test]
fn act_write_refuses_an_unknown_kind() {
    let mut r = rig("write-bad", None);
    let (_, log) = r.act(Action::Write {
        kind: "nonsense".into(),
        text: "x".into(),
        slot: None,
    });
    assert_eq!(log["ok"], false, "{log}");
    assert!(message(&log).starts_with("not written: "), "{log}");
}

#[test]
fn act_edit_saves_the_text_and_refuses_the_library_and_gone_ones() {
    let mut r = rig("edit", None);
    let key = r.script("aside", "First take.");
    let id = key.strip_prefix("script:").unwrap().to_string();
    let (_, log) = r.act(Action::Edit {
        key: key.clone(),
        text: "Second take.".into(),
    });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": format!("edited {id}"),
            "action": {"do": "edit", "jingle": key, "text": "Second take."}})
    );
    assert_eq!(r.studio.find(&key).unwrap().text, "Second take.");
    let title = r.studio.find(LIB).unwrap().title.clone();
    let (_, log) = r.act(Action::Edit {
        key: LIB.into(),
        text: "x".into(),
    });
    assert_eq!(log["ok"], false);
    assert_eq!(message(&log), format!("{title} has no script to edit"));
    let (_, log) = r.act(Action::Edit {
        key: "script:gone".into(),
        text: "x".into(),
    });
    assert_eq!(message(&log), "that jingle is gone");
}

#[test]
fn act_edit_of_a_voiced_script_moves_the_old_voice_aside() {
    let mut r = rig("edit-voiced", None);
    let key = r.script("aside", "Voice me.");
    r.act(Action::Voice { key: key.clone() });
    r.settle();
    assert!(r.studio.find(&key).unwrap().voiced());
    let (_, log) = r.act(Action::Edit {
        key: key.clone(),
        text: "Voice me again.".into(),
    });
    assert_eq!(log["ok"], true, "{log}");
    assert!(
        message(&log).ends_with(" (old voice moved aside: text only again)"),
        "{log}"
    );
    assert!(!r.studio.find(&key).unwrap().voiced());
}

#[test]
fn act_voice_starts_a_render_once_and_refuses_the_voiced() {
    let mut r = rig("voice", None);
    let key = r.script("aside", "Say it.");
    let id = key.strip_prefix("script:").unwrap().to_string();
    let (_, log) = r.act(Action::Voice { key: key.clone() });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": format!("voicing {id}..."),
            "action": {"do": "voice", "jingle": key}})
    );
    let (_, again) = r.act(Action::Voice { key: key.clone() });
    assert_eq!(again["ok"], false);
    assert_eq!(message(&again), format!("render {id} is already running"));
    r.settle();
    assert!(r.studio.find(&key).unwrap().voiced());
    // A re-voice moves the old voice aside first.
    let (_, log) = r.act(Action::Voice { key: key.clone() });
    assert_eq!(
        message(&log),
        format!("voicing {id} again (old voice moved aside)...")
    );
    r.settle();
    // The library has no script: already voiced.
    let title = r.studio.find(LIB).unwrap().title.clone();
    let (_, log) = r.act(Action::Voice { key: LIB.into() });
    assert_eq!(log["ok"], false);
    assert_eq!(message(&log), format!("{title} is already voiced"));
    let (_, log) = r.act(Action::Voice {
        key: "script:gone".into(),
    });
    assert_eq!(message(&log), "that jingle is gone");
}

#[test]
fn act_voice_without_a_voice_binary_marks_it_failed() {
    let mut r = rig("voice-missing", None);
    r.studio
        .jobs
        .bins
        .insert("voice", r.dir.join("no-such-radio-voice"));
    let key = r.script("aside", "Say it.");
    let id = key.strip_prefix("script:").unwrap().to_string();
    // The binary is set: the job starts and fails when run.
    let (_, log) = r.act(Action::Voice { key });
    assert_eq!(log["ok"], true, "{log}");
    r.settle();
    assert!(r.studio.failed.contains_key(&id), "{:?}", r.studio.failed);
}

#[test]
fn act_regenerate_starts_the_writer_again_or_says_why_not() {
    let mut r = rig("regenerate", None);
    let title = r.studio.find(LIB).unwrap().title.clone();
    let (_, log) = r.act(Action::Regenerate { key: LIB.into() });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": false,
            "message": format!("{title} is in the library: it cannot be regenerated"),
            "action": {"do": "regenerate", "jingle": LIB}})
    );
    let (_, log) = r.act(Action::Regenerate {
        key: "script:gone".into(),
    });
    assert_eq!(message(&log), "that jingle is gone");
    // A hand-written script: e edits it.
    let key = r.script("aside", "By hand.");
    let j = r.studio.find(&key).unwrap().clone();
    let (_, log) = r.act(Action::Regenerate { key: key.clone() });
    assert_eq!(log["ok"], false);
    assert_eq!(message(&log), Gen::for_jingle(&j).unwrap_err());
    // A writer's script (the intro): written again, text only.
    r.act(Action::Intro);
    r.settle();
    let intro = r
        .studio
        .list
        .iter()
        .find(|j| !j.hand && j.script.is_some())
        .expect("the intro script")
        .clone();
    let (_, log) = r.act(Action::Regenerate {
        key: intro.key.clone(),
    });
    assert_eq!(log["ok"], true, "{log}");
    assert_eq!(
        message(&log),
        format!("regenerating {} (routine intro)…", intro.id)
    );
    assert!(r.dir.join("state/regen").join(&intro.id).is_dir());
    let logs = r.settle();
    let done = logs
        .iter()
        .find(|l| l["event"] == "regenerated")
        .unwrap_or_else(|| panic!("{logs:?}"));
    assert_eq!(done["ok"], true, "{done}");
    assert!(!r.dir.join("state/regen").join(&intro.id).exists());
}

#[test]
fn act_preview_plays_a_voiced_jingle_and_refuses_a_text_only_one() {
    let mut r = rig("preview", None);
    let title = r.studio.find(LIB).unwrap().title.clone();
    let (outs, log) = r.act(Action::Preview { key: LIB.into() });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": format!("preview {title} (not aired)"),
            "action": {"do": "preview", "jingle": LIB}})
    );
    assert!(!outs.is_empty());
    assert!(
        !r.dir.join("aired").exists()
            || std::fs::read_dir(r.dir.join("aired")).unwrap().count() == 0
    );
    // Something is on air now: a second one is refused (said by the station).
    let (_, busy) = r.act(Action::Preview { key: LIB.into() });
    assert_eq!(busy["ok"], false, "{busy}");
    assert_eq!(message(&busy), "busy: something is on air");
    let busy_lines = r
        .station
        .log_lines
        .iter()
        .filter(|(_, t)| t == "busy: something is on air")
        .count();
    assert_eq!(busy_lines, 1, "said once, by the station");
    let key = r.script("aside", "Not yet voiced.");
    let t = r.studio.find(&key).unwrap().title.clone();
    let (_, log) = r.act(Action::Preview { key });
    assert_eq!(
        message(&log),
        format!("{t} is text only: v voices it first")
    );
    let (_, log) = r.act(Action::Preview {
        key: "seg:gone".into(),
    });
    assert_eq!(message(&log), "that jingle is gone");
}

#[test]
fn act_air_now_airs_a_voiced_jingle_and_waits_for_a_text_only_one() {
    let mut r = rig("air-now", None);
    let title = r.studio.find(LIB).unwrap().title.clone();
    let (outs, log) = r.act(Action::AirNow { key: LIB.into() });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": format!("air now: {title}"),
            "action": {"do": "air_now", "jingle": LIB}})
    );
    assert!(!outs.is_empty());
    // On air already: refused, in the station's own words.
    let (_, refused) = r.act(Action::AirNow { key: LIB.into() });
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(message(&refused), r.last_said());
    let mut r = rig("air-now-wait", None);
    let key = r.script("aside", "Air me when ready.");
    let (_, log) = r.act(Action::AirNow { key: key.clone() });
    assert_eq!(log["ok"], true, "{log}");
    assert_eq!(message(&log), r.last_said());
    let (_, log) = r.act(Action::AirNow {
        key: "script:gone".into(),
    });
    assert_eq!(message(&log), "that jingle is gone");
}

#[test]
fn act_schedule_move_and_unschedule_an_entry() {
    let mut r = rig("schedule", None);
    let title = r.studio.find(LIB).unwrap().title.clone();
    let when = schedule::in_minutes(5, at(NOW));
    let (outs, log) = r.act(Action::Schedule {
        key: LIB.into(),
        when: when.clone(),
        said: "in 5 min".into(),
    });
    assert!(outs.is_empty());
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": format!("scheduled {title} in 5 min"),
            "action": {"do": "schedule", "jingle": LIB, "when": "in 5 min"}})
    );
    assert_eq!(r.station.schedule.entries.len(), 1);
    let n = r.station.schedule.entries[0].n;
    let later = schedule::in_minutes(30, at(NOW));
    let said = Slot::of(later.clone()).said;
    let (_, log) = r.act(Action::Move {
        n,
        when: later.clone(),
    });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true, "message": format!("moved {title} {said}"),
            "action": {"do": "move", "entry": n, "to": said}})
    );
    assert_eq!(r.station.schedule.entries[0].when, later);
    let (_, log) = r.act(Action::Move {
        n: n + 99,
        when: later,
    });
    assert_eq!(
        (log["ok"].clone(), message(&log)),
        (json!(false), "not in the schedule")
    );
    let (_, log) = r.act(Action::Unschedule { n });
    assert_eq!(log["ok"], true, "{log}");
    assert_eq!(log["action"], json!({"do": "unschedule", "entry": n}));
    assert!(
        message(&log).starts_with(&format!("unscheduled {title} (")),
        "{log}"
    );
    assert!(r.station.schedule.entries.is_empty());
    let (_, log) = r.act(Action::Unschedule { n });
    assert_eq!(message(&log), "not in the schedule");
    let (_, log) = r.act(Action::Schedule {
        key: "lib:gone".into(),
        when: When::AfterTrack,
        said: "after this track".into(),
    });
    assert_eq!(message(&log), "that jingle is gone");
}

#[test]
fn act_delete_removes_the_files_and_its_schedule_entries() {
    let mut r = rig("delete", None);
    let key = r.script("aside", "Delete me.");
    let title = r.studio.find(&key).unwrap().title.clone();
    r.act(Action::Schedule {
        key: key.clone(),
        when: When::AfterTrack,
        said: "after this track".into(),
    });
    let (_, log) = r.act(Action::Delete { key: key.clone() });
    assert_eq!(
        log,
        json!({"event": "studio", "ok": true,
            "message": format!("deleted {title} (1 files, 1 unscheduled)"),
            "action": {"do": "delete", "jingle": key}})
    );
    assert!(r.studio.find(&key).is_none());
    assert!(r.station.schedule.entries.is_empty());
    let (_, log) = r.act(Action::Delete { key });
    assert_eq!(message(&log), "that jingle is gone");
    // The library refuses.
    let (_, log) = r.act(Action::Delete { key: LIB.into() });
    assert_eq!(log["ok"], false, "{log}");
    assert!(r.studio.find(LIB).is_some());
}

/// [`Studio::key`] on the main screen: what each key does (the key table).
#[test]
fn keys_on_the_main_screen() {
    let mut r = rig("keys", None);
    let key = r.script("aside", "Key me.");
    let st = &r.station;
    let s = &mut r.studio;
    let k = |c: char| KeyCode::Char(c);
    // Nothing picked on purpose: R and x ask for a pick.
    s.selected = None;
    assert_eq!(s.key(k('R'), st, true), Handled::Yes);
    assert_eq!(s.take_note().as_deref(), Some(PICK_FIRST));
    assert_eq!(s.key(k('x'), st, true), Handled::Yes);
    assert_eq!(s.take_note().as_deref(), Some(PICK_FIRST));
    s.selected = Some(Sel::Jingle(key.clone()));
    assert_eq!(s.key(k('g'), st, true), Handled::Act(Action::GitNews));
    assert_eq!(
        s.key(k('o'), st, true),
        Handled::Act(Action::Preview { key: key.clone() })
    );
    assert_eq!(
        s.key(k('v'), st, true),
        Handled::Act(Action::Voice { key: key.clone() })
    );
    // A text-only script: R regenerates at once.
    assert_eq!(
        s.key(k('R'), st, true),
        Handled::Act(Action::Regenerate { key: key.clone() })
    );
    // x deletes on the second press.
    assert_eq!(s.key(k('x'), st, true), Handled::Yes);
    assert!(
        s.take_note()
            .unwrap()
            .starts_with("press x again to delete ")
    );
    assert_eq!(
        s.key(k('x'), st, true),
        Handled::Act(Action::Delete { key: key.clone() })
    );
    for (c, dialog) in [
        ('i', Dialog::Menu(Menu::routines(None))),
        ('r', Dialog::Menu(Menu::retros(None))),
        ('p', Dialog::Playlist),
    ] {
        assert_eq!(s.key(k(c), st, true), Handled::Yes);
        assert_eq!(s.dialog.take(), Some(dialog), "{c}");
    }
    assert_eq!(s.key(k('w'), st, true), Handled::Yes);
    assert!(matches!(s.dialog.take(), Some(Dialog::Write(ed)) if ed.key.is_none()));
    assert_eq!(s.key(k('e'), st, true), Handled::Yes);
    assert!(
        matches!(s.dialog.take(), Some(Dialog::Write(ed)) if ed.key.as_deref() == Some(key.as_str()) && ed.text == "Key me.")
    );
    assert_eq!(s.key(k('t'), st, true), Handled::Yes);
    assert!(matches!(s.dialog.take(), Some(Dialog::Schedule(p)) if p.key == key));
    assert_eq!(s.key(k('h'), st, true), Handled::Yes);
    assert!(s.hide_aired);
    assert_eq!(
        s.take_note().as_deref(),
        Some("studio: aired jingles hidden (h shows them)")
    );
    s.key(k('h'), st, true);
    assert_eq!(
        s.take_note().as_deref(),
        Some("studio: aired jingles shown")
    );
    assert_eq!(s.key(k('f'), st, true), Handled::Yes);
    assert_eq!(s.kind_filter, 1);
    assert!(s.take_note().unwrap().starts_with("studio: "));
    s.kind_filter = 0;
    // The library: no edit, no delete, R asks first (it is voiced).
    s.selected = Some(Sel::Jingle(LIB.into()));
    assert_eq!(s.key(k('e'), st, true), Handled::Yes);
    assert!(s.dialog.is_none());
    assert!(
        s.take_note()
            .unwrap()
            .ends_with("(library and voice-only items cannot be edited)")
    );
    assert_eq!(s.key(k('x'), st, true), Handled::Yes);
    assert!(
        s.take_note()
            .unwrap()
            .ends_with(" is in the library and cannot be deleted")
    );
    assert_eq!(s.key(k('R'), st, true), Handled::Yes);
    assert!(
        s.take_note()
            .unwrap()
            .starts_with("press R again to write ")
    );
    assert_eq!(
        s.key(k('R'), st, true),
        Handled::Act(Action::Regenerate { key: LIB.into() })
    );
    // A schedule row: x unschedules.
    s.selected = Some(Sel::Entry(7));
    assert_eq!(
        s.key(k('x'), st, true),
        Handled::Act(Action::Unschedule { n: 7 })
    );
    assert_eq!(s.key(k('z'), st, true), Handled::No);
    assert_eq!(s.key(KeyCode::F(5), st, true), Handled::No);
}

/// Focus, scrolling and Enter: where the arrows go on each screen.
#[test]
fn keys_move_focus_and_scroll() {
    let mut r = rig("keys-focus", None);
    let key = r.script("aside", "Focus me.");
    for i in 0..20 {
        r.station.say(format!("line {i}"));
    }
    let st = &r.station;
    let s = &mut r.studio;
    // Wide: Tab cycles timeline -> studio -> log, BackTab back.
    assert_eq!(s.focus, Focus::Timeline);
    for want in [Focus::Studio, Focus::Log, Focus::Timeline] {
        assert_eq!(s.key(KeyCode::Tab, st, true), Handled::Yes);
        assert_eq!(s.focus, want);
    }
    for want in [Focus::Log, Focus::Studio, Focus::Timeline] {
        assert_eq!(s.key(KeyCode::BackTab, st, true), Handled::Yes);
        assert_eq!(s.focus, want);
    }
    // Narrow: Tab is not a studio key.
    assert_eq!(s.key(KeyCode::Tab, st, false), Handled::No);
    // Timeline focus (wide): ↑/↓ scroll the timeline; Enter is not ours.
    assert_eq!(s.key(KeyCode::Up, st, true), Handled::Yes);
    assert_eq!(s.timeline_scroll, 1);
    assert_eq!(s.key(KeyCode::Down, st, true), Handled::Yes);
    assert_eq!(s.key(KeyCode::Down, st, true), Handled::Yes);
    assert_eq!(s.timeline_scroll, -1);
    assert_eq!(s.key(KeyCode::PageUp, st, true), Handled::No);
    assert_eq!(s.key(KeyCode::Enter, st, true), Handled::No);
    assert_eq!(s.key(KeyCode::Esc, st, true), Handled::No);
    // Narrow, no overlay: arrows are not ours.
    assert_eq!(s.key(KeyCode::Up, st, false), Handled::No);
    // j: the studio (focus when wide, the overlay when narrow).
    assert_eq!(s.key(KeyCode::Char('j'), st, true), Handled::Yes);
    assert_eq!(s.focus, Focus::Studio);
    // Studio focus: ↑/↓ move the selection, Enter airs it, Esc leaves.
    s.selected = None;
    let rows = s.rows(st);
    let first = s.index(st).unwrap();
    assert_eq!(s.key(KeyCode::Down, st, true), Handled::Yes);
    assert_eq!(
        s.selected.as_ref(),
        rows.get((first + 1).min(rows.len() - 1))
    );
    assert_eq!(s.key(KeyCode::PageUp, st, true), Handled::Yes);
    assert_eq!(s.selected.as_ref(), rows.first());
    s.selected = Some(Sel::Jingle(key.clone()));
    assert_eq!(
        s.key(KeyCode::Enter, st, true),
        Handled::Act(Action::AirNow { key: key.clone() })
    );
    assert_eq!(s.key(KeyCode::Esc, st, true), Handled::Yes);
    assert_eq!(s.focus, Focus::Timeline);
    // Log focus: ↑ scrolls back, PageDown toward the newest; Esc leaves.
    s.focus = Focus::Log;
    assert_eq!(s.key(KeyCode::PageUp, st, true), Handled::Yes);
    assert_eq!(s.key(KeyCode::Up, st, true), Handled::Yes);
    assert_eq!(s.log_scroll, 6);
    assert_eq!(s.key(KeyCode::PageDown, st, true), Handled::Yes);
    assert_eq!(s.key(KeyCode::Down, st, true), Handled::Yes);
    assert_eq!(s.log_scroll, 0);
    assert_eq!(s.key(KeyCode::Esc, st, true), Handled::Yes);
    assert_eq!(s.focus, Focus::Timeline);
    // Narrow: j opens the overlay; in it the arrows move the selection,
    // Enter airs, Esc closes it.
    assert_eq!(s.key(KeyCode::Char('j'), st, false), Handled::Yes);
    assert_eq!(s.dialog, Some(Dialog::Overlay));
    assert_eq!(s.key(KeyCode::Up, st, false), Handled::Yes);
    s.selected = Some(Sel::Jingle(key.clone()));
    assert_eq!(
        s.key(KeyCode::Enter, st, false),
        Handled::Act(Action::AirNow { key })
    );
    assert_eq!(s.key(KeyCode::Esc, st, false), Handled::Yes);
    assert_eq!(s.dialog, None);
    // Enter in the studio on a schedule row with no jingle: nothing.
    s.focus = Focus::Studio;
    s.selected = Some(Sel::Entry(99));
    assert_eq!(s.key(KeyCode::Enter, st, true), Handled::Yes);
}
