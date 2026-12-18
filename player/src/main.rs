//! radio-player: Samurai Radio's terminal player.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use serde_json::json;

use radio_player::feed::{self, Catalog};
use radio_player::headless::{self, Track};
use radio_player::mpv::{self, Options, Player};
use radio_player::tui::{self, App};

const USAGE: &str = "\
radio-player — Samurai Radio (plays music for programming through mpv)

USAGE:
    radio-player [--episode N] [--url URL] [--ao NAME]
    radio-player --headless [--seconds N] [--ao NAME] [--episode N] [--url URL]

OPTIONS:
    --episode N   play episode N instead of the newest
    --url URL     play this URL or file instead of an episode
    --ao NAME     mpv audio output; `null` is silent (headless default: null)
    --headless    no UI: play N seconds, print JSON lines of events, exit 0
                  only if the position advanced
    --seconds N   how long headless mode plays (default 10)
    --mpv PATH    the mpv to run (default: $RADIO_MPV, PATH, Homebrew)

KEYS: space play/pause, q quit.
ENV:  RADIO_HOME (default ~/.samurai-radio): the feed cache is cache/mfp.json.
";

#[derive(Debug, Default)]
struct Args {
    headless: bool,
    seconds: Option<f64>,
    ao: Option<String>,
    url: Option<String>,
    episode: Option<u32>,
    mpv: Option<PathBuf>,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Option<Args>> {
    let mut args = Args::default();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().with_context(|| format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--headless" => args.headless = true,
            "--seconds" => {
                let s: f64 = value("--seconds")?
                    .parse()
                    .context("--seconds: not a number")?;
                if !(s.is_finite() && s > 0.) {
                    bail!("--seconds must be positive");
                }
                args.seconds = Some(s);
            }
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
            other => {
                if let Some(ao) = other.strip_prefix("--ao=") {
                    args.ao = Some(ao.to_string());
                } else {
                    bail!("unknown argument `{other}` (try --help)");
                }
            }
        }
    }
    if args.seconds.is_some() && !args.headless {
        bail!("--seconds only goes with --headless");
    }
    Ok(Some(args))
}

/// What to play: a URL, or an episode from the feed.
fn choose(args: &Args) -> Result<(String, Option<feed::Episode>, Option<Catalog>)> {
    if let Some(url) = &args.url {
        return Ok((url.clone(), None, None));
    }
    let catalog = feed::load_default()?;
    let episode = match args.episode {
        Some(n) => catalog
            .find(n)
            .with_context(|| format!("there is no episode {n} in the feed"))?
            .clone(),
        None => catalog.newest().clone(),
    };
    Ok((episode.url.clone(), Some(episode), Some(catalog)))
}

fn run(args: Args) -> Result<ExitCode> {
    let mpv = match &args.mpv {
        Some(p) => p.clone(),
        None => mpv::find_mpv().context("mpv not found: install it or set RADIO_MPV")?,
    };
    let (url, episode, catalog) = choose(&args)?;

    if args.headless {
        let options = Options {
            mpv,
            ao: Some(args.ao.clone().unwrap_or_else(|| "null".into())),
        };
        let about = match (&episode, &catalog) {
            (Some(e), Some(c)) => json!({
                "episode": e.number,
                "title": e.title,
                "feed": c.origin.describe(),
            }),
            _ => json!({}),
        };
        let track = Track { url, about };
        let seconds = args.seconds.unwrap_or(10.);
        let advanced = headless::run(&options, &track, seconds, &mut std::io::stdout().lock())?;
        return Ok(if advanced {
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
    let app = match (&episode, &catalog) {
        (Some(e), Some(c)) => App::new(
            e.label(),
            c.origin.describe(),
            e.duration_seconds.map(|d| d as f64),
        ),
        _ => App::new(url.clone(), String::new(), None),
    };
    let result = tui::run(&player, &events, &url, app);
    drop(player); // quits mpv before we return
    result.map(|()| ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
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
