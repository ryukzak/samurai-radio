//! The `am_1930s` ffmpeg chain from docs/voice-research.md section 3, verbatim.

use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

/// Last termination signal received while ffmpeg runs (0 = none).
static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    // Only an atomic store: async-signal-safe.
    SIGNAL.store(sig, Ordering::SeqCst);
}

/// Catch SIGINT/SIGTERM/SIGHUP so an interrupted run can stop ffmpeg and remove its `.tmp`
/// (a Ctrl-C reaches the whole process group; a `kill` may reach only this process).
fn catch_signals() {
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        let handler: extern "C" fn(libc::c_int) = on_signal;
        // SAFETY: the handler only performs an atomic store.
        unsafe { libc::signal(sig, handler as libc::sighandler_t) };
    }
}

/// Pink hiss bed (input 1).
pub const HISS_SRC: &str = "anoisesrc=color=pink:amplitude=0.02:sample_rate=22050:seed=7";
/// Random-impulse crackle (input 2).
pub const CRACKLE_SRC: &str = "aevalsrc='if(lt(random(0),0.0006),(random(1)-0.5)*0.9,0)':s=22050";
/// 60 Hz mains hum (input 3).
pub const HUM_SRC: &str = "sine=frequency=60:sample_rate=22050";

/// The voice branch of the filter graph, after the optional tempo stage.
pub const VOICE_CHAIN: &str = "aresample=22050,aformat=channel_layouts=mono,highpass=f=300:poles=2,highpass=f=300:poles=2,lowpass=f=3400:poles=2,lowpass=f=3400:poles=2,equalizer=f=1500:t=q:w=1.2:g=5,acompressor=threshold=0.08:ratio=6:attack=5:release=120:makeup=3,asoftclip=type=atan:threshold=0.7:oversample=4,acrusher=bits=10:samples=1:mix=0.25:mode=log:aa=1,aecho=in_gain=0.9:out_gain=0.25:delays=23|37:decays=0.35|0.2,vibrato=f=0.6:d=0.02";

/// Noise beds, mix and mastering.
pub const MIX_CHAIN: &str = "[1:a]highpass=f=400,lowpass=f=5000[hiss];[2:a]highpass=f=800,lowpass=f=6000[crk];[3:a]volume=0.006[hum];[v][hiss][crk][hum]amix=inputs=4:duration=first:weights='1 0.4 0.35 1':normalize=0,lowpass=f=4500,alimiter=limit=0.89,loudnorm=I=-16:TP=-1.5:LRA=7,aresample=44100";

/// Build the `-filter_complex` graph. `tempo` (e.g. 1.08) inserts a pitch-preserving `atempo`
/// before the chain, as the research suggests for a too-slow read.
pub fn filter_graph(tempo: Option<f64>) -> Result<String> {
    filter_graph_lufs(tempo, -16.0)
}

/// `atempo=<t>,` (empty for None), validated.
pub fn tempo_stage(tempo: Option<f64>) -> Result<String> {
    Ok(match tempo {
        None => String::new(),
        Some(t) if (0.5..=2.0).contains(&t) => format!("atempo={t},"),
        Some(t) => bail!("tempo {t} out of range 0.5..=2.0"),
    })
}

/// The same graph with the loudness target `lufs` instead of -16.
pub fn filter_graph_lufs(tempo: Option<f64>, lufs: f64) -> Result<String> {
    let tempo_stage = tempo_stage(tempo)?;
    let mix = MIX_CHAIN.replace("loudnorm=I=-16:", &format!("loudnorm=I={lufs}:"));
    Ok(format!("[0:a]{tempo_stage}{VOICE_CHAIN}[v];{mix}"))
}

/// Full ffmpeg argument list (without the program name). Output is 44.1 kHz mono s16 WAV,
/// forced with `-f wav` so it can be written to a `.tmp` name and renamed.
pub fn ffmpeg_args(input: &Path, output: &Path, tempo: Option<f64>) -> Result<Vec<String>> {
    ffmpeg_args_graph(input, output, filter_graph(tempo)?)
}

/// ffmpeg arguments for the chain with any `-filter_complex` graph built by this module.
pub fn ffmpeg_args_graph(input: &Path, output: &Path, graph: String) -> Result<Vec<String>> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.push(input.display().to_string());
    for src in [HISS_SRC, CRACKLE_SRC, HUM_SRC] {
        a.extend(["-f".into(), "lavfi".into(), "-i".into(), src.to_string()]);
    }
    a.extend(["-filter_complex".into(), graph]);
    a.extend(["-c:a".into(), "pcm_s16le".into(), "-f".into(), "wav".into()]);
    a.push(output.display().to_string());
    Ok(a)
}

/// Run the chain: `input` -> `output` (atomic: writes `<output>.tmp`, then renames).
pub fn apply(input: &Path, output: &Path, tempo: Option<f64>) -> Result<()> {
    if !input.exists() {
        bail!("input not found: {}", input.display());
    }
    let tmp = crate::audio::tmp_path(output);
    let args = ffmpeg_args(input, &tmp, tempo)?;
    catch_signals();
    let mut child = Command::new("ffmpeg")
        .args(&args)
        .spawn()
        .context("failed to start ffmpeg (is it on PATH?)")?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if SIGNAL.load(Ordering::SeqCst) != 0 {
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let sig = SIGNAL.load(Ordering::SeqCst);
    if sig != 0 {
        let _ = std::fs::remove_file(&tmp);
        eprintln!(
            "radio: interrupted by signal {sig}; {} not written",
            output.display()
        );
        std::process::exit(128 + sig);
    }
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        bail!("ffmpeg failed with {status}");
    }
    std::fs::rename(&tmp, output)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// The exact `-filter_complex` string from docs/voice-research.md section 3.
    const RESEARCH_GRAPH: &str = "[0:a]aresample=22050,aformat=channel_layouts=mono,highpass=f=300:poles=2,highpass=f=300:poles=2,lowpass=f=3400:poles=2,lowpass=f=3400:poles=2,equalizer=f=1500:t=q:w=1.2:g=5,acompressor=threshold=0.08:ratio=6:attack=5:release=120:makeup=3,asoftclip=type=atan:threshold=0.7:oversample=4,acrusher=bits=10:samples=1:mix=0.25:mode=log:aa=1,aecho=in_gain=0.9:out_gain=0.25:delays=23|37:decays=0.35|0.2,vibrato=f=0.6:d=0.02[v];[1:a]highpass=f=400,lowpass=f=5000[hiss];[2:a]highpass=f=800,lowpass=f=6000[crk];[3:a]volume=0.006[hum];[v][hiss][crk][hum]amix=inputs=4:duration=first:weights='1 0.4 0.35 1':normalize=0,lowpass=f=4500,alimiter=limit=0.89,loudnorm=I=-16:TP=-1.5:LRA=7,aresample=44100";

    #[test]
    fn graph_matches_research_doc_exactly() {
        assert_eq!(filter_graph(None).unwrap(), RESEARCH_GRAPH);
    }

    #[test]
    fn loudness_target_replaces_only_the_loudnorm_level() {
        let g = filter_graph_lufs(Some(1.05), -18.0).unwrap();
        assert_eq!(
            g,
            RESEARCH_GRAPH
                .replace("[0:a]", "[0:a]atempo=1.05,")
                .replace("loudnorm=I=-16:", "loudnorm=I=-18:")
        );
        assert_eq!(filter_graph_lufs(None, -16.0).unwrap(), RESEARCH_GRAPH);
    }

    #[test]
    fn tempo_is_inserted_first_and_validated() {
        let g = filter_graph(Some(1.08)).unwrap();
        assert!(g.starts_with("[0:a]atempo=1.08,aresample=22050,"));
        assert!(filter_graph(Some(3.0)).is_err());
        assert!(filter_graph(Some(0.1)).is_err());
    }

    #[test]
    fn args_have_inputs_in_order_and_wav_output() {
        let a = ffmpeg_args(
            &PathBuf::from("in put.wav"),
            &PathBuf::from("out.wav.tmp"),
            None,
        )
        .unwrap();
        // Paths are separate argv entries, so spaces need no quoting.
        let i_positions: Vec<_> = a
            .iter()
            .enumerate()
            .filter(|(_, s)| *s == "-i")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(i_positions.len(), 4);
        assert_eq!(a[i_positions[0] + 1], "in put.wav");
        assert_eq!(a[i_positions[1] + 1], HISS_SRC);
        assert_eq!(a[i_positions[2] + 1], CRACKLE_SRC);
        assert_eq!(a[i_positions[3] + 1], HUM_SRC);
        for p in &i_positions[1..] {
            assert_eq!(a[p - 2], "-f");
            assert_eq!(a[p - 1], "lavfi");
        }
        assert!(a.contains(&"-y".to_string()));
        assert!(a.contains(&"-nostdin".to_string()));
        let n = a.len();
        assert_eq!(
            a[n - 5..],
            ["-c:a", "pcm_s16le", "-f", "wav", "out.wav.tmp"].map(String::from)[..]
        );
        let fc = a.iter().position(|s| s == "-filter_complex").unwrap();
        assert_eq!(a[fc + 1], RESEARCH_GRAPH);
    }
}
