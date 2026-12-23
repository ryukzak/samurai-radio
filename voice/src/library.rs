//! The jingle library and one-off jingles, in Rust (this replaces integration/render_library.sh,
//! the render code of integration/lib_audio.sh and packaging/station.sh).
//!
//! A jingle file (`integration/jingles/<name>.txt`) is an optional `# sting: chime|flash|none`
//! line plus the text (other `#` lines are comments). It renders like the shell pipeline the
//! user approved: the station voice (clone, seed 7, sentence split, the splitter's own pauses),
//! then [sting, gap] voice [gap, sting] at the stings' original level, then the am_1930s chain
//! with a 1.05 tempo, -16 LUFS, 44.1 kHz. No intro/outro silence.
//! `library` writes `<out>/lib-<name>-<voice>.wav` + `.segment.json` (segment v1); a jingle whose
//! segment is newer than its text is skipped.

use crate::render::{self, Engine};
use crate::script::{self, Kind, Segment};
use crate::stings::{self, Choice};
use crate::{audio, fsutil, lang, radio, signals};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

/// The tempo the library jingles were approved at (`TEMPO` in the shell pipeline).
pub const TEMPO: f64 = 1.05;
pub const EXPIRES_AT: &str = "2099-01-01T00:00:00Z";

#[derive(Debug, Clone, PartialEq)]
pub struct Jingle {
    pub name: String,
    pub sting: Choice,
    pub text: String,
}

impl Jingle {
    /// Parse a jingle file: the first `# sting:` line (missing or empty: chime; unknown: none),
    /// the text is every line that does not start with `#`, trailing newlines dropped.
    pub fn parse(name: &str, src: &str) -> Jingle {
        let sting = src
            .lines()
            .find_map(|l| l.strip_prefix("# sting:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Choice::parse(s).unwrap_or(Choice::None))
            .unwrap_or(Choice::Chime);
        let text = src
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end_matches('\n')
            .to_string();
        Jingle {
            name: name.to_string(),
            sting,
            text,
        }
    }

    pub fn load(path: &Path) -> Result<Jingle> {
        let src =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Jingle::parse(&name, &src))
    }

    /// A flash jingle is a bulletin (kind breaking); every other one is a station id.
    pub fn kind(&self) -> Kind {
        if self.sting == Choice::Flash {
            Kind::Breaking
        } else {
            Kind::StationId
        }
    }
}

pub fn library_id(name: &str, voice: &str) -> String {
    format!("lib-{name}-{voice}")
}

/// The jingle files in `dir` (`*.txt`), sorted by name like the shell glob.
pub fn jingle_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "txt") && p.is_file())
        .collect();
    v.sort();
    Ok(v)
}

/// The default jingles folder: `integration/jingles` of the checkout this binary was built from.
pub fn default_jingles_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../integration/jingles")
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Up to date: the segment exists and is strictly newer than the jingle text (shell `-nt`).
pub fn is_fresh(segment: &Path, text: &Path) -> bool {
    match (mtime(segment), mtime(text)) {
        (Some(s), Some(t)) => s > t,
        _ => false,
    }
}

/// Lay out the stings around the dry voice and bake the am_1930s chain into `out` (atomic).
pub fn bake(voice: &[f32], rate: u32, sting: Choice, tempo: f64, out: &Path) -> Result<()> {
    let laid = stings::assemble(voice, rate, stings::layout(sting, true), 0.0, 0.0, 0.0);
    let dir = out.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let work = fsutil::tmp_path(&out.with_extension("work.wav"));
    let tmp = fsutil::tmp_path(out);
    let r = (|| {
        audio::write_wav_direct(&work, &laid, rate)?;
        let args = radio::ffmpeg_args_graph(&work, &tmp, radio::filter_graph(Some(tempo))?)?;
        let o = signals::run(Command::new("ffmpeg").args(&args))?;
        signals::check(&o, "ffmpeg")?;
        std::fs::rename(&tmp, out).with_context(|| format!("renaming {}", tmp.display()))
    })();
    let _ = std::fs::remove_file(&work);
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// The tmp-name stems `bake` and `write_segment` use for `out` (for cleanup on a signal).
pub fn tmp_stems(out: &Path) -> Vec<String> {
    let name = |p: &Path| {
        p.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    vec![
        name(out),
        name(&out.with_extension("work.wav")),
        name(&out.with_extension("segment.json")),
    ]
}

/// The segment v1 for a baked library jingle.
pub fn segment(j: &Jingle, id: &str, duration: f64, lufs: f64) -> Segment {
    Segment {
        v: 1,
        id: id.to_string(),
        script_id: id.to_string(),
        kind: j.kind(),
        priority: 0,
        expires_at: EXPIRES_AT.into(),
        created_at: None,
        voiced_at: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        audio: script::audio_name(id),
        duration_seconds: (duration * 100.0).round() / 100.0,
        loudness_lufs: lufs,
        transcript: j.text.clone(),
        effect: None,
        routine: None,
        covers: None,
        speaker: None,
        voice: None,
        lines: None,
        desk: Default::default(),
    }
}

/// Options of `radio-voice library`.
pub struct LibraryOpts {
    pub jingles: PathBuf,
    pub out_dir: PathBuf,
    pub voice: String,
    pub tempo: f64,
    pub force: bool,
    pub only: Vec<String>,
    pub device: String,
}

/// Render every stale jingle of `o.jingles` into `o.out_dir`. The model loads only when something
/// needs rendering. A failed jingle is reported and the rest still render; the call fails at the end.
pub fn run_library(o: &LibraryOpts) -> Result<()> {
    let mut files = jingle_files(&o.jingles)?;
    if !o.only.is_empty() {
        for n in &o.only {
            if !files
                .iter()
                .any(|f| f.file_stem().is_some_and(|s| s == n.as_str()))
            {
                bail!("no jingle '{n}' in {}", o.jingles.display());
            }
        }
        files.retain(|f| {
            f.file_stem()
                .is_some_and(|s| o.only.iter().any(|n| s == n.as_str()))
        });
    }
    std::fs::create_dir_all(&o.out_dir)
        .with_context(|| format!("creating {}", o.out_dir.display()))?;
    let todo: Vec<(PathBuf, String)> = files
        .into_iter()
        .filter_map(|f| {
            let name = f.file_stem()?.to_string_lossy().into_owned();
            let id = library_id(&name, &o.voice);
            let seg = script::segment_path(&o.out_dir, &id);
            (o.force || !is_fresh(&seg, &f)).then_some((f, id))
        })
        .collect();
    if !todo.is_empty() {
        let (dir, stems): (PathBuf, Vec<String>) = (
            o.out_dir.clone(),
            todo.iter()
                .flat_map(|(_, id)| tmp_stems(&o.out_dir.join(script::audio_name(id))))
                .collect(),
        );
        signals::guard(
            Duration::from_secs(3600),
            || {},
            move |sig| {
                fsutil::remove_own_tmps(&dir, &stems);
                crate::log(&format!("library: interrupted by signal {sig}"));
            },
            |sig| 128 + sig,
        );
        // One voice model per RADIO_HOME: wait while the voice worker holds its model (it lets
        // go when idle), and keep the worker waiting while the library renders (`lock`).
        let _model = crate::lock::lock_logged(
            &crate::lock::model_path(&crate::cfgfile::radio_home()),
            "the voice worker",
        )?;
        let mut engine = Engine::load(&o.device)?;
        let mut failed = Vec::new();
        for (f, id) in &todo {
            let j = Jingle::load(f)?;
            println!("rendering {}", j.name);
            if let Err(e) = render_one(&mut engine, &j, id, o) {
                eprintln!("{}: {e:#}", j.name);
                failed.push(j.name.clone());
            }
        }
        if !failed.is_empty() {
            bail!("library: {} failed: {}", failed.len(), failed.join(", "));
        }
    }
    println!("library ready");
    Ok(())
}

fn render_one(engine: &mut Engine, j: &Jingle, id: &str, o: &LibraryOpts) -> Result<()> {
    if j.text.trim().is_empty() {
        bail!("nothing to say: text is empty");
    }
    let (voice, rate) = engine.speak_as(&j.text, &o.voice, None, lang::Mode::Auto)?;
    let audio_path = o.out_dir.join(script::audio_name(id));
    bake(&voice, rate, j.sting, o.tempo, &audio_path)?;
    let duration = audio::wav_duration(&audio_path)?;
    let lufs = match render::measure_lufs(&audio_path) {
        Ok(l) => (l * 10.0).round() / 10.0,
        Err(e) => {
            crate::log(&format!("loudness measure failed ({e:#}); reporting -16"));
            -16.0
        }
    };
    let seg = segment(j, id, duration, lufs);
    script::write_json_atomic(&script::segment_path(&o.out_dir, id), &seg)
}

/// `radio-voice jingle`: one jingle (any text) baked into `out`, nothing else written.
pub fn run_one(j: &Jingle, voice: &str, tempo: f64, device: &str, out: &Path) -> Result<()> {
    if j.text.trim().is_empty() {
        bail!("nothing to say: text is empty");
    }
    let (dir, stems) = (
        out.parent().unwrap_or(Path::new(".")).to_path_buf(),
        tmp_stems(out),
    );
    signals::guard(
        Duration::from_secs(3600),
        || {},
        move |sig| {
            fsutil::remove_own_tmps(&dir, &stems);
            crate::log(&format!("jingle: interrupted by signal {sig}"));
        },
        |sig| 128 + sig,
    );
    let mut engine = Engine::load(device)?;
    let (v, rate) = engine.speak_as(&j.text, voice, None, lang::Mode::Auto)?;
    bake(&v, rate, j.sting, tempo, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jingle_files() {
        let j = Jingle::parse("n", "# sting: flash\nFlash! News.\nMore.\n\n");
        assert_eq!(j.sting, Choice::Flash);
        assert_eq!(j.text, "Flash! News.\nMore.");
        assert_eq!(j.kind(), Kind::Breaking);
        let j = Jingle::parse("n", "Hello there.\n");
        assert_eq!((j.sting, j.kind()), (Choice::Chime, Kind::StationId));
        assert_eq!(Jingle::parse("n", "# sting:\nx").sting, Choice::Chime);
        assert_eq!(Jingle::parse("n", "# sting: none\nx").sting, Choice::None);
        assert_eq!(Jingle::parse("n", "# sting: gong\nx").sting, Choice::None);
        assert_eq!(
            Jingle::parse("n", "# a comment\n# sting: chime\nx").text,
            "x"
        );
    }

    #[test]
    fn every_library_jingle_parses_with_text() {
        let files = jingle_files(&default_jingles_dir()).unwrap();
        assert!(files.len() >= 6, "{files:?}");
        for f in files {
            let j = Jingle::load(&f).unwrap();
            assert!(!j.text.trim().is_empty(), "{}", j.name);
            assert!(!j.text.contains('#'), "{}", j.name);
        }
        let nf = Jingle::load(&default_jingles_dir().join("news-flash.txt")).unwrap();
        assert_eq!(nf.sting, Choice::Flash);
        let b = Jingle::load(&default_jingles_dir().join("back-to-music.txt")).unwrap();
        assert_eq!(b.sting, Choice::None);
        assert_eq!(library_id("intro", "B"), "lib-intro-B");
    }

    fn buzz(rate: u32, secs: f32) -> Vec<f32> {
        (0..(secs * rate as f32) as usize)
            .map(|i| {
                let t = i as f32 / rate as f32;
                0.2 * ((std::f32::consts::TAU * 140.0 * t).sin()
                    + 0.5 * (std::f32::consts::TAU * 700.0 * t).sin())
            })
            .collect()
    }

    /// The post-model pipeline with a synthetic voice: lengths per sting (tempo 1.05, no
    /// silences), -16 LUFS, 44.1 kHz mono, atomic, and a segment that validate.py accepts.
    #[test]
    fn bake_lays_out_stings_and_writes_a_valid_segment() {
        let dir = std::env::temp_dir().join(format!("rv-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rate = 24_000;
        let v = buzz(rate, 3.0);
        const CHIME: f64 = 1.74 + stings::GAP_S;
        const FLASH: f64 = 1.6 + stings::GAP_S + stings::GAP_S + 1.74;
        for (sting, extra) in [
            (Choice::Chime, CHIME),
            (Choice::Flash, FLASH),
            (Choice::None, 0.0),
        ] {
            let j = Jingle {
                name: format!("t-{}", sting.as_str()),
                sting,
                text: "Test.".into(),
            };
            let id = library_id(&j.name, "B");
            let out = dir.join(script::audio_name(&id));
            bake(&v, rate, sting, TEMPO, &out).unwrap();
            let d = audio::wav_duration(&out).unwrap();
            let expect = (3.0 + extra) / TEMPO;
            assert!((d - expect).abs() < 0.05, "{sting:?}: {d} vs {expect}");
            let lufs = render::measure_lufs(&out).unwrap();
            // One-pass loudnorm on a steady synthetic buzz lands within a few LU of -16; the
            // real jingles are checked against the shell renders (R11 A/B, within 0.5 LU).
            assert!((lufs + 16.0).abs() < 3.0, "{sting:?}: {lufs}");
            let r = hound::WavReader::open(&out).unwrap();
            assert_eq!((r.spec().sample_rate, r.spec().channels), (44_100, 1));
            let seg = segment(&j, &id, d, lufs);
            script::write_json_atomic(&script::segment_path(&dir, &id), &seg).unwrap();
            assert!(is_fresh(
                &script::segment_path(&dir, &id),
                &default_jingles_dir().join("intro.txt")
            ));
        }
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(left.iter().all(|n| !n.ends_with(".tmp")), "{left:?}");
        assert_eq!(left.len(), 6, "{left:?}");
        let v = Command::new("python3")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py"))
            .arg(&dir)
            .output();
        match v {
            Ok(v) if String::from_utf8_lossy(&v.stderr).contains("No module named") => {
                eprintln!("validate.py not run: no jsonschema")
            }
            Ok(v) => assert!(
                v.status.success(),
                "validate.py failed:\n{}",
                String::from_utf8_lossy(&v.stdout)
            ),
            Err(e) => eprintln!("validate.py not run: {e}"),
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
