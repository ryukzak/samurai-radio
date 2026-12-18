//! Offline tests: replay the sanitized real HealthSamurai sample in tests/data (recorded by
//! `radio-writer dump-fixtures`) plus small synthetic cases. No network, no `gh`.

use chrono::{DateTime, Duration, TimeZone, Utc};
use radio_writer::blog;
use radio_writer::collect::{collect_all, evaluate, store_all};
use radio_writer::config::{Config, EventsCfg};
use radio_writer::event::{Event, Kind, Source, stable_id};
use radio_writer::filter::Filters;
use radio_writer::fixtures::Fixture;
use radio_writer::gh::{GhApi, sanitize};
use radio_writer::score::score;
use radio_writer::store::Store;
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;

fn fixture() -> Fixture {
    Fixture::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data"))
        .expect("load tests/data")
}

fn replay() -> (Fixture, Vec<Event>) {
    let fx = fixture();
    let got = fx.collect(&fx.cfg, fx.since());
    assert!(
        got.warnings.is_empty(),
        "replay warnings: {:?}",
        got.warnings
    );
    (fx, got.events)
}

fn ev(
    kind: Kind,
    repo: &str,
    actor: &str,
    title: &str,
    labels: &[&str],
    ts: DateTime<Utc>,
) -> Event {
    Event {
        id: stable_id(Source::Github, kind, &format!("{repo}:{title}")),
        source: Source::Github,
        kind,
        repo: Some(repo.into()),
        actor: Some(actor.into()),
        title: title.into(),
        url: format!("https://github.com/{repo}"),
        ts,
        labels: labels.iter().map(|s| s.to_string()).collect(),
        summary: None,
    }
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap()
}

// ---------- replay of the real sample ----------

#[test]
fn replay_real_sample_normalizes_events() {
    let (fx, events) = replay();
    assert!(
        events.len() >= 20,
        "expected a real sample, got {}",
        events.len()
    );
    let id_re = Regex::new(r"^[A-Za-z0-9._-]{1,120}$").unwrap();
    for e in &events {
        assert!(
            id_re.is_match(&e.id),
            "id {} must fit the script id pattern",
            e.id
        );
        assert!(
            e.ts >= fx.since() && e.ts <= fx.recorded_at,
            "{} outside window",
            e.id
        );
        assert!(!e.title.is_empty(), "{} has no title", e.id);
        assert!(e.url.starts_with("https://"), "{} url {}", e.id, e.url);
        if e.source == Source::Github {
            assert!(
                e.repo
                    .as_deref()
                    .is_some_and(|r| r.starts_with("HealthSamurai/"))
            );
        }
    }
    let kinds: std::collections::HashSet<Kind> = events.iter().map(|e| e.kind).collect();
    for k in [
        Kind::PrMerged,
        Kind::Release,
        Kind::RepoCreated,
        Kind::BlogPost,
    ] {
        assert!(kinds.contains(&k), "real sample should contain {k:?}");
    }
    // ids unique, sorted newest first
    let ids: std::collections::HashSet<&str> = events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids.len(), events.len());
    assert!(events.windows(2).all(|w| w[0].ts >= w[1].ts));
}

#[test]
fn ids_are_stable_across_runs() {
    let (fx, a) = replay();
    let b = fx.collect(&fx.cfg, fx.since()).events;
    assert_eq!(
        a.iter().map(|e| &e.id).collect::<Vec<_>>(),
        b.iter().map(|e| &e.id).collect::<Vec<_>>()
    );
    // A merged PR's id is derived from repo#number only, so retitling cannot duplicate it.
    let pr = a.iter().find(|e| e.kind == Kind::PrMerged).unwrap();
    let number = pr.url.rsplit('/').next().unwrap();
    let expected = stable_id(
        Source::Github,
        Kind::PrMerged,
        &format!("{}#{number}", pr.repo.as_ref().unwrap()),
    );
    assert_eq!(pr.id, expected);
}

#[test]
fn filters_drop_real_bots_and_chores() {
    let (fx, events) = replay();
    let ev = evaluate(events, &fx.cfg, fx.recorded_at).unwrap();
    let dropped =
        |pred: &dyn Fn(&Event) -> bool| ev.dropped.iter().filter(|(e, _)| pred(e)).count();
    // dependabot "Bump next ..." and the github-actions "Version Packages" PRs are real data.
    assert!(dropped(&|e| e.actor.as_deref() == Some("dependabot[bot]")) >= 1);
    assert!(dropped(&|e| e.title == "Version Packages") >= 1);
    assert!(dropped(&|e| e.title.to_lowercase().starts_with("chore:")) >= 1);
    for (e, why) in &ev.dropped {
        assert!(
            why.starts_with("bot author") || why.starts_with("title matches"),
            "{}: {why}",
            e.title
        );
    }
    let bump = Regex::new(r"(?i)\bbump\b").unwrap();
    for k in &ev.kept {
        let e = &k.event;
        let bot = e.actor.as_deref().is_some_and(|a| a.ends_with("[bot]"));
        assert!(
            !bot || e.kind == Kind::Release,
            "bot event kept: {} {:?}",
            e.title,
            e.actor
        );
        assert!(
            !e.title.to_lowercase().starts_with("chore"),
            "chore kept: {}",
            e.title
        );
        assert!(!bump.is_match(&e.title), "bump kept: {}", e.title);
    }
}

#[test]
fn bot_releases_follow_the_allow_flag() {
    let (fx, events) = replay();
    let mut cfg = fx.cfg.clone();
    let bot_releases = |cfg: &Config| {
        evaluate(events.clone(), cfg, fx.recorded_at)
            .unwrap()
            .kept
            .iter()
            .filter(|k| {
                k.event.kind == Kind::Release
                    && k.event
                        .actor
                        .as_deref()
                        .is_some_and(|a| a.ends_with("[bot]"))
            })
            .count()
    };
    assert!(bot_releases(&cfg) > 0, "sample has CI-published releases");
    cfg.filters.allow_bot_releases = false;
    assert_eq!(bot_releases(&cfg), 0);
}

#[test]
fn real_ranking_is_sensible() {
    let (fx, events) = replay();
    let ev = evaluate(events, &fx.cfg, fx.recorded_at).unwrap();
    assert!(
        ev.kept.windows(2).all(|w| w[0].score >= w[1].score),
        "ranked by score"
    );
    assert!(
        ev.kept
            .iter()
            .all(|k| (0.0..=1.0).contains(&k.score) && !k.reason.is_empty())
    );
    let top = &ev.kept[0].event;
    assert_ne!(
        top.kind,
        Kind::PrMerged,
        "a release/blog/new repo should outrank plain merged PRs"
    );
    let best_pr = ev
        .kept
        .iter()
        .filter(|k| k.event.kind == Kind::PrMerged)
        .map(|k| k.score)
        .fold(0.0, f64::max);
    let best_blog = ev
        .kept
        .iter()
        .filter(|k| k.event.kind == Kind::BlogPost)
        .map(|k| k.score)
        .fold(0.0, f64::max);
    assert!(best_blog > best_pr);
}

// ---------- synthetic filter cases ----------

#[test]
fn filters_rules_table() {
    let cfg = Config {
        filters: radio_writer::config::FiltersCfg {
            excluded_repos: vec!["HealthSamurai/secret-sauce".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    let f = Filters::new(&cfg).unwrap();
    let t = now();
    let r = "HealthSamurai/aidbox";
    let cases: Vec<(Event, Option<&str>)> = vec![
        (
            ev(Kind::PrMerged, r, "dependabot[bot]", "Update serde", &[], t),
            Some("bot author"),
        ),
        (
            ev(Kind::PrMerged, r, "renovate", "Update serde", &[], t),
            Some("bot author"),
        ),
        (
            ev(Kind::PrMerged, r, "Renovate[bot]", "Update serde", &[], t),
            Some("bot author"),
        ),
        (
            ev(Kind::PrMerged, r, "some-ci[bot]", "Nightly", &[], t),
            Some("bot author"),
        ),
        (
            ev(Kind::PrMerged, r, "github-actions", "Sync", &[], t),
            Some("bot author"),
        ),
        (
            ev(Kind::PrMerged, r, "alice", "chore: tidy", &[], t),
            Some("title matches"),
        ),
        (
            ev(Kind::PrMerged, r, "alice", "Chore(deps): tidy", &[], t),
            Some("title matches"),
        ),
        (
            ev(Kind::PrMerged, r, "alice", "BUMP version", &[], t),
            Some("title matches"),
        ),
        (
            ev(Kind::PrMerged, r, "alice", "[WIP] new parser", &[], t),
            Some("title matches"),
        ),
        (
            ev(Kind::PrMerged, r, "alice", "Fix CVE", &["Security"], t),
            Some("label"),
        ),
        (
            ev(
                Kind::PrMerged,
                r,
                "alice",
                "Partner deal",
                &["do-not-announce"],
                t,
            ),
            Some("label"),
        ),
        (
            ev(
                Kind::PrMerged,
                "HealthSamurai/secret-sauce",
                "alice",
                "Great feature",
                &[],
                t,
            ),
            Some("repo"),
        ),
        (
            ev(Kind::Push, r, "alice", "@alice pushed 3 commits", &[], t),
            Some("event type push is off"),
        ),
        (
            ev(Kind::Release, r, "github-actions[bot]", "v2.0.0", &[], t),
            None,
        ),
        // words that merely contain the patterns survive
        (
            ev(
                Kind::PrMerged,
                r,
                "alice",
                "Chorus of bumpers and wipers",
                &[],
                t,
            ),
            None,
        ),
        (
            ev(
                Kind::PrMerged,
                r,
                "alice",
                "Add bulk export",
                &["enhancement"],
                t,
            ),
            None,
        ),
        (
            ev(
                Kind::FirstContribution,
                r,
                "bob",
                "First contribution from @bob: Add docs",
                &[],
                t,
            ),
            None,
        ),
    ];
    for (e, want) in cases {
        let got = f.check(&e);
        match want {
            None => assert!(
                got.is_none(),
                "{:?} by {:?} should pass, got {got:?}",
                e.title,
                e.actor
            ),
            Some(w) => assert!(
                got.as_deref().is_some_and(|g| g.starts_with(w)),
                "{:?} by {:?}: want {w}, got {got:?}",
                e.title,
                e.actor
            ),
        }
    }
}

// ---------- scoring ----------

#[test]
fn scoring_order() {
    let t = now();
    let r = "HealthSamurai/aidbox";
    let s = |e: &Event| score(e, t).0;
    let major = ev(Kind::Release, r, "a", "Aidbox v3.0.0", &[], t);
    let minor = ev(Kind::Release, r, "a", "Aidbox v2.4.0", &[], t);
    let patch = ev(Kind::Release, r, "a", "Aidbox v2.4.1", &[], t);
    let pre = ev(
        Kind::Release,
        r,
        "a",
        "Aidbox v3.0.0-rc.1",
        &["prerelease"],
        t,
    );
    let feat = ev(Kind::PrMerged, r, "a", "feat: bulk export", &[], t);
    let plain = ev(Kind::PrMerged, r, "a", "Bulk export", &[], t);
    let docs = ev(Kind::PrMerged, r, "a", "docs: typo", &[], t);
    let old_plain = ev(
        Kind::PrMerged,
        r,
        "a",
        "Bulk export",
        &[],
        t - Duration::days(5),
    );
    assert!(s(&major) > s(&minor) && s(&minor) > s(&patch) && s(&patch) > s(&pre));
    assert!(s(&minor) > s(&feat) && s(&feat) > s(&plain) && s(&plain) > s(&docs));
    assert!(s(&plain) > s(&old_plain));
    let (_, why) = score(&major, t);
    assert!(why.contains("major version"), "{why}");
    for e in [
        &major, &minor, &patch, &pre, &feat, &plain, &docs, &old_plain,
    ] {
        assert!((0.0..=1.0).contains(&s(e)));
    }
}

// ---------- store / dedupe ----------

#[test]
fn store_dedupes_by_id_and_keeps_first_seen_at() {
    let (fx, events) = replay();
    let store = Store::open_in_memory().unwrap();
    let ev = evaluate(events.clone(), &fx.cfg, fx.recorded_at).unwrap();
    let first = store_all(&store, &ev, fx.recorded_at).unwrap();
    assert_eq!(first.new, events.len());
    assert_eq!(first.duplicate, 0);

    let later = fx.recorded_at + Duration::hours(2);
    let ev2 = evaluate(events.clone(), &fx.cfg, later).unwrap();
    let second = store_all(&store, &ev2, later).unwrap();
    assert_eq!(second.new, 0);
    assert_eq!(second.duplicate, events.len());
    assert_eq!(store.count().unwrap(), events.len());

    let rows = store.since(fx.since()).unwrap();
    assert_eq!(rows.len(), events.len());
    assert!(
        rows.iter().all(|r| r.seen_at == fx.recorded_at),
        "seen_at is the first sighting"
    );
    // Round trip of the event itself, and the stored verdicts.
    let by_id: std::collections::HashMap<_, _> = events.iter().map(|e| (e.id.clone(), e)).collect();
    for r in &rows {
        assert_eq!(&r.event, by_id[&r.event.id]);
        assert!(
            r.drop_reason.is_some() != r.score.is_some(),
            "either dropped or scored"
        );
    }
}

#[test]
fn collect_all_dedupes_within_a_batch() {
    struct Twice;
    impl GhApi for Twice {
        fn get(&self, path: &str) -> anyhow::Result<Value> {
            if path.contains("/pulls") {
                let pr = json!({"number": 7, "title": "Add X", "merged_at": "2026-12-17T10:00:00Z",
                    "updated_at": "2026-12-17T10:00:00Z", "user": {"login": "alice"},
                    "author_association": "MEMBER", "html_url": "https://github.com/o/r/pull/7", "labels": []});
                Ok(json!([pr.clone(), pr]))
            } else {
                Ok(json!([]))
            }
        }
    }
    let mut cfg = Config::default();
    cfg.github.repos = vec!["o/r".into(), "o/r".into()];
    cfg.blog.enabled = false;
    let got = collect_all(
        &Twice,
        &|_| unreachable!(),
        &cfg,
        now() - Duration::days(7),
        now() - Duration::days(7),
    );
    assert_eq!(
        got.events
            .iter()
            .filter(|e| e.kind == Kind::PrMerged)
            .count(),
        1
    );
}

#[test]
fn pagination_respects_caps_and_stops_at_window() {
    use std::sync::Mutex;
    struct Pages(Mutex<Vec<String>>);
    impl GhApi for Pages {
        fn get(&self, path: &str) -> anyhow::Result<Value> {
            self.0.lock().unwrap().push(path.to_string());
            let page: i64 = path.rsplit("page=").next().unwrap().parse().unwrap();
            // 2 items per page, each page one day older
            let ts = (Utc.with_ymd_and_hms(2026, 12, 18, 0, 0, 0).unwrap() - Duration::days(page))
                .to_rfc3339();
            Ok(json!([{"created_at": ts}, {"created_at": ts}]))
        }
    }
    let mut cfg = Config::default();
    cfg.github.per_page = 2;
    cfg.github.max_pages = 10;
    let api = Pages(Mutex::new(vec![]));
    let since = Utc.with_ymd_and_hms(2026, 12, 14, 12, 0, 0).unwrap();
    let items =
        radio_writer::github::paged(&api, "x/y", &cfg, None, Some(("created_at", since))).unwrap();
    assert_eq!(
        api.0.lock().unwrap().len(),
        4,
        "stops after the first page older than the window"
    );
    assert_eq!(items.len(), 8);
    cfg.github.max_pages = 2;
    let api = Pages(Mutex::new(vec![]));
    radio_writer::github::paged(&api, "x/y?a=1", &cfg, None, None).unwrap();
    assert_eq!(
        *api.0.lock().unwrap(),
        vec!["x/y?a=1&per_page=2&page=1", "x/y?a=1&per_page=2&page=2"]
    );
}

// ---------- config ----------

#[test]
fn config_round_trips() {
    let mut cfg = Config::default();
    cfg.github.orgs = vec!["HealthSamurai".into()];
    cfg.github.repos = vec![
        "HealthSamurai/aidbox-docs".into(),
        "HealthSamurai/fhirtone".into(),
    ];
    cfg.events.pushes = true;
    cfg.filters.title_patterns.push(r"^\[skip\]".into());
    cfg.filters.excluded_repos = vec!["HealthSamurai/internal".into()];
    cfg.blog.feed_url = "https://www.health-samurai.io/rss.xml".into();
    let text = cfg.to_toml().unwrap();
    assert_eq!(Config::from_toml(&text).unwrap(), cfg);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("writer.toml");
    cfg.save(&path).unwrap();
    assert!(
        !dir.path().join("writer.toml.tmp").exists(),
        "atomic write leaves no .tmp"
    );
    assert_eq!(Config::load(&path).unwrap(), cfg);

    // the committed fixture config also round-trips
    let fx = fixture();
    assert_eq!(
        Config::from_toml(&fx.cfg.to_toml().unwrap()).unwrap(),
        fx.cfg
    );
}

#[test]
fn partial_config_uses_defaults() {
    let cfg = Config::from_toml("[github]\nrepos = [\"HealthSamurai/fhirtone\"]\n").unwrap();
    assert_eq!(cfg.github.repos, vec!["HealthSamurai/fhirtone"]);
    assert_eq!(cfg.events, EventsCfg::default());
    assert!(cfg.events.releases && cfg.events.merged_prs && cfg.events.new_repos);
    assert!(cfg.events.first_time_contributors && cfg.events.closed_milestones);
    assert!(!cfg.events.pushes && !cfg.events.comments && !cfg.events.ci_runs);
    assert!(cfg.filters.bot_logins.contains(&"dependabot".to_string()));
    assert!(EventsCfg::only(&["releases".into(), "nonsense".into()]).is_err());
    let only = EventsCfg::only(&["releases".into(), "ci_runs".into()]).unwrap();
    assert!(only.releases && only.ci_runs && !only.merged_prs);
}

// ---------- blog ----------

#[test]
fn blog_fixture_parses_without_emails() {
    let fx = fixture();
    let xml = fx.blog_xml.as_ref().expect("tests/data/blog.xml");
    let all = blog::parse_feed(xml, Utc.with_ymd_and_hms(2000, 1, 1, 0, 0, 0).unwrap()).unwrap();
    assert!(all.len() >= 5);
    for e in &all {
        assert_eq!(e.kind, Kind::BlogPost);
        assert!(
            !e.url.contains("utm_"),
            "tracking params stripped: {}",
            e.url
        );
        assert!(
            e.actor.as_deref().is_none_or(|a| !a.contains('@')),
            "no emails as actor: {:?}",
            e.actor
        );
    }
    assert!(
        all.iter().any(|e| e.actor.is_some()),
        "author names extracted"
    );
}

#[test]
fn feed_discovery_from_html() {
    let html = r#"<html><head>
      <link rel="stylesheet" href="/x.css">
      <link rel="alternate" type="application/rss+xml" title="Health Samurai" href="/rss.xml" />
      <link type='application/atom+xml' href='https://cdn.example.com/atom.xml' rel='alternate'>
    </head></html>"#;
    assert_eq!(
        blog::feed_links_in_html("https://www.health-samurai.io/", html),
        vec![
            "https://www.health-samurai.io/rss.xml",
            "https://cdn.example.com/atom.xml"
        ]
    );
    assert_eq!(
        blog::clean_url("https://x.io/a?utm_source=rss&utm_medium=feed"),
        "https://x.io/a"
    );
    assert_eq!(
        blog::clean_url("https://x.io/a?id=3&utm_source=rss"),
        "https://x.io/a?id=3"
    );
    assert_eq!(
        blog::author_name("author", Some("noreply@x.io (Jane Doe)")).as_deref(),
        Some("Jane Doe")
    );
    assert_eq!(blog::author_name("jane@x.io", None), None);
}

#[test]
fn atom_feeds_parse_too() {
    let atom = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title>T</title><id>urn:t</id><updated>2026-12-17T00:00:00Z</updated>
<entry><title>Hello Atom</title><id>urn:e1</id><link href="https://x.io/p1?utm_source=a"/>
<updated>2026-12-17T09:00:00Z</updated><author><name>Ann</name></author><category term="News"/></entry>
</feed>"#;
    let v = blog::parse_feed(atom, now() - Duration::days(7)).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].title, "Hello Atom");
    assert_eq!(v[0].url, "https://x.io/p1");
    assert_eq!(v[0].actor.as_deref(), Some("Ann"));
    assert_eq!(v[0].labels, vec!["News"]);
    assert!(
        blog::parse_feed(atom, now()).unwrap().is_empty(),
        "older than the window"
    );
}

// ---------- sanitizing ----------

#[test]
fn sanitize_strips_private_and_secrets() {
    let raw = json!([
        {"full_name": "o/public", "private": false, "owner": {"login": "o", "avatar_url": "x"},
         "url": "https://api.github.com/repos/o/public", "html_url": "https://github.com/o/public",
         "issues_url": "https://api.github.com/x", "body": "ping me at jane@example.com, token ghp_abcdefghijklmnopqrstuvwxyz0123"},
        {"full_name": "o/secret", "private": true},
        {"type": "PushEvent", "public": false},
    ]);
    let s = sanitize(&raw);
    let a = s.as_array().unwrap();
    assert_eq!(a.len(), 1);
    let o = &a[0];
    assert!(o.get("owner").is_none() && o.get("url").is_none() && o.get("issues_url").is_none());
    assert_eq!(o["html_url"], "https://github.com/o/public");
    let body = o["body"].as_str().unwrap();
    assert!(
        !body.contains("jane@example.com") && !body.contains("ghp_"),
        "{body}"
    );
}

#[test]
fn committed_fixtures_hold_no_secrets() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let token = Regex::new(r"gh[pousr]_[A-Za-z0-9_]{8,}|github_pat_").unwrap();
    let email = Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap();
    for f in ["github.json", "blog.xml", "writer.toml"] {
        let text = std::fs::read_to_string(dir.join(f)).unwrap();
        assert!(!token.is_match(&text), "{f} contains a token-shaped string");
        for m in email.find_iter(&text) {
            assert_eq!(
                m.as_str(),
                "author@redacted.invalid",
                "{f} contains an email"
            );
        }
        assert!(
            !text.contains("\"private\": true"),
            "{f} contains a private repo"
        );
    }
}

#[test]
fn preview_render_lists_kept_and_dropped() {
    let (fx, events) = replay();
    let ev = evaluate(events, &fx.cfg, fx.recorded_at).unwrap();
    let opts = radio_writer::preview::Opts {
        show_dropped: true,
        verbose: true,
        ..Default::default()
    };
    let text = radio_writer::preview::render(&ev, &fx.cfg, fx.recorded_at, &opts);
    assert!(text.contains(&format!("Dropped {}:", ev.dropped.len())));
    assert!(text.contains("score "));
    assert!(text.contains("— dependabot[bot] [bot author dependabot[bot]]"));
}
