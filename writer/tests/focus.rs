//! Breaking news follows the focus (the repo the user works in now); regular news comes from
//! every repo. Fake repos made with git in temp dirs, their git dirs' mtimes set with
//! `touch -t` relative to a fixed clock.

mod common;

use chrono::{DateTime, Duration, Local, Utc};
use common::{BIN, NO_BIN, git, rev_parse};
use radio_writer::cfgfile::{RepoEntry, WriterConfig};
use radio_writer::compose::{self, Ask};
use radio_writer::focus::{self, BreakingCfg, How, Mode};
use radio_writer::gitlog::{GitKind, Repo};
use radio_writer::news::{self, Gen};
use radio_writer::sources::Item;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

const WHO: (&str, &str) = ("Ada", "ada@example.invalid");
/// The fixed clock.
const NOW: &str = "2026-12-18T12:00:00Z";

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(NOW)
        .unwrap()
        .with_timezone(&Utc)
}

/// A repo on `main` with a merged branch (`feat`) at 11:00 of the fixed day; returns its path
/// and the first commit.
fn repo(root: &Path, name: &str) -> (PathBuf, String) {
    let r = root.join(name);
    std::fs::create_dir_all(&r).unwrap();
    let d = "2026-12-18T10:00:00Z";
    git(&r, WHO, d, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("README"), format!("{name}\n")).unwrap();
    git(&r, WHO, d, &["add", "-A"]);
    git(&r, WHO, d, &["commit", "-q", "-m", "init"]);
    let first = rev_parse(&r, "HEAD");
    git(&r, WHO, d, &["checkout", "-q", "-b", "feat"]);
    std::fs::write(r.join("README"), "b\n").unwrap();
    git(
        &r,
        WHO,
        d,
        &["commit", "-q", "-am", "feat: a better readme"],
    );
    git(&r, WHO, d, &["checkout", "-q", "main"]);
    let m = "2026-12-18T11:00:00Z";
    git(
        &r,
        WHO,
        m,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge feat: a better readme",
            "feat",
        ],
    );
    (r, first)
}

/// Every file and folder under `dir` last modified `minutes` before the fixed clock.
fn age(dir: &Path, minutes: i64) {
    let t = (now() - Duration::minutes(minutes))
        .with_timezone(&Local)
        .format("%Y%m%d%H%M.%S")
        .to_string();
    let out = Command::new("find")
        .arg(dir)
        .args(["-exec", "touch", "-t", &t, "{}", "+"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn entry(path: &Path, github: Option<&str>) -> RepoEntry {
    RepoEntry {
        github: github.map(String::from),
        paths: vec![path.display().to_string()],
    }
}

fn cfg(entries: Vec<RepoEntry>, b: BreakingCfg) -> WriterConfig {
    let mut c = WriterConfig::defaults(&Default::default());
    c.repos = entries;
    c.breaking = b;
    c
}

fn resolve(home: &Path, c: &WriterConfig, root: Option<&Path>) -> focus::Focus {
    focus::resolve(home, focus::repos(c, None), &c.breaking, root, now())
}

struct World {
    _t: tempfile::TempDir,
    home: PathBuf,
    alpha: PathBuf,
    alpha_first: String,
    beta: PathBuf,
    cfg: WriterConfig,
}

/// Two repos: alpha (path entry) and beta (GitHub o/beta + its clone), both idle for an hour.
fn world() -> World {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap();
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let (alpha, alpha_first) = repo(&root, "alpha");
    let (beta, _) = repo(&root, "beta");
    age(&alpha.join(".git"), 60);
    age(&beta.join(".git"), 60);
    let cfg = cfg(
        vec![entry(&alpha, None), entry(&beta, Some("o/beta"))],
        BreakingCfg::default(),
    );
    World {
        _t: t,
        home,
        alpha,
        alpha_first,
        beta,
        cfg,
    }
}

#[test]
fn auto_picks_the_most_recently_active_clone() {
    let w = world();
    age(&w.alpha.join(".git"), 10);
    age(&w.beta.join(".git"), 5);
    let f = resolve(&w.home, &w.cfg, None);
    assert_eq!(f.how, How::Auto);
    assert_eq!(f.name.as_deref(), Some("beta"));
    assert_eq!(f.label.as_deref(), Some("o/beta"));
    assert_eq!(f.clone.as_deref(), Some(w.beta.as_path()));
    assert_eq!(f.last_activity, Some(now() - Duration::minutes(5)));
    assert_eq!(f.line(), "breaking news: beta (auto)");
    assert!(f.why().starts_with("auto: last activity "), "{}", f.why());
    // alpha moves (a commit, a checkout: its index / HEAD / refs): the focus follows.
    std::fs::write(w.alpha.join(".git/index"), b"x").unwrap();
    age(&w.alpha.join(".git"), 1);
    assert_eq!(
        resolve(&w.home, &w.cfg, None).name.as_deref(),
        Some("alpha")
    );
}

#[test]
fn no_activity_in_the_window_means_no_focus() {
    let w = world();
    age(&w.alpha.join(".git"), 31);
    let f = resolve(&w.home, &w.cfg, None);
    assert_eq!(f.how, How::None);
    assert!(!f.is_some());
    assert_eq!(f.line(), "breaking news: none");
    assert!(f.why().contains("last 30 min"), "{}", f.why());
    // A wider window takes it in.
    let mut c = w.cfg.clone();
    c.breaking.focus_window_minutes = 45;
    assert_eq!(resolve(&w.home, &c, None).name.as_deref(), Some("alpha"));
    // Fetches do not count: a fresh refs/remotes and FETCH_HEAD leave the focus empty.
    std::fs::create_dir_all(w.beta.join(".git/refs/remotes/origin")).unwrap();
    std::fs::write(w.beta.join(".git/refs/remotes/origin/main"), "x\n").unwrap();
    std::fs::write(w.beta.join(".git/FETCH_HEAD"), "x\n").unwrap();
    age(&w.beta.join(".git/refs/remotes"), 1);
    age(&w.beta.join(".git/FETCH_HEAD"), 1);
    assert_eq!(resolve(&w.home, &w.cfg, None).how, How::None);
}

#[test]
fn a_pin_wins_until_cleared_or_expired() {
    let w = world();
    age(&w.beta.join(".git"), 2);
    let repos = focus::repos(&w.cfg, None);
    // A subfolder of the clone names its entry.
    std::fs::create_dir_all(w.alpha.join("src")).unwrap();
    let p = focus::pin(&w.home, &repos, &w.alpha.join("src"), None, now()).unwrap();
    assert_eq!(p.repo, w.alpha.display().to_string());
    let f = resolve(&w.home, &w.cfg, None);
    assert_eq!((f.how, f.name.as_deref()), (How::Pinned, Some("alpha")));
    assert_eq!(f.line(), "breaking news: alpha (pinned)");
    // focus.json is contracts/focus.v1.
    let j: Value =
        serde_json::from_str(&std::fs::read_to_string(focus::pin_path(&w.home)).unwrap()).unwrap();
    assert_eq!(j["v"], 1);
    assert_eq!(j["pinned_at"], NOW);
    assert!(j.get("expires_at").is_none());
    // Clear: back to auto (beta is the active one).
    assert!(focus::clear(&w.home).unwrap());
    assert!(!focus::clear(&w.home).unwrap());
    let f = resolve(&w.home, &w.cfg, None);
    assert_eq!((f.how, f.name.as_deref()), (How::Auto, Some("beta")));
    // A pin that expired is not used (and the why says so).
    focus::pin(
        &w.home,
        &repos,
        &w.alpha,
        Some(now() - Duration::minutes(1)),
        now() - Duration::hours(2),
    )
    .unwrap();
    let f = resolve(&w.home, &w.cfg, None);
    assert_eq!((f.how, f.name.as_deref()), (How::Auto, Some("beta")));
    assert!(f.why().contains("expired"), "{}", f.why());
    // A path of no entry: an error listing the repos.
    let other = w.home.join("elsewhere");
    std::fs::create_dir_all(&other).unwrap();
    let e = focus::pin(&w.home, &repos, &other, None, now()).unwrap_err();
    let msg = format!("{e:#}");
    assert!(msg.contains("no [[writer.repos]] entry has"), "{msg}");
    assert!(msg.contains("o/beta"), "{msg}");
}

#[test]
fn worktree_activity_counts_for_its_repo() {
    let w = world();
    let wt = w.alpha.parent().unwrap().join("alpha-feature");
    git(
        &w.alpha,
        WHO,
        "2026-12-18T10:00:00Z",
        &["worktree", "add", "-q", "-b", "work", wt.to_str().unwrap()],
    );
    age(&w.alpha.join(".git"), 60);
    age(&w.beta.join(".git"), 20);
    // Only the worktree's own git dir moved (a commit there touches its HEAD, index, logs).
    let gd = w.alpha.join(".git/worktrees/alpha-feature");
    assert!(gd.is_dir());
    age(&gd, 3);
    let f = resolve(&w.home, &w.cfg, None);
    assert_eq!((f.how, f.name.as_deref()), (How::Auto, Some("alpha")));
    assert_eq!(
        f.clone
            .as_deref()
            .map(|p| std::fs::canonicalize(p).unwrap()),
        Some(std::fs::canonicalize(&wt).unwrap())
    );
    // A pin by the worktree's path names its entry too.
    let p = focus::pin(&w.home, &focus::repos(&w.cfg, None), &wt, None, now()).unwrap();
    assert_eq!(p.repo, w.alpha.display().to_string());
}

#[test]
fn modes_station_root_and_off() {
    let w = world();
    age(&w.beta.join(".git"), 1);
    let mut c = w.cfg.clone();
    c.breaking.mode = Mode::StationRoot;
    let f = resolve(&w.home, &c, Some(&w.alpha));
    assert_eq!(
        (f.how, f.name.as_deref()),
        (How::StationRoot, Some("alpha"))
    );
    assert_eq!(f.line(), "breaking news: alpha (station root)");
    // A pin does not count there.
    focus::pin(&w.home, &focus::repos(&c, None), &w.beta, None, now()).unwrap();
    assert_eq!(resolve(&w.home, &c, Some(&w.alpha)).how, How::StationRoot);
    c.breaking.mode = Mode::Off;
    let f = resolve(&w.home, &c, Some(&w.alpha));
    assert_eq!((f.how, f.is_some()), (How::Off, false));
    assert_eq!(f.line(), "breaking news: off");
    // Off: a fresh merge of any repo is regular news.
    let g = gated(f);
    let e = merge_event(&w.alpha);
    let (s, _) = news::news(&g, &e, now());
    assert_eq!(s.kind, "news");
    assert!(!s.air_asap);
    assert!(
        s.sources
            .iter()
            .any(|x| x.title.contains("breaking news is off")),
        "{:?}",
        s.sources
    );
}

fn gated(f: focus::Focus) -> Gen {
    Gen {
        focus: Some(Arc::new(f)),
        ..Default::default()
    }
}

fn merge_event(repo: &Path) -> radio_writer::gitlog::GitEvent {
    let r = Repo::open(repo).unwrap();
    let ev = r.events(now() - Duration::days(1), now()).unwrap();
    ev.into_iter().find(|e| e.kind == GitKind::Merge).unwrap()
}

#[test]
fn breaking_only_for_the_focus_repo_and_its_item_leaves_the_news_pool() {
    let w = world();
    age(&w.alpha.join(".git"), 2);
    let f = resolve(&w.home, &w.cfg, None);
    assert_eq!(f.name.as_deref(), Some("alpha"));
    let g = gated(f);

    // alpha (the focus): breaking, air_asap, its inbox item id in the sources.
    let ea = merge_event(&w.alpha);
    assert!(ea.score >= g.breaking_score, "a fresh merge: {}", ea.score);
    let (sa, _) = news::news(&g, &ea, now());
    assert_eq!(sa.kind, "breaking");
    assert!(sa.air_asap);
    let sha = rev_parse(&w.alpha, "main");
    let item = format!("git:{}:sha:{}", w.alpha.display(), &sha[..7]);
    assert_eq!(sa.sources[0].id.as_deref(), Some(item.as_str()));

    // beta: the same kind of merge is regular news, the reason in its sources.
    let eb = merge_event(&w.beta);
    let (sb, _) = news::news(&g, &eb, now());
    assert_eq!(sb.kind, "news");
    assert!(!sb.air_asap);
    let note = &sb.sources.last().unwrap();
    assert_eq!(note.kind, "station");
    assert!(
        note.title
            .starts_with("regular news, not breaking: beta is not the breaking-news repo"),
        "{}",
        note.title
    );
    assert!(note.title.contains("alpha (auto)"), "{}", note.title);

    // Dedupe: the script that broke in uses the inbox's merge item, so the news slots (which
    // skip items used by a script that is not a slot's) do not repeat it.
    news::write_script(&w.home.join("scripts"), &sa).unwrap();
    let mut items = radio_writer::sources::git::items(
        &w.alpha.display().to_string(),
        None,
        std::slice::from_ref(&w.alpha),
        now() - Duration::days(1),
        now(),
    )
    .unwrap();
    radio_writer::sources::annotate(&mut items, &w.home, now());
    let it = items.iter().find(|i| i.id == item).expect("the merge item");
    assert_eq!(it.used_in.len(), 1, "{:?}", it.used_in);
    assert_eq!(it.used_in[0].script.as_deref(), Some(sa.id.as_str()));
    assert!(!sa.id.starts_with("slot-"));
}

fn hinted(id: &str, repo: &str) -> Item {
    Item {
        id: id.into(),
        source: "ci".into(),
        repo: Some(repo.into()),
        title: "CI red on main".into(),
        at: now() - Duration::minutes(3),
        score: 80,
        kind_hint: Some("breaking".into()),
        ..Default::default()
    }
}

#[test]
fn other_repos_breaking_hints_are_downgraded() {
    let w = world();
    age(&w.beta.join(".git"), 2);
    let g = gated(resolve(&w.home, &w.cfg, None));
    // beta (o/beta) is the focus: its red CI breaks in.
    let items = [hinted("ci:o/beta:run:1", "o/beta")];
    let (v, _) = compose::from_items(&g, &items, &Ask::default(), now());
    assert_eq!(v["kind"], "breaking");
    assert_eq!(v["air_asap"], true);
    // alpha's red CI: regular news, the reason in the sources.
    let label = w.alpha.display().to_string();
    let items = [hinted(&format!("ci:{label}:run:2"), &label)];
    let (v, _) = compose::from_items(&g, &items, &Ask::default(), now());
    assert_eq!(v["kind"], "news");
    assert!(v.get("air_asap").is_none());
    let note = v["sources"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(note["type"], "station");
    assert!(
        note["title"]
            .as_str()
            .unwrap()
            .contains("alpha is not the breaking-news repo"),
        "{note}"
    );
    // The user's explicit kind stands.
    let ask = Ask {
        kind: Some("breaking".into()),
        ..Default::default()
    };
    let (v, _) = compose::from_items(&g, &items, &ask, now());
    assert_eq!(v["kind"], "breaking");
    assert!(v.get("air_asap").is_none());
}

// ---------------------------------------------------------------- the CLI

fn writer(home: &Path, cwd: &Path, args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .arg("--home")
        .arg(home)
        .args(args)
        .current_dir(cwd)
        .env_remove("STATION_ROOT")
        .env("RADIO_WRITER_CLAUDE", NO_BIN)
        .env("RADIO_WRITER_GH", NO_BIN)
        .output()
        .unwrap()
}

fn config_toml(w: &World, extra: &str) {
    std::fs::write(
        w.home.join("config.toml"),
        format!(
            "[writer]\n[[writer.repos]]\npaths = [\"{}\"]\n[[writer.repos]]\ngithub = \"o/beta\"\npaths = [\"{}\"]\n{extra}",
            w.alpha.display(),
            w.beta.display()
        ),
    )
    .unwrap();
}

fn json_out(o: &std::process::Output) -> Value {
    assert!(
        o.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn focus_command_shows_pins_and_clears() {
    let w = world();
    config_toml(&w, "");
    age(&w.beta.join(".git"), 4);
    let cwd = w.home.clone();
    let v = json_out(&writer(&w.home, &cwd, &["focus", "--json", "--now", NOW]));
    assert_eq!(v["line"], "breaking news: beta (auto)");
    assert_eq!(v["how"], "auto");
    assert_eq!(v["label"], "o/beta");
    // Pin alpha for 2 h.
    let a = w.alpha.display().to_string();
    let o = writer(&w.home, &cwd, &["focus", &a, "--for", "2h", "--now", NOW]);
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(o.status.success(), "{text}");
    assert!(
        text.starts_with("breaking news: alpha (pinned)\n  pinned at "),
        "{text}"
    );
    let pin: Value =
        serde_json::from_str(&std::fs::read_to_string(w.home.join("state/focus.json")).unwrap())
            .unwrap();
    assert_eq!(pin["expires_at"], "2026-12-18T14:00:00Z");
    validate(&w.home.join("state"));
    let v = json_out(&writer(&w.home, &cwd, &["focus", "--json", "--now", NOW]));
    assert_eq!(
        (v["how"].as_str(), v["repo"].as_str()),
        (Some("pinned"), Some("alpha"))
    );
    // After the pin's end: auto again.
    let later = "2026-12-18T14:00:01Z";
    let v = json_out(&writer(&w.home, &cwd, &["focus", "--json", "--now", later]));
    assert_eq!(v["how"], "none"); // beta's activity is 2 h old by then
    // An unknown folder: exit 1, the repos listed.
    let o = writer(&w.home, &cwd, &["focus", "/", "--now", NOW]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("no [[writer.repos]] entry has /"), "{err}");
    // --clear: back to auto.
    let o = writer(&w.home, &cwd, &["focus", "--clear", "--now", NOW]);
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(text.starts_with("pin cleared"), "{text}");
    assert!(text.contains("breaking news: beta (auto)"), "{text}");
    assert!(!w.home.join("state/focus.json").exists());
    // Modes from config.toml.
    config_toml(&w, "[writer.breaking]\nmode = \"off\"\n");
    let v = json_out(&writer(&w.home, &cwd, &["focus", "--json", "--now", NOW]));
    assert_eq!(
        (v["how"].as_str(), v["mode"].as_str()),
        (Some("off"), Some("off"))
    );
    config_toml(&w, "[writer.breaking]\nmode = \"bogus\"\n");
    let o = writer(&w.home, &cwd, &["focus", "--now", NOW]);
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("writer.breaking.mode"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// What station.sh asks on a restart: the merge news is air_asap only when the repo is the focus.
#[test]
fn merge_news_air_asap_only_when_the_repo_is_the_focus() {
    let w = world();
    config_toml(&w, "");
    let cwd = w.home.clone();
    let a = w.alpha.display().to_string();
    let args = |out: &str| {
        vec![
            "git-news".to_string(),
            "--repo".into(),
            a.clone(),
            "--since-commit".into(),
            w.alpha_first.clone(),
            "--air-asap-if-focus".into(),
            "--offline".into(),
            "--now".into(),
            NOW.into(),
            "--out-dir".into(),
            out.into(),
        ]
    };
    let run = |home: &Path, out: &Path| -> Value {
        let a = args(out.to_str().unwrap());
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let o = writer(home, &cwd, &a);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let f = std::fs::read_dir(out)
            .unwrap()
            .flatten()
            .find(|f| f.file_name().to_string_lossy().ends_with(".script.json"))
            .expect("a script");
        serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap()
    };
    // alpha (the station's repo) is where the user works: the merge breaks in.
    age(&w.alpha.join(".git"), 1);
    let out1 = w.home.join("out1");
    let s = run(&w.home, &out1);
    assert_eq!(s["air_asap"], true, "{s}");
    assert_eq!(s["priority"], 95);
    validate(&out1);
    // The user works in beta now: the same merge is regular news (another home: the ledger
    // would skip it).
    let home2 = w.home.join("h2");
    std::fs::create_dir_all(&home2).unwrap();
    std::fs::copy(w.home.join("config.toml"), home2.join("config.toml")).unwrap();
    age(&w.alpha.join(".git"), 60);
    age(&w.beta.join(".git"), 1);
    let out2 = w.home.join("out2");
    let s = run(&home2, &out2);
    assert!(s.get("air_asap").is_none(), "{s}");
    assert_eq!(s["priority"], 50);
    let notes: Vec<&str> = s["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["title"].as_str())
        .collect();
    assert!(
        notes.iter().any(|n| n.starts_with(
            "regular news, not breaking: alpha is not the breaking-news repo; breaking news comes only from beta (auto)"
        )),
        "{notes:?}"
    );
    validate(&out2);
}

/// contracts/validate.py over a dir, when Python + jsonschema are available (dev tool only).
fn validate(dir: &Path) {
    let has = Command::new("python3")
        .args(["-c", "import jsonschema"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !has {
        eprintln!("python3 jsonschema not available: validate.py skipped");
        return;
    }
    let v = Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py");
    let out = Command::new("python3").arg(v).arg(dir).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "validate.py failed:\n{text}");
}
