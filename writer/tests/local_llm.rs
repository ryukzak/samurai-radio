//! L1: the local backend with the real model (Qwen3-1.7B GGUF). Ignored by default: it needs
//! the 1.75 GB model (writer/scripts/fetch_llm.sh) and Metal. Run:
//!   cargo test --release --test local_llm -- --ignored --nocapture
#![cfg(all(feature = "local-llm", target_os = "macos"))]

use radio_writer::llm::{self, Llm, LlmCfg, Local, Reply};
use std::time::{Duration, Instant};

fn model_present() -> bool {
    llm::local::model_path("").is_ok_and(|p| p.is_file())
}

fn rss_mb() -> u64 {
    let o = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout)
        .trim()
        .parse::<u64>()
        .unwrap_or(0)
        / 1024
}

/// Lazy load, a reply of each shape, reuse without a second load, then the unload after
/// `idle_unload_secs`.
#[test]
#[ignore]
fn loads_lazily_replies_in_shape_and_unloads_when_idle() {
    if !model_present() {
        eprintln!("skip: no model (run writer/scripts/fetch_llm.sh)");
        return;
    }
    let cfg = LlmCfg {
        idle_unload_secs: 3,
        max_tokens: 200,
        ..LlmCfg::default()
    };
    let l = Local { cfg };
    assert!(
        !llm::local::loaded(),
        "nothing loaded before the first reply"
    );
    let before = rss_mb();

    let t = Instant::now();
    let w = l
        .complete(
            llm::SYSTEM_PROMPT,
            "Write a one-sentence station ident for Samurai Radio.",
            None,
        )
        .unwrap();
    let first = t.elapsed();
    let v: serde_json::Value = serde_json::from_str(&w).unwrap();
    assert!(v["text"].as_str().is_some_and(|s| !s.is_empty()), "{w}");
    assert!(
        v["title"].as_str().is_some_and(|s| s.chars().count() <= 60),
        "{w}"
    );
    assert!(llm::local::loaded());
    let loaded_rss = rss_mb();

    let t = Instant::now();
    let p = l
        .complete_as(
            Reply::Polish,
            "You polish radio copy. Reply with JSON {\"text\", \"title\", \"notes\"}.",
            "Polish: Ivan shipped the new player.",
            None,
        )
        .unwrap();
    let second = t.elapsed();
    let v: serde_json::Value = serde_json::from_str(&p).unwrap();
    assert!(v["notes"].is_string(), "{p}");

    std::thread::sleep(Duration::from_secs(5));
    assert!(!llm::local::loaded(), "unloaded after 3 s idle");
    let after = rss_mb();
    eprintln!(
        "first reply (with load) {:.2} s, second {:.2} s; RSS before {before} MB, loaded {loaded_rss} MB, after unload {after} MB",
        first.as_secs_f64(),
        second.as_secs_f64()
    );
    assert!(second < first, "the second reply reuses the loaded model");
}

/// A cancel flag ends a reply early with an error.
#[test]
#[ignore]
fn a_cancel_ends_the_reply() {
    if !model_present() {
        return;
    }
    let l = Local {
        cfg: LlmCfg {
            idle_unload_secs: 0,
            ..LlmCfg::default()
        },
    };
    let c = std::sync::atomic::AtomicBool::new(true);
    let e = l
        .complete(llm::SYSTEM_PROMPT, "Hello.", Some(&c))
        .unwrap_err();
    assert!(e.to_string().contains("cancelled"), "{e}");
    assert!(
        !llm::local::loaded(),
        "idle_unload_secs = 0: dropped right away"
    );
}

/// Load and unload six times (the watch worker will do this all day). Measured (L1): the first
/// unload returns everything (~300 MB left); from the second load on ~1.5 GB stays resident and
/// creeps ~15 MB a cycle, so this only guards against a full model leaking per cycle.
#[test]
#[ignore]
fn repeated_load_and_unload_does_not_grow() {
    if !model_present() {
        return;
    }
    let l = Local {
        cfg: LlmCfg {
            idle_unload_secs: 0,
            max_tokens: 64,
            ..LlmCfg::default()
        },
    };
    let mut after = vec![];
    for _ in 0..6 {
        l.complete(llm::SYSTEM_PROMPT, "A short station ident.", None)
            .unwrap();
        assert!(!llm::local::loaded());
        std::thread::sleep(Duration::from_secs(1));
        after.push(rss_mb());
    }
    eprintln!("RSS after each unload: {after:?} MB");
    assert!(after[5] < after[1] + 300, "{after:?}");
}
