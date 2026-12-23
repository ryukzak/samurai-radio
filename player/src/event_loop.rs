//! The event loop on the real terminal: it feeds mpv's events, the
//! settings file, restart requests and the terminal's keys and mouse to
//! the [`Ui`], draws it, and runs the station's outs on the deck. The
//! terminal itself (mouse capture, signals) is [`crate::tui`].

use std::path::Path;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use ratatui::crossterm::event::{self, Event as TermEvent, KeyEventKind};

use crate::deck::{Deck, Events, PreviewResult};
use crate::form::Form;
use crate::state::SAVE_EVERY;
use crate::station::{Out, Station};
use crate::studio::Studio;
use crate::tui::{
    Input, catch_terminate, release_mouse_on_panic, set_mouse, terminated, wait_input,
};
use crate::ui::Ui;

fn save(station: &Station, deck: &Deck, state_path: Option<&Path>) {
    if let (Some(path), Some(saved)) = (state_path, station.app.snapshot(deck.music.time_pos())) {
        // Losing a resume point is not worth stopping the music for.
        let _ = crate::state::save(path, &saved);
    }
}

/// How often the player's config file is checked for outside changes.
const WATCH_EVERY: Duration = Duration::from_secs(1);

/// Runs the UI until q, starting the current episode at `start` seconds.
/// Saves the resume point to `state_path` every [`SAVE_EVERY`] and on the
/// way out. `ratatui::init` puts the terminal back on panic (the mouse is
/// released first); the terminal is also restored on every return path
/// here.
pub fn run(
    deck: &Deck,
    events: &Events,
    mut station: Station,
    form: Form,
    start: f64,
    state_path: Option<&Path>,
) -> Result<crate::restart::Exit> {
    let mut logs = vec![];
    // A failed mpv command (a dead mpv, a broken pipe) is a LOG line, not
    // the end of the TUI: the deck starts a dead mpv again once.
    let run_all = |outs: Vec<Out>, logs: &mut Vec<serde_json::Value>| -> Result<bool> {
        for out in &outs {
            match deck.run(out, logs) {
                Ok(true) => {}
                Ok(false) => return Ok(false),
                Err(e) => logs.push(serde_json::json!({
                    "event": "deck_error",
                    "message": format!("{e:#}"),
                })),
            }
        }
        Ok(true)
    };
    run_all(station.start(start, Instant::now()), &mut logs)?;
    let (preview_tx, preview_rx) = channel::<PreviewResult>();
    let mut watch = crate::config::Watch::new(&crate::config::path());
    let mut warned: std::collections::HashSet<String> = Default::default();
    let mut last_watch = Instant::now();
    let studio = Studio::default_dirs(crate::home::news_repo(&station.settings.news_repo));
    let home = crate::home::radio_home();
    // Before the terminal is taken: a signal from here on is a polite quit.
    catch_terminate();
    let mut terminal = ratatui::init();
    release_mouse_on_panic();
    let mut mouse_on = station.settings.mouse;
    set_mouse(mouse_on);
    let size = terminal.size()?;
    let mut ui = Ui::new(station, studio, form, (size.width, size.height), preview_tx);
    ui.studio.reopen_draft();
    let mut last_save = Instant::now();
    let mut restart = crate::restart::Watch::new(crate::restart::request_path(), Instant::now());
    let mut leaving: Option<crate::restart::Pending> = None;
    // A restart request waiting for the jingle on air to end (AIR-1).
    let mut held: Option<(crate::restart::Request, Instant)> = None;
    let result = (|| -> Result<crate::restart::Exit> {
        loop {
            let now = Instant::now();
            if terminated() {
                return Ok(crate::restart::Exit::Quit);
            }
            // G3: the station has a new build: save, fade out, exit 75.
            // A jingle on air finishes first (up to HOLD_FOR_JINGLE).
            if let Some(request) = restart.poll(now) {
                if ui.station.holds_restart() {
                    ui.station
                        .say("update ready: restarting after this jingle".to_string());
                }
                held = Some((request, now));
            }
            let go = held.as_ref().is_some_and(|(_, since)| {
                !ui.station.holds_restart() || now >= *since + crate::restart::HOLD_FOR_JINGLE
            });
            if let Some((request, _)) = held.take_if(|_| go) {
                save(&ui.station, deck, state_path);
                let (pending, outs) = crate::restart::begin(
                    &mut ui.station,
                    deck.music.time_pos(),
                    request,
                    &crate::restart::marker_path(),
                    now,
                );
                leaving = Some(pending);
                run_all(outs, &mut logs)?;
            }
            if leaving.as_ref().is_some_and(|p| now >= p.exit_at) {
                restart.done();
                return Ok(crate::restart::Exit::Restart);
            }
            while let Ok(event) = events.music.try_recv() {
                let outs = ui.station.music_event(&event);
                run_all(outs, &mut logs)?;
            }
            while let Ok(event) = events.segment.try_recv() {
                let outs = ui.station.segment_event(&event, Instant::now());
                run_all(outs, &mut logs)?;
            }
            while let Ok((track, result)) = preview_rx.try_recv() {
                let outs = match result {
                    Ok(path) => ui.station.preview(&track, path, false, Instant::now()),
                    Err(why) => {
                        ui.form.say_now(format!("preview failed: {why}"));
                        vec![]
                    }
                };
                run_all(outs, &mut logs)?;
            }
            if ui.own_write {
                ui.own_write = false;
                watch.ours(); // our own write
            }
            if last_watch.elapsed() >= WATCH_EVERY {
                last_watch = Instant::now();
                if watch.poll() {
                    let outs = ui.reload_config(&mut warned);
                    run_all(outs, &mut logs)?;
                }
            }
            if ui.station.settings.mouse != mouse_on {
                mouse_on = ui.station.settings.mouse;
                set_mouse(mouse_on);
            }
            ui.studio.tick(&mut ui.station, Instant::now());
            ui.retake_dangling();
            ui.breaking_after_update();
            ui.prepare_due();
            if let Some(note) = ui.studio.take_note() {
                ui.station.say(note);
            }
            run_all(ui.station.tick(Instant::now(), Utc::now()), &mut logs)?;
            run_all(ui.replay_tick(), &mut logs)?;
            // The deck's verdicts on filter changes: shown as a note.
            for log in logs.drain(..) {
                if log["event"] == "deck_error" {
                    let m = log["message"].as_str().unwrap_or("?");
                    ui.station.say(format!("mpv: {m}"));
                } else if log["event"] == "mpv_restarted" {
                    let which = log["which"].as_str().unwrap_or("an");
                    ui.station
                        .say(format!("the {which} mpv had died: started again"));
                } else if log["mpv"].as_str().is_some_and(|v| v != "success") {
                    ui.form
                        .say_now(format!("mpv refused a filter change: {}", log["mpv"]));
                }
            }
            if last_save.elapsed() >= SAVE_EVERY {
                save(&ui.station, deck, state_path);
                last_save = Instant::now();
            }
            ui.sense(&home);
            crate::nowline::take_scrolled();
            if let Err(e) = terminal.draw(|f| ui.draw(f)) {
                // A terminal that went away: leave as q does.
                if wait_input(Duration::ZERO) == Input::Gone {
                    return Ok(crate::restart::Exit::Quit);
                }
                return Err(e.into());
            }
            let wait = if ui.station.busy(now) || ui.studio.jobs.any_running() {
                RAMP_TICK
            } else if crate::nowline::take_scrolled() {
                // A headline (the jingle's, or the day view's rolling line)
                // wider than its room scrolls smoothly; else the idle tick.
                MARQUEE_TICK
            } else {
                IDLE_TICK
            };
            // The terminal is checked by hand first: crossterm would spin
            // forever on a hung-up one (tmux killed, window closed).
            if wait_input(wait) == Input::Gone || terminated() {
                return Ok(crate::restart::Exit::Quit);
            }
            // Ready, or idle with events crossterm parsed earlier: it reads
            // only bytes that are there, so this does not block.
            let ready = match event::poll(Duration::ZERO) {
                Ok(r) => r,
                Err(_) if terminated() => return Ok(crate::restart::Exit::Quit),
                Err(e) => return Err(e.into()),
            };
            if !ready {
                continue;
            }
            let outs = match event::read()? {
                TermEvent::Key(press) if press.kind == KeyEventKind::Press => {
                    ui.key(press.code, press.modifiers, deck.music.time_pos())
                }
                TermEvent::Mouse(m) if mouse_on => {
                    ui.mouse(m, deck.music.time_pos(), Instant::now())
                }
                _ => continue,
            };
            if !run_all(outs, &mut logs)? {
                return Ok(crate::restart::Exit::Quit);
            }
        }
    })();
    crate::tui::detach_if_gone();
    save(&ui.station, deck, state_path);
    // An open write / edit dialog's text survives a restart (tui-3).
    ui.studio.stash_draft(true);
    let _ = run_all(ui.station.shutdown(Instant::now()), &mut logs);
    set_mouse(false);
    ratatui::restore();
    result
}

/// Poll timeouts: fast while a volume ramp runs, else a few times a second.
const RAMP_TICK: Duration = Duration::from_millis(30);
const IDLE_TICK: Duration = Duration::from_millis(200);
/// While a marquee scrolls: it moves a column every 1/8 s.
const MARQUEE_TICK: Duration = Duration::from_millis(60);
