//! L1/L2: the local backend with the real model. Ignored by default: it needs a model
//! (writer/scripts/fetch_llm.sh; `RADIO_WRITER_TEST_MODEL`, default the recommended one) and
//! Metal. The tests take turns (one model in memory at a time; a lock, and `make test-local`
//! also passes --test-threads=1):
//!   cargo test --release --test local_llm -- --ignored --nocapture --test-threads=1
#![cfg(all(feature = "local-llm", target_os = "macos"))]

use radio_writer::llm::local::{self, Mode};
use radio_writer::llm::{self, Llm, LlmCfg, Local, Reply};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// One test at a time: the model slot, the child and the memory figures are process-wide.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    local::stop();
    g
}

fn model() -> String {
    std::env::var("RADIO_WRITER_TEST_MODEL").unwrap_or_default()
}

fn model_present() -> bool {
    let ok = local::model_path(&model()).is_ok_and(|p| p.is_file());
    if !ok {
        eprintln!("skip: no model (run writer/scripts/fetch_llm.sh)");
    }
    ok
}

fn cfg() -> LlmCfg {
    LlmCfg {
        model: model(),
        ..LlmCfg::default()
    }
}

fn in_process(cfg: LlmCfg) -> Local {
    Local {
        cfg,
        mode: Mode::InProcess,
        guard: false,
    }
}

fn in_child(cfg: LlmCfg) -> Local {
    Local {
        cfg,
        mode: Mode::Child(env!("CARGO_BIN_EXE_radio-writer").into()),
        guard: false,
    }
}

fn rss_mb() -> u64 {
    local::rss_mb_of(std::process::id())
}

/// Lazy load, a reply of each shape, reuse without a second load, then the unload after
/// `idle_unload_secs`.
#[test]
#[ignore]
fn loads_lazily_replies_in_shape_and_unloads_when_idle() {
    let _g = serial();
    if !model_present() {
        return;
    }
    let l = in_process(LlmCfg {
        idle_unload_secs: 3,
        ..cfg()
    });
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
    assert!(v["title"].as_str().is_some_and(|s| !s.is_empty()), "{w}");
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

    let ph = l
        .complete_as(
            Reply::WordsPhrase,
            llm::SYSTEM_PROMPT,
            "One sentence of news: the player track was merged. End with a phrase in Russian.",
            None,
        )
        .unwrap();
    let (words, _) = llm::split_reply(&ph);
    assert!(words.contains("\nPHRASE: "), "{ph}");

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
    let _g = serial();
    if !model_present() {
        return;
    }
    let l = in_process(LlmCfg {
        idle_unload_secs: 0,
        ..cfg()
    });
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

/// Load and unload six times in-process. Measured (L1): the first unload returns everything
/// (~300 MB left); from the second load on ~1.5 GB stays resident and creeps ~15 MB a cycle,
/// so this only guards against a full model leaking per cycle (the reason for `llm-serve`).
#[test]
#[ignore]
fn repeated_load_and_unload_does_not_grow() {
    let _g = serial();
    if !model_present() {
        return;
    }
    let l = in_process(LlmCfg {
        idle_unload_secs: 0,
        max_tokens: 64,
        ..cfg()
    });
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

/// L2: the model in its `llm-serve` child. The writer stays small, the child answers, it is
/// reused while warm, and it exits after its idle time, giving all of its memory back.
#[test]
#[ignore]
fn the_child_answers_stays_warm_and_exits_when_idle() {
    let _g = serial();
    if !model_present() {
        return;
    }
    let l = in_child(LlmCfg {
        idle_unload_secs: 3,
        max_tokens: 200,
        ..cfg()
    });
    // (The in-process tests before this one leave ~2 GB in this test process: measure growth.)
    let before = rss_mb();
    let w = l
        .complete(llm::SYSTEM_PROMPT, "A one-sentence station ident.", None)
        .unwrap();
    assert!(serde_json::from_str::<serde_json::Value>(&w).is_ok(), "{w}");
    let s1 = local::last_stats().unwrap();
    let pid = s1.pid.expect("a child answered");
    assert!(s1.load_secs.is_some() && s1.spawn_secs.is_some(), "{s1:?}");
    assert!(local::loaded());
    let child_rss = local::rss_mb_of(pid);
    let mine = rss_mb();
    l.complete(llm::SYSTEM_PROMPT, "Another ident.", None)
        .unwrap();
    let s2 = local::last_stats().unwrap();
    assert_eq!(s2.pid, Some(pid), "the warm child is reused");
    assert_eq!(s2.load_secs, None, "no second load");
    std::thread::sleep(Duration::from_secs(5));
    assert!(!local::loaded(), "the child exited after 3 s idle");
    assert_eq!(local::rss_mb_of(pid), 0, "its memory is gone");
    eprintln!(
        "child pid {pid}: load {:.2} s, RSS {child_rss} MB (peak {} MB); writer RSS {before} -> {mine} MB",
        s1.load_secs.unwrap(),
        s1.peak_mb
    );
    assert!(
        mine < before + 200,
        "the writer never maps the model ({before} -> {mine} MB)"
    );
}

/// L2: concurrent replies take turns (the L1 in-process slot failed one with "channel
/// closed"); each one's timeout counts its wait.
#[test]
#[ignore]
fn concurrent_replies_take_turns() {
    let _g = serial();
    if !model_present() {
        return;
    }
    for l in [
        in_child(LlmCfg {
            idle_unload_secs: 0,
            max_tokens: 120,
            ..cfg()
        }),
        in_process(LlmCfg {
            idle_unload_secs: 0,
            max_tokens: 120,
            ..cfg()
        }),
    ] {
        let l = Arc::new(l);
        let hs: Vec<_> = (0..3)
            .map(|i| {
                let l = l.clone();
                std::thread::spawn(move || {
                    l.complete(
                        llm::SYSTEM_PROMPT,
                        &format!("Station ident number {i}, one sentence."),
                        None,
                    )
                })
            })
            .collect();
        for h in hs {
            let r = h.join().unwrap();
            assert!(r.is_ok(), "{:?}: {r:?}", l.mode);
        }
        assert!(!local::loaded(), "idle 0: gone after the replies");
    }
}

/// L2: the timeout covers starting the child and loading the model: a cold child with a
/// 1 s budget times out, and is killed.
#[test]
#[ignore]
fn the_timeout_covers_the_load() {
    let _g = serial();
    if !model_present() {
        return;
    }
    let l = in_child(LlmCfg {
        timeout_secs: 1,
        ..cfg()
    });
    let t = Instant::now();
    let e = l
        .complete(llm::SYSTEM_PROMPT, "Hello.", None)
        .unwrap_err()
        .to_string();
    assert!(e.contains("timed out"), "{e}");
    assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
    assert!(!local::loaded(), "the child was killed");
}
