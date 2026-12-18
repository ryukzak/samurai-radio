//! PFX "Radio break-in" through real mpvs, silent (`--ao null`) and
//! offline: the station drives the music, segment and static mpvs; every
//! command it sends is recorded with its time from the start of the
//! break, then checked (static on and rising under the music, the duck
//! after it, the jingle loaded at the voice time, the tail, the music all
//! the way back, the static stopped). Run with `--nocapture` to see the
//! transcripts.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::{Value, json};

use radio_player::app::{App, Command, Key};
use radio_player::deck::{Deck, Events};
use radio_player::feed::Episode;
use radio_player::mpv::{Options, find_mpv};
use radio_player::player_settings::{AirMode, PlayerSettings};
use radio_player::schedule::When;
use radio_player::station::{Air, Out, Spool, Station};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/segments")
        .canonicalize()
        .unwrap()
}

fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("radio-player-pfx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("segments/library")).unwrap();
    dir
}

fn episode(number: u32, url: &str) -> Episode {
    Episode {
        number,
        title: format!("Fixture {number}"),
        url: url.into(),
        length_bytes: 0,
        duration_seconds: Some(3),
    }
}

/// One recorded command, `t` seconds after the break began.
struct Seen {
    t: f64,
    out: Out,
}

struct Rig {
    deck: Deck,
    events: Events,
    station: Station,
    logs: Vec<Value>,
    seen: Vec<Seen>,
    zero: Instant,
    home: PathBuf,
}

impl Rig {
    fn new(name: &str, episodes: Vec<Episode>, settings: PlayerSettings) -> Self {
        let home = home(name);
        let options = Options {
            mpv: find_mpv().expect("mpv is installed"),
            ao: Some("null".into()),
        };
        let (deck, events) = Deck::start(&options).unwrap();
        let spool = Spool {
            segments: home.join("segments"),
            aired: home.join("aired"),
        };
        let station = Station::new(
            App::new(episodes, 0, String::new(), 100),
            settings,
            spool,
            Instant::now(),
        );
        Self {
            deck,
            events,
            station,
            logs: vec![],
            seen: vec![],
            zero: Instant::now(),
            home,
        }
    }

    fn t(&self) -> f64 {
        Instant::now()
            .saturating_duration_since(self.zero)
            .as_secs_f64()
    }

    fn carry(&mut self, outs: Vec<Out>) {
        for o in outs {
            self.deck.run(&o, &mut self.logs).unwrap();
            self.seen.push(Seen {
                t: self.t(),
                out: o,
            });
        }
    }

    /// Ticks (every 20 ms) and feeds mpv's events to the station until
    /// `done` or `limit` seconds.
    fn run_until(&mut self, limit: f64, mut done: impl FnMut(&Rig) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs_f64(limit);
        while Instant::now() < deadline {
            let outs = self.station.tick(Instant::now(), Utc::now());
            self.carry(outs);
            while let Ok(e) = self.events.segment.try_recv() {
                let outs = self.station.segment_event(&e, Instant::now());
                self.carry(outs);
            }
            while let Ok(e) = self.events.music.try_recv() {
                let outs = self.station.music_event(&e);
                self.carry(outs);
            }
            if done(self) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn start_music(&mut self) {
        let outs = self.station.start(0., Instant::now());
        self.carry(outs);
        let playing = self.run_until(10., |r| r.station.app.loaded());
        assert!(playing, "the music started");
    }

    fn first(&self, f: impl Fn(&Out) -> bool) -> Option<f64> {
        self.seen.iter().find(|s| f(&s.out)).map(|s| s.t)
    }

    fn values(&self, f: impl Fn(&Out) -> Option<f64>) -> Vec<(f64, f64)> {
        self.seen
            .iter()
            .filter_map(|s| f(&s.out).map(|v| (s.t, v)))
            .collect()
    }

    fn log_events(&self) -> Vec<String> {
        self.seen
            .iter()
            .filter_map(|s| match &s.out {
                Out::Log(v) => v["event"].as_str().map(str::to_string),
                _ => None,
            })
            .collect()
    }

    /// The transcript: every command but the small volume steps.
    fn print(&self, title: &str) {
        println!("--- {title} (t = seconds since the break began)");
        let mut last_music = None;
        let mut last_static = None;
        for s in &self.seen {
            let text = match &s.out {
                Out::MusicVolume(v) => {
                    let show = last_music.is_none_or(|l: f64| (l - v).abs() >= 10. || *v == 100.);
                    if !show {
                        continue;
                    }
                    last_music = Some(*v);
                    format!("music volume {v:.2}")
                }
                Out::StaticVolume(v) => {
                    let show = last_static.is_none_or(|l: f64| (l - v).abs() >= 10. || *v == 0.);
                    if !show {
                        continue;
                    }
                    last_static = Some(*v);
                    format!("static volume {v:.2}")
                }
                Out::StaticSweep(v) => {
                    if (0.01..0.99).contains(v) && (v * 10.).fract() > 0.1 {
                        continue;
                    }
                    format!("whistle {v}")
                }
                Out::StaticStart => "static start (lavfi bed, volume 0)".into(),
                Out::StaticStop => "static stop".into(),
                Out::SegmentPlay { path, .. } => format!(
                    "segment loadfile {}",
                    path.file_name().unwrap().to_string_lossy()
                ),
                Out::Music(Command::Play { url, .. }) => format!(
                    "music loadfile {}",
                    Path::new(url).file_name().unwrap().to_string_lossy()
                ),
                Out::Music(c) => format!("music {c:?}"),
                Out::Log(v) => {
                    let mut v = v.clone();
                    v.as_object_mut().unwrap().retain(|k, _| {
                        [
                            "event",
                            "style",
                            "id",
                            "voice_in",
                            "seconds",
                            "volume",
                            "direction",
                            "on",
                        ]
                        .contains(&k.as_str())
                    });
                    format!("log {v}")
                }
                other => format!("{other:?}"),
            };
            println!("{:>7.3}  {text}", s.t);
        }
        for l in &self.logs {
            println!("         mpv {l}");
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn music_volume(o: &Out) -> Option<f64> {
    match o {
        Out::MusicVolume(v) => Some(*v),
        _ => None,
    }
}

fn static_volume(o: &Out) -> Option<f64> {
    match o {
        Out::StaticVolume(v) => Some(*v),
        _ => None,
    }
}

#[test]
fn a_full_break_in_over_the_music() {
    let mut settings = PlayerSettings::default();
    settings.transition.tuning_sweep = true;
    let tone = "av://lavfi:sine=frequency=220:sample_rate=44100";
    let mut r = Rig::new("full", vec![episode(1, tone)], settings);
    r.start_music();
    r.seen.clear();
    r.zero = Instant::now();
    let outs = r.station.preview(
        "voice",
        fixtures().join("fx-003-station-id.m4a"),
        false,
        Instant::now(),
    );
    r.carry(outs);
    // Mid-cross: what the static mpv itself says.
    r.run_until(1.6, |_| false);
    let af = r.deck.noise_property("af").unwrap();
    let probe = json!({
        "volume": r.deck.noise_property("volume").unwrap(),
        "path": r.deck.noise_property("path").unwrap(),
        "af_label": af[0]["label"],
    });
    let finished = r.run_until(20., |r| {
        matches!(r.station.air, Air::Idle) && r.seen.iter().any(|s| s.out == Out::StaticStop)
    });
    r.print("a full break-in over the music (preview of fx-003, tuning whistle on)");
    println!("static mpv at t=1.6: {probe}");
    assert!(finished, "the break ended and the static stopped");

    // 1. The static starts silent, then rises; the music stays up.
    assert!(matches!(r.seen[0].out, Out::StaticStart));
    assert_eq!(probe["af_label"], "radio", "mpv took the whistle filter");
    let voice_at = r
        .first(|o| matches!(o, Out::SegmentPlay { .. }))
        .expect("the jingle played");
    let rise: Vec<f64> = r
        .values(static_volume)
        .into_iter()
        .filter(|(t, _)| *t <= 1.2)
        .map(|(_, v)| v)
        .collect();
    assert!(rise.len() > 5, "{rise:?}");
    assert!(rise.windows(2).all(|w| w[1] >= w[0]), "rises: {rise:?}");
    assert!(
        r.values(music_volume)
            .iter()
            .filter(|(t, _)| *t < 1.15)
            .all(|(_, v)| *v == 100.),
        "the music stays up under the rising static"
    );
    // 2. The cross: the music goes down to 15 % (53.13) by the voice.
    let cross: Vec<f64> = r
        .values(music_volume)
        .into_iter()
        .filter(|(t, _)| *t > 1.2 && *t <= voice_at + 0.05)
        .map(|(_, v)| v)
        .collect();
    assert!(cross.windows(2).all(|w| w[1] <= w[0]), "ducks: {cross:?}");
    assert!((cross.last().unwrap() - 53.13).abs() < 0.3, "{cross:?}");
    // 3. The voice at 2.0 s (static in 1.2 + cross 0.8).
    assert!(
        (1.95..2.25).contains(&voice_at),
        "the jingle loaded at {voice_at}"
    );
    assert!(
        probe["volume"].as_f64().unwrap() > 70.,
        "the static mpv is loud mid-cross: {probe}"
    );
    assert!(
        probe["path"]
            .as_str()
            .unwrap()
            .starts_with("av://lavfi:anoisesrc")
    );
    // 4. Out: the whistle swept and ended; the music all the way back.
    let sweeps: Vec<f64> = r
        .seen
        .iter()
        .filter_map(|s| match s.out {
            Out::StaticSweep(v) => Some(v),
            _ => None,
        })
        .collect();
    assert!(sweeps.iter().any(|v| *v > 0.95), "{sweeps:?}");
    assert_eq!(sweeps.last(), Some(&0.));
    assert_eq!(r.values(music_volume).last().unwrap().1, 100.);
    assert_eq!(r.values(static_volume).last().unwrap().1, 0.);
    assert_eq!(r.deck.music.get_property("volume").unwrap(), json!(100.0));
    assert_eq!(r.deck.noise_property("idle-active").unwrap(), json!(true));
    let events = r.log_events();
    for e in ["duck", "on_air", "preview_done", "unduck", "music_back"] {
        assert!(events.contains(&e.to_string()), "{e}: {events:?}");
    }
    assert!(!r.home.join("aired").exists(), "a preview writes no aired/");
}

#[test]
fn a_pause_mid_break_leaves_no_static_and_the_music_comes_back() {
    let tone = "av://lavfi:sine=frequency=220:sample_rate=44100";
    let mut r = Rig::new("pause", vec![episode(1, tone)], PlayerSettings::default());
    r.start_music();
    r.seen.clear();
    r.zero = Instant::now();
    let outs = r.station.preview(
        "voice",
        fixtures().join("fx-003-station-id.m4a"),
        false,
        Instant::now(),
    );
    r.carry(outs);
    r.run_until(1.5, |_| false);
    let outs = r.station.key(Key::PlayPause, None, 1, Instant::now());
    r.carry(outs);
    let paused = r.run_until(5., |r| r.station.app.paused);
    assert!(paused);
    r.run_until(1., |_| false);
    let outs = r.station.key(Key::PlayPause, None, 1, Instant::now());
    r.carry(outs);
    let back = r.run_until(5., |r| {
        !r.station.app.paused && !r.station.busy(Instant::now())
    });
    r.print("space in the middle of the cross, then space again");
    assert!(back);
    assert!(
        !r.seen
            .iter()
            .any(|s| matches!(s.out, Out::SegmentPlay { .. })),
        "the jingle waits"
    );
    assert!(r.seen.iter().any(|s| s.out == Out::StaticStop));
    assert_eq!(r.values(music_volume).last().unwrap().1, 100.);
    assert_eq!(r.deck.music.get_property("volume").unwrap(), json!(100.0));
}

#[test]
fn between_episodes_static_voice_static_then_the_next_episode() {
    let settings = PlayerSettings {
        air_mode: AirMode::Manual,
        ..PlayerSettings::default()
    };
    let short = fixtures().join("fx-004-expired.m4a"); // 2 s "episode"
    let url = short.display().to_string();
    let mut r = Rig::new(
        "between",
        vec![episode(2, &url), episode(1, &url)],
        settings,
    );
    let lib = r.home.join("segments/library");
    for ext in ["segment.json", "m4a"] {
        std::fs::copy(
            fixtures().join(format!("fx-003-station-id.{ext}")),
            lib.join(format!("fx-003-station-id.{ext}")),
        )
        .unwrap();
    }
    r.station.schedule.add(
        "lib:fx-003-station-id",
        "station id",
        "station_id",
        When::AfterTrack,
        "after this track",
        Utc::now(),
    );
    r.start_music();
    let ended = r.run_until(10., |r| r.station.between_tracks());
    assert!(ended, "the episode ended into the break");
    r.seen.clear();
    r.zero = Instant::now();
    let done = r.run_until(20., |r| r.seen.iter().any(|s| s.out == Out::StaticStop));
    r.print("after this track: static in, voice, static tail, next episode");
    assert!(done);
    let start = r.first(|o| *o == Out::StaticStart).unwrap();
    let voice = r.first(|o| matches!(o, Out::SegmentPlay { .. })).unwrap();
    let next = r
        .first(|o| matches!(o, Out::Music(Command::Play { .. })))
        .unwrap();
    assert!(
        (1.1..1.45).contains(&(voice - start)),
        "voice 1.2 s after the static started (no cross): {start} {voice}"
    );
    let voice_end = r
        .first(|o| matches!(o, Out::Log(v) if v["event"] == "unduck"))
        .unwrap();
    assert!(voice_end > voice + 2.);
    assert!(
        next >= voice_end + 0.6 - 0.05,
        "the next episode after the 0.6 s tail: {voice_end} {next}"
    );
    assert!(
        r.values(music_volume).iter().all(|(_, v)| *v == 100.),
        "nothing ducked between episodes"
    );
    let stop = r.first(|o| *o == Out::StaticStop).unwrap();
    assert!(stop > next, "the static fades under the next episode");
    assert!(r.home.join("aired/fx-003-station-id.aired.json").exists());
}
