//! radio-voice: render Samurai Radio announcer audio locally (Qwen3-TTS on Candle/Metal)
//! and run it through the 1930s AM radio chain.

mod audio;
mod radio;
mod text;
mod tts;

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
    /// Print how a text would be cut into render chunks (no model needed).
    Split {
        #[command(flatten)]
        text: TextArg,
        #[arg(long, value_enum, default_value_t = Split::Sentence)]
        split: Split,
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
            (None, Some(p)) => std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display())),
            (None, None) => unreachable!("clap enforces one of --text/--text-file"),
        }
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
    #[arg(long, default_value_t = 0.9)]
    temperature: f64,
    #[arg(long, default_value_t = 0.9)]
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
            let dir = common.model_dir.clone().unwrap_or_else(|| tts::default_models_dir().join(tts::DESIGN_MODEL));
            let t = Instant::now();
            let model = tts::load_model(&dir, &common.device)?;
            let mut stats = tts::Stats { model: dir_name(&dir), mode: "design", load_s: secs(t), ..Default::default() };
            let voice = tts::Voice::Design { description: &desc };
            synth_and_save(&model, &voice, &text, &common, &mut stats)
        }
        Cmd::Clone { ref_wav, ref_text, common } => {
            let text = checked_text(&common)?;
            if !ref_wav.exists() {
                bail!("reference not found: {}", ref_wav.display());
            }
            let dir = common.model_dir.clone().unwrap_or_else(|| tts::default_models_dir().join(tts::CLONE_MODEL));
            let t = Instant::now();
            let model = tts::load_model(&dir, &common.device)?;
            let load_s = secs(t);
            let t = Instant::now();
            let prompt = tts::clone_prompt(&model, &ref_wav, ref_text.as_deref())?;
            let mode = if ref_text.is_some() { "clone-icl" } else { "clone-xvec" };
            let mut stats = tts::Stats { model: dir_name(&dir), mode, load_s, prompt_s: secs(t), ..Default::default() };
            let voice = tts::Voice::Clone { prompt };
            synth_and_save(&model, &voice, &text, &common, &mut stats)
        }
        Cmd::Radio { input, output, tempo } => radio::apply(&input, &output, tempo),
        Cmd::Similarity { ref_wav, wavs, model_dir, device } => {
            let dir = model_dir.unwrap_or_else(|| tts::default_models_dir().join(tts::CLONE_MODEL));
            let model = tts::load_model(&dir, &device)?;
            let r = tts::speaker_embedding(&model, &ref_wav)?;
            for w in wavs {
                let e = tts::speaker_embedding(&model, &w)?;
                println!("{:.3}  {}", audio::cosine(&r, &e), w.display());
            }
            Ok(())
        }
        Cmd::Split { text, split } => {
            for c in text::chunks(&text.get()?, split) {
                println!("{:>4}ms | {}", c.pause_ms, c.text);
            }
            Ok(())
        }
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
    let knobs = tts::Knobs { seed: c.seed, temperature: c.temperature, top_p: c.top_p };
    let (samples, rate) = tts::render(model, voice, text, c.split, &knobs, stats)?;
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
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}
