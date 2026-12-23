//! radio-voice: render Samurai Radio announcer audio locally (Qwen3-TTS on Candle/Metal)
//! and run it through the 1930s AM radio chain.

mod audio;
mod cast;
mod cfgfile;
mod config;
mod fsutil;
mod lang;
mod library;
mod lock;
mod memory;
mod radio;
mod render;
mod script;
mod signals;
mod status;
mod stings;
mod text;
mod tts;
mod voices;
mod watch;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::time::Instant;
use text::Split;

#[derive(Parser)]
#[command(name = "radio-voice", version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Invent a voice from a trait-only text description (Qwen3-TTS 1.7B VoiceDesign).
    Design {
        /// Voice description (traits only; never name a real person or character).
        #[arg(long)]
        desc: String,
        #[command(flatten)]
        common: Common,
    },
    /// Speak in the voice of a reference clip we generated ourselves (Qwen3-TTS 0.6B Base).
    Clone {
        /// Reference WAV (our own designed take).
        #[arg(long = "ref")]
        ref_wav: PathBuf,
        /// Exact transcript of the reference clip (enables ICL cloning, the best mode).
        /// Omit for speaker-embedding-only cloning.
        #[arg(long)]
        ref_text: Option<String>,
        #[command(flatten)]
        common: Common,
    },
    /// Apply the am_1930s ffmpeg chain: IN.wav -> OUT.wav (44.1 kHz, -16 LUFS).
    Radio {
        input: PathBuf,
        output: PathBuf,
        /// Optional pitch-preserving speed-up before the chain, e.g. 1.08.
        #[arg(long)]
        tempo: Option<f64>,
    },
    /// Speaker similarity (cosine of Base-model speaker embeddings) of each WAV to a reference.
    /// A quick objective check that a clone stays in the reference voice.
    Similarity {
        #[arg(long = "ref")]
        ref_wav: PathBuf,
        wavs: Vec<PathBuf>,
        #[arg(long)]
        model_dir: Option<PathBuf>,
        #[arg(long, default_value = "auto")]
        device: String,
    },
    /// Render one script v1 into DIR/<id>.segment.json + DIR/<id>.wav (station voice, stings,
    /// settings from the [voice] table of $RADIO_HOME/config.toml). Expired scripts are skipped.
    Render {
        script: PathBuf,
        #[arg(long)]
        out_dir: PathBuf,
        /// auto | metal | cpu
        #[arg(long, default_value = "auto")]
        device: String,
    },
    /// Voice worker: render new scripts from $RADIO_HOME/scripts/ into $RADIO_HOME/segments/,
    /// highest priority first, until SIGTERM/SIGINT.
    Watch {
        /// Exit once nothing is left to render (demos and tests).
        #[arg(long)]
        exit_when_idle: bool,
        /// How often to look for new scripts and config changes, in milliseconds.
        #[arg(long, default_value_t = 2000)]
        poll_ms: u64,
        #[arg(long, default_value = "auto")]
        device: String,
    },
    /// Render the jingle library: each JINGLES/<name>.txt (`# sting: chime|flash|none` + text)
    /// into OUT_DIR/lib-<name>-<voice>.wav + .segment.json (station voice, stings, baked am_1930s
    /// sound). Jingles whose segment is newer than their text are skipped.
    Library {
        /// Folder of jingle texts (default: integration/jingles of this checkout).
        #[arg(long)]
        jingles: Option<PathBuf>,
        /// Output folder (default: $RADIO_HOME/segments/library).
        #[arg(long)]
        out_dir: Option<PathBuf>,
        /// Station voice reference NAME (default: the station's default voice). Ids end in it
        /// (`lib-intro-C`); the player prefers the default voice's take of each jingle.
        #[arg(long, default_value = voices::DEFAULT)]
        voice: String,
        #[arg(long, default_value_t = library::TEMPO)]
        tempo: f64,
        /// Re-render even when up to date.
        #[arg(long)]
        force: bool,
        /// Only these jingles (names without .txt); default all.
        #[arg(long)]
        only: Vec<String>,
        #[arg(long, default_value = "auto")]
        device: String,
    },
    /// Render one jingle like the library does (voice, stings, baked am_1930s sound) into OUT.wav:
    /// any text, a jingle file (its `# sting:` line), or the text of a script v1.
    Jingle {
        #[command(flatten)]
        source: JingleSource,
        /// chime | flash | none (default: the jingle file's, else chime).
        #[arg(long)]
        sting: Option<String>,
        #[arg(long)]
        out: PathBuf,
        /// Station voice reference NAME (default: the station's default voice).
        #[arg(long, default_value = voices::DEFAULT)]
        voice: String,
        #[arg(long, default_value_t = library::TEMPO)]
        tempo: f64,
        #[arg(long, default_value = "auto")]
        device: String,
    },
    /// Print the voice models folder in use; exit 1 when the clone model is not there.
    /// Lookup: $RADIO_VOICE_MODELS, else voice/models of the build checkout, $RADIO_HOME/models,
    /// ~/.samurai-radio/models (the first that has the model).
    ModelDir,
    /// Print the settings v1 descriptor (--schema) or the effective settings.
    Settings {
        #[arg(long)]
        schema: bool,
    },
    /// Render one short line with the current settings and print the audio path.
    Preview {
        #[arg(long, default_value = PREVIEW_LINE)]
        text: String,
        #[arg(long, default_value = "auto")]
        device: String,
    },
    /// Print how a text would be cut into render chunks, with each chunk's language
    /// (no model needed).
    Split {
        #[command(flatten)]
        text: TextArg,
        #[arg(long, value_enum, default_value_t = Split::Sentence)]
        split: Split,
        /// auto | en | ru | es
        #[arg(long, default_value = "auto", value_parser = parse_language)]
        language: lang::Mode,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct TextArg {
    /// Text to speak.
    #[arg(long)]
    text: Option<String>,
    /// Read the text from a file instead.
    #[arg(long)]
    text_file: Option<PathBuf>,
}

impl TextArg {
    fn get(&self) -> Result<String> {
        match (&self.text, &self.text_file) {
            (Some(t), _) => Ok(t.clone()),
            (None, Some(p)) => {
                std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))
            }
            (None, None) => unreachable!("clap enforces one of --text/--text-file"),
        }
    }
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct JingleSource {
    #[arg(long)]
    text: Option<String>,
    /// A jingle file (`# sting: ...` + text).
    #[arg(long)]
    file: Option<PathBuf>,
    /// A script v1 JSON: its text is spoken.
    #[arg(long)]
    script: Option<PathBuf>,
}

impl JingleSource {
    fn load(&self) -> Result<library::Jingle> {
        Ok(match (&self.text, &self.file, &self.script) {
            (Some(t), _, _) => library::Jingle {
                name: "custom".into(),
                sting: stings::Choice::Chime,
                text: t.clone(),
            },
            (None, Some(f), _) => library::Jingle::load(f)?,
            (None, None, Some(p)) => {
                let s = script::Script::load(p)?;
                library::Jingle {
                    name: s.id,
                    sting: stings::Choice::Chime,
                    text: s.text,
                }
            }
            _ => unreachable!("clap enforces one of --text/--file/--script"),
        })
    }
}

#[derive(Args)]
struct Common {
    #[command(flatten)]
    text: TextArg,
    /// Output WAV (24 kHz mono 16-bit, written atomically).
    #[arg(long)]
    out: PathBuf,
    /// Sampling seed; same seed + same text + same model = same take.
    #[arg(long, default_value_t = 42)]
    seed: u64,
    /// How to cut long text into render passes.
    #[arg(long, value_enum, default_value_t = Split::Sentence)]
    split: Split,
    /// auto (per sentence: Cyrillic -> ru, Spanish markers -> es, else en) | en | ru | es
    #[arg(long, default_value = "auto", value_parser = parse_language)]
    language: lang::Mode,
    #[arg(long, default_value_t = 1.0)]
    temperature: f64,
    #[arg(long, default_value_t = 0.95)]
    top_p: f64,
    /// Model directory (default: <models>/1.7b-voicedesign or <models>/0.6b-base).
    #[arg(long)]
    model_dir: Option<PathBuf>,
    /// auto | metal | cpu
    #[arg(long, default_value = "auto")]
    device: String,
    /// Also write the run statistics JSON here.
    #[arg(long)]
    stats: Option<PathBuf>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Design { desc, common } => {
            let text = checked_text(&common)?;
            let dir = common
                .model_dir
                .clone()
                .unwrap_or_else(|| tts::default_models_dir().join(tts::DESIGN_MODEL));
            let t = Instant::now();
            let model = tts::load_model(&dir, &common.device)?;
            let mut stats = tts::Stats {
                model: dir_name(&dir),
                mode: "design",
                load_s: secs(t),
                ..Default::default()
            };
            let voice = tts::Voice::Design { description: &desc };
            synth_and_save(&model, &voice, &text, &common, &mut stats)
        }
        Cmd::Clone {
            ref_wav,
            ref_text,
            common,
        } => {
            let text = checked_text(&common)?;
            if !ref_wav.exists() {
                bail!("reference not found: {}", ref_wav.display());
            }
            let dir = common
                .model_dir
                .clone()
                .unwrap_or_else(|| tts::default_models_dir().join(tts::CLONE_MODEL));
            let t = Instant::now();
            let model = tts::load_model(&dir, &common.device)?;
            let load_s = secs(t);
            let t = Instant::now();
            let prompt = tts::clone_prompt(&model, &ref_wav, ref_text.as_deref())?;
            let mode = if ref_text.is_some() {
                "clone-icl"
            } else {
                "clone-xvec"
            };
            let mut stats = tts::Stats {
                model: dir_name(&dir),
                mode,
                load_s,
                prompt_s: secs(t),
                ..Default::default()
            };
            let voice = tts::Voice::Clone { prompt: &prompt };
            synth_and_save(&model, &voice, &text, &common, &mut stats)
        }
        Cmd::Radio {
            input,
            output,
            tempo,
        } => radio::apply(&input, &output, tempo),
        Cmd::Similarity {
            ref_wav,
            wavs,
            model_dir,
            device,
        } => {
            let dir = model_dir.unwrap_or_else(|| tts::default_models_dir().join(tts::CLONE_MODEL));
            let model = tts::load_model(&dir, &device)?;
            let r = tts::speaker_embedding(&model, &ref_wav)?;
            for w in wavs {
                let e = tts::speaker_embedding(&model, &w)?;
                println!("{:.3}  {}", audio::cosine(&r, &e), w.display());
            }
            Ok(())
        }
        Cmd::Render {
            script,
            out_dir,
            device,
        } => cmd_render(&script, &out_dir, &device),
        Cmd::Watch {
            exit_when_idle,
            poll_ms,
            device,
        } => watch::run(
            &cfgfile::radio_home(),
            watch::Opts {
                exit_when_idle,
                poll: std::time::Duration::from_millis(poll_ms),
                device,
            },
        ),
        Cmd::Library {
            jingles,
            out_dir,
            voice,
            tempo,
            force,
            only,
            device,
        } => library::run_library(&library::LibraryOpts {
            jingles: jingles.unwrap_or_else(library::default_jingles_dir),
            out_dir: out_dir
                .unwrap_or_else(|| cfgfile::radio_home().join("segments").join("library")),
            voice,
            tempo,
            force,
            only,
            device,
        }),
        Cmd::Jingle {
            source,
            sting,
            out,
            voice,
            tempo,
            device,
        } => {
            let mut j = source.load()?;
            if let Some(s) = sting {
                j.sting = stings::Choice::parse(&s).with_context(|| {
                    format!("--sting {s}: expected one of {:?}", stings::Choice::ALL)
                })?;
            }
            library::run_one(&j, &voice, tempo, &device, &out)?;
            println!("{}", out.display());
            Ok(())
        }
        Cmd::ModelDir => {
            let d = tts::default_models_dir();
            println!("{}", d.display());
            if !tts::models_present(&d) {
                bail!(
                    "no voice model in {} (need {}/ and speech_tokenizer/)",
                    d.display(),
                    tts::CLONE_MODEL
                );
            }
            Ok(())
        }
        Cmd::Settings { schema } => {
            if schema {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&config::Config::descriptor())?
                );
            } else {
                let w = cfgfile::Watched::open(&cfgfile::radio_home());
                println!(
                    "# effective [voice] settings ({}; {})\n{:#?}",
                    w.path().display(),
                    w.note.as_deref().unwrap_or("absent, all defaults"),
                    w.config
                );
            }
            Ok(())
        }
        Cmd::Preview { text, device } => cmd_preview(&text, &device),
        Cmd::Split {
            text,
            split,
            language,
        } => {
            for (c, l) in lang::chunks(&text.get()?, split, language) {
                println!("{:>4}ms | {} | {}", c.pause_ms, l.code(), c.text);
            }
            Ok(())
        }
    }
}

/// English, Russian and Spanish, so the preview covers every language the announcer speaks.
const PREVIEW_LINE: &str = "This is Samurai Radio, testing the wire. Добрый вечер, друзья! ¡Buenas noches, amigos! Stay tuned, folks!";

fn parse_language(s: &str) -> std::result::Result<lang::Mode, String> {
    lang::Mode::parse(s).ok_or_else(|| format!("expected one of {:?}", lang::CHOICES))
}

/// Timestamped log line on stderr.
pub fn log(msg: &str) {
    eprintln!("{} voice: {msg}", chrono::Local::now().format("%H:%M:%S"));
}

/// Stop `render`/`preview` cleanly on a signal: kill ffmpeg, drop `.tmp` files, exit 128+sig.
fn guard_one_shot(out_dir: &Path, id: &str) {
    let (dir, id) = (out_dir.to_path_buf(), id.to_string());
    signals::guard(
        std::time::Duration::from_secs(3600),
        || {},
        move |sig| {
            render::remove_tmp(&dir, &id);
            log(&format!(
                "interrupted by signal {sig}; nothing written for {id}"
            ));
        },
        |sig| 128 + sig,
    );
}

fn cmd_render(path: &Path, out_dir: &Path, device: &str) -> Result<()> {
    let s = script::Script::load(path)?;
    if s.is_expired(chrono::Utc::now()) {
        log(&format!(
            "skip {}: expired at {}, not rendered",
            s.id, s.expires_at
        ));
        return Ok(());
    }
    let cfg = cfgfile::Watched::open(&cfgfile::radio_home()).config;
    guard_one_shot(out_dir, &s.id);
    let mut engine = render::Engine::load(device)?;
    let t = Instant::now();
    let seg = render::render_script(&mut engine, &s, &cfg, out_dir)?.segment;
    log(&format!(
        "rendered {} in {:.1} s: {:.2} s audio, {} LUFS",
        s.id,
        secs(t),
        seg.duration_seconds,
        seg.loudness_lufs
    ));
    println!("{}", script::segment_path(out_dir, &s.id).display());
    Ok(())
}

/// The preview always bakes the am_1930s chain, so it sounds like air whatever `bake_effect` says.
fn cmd_preview(text: &str, device: &str) -> Result<()> {
    let home = cfgfile::radio_home();
    let cfg = preview_config(cfgfile::Watched::open(&home).config);
    let dir = home.join("cache").join("voice").join("preview");
    let s = script::Script {
        v: 1,
        id: "preview".into(),
        kind: script::Kind::StationId,
        priority: 0,
        created_at: chrono::Utc::now().to_rfc3339(),
        expires_at: "2099-01-01T00:00:00Z".into(),
        target_seconds: 5.0,
        text: text.to_string(),
        routine: None,
        covers: None,
        speaker: None,
        voice: None,
        lines: None,
        desk: Default::default(),
    };
    if s.text.trim().is_empty() {
        bail!("nothing to say: text is empty");
    }
    guard_one_shot(&dir, &s.id);
    let mut engine = render::Engine::load(device)?;
    let seg = render::render_script(&mut engine, &s, &cfg, &dir)?.segment;
    println!("{}", dir.join(seg.audio).display());
    Ok(())
}

fn preview_config(cfg: config::Config) -> config::Config {
    config::Config {
        bake_effect: true,
        ..cfg
    }
}

/// Read the text and reject an empty one before the (slow) model load and Metal init.
fn checked_text(c: &Common) -> Result<String> {
    let text = c.text.get()?;
    if text::chunks(&text, c.split).is_empty() {
        bail!("nothing to say: text is empty");
    }
    Ok(text)
}

fn synth_and_save(
    model: &qwen3_tts::Qwen3TTS,
    voice: &tts::Voice,
    text: &str,
    c: &Common,
    stats: &mut tts::Stats,
) -> Result<()> {
    let knobs = tts::Knobs {
        seed: c.seed,
        temperature: c.temperature,
        top_p: c.top_p,
    };
    let (samples, rate) =
        tts::render(model, voice, text, c.split, c.language, &knobs, None, stats)?;
    audio::write_wav(&c.out, &samples, rate)?;
    let json = stats.to_json();
    eprintln!("wrote {} | {json}", c.out.display());
    if let Some(p) = &c.stats {
        std::fs::write(p, format!("{json}\n"))?;
    }
    Ok(())
}

fn secs(t: Instant) -> f64 {
    t.elapsed().as_secs_f64()
}

fn dir_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_always_bakes_and_speaks_three_languages() {
        let dry = config::Config {
            bake_effect: false,
            ..config::Config::default()
        };
        let p = preview_config(dry.clone());
        assert!(p.bake_effect);
        assert_eq!(
            config::Config {
                bake_effect: false,
                ..p
            },
            dry
        );
        let langs: Vec<lang::Lang> = lang::chunks(PREVIEW_LINE, Split::Sentence, lang::Mode::Auto)
            .into_iter()
            .map(|(_, l)| l)
            .collect();
        assert_eq!(
            langs,
            [
                lang::Lang::En,
                lang::Lang::Ru,
                lang::Lang::Es,
                lang::Lang::En
            ]
        );
    }

    #[test]
    fn library_and_jingle_default_to_the_station_voice() {
        let Cmd::Library { voice, .. } = Cli::parse_from(["radio-voice", "library"]).cmd else {
            panic!("library");
        };
        assert_eq!(voice, voices::DEFAULT);
        let Cmd::Jingle { voice, .. } =
            Cli::parse_from(["radio-voice", "jingle", "--text", "x", "--out", "o.wav"]).cmd
        else {
            panic!("jingle");
        };
        assert_eq!(voice, voices::DEFAULT);
    }
}
