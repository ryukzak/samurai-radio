//! The human-readable preview (T1b): grouped, wrapped, plain when piped. Offline, on the
//! committed real sample in tests/data with its recorded "now", so the output is stable.
//! Regenerate the snapshot after an intended change: `UPDATE_SNAPSHOTS=1 cargo test --test preview`.

use chrono::{DateTime, Duration, TimeZone, Utc};
use radio_writer::collect::{Evaluated, evaluate};
use radio_writer::config::Config;
use radio_writer::event::{Event, Kind, Source, stable_id};
use radio_writer::fixtures::Fixture;
use radio_writer::preview::{Opts, report, wrap};
use regex::Regex;
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthStr;

const DAYS: u32 = 30;

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn sample() -> (Config, DateTime<Utc>, Evaluated) {
    let fx = Fixture::load(&data()).expect("load tests/data");
    let now = fx.recorded_at;
    let got = fx.collect(&fx.cfg, now - Duration::days(DAYS as i64));
    let ev = evaluate(got.events, &fx.cfg, now).unwrap();
    (fx.cfg, now, ev)
}

fn render(opts: &Opts) -> String {
    let (cfg, now, ev) = sample();
    report(&cfg, DAYS, now, &ev, &[], opts)
}

/// Lines of the form "  ***  2d  ..." (one per shown item).
fn item_lines(text: &str) -> usize {
    let re = Regex::new(r"^  \*{1,3} +\d+[mhd]  \S").unwrap();
    text.lines().filter(|l| re.is_match(l)).count()
}

fn kinds_shown(ev: &Evaluated, cap: usize) -> usize {
    Kind::ALL
        .iter()
        .map(|k| {
            ev.kept
                .iter()
                .filter(|s| s.event.kind == *k)
                .count()
                .min(cap)
        })
        .sum()
}

#[test]
fn default_output_matches_snapshot() {
    let text = render(&Opts::default());
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/preview_default.txt");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let want =
        std::fs::read_to_string(&path).expect("snapshot missing: run with UPDATE_SNAPSHOTS=1");
    assert_eq!(
        text, want,
        "preview output changed; see tests/snapshots/preview_default.txt"
    );
}

#[test]
fn default_is_summary_grouped_top5_and_short_dropped_note() {
    let (_, _, ev) = sample();
    let text = render(&Opts::default());
    assert!(text.contains(&format!(
        "News:    {} would be announced, {} dropped:",
        ev.kept.len(),
        ev.dropped.len()
    )));
    for h in [
        "Blog posts (",
        "New repos (",
        "Releases (",
        "Merged pull requests (",
    ] {
        assert!(text.contains(&format!("\n{h}")), "missing heading {h}");
    }
    assert!(
        !text.contains("pr_merged") && !text.contains("blog_post"),
        "raw kinds leaked"
    );
    assert!(
        !text.contains("HealthSamurai/"),
        "org prefix should be dropped"
    );
    assert!(!text.contains("https://"), "no links by default");
    assert!(!text.contains("score 0."), "no exact scores by default");
    assert!(text.contains("more (use --all)"));
    assert_eq!(item_lines(&text), kinds_shown(&ev, 5));
    // Dropped: one paragraph, no list.
    assert!(text.contains("Dropped 6: 5 by bots (github-actions, dependabot), 1 routine title."));
    assert!(!text.contains("Version Packages"));
}

#[test]
fn all_shows_every_item() {
    let (_, _, ev) = sample();
    let text = render(&Opts {
        all: true,
        ..Default::default()
    });
    assert_eq!(item_lines(&text), ev.kept.len());
    assert!(!text.contains("use --all"));
}

#[test]
fn show_dropped_lists_each_with_its_rule() {
    let (_, _, ev) = sample();
    let text = render(&Opts {
        show_dropped: true,
        ..Default::default()
    });
    assert!(text.contains("Dropped: by bots (5)"));
    assert!(text.contains("Dropped: routine titles (1)"));
    assert_eq!(text.matches("Version Packages").count(), 4);
    assert!(text.contains("— dependabot[bot]"));
    assert!(text.contains(r"^\s*chore(\(.*?\))?!?:]"));
    assert!(!text.contains("Add --show-dropped"));
    assert!(ev.dropped.len() == 6);
}

#[test]
fn verbose_and_links_add_scores_and_urls() {
    let links = render(&Opts {
        links: true,
        ..Default::default()
    });
    assert!(links.contains("https://www.health-samurai.io/articles/2611-release"));
    assert!(!links.contains("score 0."));
    let v = render(&Opts {
        verbose: true,
        ..Default::default()
    });
    assert!(v.contains("score 0.62 · blog post; 2d old"));
    assert!(v.contains("https://"));
    assert!(v.contains("Repos:   hyper-fhir-studio"));
}

/// Every line fits the width and every title word appears whole.
fn check_wrapping(width: usize) {
    let (_, _, ev) = sample();
    let text = render(&Opts {
        width,
        all: true,
        show_dropped: true,
        ..Default::default()
    });
    for l in text.lines() {
        assert!(
            UnicodeWidthStr::width(l) <= width,
            "line wider than {width}: {l:?}"
        );
    }
    let tokens: std::collections::HashSet<&str> = text.split_whitespace().collect();
    for s in &ev.kept {
        for w in s.event.title.split_whitespace() {
            // Repo-created/first-contribution titles carry a prefix we strip; its words may be gone.
            if s.event.title.starts_with("New repo ")
                || s.event.title.starts_with("First contribution")
            {
                continue;
            }
            assert!(
                tokens.contains(w),
                "word {w:?} split or lost at width {width}"
            );
        }
    }
}

#[test]
fn wraps_to_width_80_without_splitting_words() {
    check_wrapping(80);
}

#[test]
fn wraps_to_width_160_without_splitting_words() {
    check_wrapping(160);
    // Wider terminal, fewer lines.
    let narrow = render(&Opts {
        width: 80,
        ..Default::default()
    });
    let wide = render(&Opts {
        width: 160,
        ..Default::default()
    });
    assert!(wide.lines().count() < narrow.lines().count());
}

#[test]
fn unicode_titles_wrap_by_display_width() {
    let title = "Обновление документации: résumé café 🎉 emoji 🚀 и ещё немного слов для переноса";
    for width in [20, 33, 47] {
        for line in wrap(title, width) {
            assert!(
                UnicodeWidthStr::width(line.as_str()) <= width,
                "{line:?} > {width}"
            );
        }
        let rejoined = wrap(title, width).join(" ");
        assert_eq!(rejoined, title, "wrap must not split or drop words");
    }
    // Through the whole renderer too.
    let now = Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap();
    let e = Event {
        id: stable_id(Source::Github, Kind::PrMerged, "x"),
        source: Source::Github,
        kind: Kind::PrMerged,
        repo: Some("acme/сервис".into()),
        actor: Some("Иван".into()),
        title: title.into(),
        url: "https://example.invalid/1".into(),
        ts: now - Duration::hours(3),
        labels: vec![],
        summary: None,
    };
    let cfg = Config::default();
    let ev = evaluate(vec![e], &cfg, now).unwrap();
    let text = report(
        &cfg,
        7,
        now,
        &ev,
        &[],
        &Opts {
            width: 40,
            ..Default::default()
        },
    );
    for l in text.lines() {
        assert!(UnicodeWidthStr::width(l) <= 40, "{l:?}");
    }
    assert!(text.contains("acme/сервис:"));
    assert!(text.contains("— Иван"));
}

#[test]
fn piped_output_has_no_ansi() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_radio-writer"))
        .args(["preview", "--fixtures"])
        .arg(data())
        .args(["--days", "30", "--show-dropped", "--all"])
        .env_remove("NO_COLOR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains('\x1b'), "ANSI escape in piped output");
    assert!(text.contains("Merged pull requests ("));
    // And the library emits colour only when asked.
    let colored = render(&Opts {
        color: true,
        ..Default::default()
    });
    assert!(colored.contains("\x1b[1m"));
}
