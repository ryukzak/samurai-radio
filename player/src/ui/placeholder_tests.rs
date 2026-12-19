//! A new jingle shows at once (the user's ask: "on adding a new jingle,
//! add it immediately as a placeholder"). For every way one is added, its
//! row is on the very next frame after the key, in the SCHEDULE at its
//! place (when it has one) and in the studio list, with its kind badge and
//! a live state: writing… (spinner, seconds), voicing…, ready; or
//! `failed: <why>`, kept with a retry key. The row keeps its place and the
//! selection through writing -> voicing -> ready (stable ids: the slot id,
//! the write's id).
//!
//! The stand-in writer and voice wait for a gate file (`go-writer`,
//! `go-voice`) so each phase can be looked at; the test plays the writer's
//! part in the day file (`radio-writer plan` writes `writing`, then
//! `voicing` with the script). The SCHEDULE fixture day (Friday 18 Dec,
//! 14:11) of `slot_tests`, the 170 x 60 screen. Silent, offline.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::slot_tests::{Rig, rig, t};
use super::*;
use crate::slots::{Hardness, Origin, Slot, SlotState};

const NEWS_1515: &str = "20261218-1515-news";

fn fake(tool: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("demo/fake-bin")
        .join(format!("radio-{tool}"))
}

/// A script that waits for `<home>/go-<tool>` (one go per run), then runs
/// the stand-in; `<home>/fail-writer` makes the writer fail. `plan` only
/// waits (the test writes the day file and the script, as the writer).
fn gated(home: &Path, tool: &str) -> PathBuf {
    let bin = home.join(format!("gated-{tool}.sh"));
    let go = home.join(format!("go-{tool}"));
    let fail = home.join(format!("fail-{tool}"));
    let script = format!(
        "#!/bin/sh\n\
         [ \"$2\" = --help ] && exec {real} \"$@\"\n\
         i=0\n\
         while [ ! -f {go} ] && [ $i -lt 1500 ]; do sleep 0.02; i=$((i+1)); done\n\
         rm -f {go}\n\
         if [ -f {fail} ]; then echo \"fake {tool}: claude is not signed in\" >&2; exit 1; fi\n\
         [ \"$1\" = plan ] && exit 0\n\
         FAKE_WRITER_SLEEP=0 FAKE_VOICE_SLEEP=0 exec {real} \"$@\"\n",
        real = fake(tool).display(),
        go = go.display(),
        fail = fail.display(),
    );
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    bin
}

fn gated_rig(name: &str) -> Rig {
    let mut r = rig(&format!("ph-{name}"));
    let writer = gated(&r.home, "writer");
    let voice = gated(&r.home, "voice");
    r.ui.studio.jobs.bins.insert("writer", writer);
    r.ui.studio.jobs.bins.insert("voice", voice);
    r.ui.studio.repo = Some(r.home.clone());
    r
}

impl Rig {
    fn go(&self, tool: &str) {
        std::fs::write(self.home.join(format!("go-{tool}")), "").unwrap();
    }

    /// One turn of the event loop: jobs, the station's slot driver, a
    /// frame.
    fn turn(&mut self) -> String {
        self.ui.studio.tick(&mut self.ui.station, Instant::now());
        if let Some(n) = self.ui.studio.take_note() {
            self.ui.station.say(n);
        }
        self.ui.station.slots_soon();
        self.ui.station.tick(Instant::now(), t(14, 11));
        self.screen(170, 60)
    }

    /// Turns until `ok` holds for the screen (at most 10 s).
    fn until(&mut self, what: &str, ok: impl Fn(&str, &Rig) -> bool) -> String {
        let t0 = Instant::now();
        loop {
            let s = self.turn();
            if ok(&s, self) {
                return s;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(10),
                "never {what}:\n{s}\n{:?}",
                self.ui.station.log_lines
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A key, then the very next frame.
    fn press(&mut self, code: KeyCode) -> String {
        self.ui.key(code, KeyModifiers::NONE, None);
        if let Some(n) = self.ui.studio.take_note() {
            self.ui.station.say(n);
        }
        self.screen(170, 60)
    }

    /// The writer's part in the day file: `f` on slot `id`.
    fn writer_sets(&self, id: &str, f: impl FnOnce(&mut Slot)) {
        let path = self.ui.station.slots.as_ref().unwrap().path.clone();
        crate::slots::store::update(
            &path,
            || unreachable!(),
            |d| {
                f(d.get_mut(id).unwrap());
                true
            },
        )
        .unwrap();
    }

    /// The writer writes the slot's script (scripts/, tmp + rename): its id.
    fn writer_writes(&self) -> String {
        let dirs = &self.ui.studio.dirs;
        let (id, _) =
            crate::jingles::write_script(dirs, "news", "Two merges and a release.", t(14, 11))
                .unwrap();
        id
    }
}

/// The line holding `needle` on the left (SCHEDULE) or right (studio)
/// half, and its row.
fn line_with(screen: &str, needle: &str) -> Option<(usize, String)> {
    screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains(needle))
        .map(|(y, l)| (y, l.to_string()))
}

fn row(screen: &str, needle: &str) -> (usize, String) {
    line_with(screen, needle).unwrap_or_else(|| panic!("no `{needle}` on screen:\n{screen}"))
}

/// The studio list's picked row (`▸ ` on the right half), and its place
/// in the JINGLES list (rows under the list's title: the armed rows above
/// it may grow).
fn studio_pick(screen: &str) -> (usize, String) {
    let title = row(screen, "JINGLES (").0;
    screen
        .lines()
        .enumerate()
        .find_map(|(y, l)| {
            let right: String = l.chars().skip(72).collect();
            (y > title && (right.contains("│ ▸ ") || right.contains("┃ ▸ ")))
                .then(|| (y - title, right))
        })
        .unwrap_or_else(|| panic!("nothing picked in the studio:\n{screen}"))
}

/// The SCHEDULE's picked row (`▸hh:mm`).
fn schedule_pick(screen: &str) -> (usize, String) {
    screen
        .lines()
        .enumerate()
        .find_map(|(y, l)| {
            let left: String = l.chars().take(72).collect();
            (left.contains("┃▸") || left.contains("│▸")).then_some((y, left))
        })
        .unwrap_or_else(|| panic!("nothing picked in the SCHEDULE:\n{screen}"))
}

/// Ends the rig's jobs and removes its home.
fn done(mut r: Rig) {
    r.ui.studio.jobs.shutdown();
    std::fs::remove_dir_all(&r.home).unwrap();
}

/// `g`, `i` and `r` (the studio's writes, no place): the row is in the
/// studio list on the very next frame, picked, NEWS / ROUTINE / RETRO,
/// "writing… 0 s"; it turns into the jingle in the same row, still picked;
/// `v` voices it in that row (voicing…, then voiced).
#[test]
fn studio_writes_show_at_once_and_turn_into_their_jingle_in_place() {
    for (key, pick, badge, what) in [
        // The stand-in writes merge news: the writer decides news or
        // breaking, so the written row may say BREAKING.
        ('g', None, "NEWS", "git-news "),
        (
            'i',
            Some("station id"),
            "ROUTINE·station id",
            "routine station id",
        ),
        ('r', Some("today"), "RETRO", "retro day "),
    ] {
        let mut r = gated_rig(&format!("studio-{key}"));
        let mut s = r.press(KeyCode::Char(key));
        if let Some(label) = pick {
            let Some(Dialog::Menu(m)) = &mut r.ui.studio.dialog else {
                panic!("no menu")
            };
            m.choice = m.items.iter().position(|(l, _)| l == label).unwrap();
            s = r.press(KeyCode::Enter);
        }
        let (y, line) = studio_pick(&s);
        println!("  {key} next frame: {}", line.trim_end());
        assert!(line.contains(badge) && line.contains(what), "{line}");
        assert!(line.contains("writing… 0 s"), "{line}");
        let id = r.ui.studio.pending[0].id;
        assert_eq!(r.ui.studio.selected, Some(Sel::Pending(id)));
        // Writing: the seconds count, the row stays.
        std::thread::sleep(Duration::from_millis(1100));
        let s = r.turn();
        assert!(studio_pick(&s).1.contains("writing… 1 s"), "{s}");
        r.go("writer");
        let s = r.until("written", |_, r| r.ui.studio.pending.is_empty());
        let (y2, line) = studio_pick(&s);
        println!("  {key} written:    {}", line.trim_end());
        assert_eq!(y2, y, "the same row");
        assert!(
            (line.contains(badge) || key == 'g' && line.contains("BREAKING"))
                && line.contains("text only"),
            "{line}"
        );
        let Some(Sel::Jingle(key_)) = r.ui.studio.selected.clone() else {
            panic!("{:?}", r.ui.studio.selected)
        };
        // v voices it, in its row.
        r.ui.studio.focus = Focus::Studio;
        let s = r.press(KeyCode::Char('v'));
        let (y3, line) = studio_pick(&s);
        println!("  {key} voicing:    {}", line.trim_end());
        assert_eq!(y3, y);
        assert!(line.contains("voicing"), "{line}");
        r.go("voice");
        let s = r.until("voiced", |_, r| {
            r.ui.studio.find(&key_).is_some_and(|j| j.voiced())
        });
        let (y4, line) = studio_pick(&s);
        println!("  {key} voiced:     {}", line.trim_end());
        assert_eq!(y4, y);
        assert!(line.contains("voiced"), "{line}");
        assert_eq!(r.ui.studio.selected, Some(Sel::Jingle(key_)));
        done(r);
    }
}

/// F on an empty slot: the very next frame says "writing… 0 s" in its
/// SCHEDULE row (the writer has not touched the day file yet) and in the
/// studio list ("fill · slot 15:15"); then voicing… (the writer's
/// `voicing` + the studio's voice), then ready, in the same row, still
/// picked.
#[test]
fn f_fill_shows_writing_at_once_then_voicing_then_ready_in_place() {
    let mut r = gated_rig("fill");
    r.ui.studio.slot_pick = Some(NEWS_1515.into());
    let before = r.screen(170, 60);
    let (y, line) = schedule_pick(&before);
    assert!(line.contains("15:15 · NEWS empty"), "{line}");
    let s = r.press(KeyCode::Char('F'));
    let (y1, line) = schedule_pick(&s);
    println!("  F next frame: {}", line.trim_end());
    assert_eq!(y1, y);
    assert!(line.contains("15:15 ◐ NEWS writing… ⠋ 0 s"), "{line}");
    let (_, studio) = row(&s, "fill · slot 15:15");
    println!("  studio list:  {}", studio.trim_end());
    assert!(studio.contains("NEWS") && studio.contains("writing… 0 s"));
    // The writer: planned, writing (its own words), then the script.
    r.writer_sets(NEWS_1515, |s| {
        s.state = SlotState::Writing;
        s.headline = Some("two merges, one release".into());
        s.updated_at = Some(t(14, 11));
    });
    let s = r.turn();
    let (y2, line) = schedule_pick(&s);
    assert_eq!(y2, y);
    assert!(
        line.contains("◐ NEWS writing… ⠋ 0 s · two merges, one release"),
        "{line}"
    );
    let script = r.writer_writes();
    r.writer_sets(NEWS_1515, |s| {
        s.state = SlotState::Voicing;
        s.script_id = Some(script.clone());
    });
    r.go("writer");
    let s = r.until("voicing", |s, r| {
        r.ui.studio.pending.is_empty() && schedule_pick(s).1.contains("voicing…")
    });
    let (y3, line) = schedule_pick(&s);
    println!("  voicing:      {}", line.trim_end());
    assert_eq!(y3, y);
    assert!(
        r.ui.studio.pending.is_empty(),
        "the placeholder became the jingle"
    );
    assert!(
        line_with(&s, "fill · slot 15:15").is_none(),
        "no placeholder left"
    );
    r.go("voice");
    let s = r.until("ready", |s, _| schedule_pick(s).1.contains("● NEWS ready"));
    let (y4, line) = schedule_pick(&s);
    println!("  ready:        {}", line.trim_end());
    assert_eq!(y4, y);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(NEWS_1515));
    assert_eq!(r.slot(NEWS_1515).state, SlotState::Ready);
    done(r);
}

/// A writer that fails: the row says `failed: <why> · F retries` (red, it
/// stays), the studio list too (`R retries`); F writes it again in the same
/// row, with the same id.
#[test]
fn a_failed_fill_keeps_its_row_with_the_reason_and_f_retries_it() {
    let mut r = gated_rig("fail");
    std::fs::write(r.home.join("fail-writer"), "").unwrap();
    r.ui.studio.slot_pick = Some(NEWS_1515.into());
    r.press(KeyCode::Char('F'));
    let id = r.ui.studio.pending[0].id;
    r.go("writer");
    let s = r.until("failed", |_, r| {
        r.ui.studio.pending.iter().any(|p| p.failed.is_some())
    });
    let (_, line) = schedule_pick(&s);
    println!("  failed:  {}", line.trim_end());
    assert!(
        line.contains("15:15 ✗ NEWS failed: fake writer: claude is not signed in"),
        "{line}"
    );
    // The picked row's second line: the retry key.
    let (_, how) = row(&s, "F writes it again");
    println!(
        "           {}",
        how.chars().take(72).collect::<String>().trim_end()
    );
    let (_, studio) = row(&s, "fill · slot 15:15");
    println!("  studio:  {}", studio.trim_end());
    assert!(
        studio.contains("failed: fake writer: claude is not"),
        "{studio}"
    );
    // Still there a while later.
    std::thread::sleep(Duration::from_millis(300));
    let s = r.turn();
    assert!(schedule_pick(&s).1.contains("failed:"));
    // F again: writing, the same row and id.
    std::fs::remove_file(r.home.join("fail-writer")).unwrap();
    let s = r.press(KeyCode::Char('F'));
    let (_, line) = schedule_pick(&s);
    println!("  F again: {}", line.trim_end());
    assert!(line.contains("writing… ⠋ 0 s"), "{line}");
    assert_eq!(r.ui.studio.pending.len(), 1);
    assert_eq!(r.ui.studio.pending[0].id, id, "the same placeholder");
    r.go("writer");
    r.until("done", |_, r| r.ui.studio.pending.is_empty());
    done(r);
}

/// `a` in the SCHEDULE (no jingle picked in the studio): a user slot 5 min
/// after the picked one, writing at once, picked; Enter on an empty slot
/// and a double-click on one: writing at once too.
#[test]
fn a_enter_and_double_click_fill_at_once() {
    let mut r = gated_rig("add");
    r.ui.studio.slot_pick = Some("20261218-1415-news".into());
    let s = r.press(KeyCode::Char('a'));
    let (_, line) = schedule_pick(&s);
    println!("  a next frame:      {}", line.trim_end());
    assert!(line.contains("14:20 ◐ NEWS user writing… ⠋ 0 s"), "{line}");
    let user = r.ui.studio.slot_pick.clone().unwrap();
    assert_eq!(r.slot(&user).origin, Origin::User);
    assert!(row(&s, "fill · slot 14:20").1.contains("writing… 0 s"));
    r.go("writer");
    r.until("done", |_, r| !r.ui.studio.jobs.any_running());
    // Enter on an empty slot: it airs now, so it moves to now, written at
    // once (and airs when ready); the slot id and the pick stay.
    r.ui.studio.slot_pick = Some(NEWS_1515.into());
    let s = r.press(KeyCode::Enter);
    let (_, line) = schedule_pick(&s);
    println!("  Enter next frame:  {}", line.trim_end());
    assert!(line.contains("14:11 ◐ NEWS writing… ⠋ 0 s"), "{line}");
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(NEWS_1515));
    r.go("writer");
    r.until("done", |_, r| !r.ui.studio.jobs.any_running());
    // A double-click on an empty slot.
    let id = "20261218-1600-routine-time_check".to_string();
    r.click(&Target::SlotRow(id.clone()), true);
    let s = r.screen(170, 60);
    let (_, line) = schedule_pick(&s);
    println!("  double-click:      {}", line.trim_end());
    assert!(
        line.contains("14:11 ◐ ROUTINE·time_check writing… ⠋ 0 s"),
        "{line}"
    );
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(id.as_str()));
    let (_, studio) = row(&s, "fill · slot 14:11");
    assert!(studio.contains("ROUTINE·time check"), "{studio}");
    r.go("writer");
    r.until("done", |_, r| !r.ui.studio.jobs.any_running());
    done(r);
}

/// "Add a jingle here" (the studio's `a`, a kind from the menu): its user
/// slot is in the SCHEDULE on the very next frame (writing…, picked) and
/// its row in the studio list (picked); written, the slot gets the script
/// (voicing…), then it is ready; the slot id and the rows stay.
#[test]
fn add_at_a_place_makes_its_slot_at_once_and_fills_it_in_place() {
    let mut r = gated_rig("add-at");
    r.ui.studio.focus = Focus::Studio;
    r.press(KeyCode::Char('a'));
    let Some(Dialog::Menu(m)) = &mut r.ui.studio.dialog else {
        panic!("no menu: {:?}", r.ui.studio.dialog)
    };
    m.choice = m
        .items
        .iter()
        .position(|(l, _)| l == "routine: closing")
        .unwrap();
    let s = r.press(KeyCode::Enter);
    let slot = r.ui.studio.slot_pick.clone().expect("a slot made");
    assert_eq!(
        (
            r.slot(&slot).origin,
            r.slot(&slot).state,
            r.slot(&slot).locked
        ),
        (Origin::User, SlotState::Empty, true)
    );
    let (ys, line) = schedule_pick(&s);
    println!("  next frame SCHEDULE: {}", line.trim_end());
    assert!(
        line.contains("◐ ROUTINE·closing user writing… ⠋ 0 s"),
        "{line}"
    );
    let (y, studio) = studio_pick(&s);
    println!("  next frame studio:   {}", studio.trim_end());
    assert!(studio.contains("routine closing · after this track"));
    r.go("writer");
    let s = r.until("voicing", |s, r| {
        r.ui.studio.pending.is_empty() && schedule_pick(s).1.contains("voicing…")
    });
    let (ys2, line) = schedule_pick(&s);
    println!("  voicing:             {}", line.trim_end());
    assert_eq!(ys2, ys);
    assert_eq!(r.slot(&slot).state, SlotState::Voicing);
    let (y2, studio) = studio_pick(&s);
    assert_eq!(y2, y, "the jingle took the placeholder's row");
    assert!(studio.contains("closing"), "{studio}");
    r.go("voice");
    let s = r.until("ready", |s, _| {
        schedule_pick(s).1.contains("● ROUTINE·closing user ready")
    });
    println!("  ready:               {}", schedule_pick(&s).1.trim_end());
    assert_eq!(schedule_pick(&s).0, ys);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(slot.as_str()));
    done(r);
}

/// Merge news the station asked for: "merge news" writing… right under
/// now in the SCHEDULE and in the studio list, as soon as the station
/// sees the request.
#[test]
fn merge_news_shows_writing_under_now() {
    let mut r = gated_rig("merge");
    let asked = chrono::Utc::now() - chrono::TimeDelta::seconds(3);
    std::fs::write(
        r.ui.studio.dirs.state.join("station.json"),
        serde_json::json!({"v": 1, "news_since": "abc1234",
            "last_start": crate::slots::utc_secs::text(&asked)})
        .to_string(),
    )
    .unwrap();
    r.ui.station.asap.started = Some(asked);
    let s = r.turn();
    let (y, line) = row(&s, "HARD merge writing…");
    let (now_y, _) = row(&s, "── now 14:11");
    println!("  SCHEDULE: {}", line.chars().take(72).collect::<String>());
    assert_eq!(y, now_y + 1, "right under now");
    let (_, studio) = row(&s, "merge news");
    println!(
        "  studio:   {}",
        studio.chars().skip(72).collect::<String>()
    );
    assert!(studio.contains("NEWS") && studio.contains("writing…"));
    done(r);
}

/// A calendar reminder the writer adds (a one-off hard slot): its row is
/// in the SCHEDULE at its time as soon as the day file has it, writing…
/// with the seconds since the writer started, and in the studio list.
#[test]
fn a_reminder_the_writer_adds_shows_writing_at_its_time() {
    let mut r = gated_rig("reminder");
    let path = r.ui.station.slots.as_ref().unwrap().path.clone();
    crate::slots::store::update(
        &path,
        || unreachable!(),
        |d| {
            let mut s = Slot::new(
                "20261218-1450-reminder-feedbeef".into(),
                t(14, 50),
                "routine",
                Hardness::Hard,
                Origin::Reminder,
            );
            s.routine = Some("reminder".into());
            s.state = SlotState::Writing;
            s.headline = Some("Retro at 15:00, Osaka room".into());
            s.updated_at = Some(t(14, 11) - chrono::TimeDelta::seconds(4));
            d.slots.push(s);
            d.sort();
            true
        },
    )
    .unwrap();
    let s = r.turn();
    let (_, line) = row(&s, "14:50 ◐ ROUTINE·reminder HARD reminder writing…");
    println!("  SCHEDULE: {}", line.chars().take(72).collect::<String>());
    assert!(line.contains("writing… ⠋ 4 s · Retro at 15"), "{line}");
    let (_, studio) = row(&s, "slot 14:50 · Retro at 15:00, Osaka room");
    println!(
        "  studio:   {}",
        studio.chars().skip(72).collect::<String>()
    );
    assert!(studio.contains("ROUTINE") && studio.contains("writing… 4 s"));
    done(r);
}

/// x on a placeholder in the studio list asks, then drops it (and the
/// empty user slot made for it); R on a failed one writes it again.
#[test]
fn x_drops_a_placeholder_and_r_retries_a_failed_one() {
    let mut r = gated_rig("drop");
    std::fs::write(r.home.join("fail-writer"), "").unwrap();
    r.press(KeyCode::Char('g'));
    r.go("writer");
    let s = r.until("failed", |_, r| {
        r.ui.studio.pending.iter().any(|p| p.failed.is_some())
    });
    let (y, line) = studio_pick(&s);
    println!("  failed:  {}", line.trim_end());
    assert!(
        line.contains("failed: fake writer: claude is not signed in · R retries"),
        "{line}"
    );
    std::fs::remove_file(r.home.join("fail-writer")).unwrap();
    r.ui.studio.focus = Focus::Studio;
    let s = r.press(KeyCode::Char('R'));
    let (y2, line) = studio_pick(&s);
    println!("  R:       {}", line.trim_end());
    assert_eq!(y2, y);
    assert!(line.contains("writing… 0 s"), "{line}");
    // x twice drops it.
    r.press(KeyCode::Char('x'));
    assert_eq!(r.ui.studio.pending.len(), 1, "the first x asks");
    let s = r.press(KeyCode::Char('x'));
    assert!(r.ui.studio.pending.is_empty());
    assert!(line_with(&s, "NEWS                git-news ").is_none());
    r.go("writer");
    done(r);
}

/// Writing by hand (`w`; "write my own…" at a place): no writer to wait
/// for, so the row is the jingle itself on the very next frame after
/// ctrl+s, picked; at a place its user slot is in the SCHEDULE on that
/// frame too (voicing…), then ready, the slot and its row the same.
#[test]
fn written_by_hand_shows_at_once_and_at_a_place_its_slot_too() {
    let mut r = gated_rig("hand");
    let save = |r: &mut Rig| {
        for c in "Good evening, Samurai listeners.".chars() {
            r.ui.key(KeyCode::Char(c), KeyModifiers::NONE, None);
        }
        r.ui.key(KeyCode::Char('s'), KeyModifiers::CONTROL, None);
        r.screen(170, 60)
    };
    // w: the jingle row, picked, text only (the voice worker voices it).
    r.ui.studio.focus = Focus::Studio;
    r.press(KeyCode::Char('w'));
    let s = save(&mut r);
    let (_, line) = studio_pick(&s);
    println!("  w next frame:        {}", line.trim_end());
    assert!(
        line.contains("written by hand") && line.contains("text only"),
        "{line}"
    );
    // At a place: "write my own…" in the add menu.
    r.press(KeyCode::Char('a'));
    let Some(Dialog::Menu(m)) = &mut r.ui.studio.dialog else {
        panic!("no menu")
    };
    m.choice = m
        .items
        .iter()
        .position(|(l, _)| l == "write my own…")
        .unwrap();
    r.press(KeyCode::Enter);
    let s = save(&mut r);
    let slot = r.ui.studio.slot_pick.clone().expect("a slot made");
    let (ys, line) = schedule_pick(&s);
    println!("  next frame SCHEDULE: {}", line.trim_end());
    assert!(line.contains("user voicing…"), "{line}");
    assert!(line.contains("written by hand"), "{line}");
    let (y, studio) = studio_pick(&s);
    println!("  next frame studio:   {}", studio.trim_end());
    assert!(studio.contains("voicing"), "{studio}");
    r.go("voice");
    let s = r.until("ready", |s, _| schedule_pick(s).1.contains("user ready"));
    println!("  ready:               {}", schedule_pick(&s).1.trim_end());
    assert_eq!(schedule_pick(&s).0, ys);
    assert_eq!(studio_pick(&s).0, y);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(slot.as_str()));
    assert_eq!(r.slot(&slot).state, SlotState::Ready);
    done(r);
}

/// R (write it again): in the SCHEDULE a ready slot says writing… on the
/// next frame (its old voice stays ready until the new one is voiced); in
/// the studio list a written jingle says writing in its own row.
#[test]
fn regenerate_shows_writing_at_once_in_place() {
    let mut r = gated_rig("regen");
    let ready = "20261218-1415-news";
    r.ui.studio.slot_pick = Some(ready.into());
    let before = schedule_pick(&r.screen(170, 60));
    assert!(before.1.contains("14:15 ● NEWS ready"), "{}", before.1);
    let s = r.press(KeyCode::Char('R'));
    let (y, line) = schedule_pick(&s);
    println!("  SCHEDULE R: {}", line.trim_end());
    assert_eq!(y, before.0);
    assert!(
        line.contains("14:15 ◐ NEWS writing… ⠋ 0 s · codegen 0.9"),
        "{line}"
    );
    assert!(
        row(&s, "write again · slot 14:15")
            .1
            .contains("writing… 0 s")
    );
    r.go("writer");
    r.until("done", |_, r| !r.ui.studio.jobs.any_running());
    // The studio: a written jingle, R.
    r.press(KeyCode::Char('g'));
    r.go("writer");
    r.until("written", |_, r| r.ui.studio.pending.is_empty());
    r.ui.studio.focus = Focus::Studio;
    let (y, _) = studio_pick(&r.screen(170, 60));
    let s = r.press(KeyCode::Char('R'));
    let (y2, line) = studio_pick(&s);
    println!("  studio R:   {}", line.trim_end());
    assert_eq!(y2, y);
    assert!(line.contains("writing 0 s"), "{line}");
    r.go("writer");
    r.until("done", |_, r| !r.ui.studio.jobs.any_running());
    done(r);
}
