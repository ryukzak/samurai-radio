//! radio-player: Samurai Radio's terminal player.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use serde_json::json;

use radio_player::app::App;
use radio_player::feed::{self, Catalog};
use radio_player::headless::{self, Plan};
use radio_player::mpv::{self, Options, Player};
use radio_player::state::{self, Saved};
use radio_player::tui;

const USAGE: &str = "\
radio-player — Samurai Radio (plays music for programming through mpv)

USAGE:
    radio-player settings --schema     print the player's settings descriptor
    radio-player [--episode N] [--start-at S] [--fresh] [--url URL] [--ao NAME]
    radio-player --headless [--seconds N] [--seek-test] [--resume] [--episode N]
                 [--start-at S] [--url URL] [--ao NAME]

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

KEYS: space play/pause, ←/→ -30s/+30s, n/p next (older)/previous (newer),
      +/- volume, l or tab list, ↑/↓ home/end select, enter play, c current,
      q quit. An episode that ends is followed by the next older one.
ENV:  RADIO_HOME (default ~/.samurai-radio): the feed cache is cache/mfp.json,
      the resume point state/player.json.
";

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
        (args.resume, "--resume"),
    ] {
        if set && !args.headless {
            bail!("{flag} only goes with --headless");
        }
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
fn choose(args: &Args, saved: Option<&Saved>) -> Result<Choice> {
    let volume = saved.map_or(100, |s| s.volume);
    if let Some(url) = &args.url {
        return Ok(Choice {
            app: App::single(url, volume),
            start: args.start_at.unwrap_or(0.),
            resumed: false,
            catalog: None,
        });
    }
    let catalog = feed::load_default()?;
    let episodes = catalog.episodes.clone();
    let resume = saved
        .filter(|_| !args.fresh)
        .and_then(|s| state::resume_point(s, &episodes));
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

fn run(args: Args) -> Result<ExitCode> {
    let mpv = match &args.mpv {
        Some(p) => p.clone(),
        None => mpv::find_mpv().context("mpv not found: install it or set RADIO_MPV")?,
    };
    // Headless leaves the resume point alone unless --resume.
    let uses_state = !args.headless || args.resume;
    let state_path = uses_state.then(state::default_path);
    let saved = state_path.as_deref().and_then(state::load);
    let choice = choose(&args, saved.as_ref())?;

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
        let default_seconds = if args.seek_test { 60. } else { 10. };
        let plan = Plan {
            seconds: args.seconds.unwrap_or(default_seconds),
            start: choice.start,
            seek_test: args.seek_test,
            state_path: state_path.filter(|_| choice.catalog.is_some()),
            about,
        };
        let ok = headless::run(&options, choice.app, &plan, &mut std::io::stdout().lock())?;
        return Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }

    let options = Options {
        mpv,
        ao: args.ao.clone(),
    };
    let (player, events) = Player::start(&options)?;
    let result = tui::run(
        &player,
        &events,
        choice.app,
        choice.start,
        state_path.as_deref(),
    );
    drop(player); // quits mpv before we return
    result.map(|()| ExitCode::SUCCESS)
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
    let args = match parse_args(argv.into_iter()) {
        Ok(Some(args)) => args,
        Ok(None) => {
            print!("{USAGE}");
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
