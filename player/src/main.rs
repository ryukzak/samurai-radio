//! radio-player: Samurai Radio's terminal player.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use serde_json::json;

use radio_player::app::App;
use radio_player::deck::Deck;
use radio_player::event_loop;
use radio_player::feed::{self, Catalog};
use radio_player::form::Form;
use radio_player::headless::{self, Plan};
use radio_player::mpv::{self, Options};
use radio_player::player_settings::PlayerSettings;
use radio_player::restart::{self, Exit, Marker};
use radio_player::schedule::{self, Schedule};
use radio_player::state::{self, Saved};
use radio_player::station::{Spool, Station};

/// Exit code when another player already holds this RADIO_HOME (AIR-3).
const LOCKED_EXIT: u8 = 3;

const USAGE: &str = "\
radio-player — Samurai Radio (plays music for programming through mpv)

USAGE:
    radio-player settings --schema     print the player's settings descriptor
    radio-player render-break [--out WAV] [--jingle AUDIO] [--music AUDIO] [--seconds N]
                 [--break-at S] [--sweep] [--between]
                                       render one radio break-in to a WAV (PFX demo; needs ffmpeg)
    radio-player [--episode N] [--start-at S] [--fresh] [--url URL] [--ao NAME]
    radio-player --headless [--seconds N] [--seek-test | --air-test | --studio-test] [--resume]
                 [--episode N] [--start-at S] [--url URL] [--ao NAME]

OPTIONS:
    --episode N    play episode N instead of resuming (or the newest)
    --start-at S   start S seconds into the episode
    --fresh        ignore the saved resume point: start the newest episode
                   (the saved volume is kept)
    --url URL      play this URL or file instead of an episode
    --ao NAME      mpv audio output; `null` is silent (headless default: null)
    --mpv PATH     the mpv to run (default: $RADIO_MPV, PATH, Homebrew)
    --headless     no UI: print JSON lines of events; exit 0 only if the
                   position advanced
    --seconds N    how long headless mode plays (default 10; 60 with --seek-test)
    --seek-test    headless: after 1 s, seek +30 s then -30 s and print where
                   each landed; exit 0 only if both are within 2 s of target
    --resume       headless: resume from and save to the state file, like the
                   TUI (by default headless leaves it alone)
    --air-test     headless: set the min gap to 0 through the settings form
                   (writes [player] in config.toml), air what is ready in
                   segments/, move radio-effect sliders during an
                   am_1930s segment, then check the pause fade out and in;
                   exit 0 only if all of it worked (default 120 s at most)
    --studio-test  headless: the jingle studio end to end:
                   git news, voice, write, edit, air now, schedule in 1 s
                   and after this track, delete; uses the radio-writer /
                   radio-voice it finds; exit 0 only if every check passed

";

/// The part of --help after the KEYS list.
const USAGE_TAIL: &str = "\
MOUSE: click a pane to focus it; the wheel scrolls the timeline, studio,
      playlist, log and settings. Timeline: click picks a row (the studio
      shows its text), double-click plays it now (an episode: plays it; a
      jingle: airs it), right-click opens a menu (play now, voice, edit,
      reschedule, remove). Studio: click selects, double-click airs, the
      [g news] .. [x delete] buttons. NOW: click or drag the bar to seek
      (the jingle's own while one airs; to the end skips it); header and
      NOW: ▶/⏸ toggles, the vol ▕█████░░░░░▏ slider: click or drag sets
      it, the wheel steps it. Settings: tabs, sliders (click or drag),
      toggles, [Preview].
      Dialogs: fields and buttons; a click outside cancels. Every key in
      the bottom bar is clickable. Settings > Screen > Mouse turns it off.
ENV:  RADIO_HOME (default ~/.samurai-radio): the feed cache is cache/mfp.json,
      the resume point state/player.json, settings config.toml (one table per track);
      segments/ is aired, aired/ written.
      The schedule is kept in state/player-schedule.json; tool output goes
      to logs/<tool>.log.
      RADIO_WRITER_BIN, RADIO_VOICE_BIN: the other tracks' binaries (else
      radio-writer / radio-voice on PATH, else <git top level>/<track>/
      target/release/radio-<track>) for the studio and the settings tabs.
";

/// --help: the options, the day view's keys (the same list as its `?`
/// panel), then the mouse and the environment.
fn usage() -> String {
    format!(
        "{USAGE}KEYS (the day view; ? shows them on screen):\n{}{USAGE_TAIL}",
        radio_player::ui::keys_help()
    )
}

#[derive(Debug, Default)]
struct Args {
    headless: bool,
    seconds: Option<f64>,
    ao: Option<String>,
    url: Option<String>,
    episode: Option<u32>,
    mpv: Option<PathBuf>,
    start_at: Option<f64>,
    fresh: bool,
    seek_test: bool,
    air_test: bool,
    studio_test: bool,
    resume: bool,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Option<Args>> {
    let mut args = Args::default();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().with_context(|| format!("{name} needs a value"));
        let number = |name: &str, text: String| -> Result<f64> {
            let n: f64 = text
                .parse()
                .with_context(|| format!("{name}: not a number"))?;
            if !n.is_finite() || n < 0. {
                bail!("{name} must be a positive number");
            }
            Ok(n)
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--headless" => args.headless = true,
            "--seconds" => {
                let s = number("--seconds", value("--seconds")?)?;
                if s == 0. {
                    bail!("--seconds must be positive");
                }
                args.seconds = Some(s);
            }
            "--start-at" => args.start_at = Some(number("--start-at", value("--start-at")?)?),
            "--ao" => args.ao = Some(value("--ao")?),
            "--url" => args.url = Some(value("--url")?),
            "--episode" => {
                args.episode = Some(
                    value("--episode")?
                        .parse()
                        .context("--episode: not a number")?,
                )
            }
            "--mpv" => args.mpv = Some(PathBuf::from(value("--mpv")?)),
            "--fresh" => args.fresh = true,
            "--seek-test" => args.seek_test = true,
            "--air-test" => args.air_test = true,
            "--studio-test" => args.studio_test = true,
            "--resume" => args.resume = true,
            other => {
                if let Some(ao) = other.strip_prefix("--ao=") {
                    args.ao = Some(ao.to_string());
                } else {
                    bail!("unknown argument `{other}` (try --help)");
                }
            }
        }
    }
    for (set, flag) in [
        (args.seconds.is_some(), "--seconds"),
        (args.seek_test, "--seek-test"),
        (args.air_test, "--air-test"),
        (args.studio_test, "--studio-test"),
        (args.resume, "--resume"),
    ] {
        if set && !args.headless {
            bail!("{flag} only goes with --headless");
        }
    }
    if [args.seek_test, args.air_test, args.studio_test]
        .iter()
        .filter(|b| **b)
        .count()
        > 1
    {
        bail!("--seek-test, --air-test and --studio-test do not go together");
    }
    Ok(Some(args))
}

/// What to play and from where.
struct Choice {
    app: App,
    start: f64,
    resumed: bool,
    catalog: Option<Catalog>,
}

/// A URL; else `--episode`; else the saved resume point (unless `--fresh`
/// or `saved` is None); else the newest episode.
///
/// After a station restart (`marker`), the same audio at the same spot,
/// unless the arguments say otherwise.
fn choose(args: &Args, saved: Option<&Saved>, marker: Option<&Marker>) -> Result<Choice> {
    let volume = saved.map_or(100, |s| s.volume);
    let marker =
        marker.filter(|_| !args.fresh && args.start_at.is_none() && args.episode.is_none());
    if let Some(url) = &args.url {
        let back = marker.filter(|m| m.url == *url).map(Marker::start_at);
        return Ok(Choice {
            app: App::single(url, volume),
            start: args.start_at.or(back).unwrap_or(0.),
            resumed: false,
            catalog: None,
        });
    }
    let catalog = feed::load_default()?;
    let episodes = catalog.episodes.clone();
    let resume = saved
        .filter(|_| !args.fresh)
        .and_then(|s| state::resume_point(s, &episodes));
    let back = marker.and_then(|m| {
        let index = episodes.iter().position(|e| Some(e.number) == m.episode)?;
        Some((index, m.start_at()))
    });
    let resume = back.or(resume);
    let (index, start, resumed) = match (args.episode, resume) {
        (Some(n), _) => {
            let index = episodes
                .iter()
                .position(|e| e.number == n)
                .with_context(|| format!("there is no episode {n} in the feed"))?;
            (index, args.start_at.unwrap_or(0.), false)
        }
        (None, Some((index, at))) => (index, args.start_at.unwrap_or(at), true),
        (None, None) => (0, args.start_at.unwrap_or(0.), false),
    };
    Ok(Choice {
        app: App::new(episodes, index, catalog.origin.describe(), volume),
        start,
        resumed,
        catalog: Some(catalog),
    })
}

/// A 60 s, 220 Hz tone (8 kHz mono WAV) for `--studio-test`: a "track"
/// with an exact length that can be sought to its end.
fn studio_tone() -> Result<PathBuf> {
    const RATE: u32 = 8000;
    const SECONDS: u32 = 60;
    let path = radio_player::home::cache_dir().join("studio-test-tone.wav");
    let samples = RATE * SECONDS;
    let mut wav = Vec::with_capacity(44 + samples as usize * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    for i in 0..samples {
        let t = f64::from(i) / f64::from(RATE);
        let v = (t * 220. * std::f64::consts::TAU).sin() * 0.2 * f64::from(i16::MAX);
        wav.extend_from_slice(&(v as i16).to_le_bytes());
    }
    radio_player::home::write_atomically(&path, &wav)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(path)
}

fn run(mut args: Args) -> Result<ExitCode> {
    // One on-air player per RADIO_HOME (AIR-3). Taken before anything reads
    // the restart marker, so a refused second player leaves it alone.
    let _lock = if args.headless {
        None
    } else {
        let path = radio_player::lock::default_path();
        match radio_player::lock::take(&path)
            .with_context(|| format!("cannot lock {}", path.display()))?
        {
            Ok(lock) => Some(lock),
            Err(pid) => {
                let who = pid.map_or_else(String::new, |p| format!(" (pid {p})"));
                eprintln!(
                    "radio-player: another player is already on air on {}{who}; quit it first",
                    radio_player::home::radio_home().display()
                );
                return Ok(ExitCode::from(LOCKED_EXIT));
            }
        }
    };
    if args.studio_test && args.url.is_none() {
        args.url = Some(studio_tone()?.display().to_string());
    }
    let mpv = match &args.mpv {
        Some(p) => p.clone(),
        None => mpv::find_mpv().context("mpv not found: install it or set RADIO_MPV")?,
    };
    // Headless leaves the resume point alone unless --resume.
    let uses_state = !args.headless || args.resume;
    let state_path = uses_state.then(state::default_path);
    let saved = state_path.as_deref().and_then(state::load);
    // Started again by the station after a merge (G3)?
    let marker = restart::take_marker(&restart::marker_path());
    let choice = choose(&args, saved.as_ref(), marker.as_ref())?;
    let restarted = |exit: Exit| match exit {
        Exit::Restart => ExitCode::from(restart::EXIT_CODE),
        Exit::Quit => ExitCode::SUCCESS,
    };

    if args.headless {
        let options = Options {
            mpv,
            ao: Some(args.ao.clone().unwrap_or_else(|| "null".into())),
        };
        let about = match &choice.catalog {
            Some(c) => {
                let e = choice.app.episode();
                json!({
                    "episode": e.number,
                    "title": e.title,
                    "feed": c.origin.describe(),
                    "resumed": choice.resumed,
                    "place": choice.app.place().0,
                    "of": choice.app.place().1,
                })
            }
            None => json!({}),
        };
        let default_seconds = if args.air_test || args.studio_test {
            120.
        } else if args.seek_test {
            60.
        } else {
            10.
        };
        let plan = Plan {
            seconds: args.seconds.unwrap_or(default_seconds),
            start: choice.start,
            seek_test: args.seek_test,
            air_test: args.air_test,
            studio_test: args.studio_test,
            state_path: state_path.filter(|_| choice.catalog.is_some()),
            about,
            back_after: marker.as_ref().map(Marker::banner),
        };
        let (ok, exit) =
            headless::run_until(&options, choice.app, &plan, &mut std::io::stdout().lock())?;
        return Ok(match exit {
            Exit::Restart => restarted(exit),
            Exit::Quit if ok => ExitCode::SUCCESS,
            Exit::Quit => ExitCode::FAILURE,
        });
    }

    let options = Options {
        mpv,
        ao: args.ao.clone(),
    };
    let (mut deck, events) = Deck::start(&options)?;
    // The TUI never waits for mpv's filter verdicts (they are logged later).
    deck.wait_verdicts = false;
    // Creates config.toml (from the old files) before the player reads it.
    let form = Form::discover();
    let station = Station::new(
        choice.app,
        PlayerSettings::load(),
        Spool::default_dirs(),
        std::time::Instant::now(),
    )
    .with_schedule(Schedule::load(&schedule::default_path()))
    .with_history(radio_player::station::history_path())
    .with_asap(radio_player::asap::default_path())
    .with_log(radio_player::station_log::default_path())
    .with_playlist(radio_player::station::music::playlist_path());
    let mut station = if radio_player::slots::enabled_by_env() {
        station.with_slots(
            radio_player::slots::Desk::default_desk(),
            Some(&schedule::default_path()),
            chrono::Utc::now(),
        )
    } else {
        station
    };
    // A new build: the station tells what changed, at once (breaking news).
    if let Some(m) = &marker {
        station.after_update = Some(m.commit.clone());
        // Muted stays muted across the update.
        station.muted = m.muted;
        if m.muted {
            station.say("muted, as you left it (m unmutes)");
        }
    }
    match &marker {
        Some(m) if m.paused => {
            station.back_after_update_paused(m.banner(), std::time::Instant::now());
        }
        Some(m) => {
            station.back_after_update(m.banner(), std::time::Instant::now(), restart::FADE_IN);
        }
        None => {}
    }
    radio_player::music_cache::enable();
    let result = event_loop::run(
        &deck,
        &events,
        station,
        form,
        choice.start,
        state_path.as_deref(),
    );
    radio_player::music_cache::stop();
    drop(deck); // quits both mpvs before we return
    result.map(restarted)
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("settings") {
        if argv.get(1).map(String::as_str) == Some("--schema") && argv.len() == 2 {
            let d = radio_player::player_settings::descriptor();
            println!(
                "{}",
                serde_json::to_string_pretty(&d).expect("descriptor as JSON")
            );
            return ExitCode::SUCCESS;
        }
        eprintln!("radio-player: usage: radio-player settings --schema");
        return ExitCode::from(2);
    }
    if argv.first().map(String::as_str) == Some("render-break") {
        return match render_break(&argv[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("radio-player: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    let args = match parse_args(argv.into_iter()) {
        Ok(Some(args)) => args,
        Ok(None) => {
            print!("{}", usage());
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("radio-player: {e:#}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("radio-player: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// `render-break`: one break-in to a WAV, with the player's settings
/// (config/player.toml under $RADIO_HOME, else the defaults). Prints JSON
/// lines: the file, then each phase with its times and loudness.
fn render_break(argv: &[String]) -> Result<()> {
    use radio_player::render::{self, Render};
    let settings = PlayerSettings::load();
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut r = Render {
        out: manifest.join("out/pfx-demo.wav"),
        // The station's own voice when its library is rendered (the fixture is an old placeholder).
        jingle: radio_player::jingles::library_audio(
            &crate_home().join("segments/library"),
            "news-flash",
        )
        .unwrap_or_else(|| manifest.join("../contracts/fixtures/segments/fx-001-breaking.m4a")),
        music: None,
        seconds: 20.,
        break_at: 3.,
        transition: settings.transition.clone(),
        duck_level: settings.duck_level,
        between: false,
    };
    r.transition.on = true;
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .with_context(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--out" => r.out = PathBuf::from(value("--out")?),
            "--jingle" => r.jingle = PathBuf::from(value("--jingle")?),
            "--music" => r.music = Some(PathBuf::from(value("--music")?)),
            "--seconds" => r.seconds = value("--seconds")?.parse().context("--seconds")?,
            "--break-at" => r.break_at = value("--break-at")?.parse().context("--break-at")?,
            "--sweep" => r.transition.tuning_sweep = true,
            "--between" => r.between = true,
            other => bail!("render-break: unknown argument `{other}`"),
        }
    }
    r.jingle = r.jingle.canonicalize().unwrap_or(r.jingle);
    for line in render::render(&r)? {
        println!("{line}");
    }
    Ok(())
}

/// The user's spool ($RADIO_HOME or ~/.samurai-radio), for the demo's default jingle.
fn crate_home() -> PathBuf {
    std::env::var_os("RADIO_DEMO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".samurai-radio")))
        .unwrap_or_default()
}
