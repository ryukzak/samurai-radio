//! `radio-writer setup`: six-step wizard (interactive with inquire, or fully driven by flags).

use crate::blog::{self, FeedCheck};
use crate::cfgfile::{self, RepoEntry};
use crate::config::{Config, EVENT_TOGGLES, EventsCfg};
use crate::gh::{self, GhCli};
use crate::github::{RepoInfo, list_org_repos, list_user_orgs};
use anyhow::{Context, Result, bail};
use chrono::{Duration, Utc};
use inquire::{Confirm, MultiSelect, Select, Text};
use std::io::IsTerminal;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct SetupArgs {
    pub orgs: Vec<String>,
    pub repos: Vec<String>,
    pub top_repos: Option<usize>,
    pub events: Option<Vec<String>>,
    pub bot_logins: Option<Vec<String>>,
    pub title_patterns: Option<Vec<String>>,
    pub labels: Option<Vec<String>>,
    pub exclude_repos: Vec<String>,
    pub blog_site: Option<String>,
    pub blog_url: Option<String>,
    pub no_blog: bool,
    pub yes: bool,
    pub preview_days: u32,
    pub no_preview: bool,
    pub show_dropped: bool,
    /// Look here for local clones of the chosen repos (None = don't).
    pub src_dir: Option<std::path::PathBuf>,
}

const DEFAULT_TOP_REPOS: usize = 5;
const RECENT_DAYS: i64 = 14;
const MAX_DEFAULT_CHECKED: usize = 10;

fn step(n: u8, title: &str) {
    println!("\n[{n}/6] {title}");
}

fn cancelled<T>(r: Result<T, inquire::InquireError>) -> Result<T> {
    r.map_err(|e| match e {
        inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted => {
            anyhow::anyhow!("setup cancelled; nothing saved")
        }
        other => anyhow::anyhow!(other),
    })
}

fn split_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// `name` -> `org/name` using the first org; `owner/name` unchanged.
pub fn qualify(repo: &str, orgs: &[String]) -> String {
    if repo.contains('/') || orgs.is_empty() {
        repo.to_string()
    } else {
        format!("{}/{repo}", orgs[0])
    }
}

/// The `n` most recently pushed public, non-archived, non-fork repos.
pub fn top_public(repos: &[RepoInfo], n: usize) -> Vec<String> {
    repos
        .iter()
        .filter(|r| !r.private && !r.archived && !r.fork)
        .take(n)
        .map(|r| r.full_name.clone())
        .collect()
}

pub fn run(home: &Path, args: &SetupArgs) -> Result<Config> {
    let interactive =
        !args.yes && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let cfg_path = cfgfile::path(home);
    let existing = cfgfile::load_or_exit(home)?;
    let mut cfg = existing.collectors();
    let api = GhCli;
    println!(
        "Samurai Radio writer setup  ({})",
        if interactive {
            "interactive"
        } else {
            "non-interactive"
        }
    );
    println!("Config: {}", cfg_path.display());

    // 1) Connect
    step(
        1,
        "Connect to GitHub (via the gh CLI; no tokens are read or stored)",
    );
    let login = gh::auth_status()?;
    println!("  ok: gh is signed in to github.com as {login}");

    // 2) Orgs and repos
    step(2, "Organizations and repositories");
    let my_orgs = list_user_orgs(&api).unwrap_or_default();
    let mut orgs: Vec<String> = if !args.orgs.is_empty() {
        args.orgs.clone()
    } else {
        cfg.github.orgs.clone()
    };
    if interactive {
        let preset: Vec<String> = if orgs.is_empty() && my_orgs.iter().any(|o| o == "HealthSamurai")
        {
            vec!["HealthSamurai".into()]
        } else {
            orgs.clone()
        };
        let mut options = my_orgs.clone();
        for o in &preset {
            if !options.contains(o) {
                options.push(o.clone());
            }
        }
        let defaults: Vec<usize> = options
            .iter()
            .enumerate()
            .filter(|(_, o)| preset.contains(o))
            .map(|(i, _)| i)
            .collect();
        orgs = if options.is_empty() {
            vec![]
        } else {
            cancelled(
                MultiSelect::new("Which orgs should the radio follow?", options)
                    .with_default(&defaults)
                    .prompt(),
            )?
        };
        let extra = cancelled(Text::new("Other orgs (comma-separated, blank for none):").prompt())?;
        orgs.extend(split_list(&extra));
    }
    if orgs.is_empty() {
        bail!("no org selected (pass --org NAME)");
    }
    println!("  orgs: {}", orgs.join(", "));

    let mut all_repos: Vec<RepoInfo> = Vec::new();
    for o in &orgs {
        let list = list_org_repos(&api, o, 3).with_context(|| format!("list repos of {o}"))?;
        println!("  {o}: {} repos visible", list.len());
        all_repos.extend(list);
    }
    all_repos.sort_by_key(|r| std::cmp::Reverse(r.pushed_at));

    let explicit: Vec<String> = args.repos.iter().map(|r| qualify(r, &orgs)).collect();
    let repos: Vec<String> = if interactive {
        let now = Utc::now();
        let preset: Vec<String> = if !explicit.is_empty() {
            explicit.clone()
        } else if !cfg.github.repos.is_empty() {
            cfg.github.repos.clone()
        } else {
            all_repos
                .iter()
                .filter(|r| {
                    !r.private
                        && !r.archived
                        && !r.fork
                        && r.pushed_at
                            .is_some_and(|p| now - p < Duration::days(RECENT_DAYS))
                })
                .take(MAX_DEFAULT_CHECKED)
                .map(|r| r.full_name.clone())
                .collect()
        };
        let labels: Vec<String> = all_repos
            .iter()
            .map(|r| {
                let mut tags = Vec::new();
                if r.private {
                    tags.push("private");
                }
                if r.archived {
                    tags.push("archived");
                }
                if r.fork {
                    tags.push("fork");
                }
                let pushed = r
                    .pushed_at
                    .map(|p| crate::util::ago(p, now))
                    .unwrap_or_else(|| "never".into());
                let tags = if tags.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", tags.join(", "))
                };
                format!("{:<45} pushed {pushed}{tags}", r.full_name)
            })
            .collect();
        let defaults: Vec<usize> = all_repos
            .iter()
            .enumerate()
            .filter(|(_, r)| preset.contains(&r.full_name))
            .map(|(i, _)| i)
            .collect();
        let picked = cancelled(
            MultiSelect::new(
                "Repos to watch (newest push first; type to filter, space to toggle):",
                labels,
            )
            .with_default(&defaults)
            .with_page_size(15)
            .with_formatter(&|picked| format!("{} repos selected", picked.len()))
            .raw_prompt(),
        )?;
        let mut v: Vec<String> = picked
            .into_iter()
            .map(|o| all_repos[o.index].full_name.clone())
            .collect();
        // Keep explicitly requested repos that were not in the listing (e.g. other owners).
        for r in explicit.iter().chain(cfg.github.repos.iter()) {
            if !all_repos.iter().any(|x| &x.full_name == r) && !v.contains(r) {
                v.push(r.clone());
            }
        }
        v
    } else if !explicit.is_empty() {
        explicit
    } else if let Some(n) = args.top_repos {
        top_public(&all_repos, n)
    } else if !cfg.github.repos.is_empty() {
        cfg.github.repos.clone()
    } else {
        top_public(&all_repos, DEFAULT_TOP_REPOS)
    };
    if repos.is_empty() {
        println!("  warning: no repos selected; only new-repo and blog events will be collected");
    }
    for r in &repos {
        let private = all_repos
            .iter()
            .find(|x| &x.full_name == r)
            .is_some_and(|x| x.private);
        println!("  watch: {r}{}", if private { "  [private]" } else { "" });
    }
    cfg.github.orgs = orgs;
    cfg.github.repos = repos;

    // Local clones of the chosen repos (local git news: branches, worktrees, commits, merges).
    let mut clones: Vec<(std::path::PathBuf, String)> = vec![];
    if let Some(src) = &args.src_dir {
        let found = new_clones(
            &existing.repos,
            &cfg.github.repos,
            &cfgfile::scan_clones(src),
        );
        if found.is_empty() {
            println!("  local clones: none new under {}", src.display());
        } else if interactive {
            let labels: Vec<String> = found
                .iter()
                .map(|(p, g)| format!("{}  ({g})", cfgfile::tilde(p)))
                .collect();
            let all: Vec<usize> = (0..labels.len()).collect();
            let picked = cancelled(
                MultiSelect::new(
                    "Local clones of these repos (for local git news):",
                    labels.clone(),
                )
                .with_default(&all)
                .prompt(),
            )?;
            clones = found
                .into_iter()
                .zip(labels)
                .filter(|(_, l)| picked.contains(l))
                .map(|(c, _)| c)
                .collect();
        } else {
            clones = found;
        }
        for (p, g) in &clones {
            println!("  local clone: {} ({g})", cfgfile::tilde(p));
        }
    }

    // 3) Event types
    step(3, "Event types");
    if let Some(names) = &args.events {
        cfg.events = EventsCfg::only(names)?;
    }
    if interactive {
        let labels: Vec<String> = EVENT_TOGGLES.iter().map(|(_, l)| l.to_string()).collect();
        let defaults: Vec<usize> = EVENT_TOGGLES
            .iter()
            .enumerate()
            .filter(|(_, (n, _))| cfg.events.get(n) == Some(true))
            .map(|(i, _)| i)
            .collect();
        let picked = cancelled(
            MultiSelect::new("Announce these event types:", labels)
                .with_default(&defaults)
                .raw_prompt(),
        )?;
        let names: Vec<String> = picked
            .iter()
            .map(|o| EVENT_TOGGLES[o.index].0.to_string())
            .collect();
        cfg.events = EventsCfg::only(&names)?;
    }
    for (n, l) in EVENT_TOGGLES {
        println!(
            "  [{}] {l} ({n})",
            if cfg.events.get(n) == Some(true) {
                "x"
            } else {
                " "
            }
        );
    }

    // 4) Never-announce rules
    step(4, "Never-announce rules");
    if let Some(v) = &args.bot_logins {
        cfg.filters.bot_logins = v.clone();
    }
    if let Some(v) = &args.title_patterns {
        cfg.filters.title_patterns = v.clone();
    }
    if let Some(v) = &args.labels {
        cfg.filters.labels = v.clone();
    }
    for r in &args.exclude_repos {
        let r = qualify(r, &cfg.github.orgs);
        if !cfg.filters.excluded_repos.contains(&r) {
            cfg.filters.excluded_repos.push(r);
        }
    }
    print_rules(&cfg);
    if interactive
        && !cancelled(
            Confirm::new("Keep these rules?")
                .with_default(true)
                .prompt(),
        )?
    {
        cfg.filters.bot_logins = ask_list(
            "Bot logins (any login ending in [bot] is always a bot):",
            &cfg.filters.bot_logins,
        )?;
        loop {
            let pats = ask_list(
                "Title patterns (case-insensitive regexes):",
                &cfg.filters.title_patterns,
            )?;
            let bad: Vec<_> = pats
                .iter()
                .filter(|p| regex::Regex::new(p).is_err())
                .cloned()
                .collect();
            if bad.is_empty() {
                cfg.filters.title_patterns = pats;
                break;
            }
            println!("  not a valid regex: {}", bad.join(", "));
        }
        cfg.filters.labels = ask_list("Blocking labels:", &cfg.filters.labels)?;
        cfg.filters.excluded_repos =
            ask_list("Excluded repos (owner/name):", &cfg.filters.excluded_repos)?
                .into_iter()
                .map(|r| qualify(&r, &cfg.github.orgs))
                .collect();
        print_rules(&cfg);
    }
    crate::filter::Filters::new(&cfg)?; // validate regexes before saving

    // 5) Blog
    step(5, "Blog feed");
    if let Some(site) = &args.blog_site {
        cfg.blog.site = site.clone();
    }
    if args.no_blog {
        cfg.blog.enabled = false;
        println!("  blog: off");
    } else if interactive {
        let on = cancelled(
            Confirm::new("Announce new blog posts?")
                .with_default(cfg.blog.enabled)
                .prompt(),
        )?;
        cfg.blog.enabled = on;
        if on {
            cfg.blog.feed_url = pick_feed_interactive(&cfg, args.blog_url.as_deref())?;
            if cfg.blog.feed_url.is_empty() {
                cfg.blog.enabled = false;
            }
        }
    } else {
        cfg.blog.enabled = true;
        let check = match &args.blog_url {
            Some(u) => blog::check_feed(u, "flag").map(|c| vec![c]),
            None if !cfg.blog.feed_url.is_empty() => {
                blog::check_feed(&cfg.blog.feed_url, "config").map(|c| vec![c])
            }
            None => {
                println!("  discovering feed at {} ...", cfg.blog.site);
                blog::discover(&cfg.blog.site)
            }
        };
        match check {
            Ok(found) => {
                print_feed(&found[0]);
                cfg.blog.feed_url = found[0].url.clone();
            }
            Err(e) => {
                println!("  warning: {e:#}; blog disabled");
                cfg.blog.enabled = false;
            }
        }
    }

    let entries = plan_repos(&existing.repos, &cfg.github.repos, &clones);
    let n = cfgfile::save_sources(home, &cfg, &entries)?;
    println!(
        "\nSaved [writer.sources] and [[writer.repos]] in {} ({n} change{}; other tables untouched)",
        cfg_path.display(),
        if n == 1 { "" } else { "s" }
    );

    // 6) Preview
    step(
        6,
        &format!(
            "Preview: replay the last {} days through the filters",
            args.preview_days
        ),
    );
    let go = if args.no_preview {
        false
    } else if interactive {
        cancelled(
            Confirm::new("Run the preview now?")
                .with_default(true)
                .prompt(),
        )?
    } else {
        true
    };
    if go {
        let now = Utc::now();
        let (ev, warnings) = crate::preview::live(&cfg, args.preview_days, now)?;
        let opts = crate::preview::Opts {
            show_dropped: args.show_dropped,
            ..crate::preview::Opts::for_stdout()
        };
        let days = args.preview_days;
        print!(
            "{}",
            crate::preview::report(&cfg, days, now, &ev, &warnings, &opts)
        );
    } else {
        println!(
            "  deferred: run `radio-writer preview --days {}`",
            args.preview_days
        );
    }
    Ok(cfg)
}

/// Clones (from [`cfgfile::scan_clones`]) of the chosen repos that no entry lists yet.
pub fn new_clones(
    existing: &[RepoEntry],
    chosen: &[String],
    scanned: &[(std::path::PathBuf, String)],
) -> Vec<(std::path::PathBuf, String)> {
    let known: std::collections::BTreeSet<std::path::PathBuf> = existing
        .iter()
        .flat_map(|e| e.local_paths())
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .collect();
    scanned
        .iter()
        .filter(|(p, g)| {
            chosen.iter().any(|c| c.eq_ignore_ascii_case(g))
                && !known.contains(&std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
        })
        .cloned()
        .collect()
}

/// The `[[writer.repos]]` list after the wizard: entries of chosen repos kept as they are (with
/// their paths), new ones added, unchosen GitHub repos dropped (their local paths stay, for
/// local news), path-only entries kept; `clones` join their repo's entry.
pub fn plan_repos(
    existing: &[RepoEntry],
    chosen: &[String],
    clones: &[(std::path::PathBuf, String)],
) -> Vec<RepoEntry> {
    let is = |a: &Option<String>, b: &str| a.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(b));
    let mut out: Vec<RepoEntry> = vec![];
    for e in existing {
        match &e.github {
            Some(g) if chosen.iter().any(|c| c.eq_ignore_ascii_case(g)) => out.push(e.clone()),
            Some(_) if !e.paths.is_empty() => out.push(RepoEntry {
                github: None,
                paths: e.paths.clone(),
            }),
            Some(_) => {}
            None => out.push(e.clone()),
        }
    }
    for c in chosen {
        if !out.iter().any(|e| is(&e.github, c)) {
            out.push(RepoEntry::github(c));
        }
    }
    for (p, g) in clones {
        if let Some(e) = out.iter_mut().find(|e| is(&e.github, g)) {
            let t = cfgfile::tilde(p);
            if !e.paths.contains(&t) {
                e.paths.push(t);
            }
        }
    }
    out
}

fn ask_list(msg: &str, current: &[String]) -> Result<Vec<String>> {
    let s = cancelled(
        Text::new(msg)
            .with_initial_value(&current.join(", "))
            .with_help_message("comma-separated")
            .prompt(),
    )?;
    Ok(split_list(&s))
}

fn print_rules(cfg: &Config) {
    let f = &cfg.filters;
    println!(
        "  bot authors:    {} + any login ending in [bot]{}",
        f.bot_logins.join(", "),
        if f.allow_bot_releases {
            " (releases published by CI bots are still announced)"
        } else {
            ""
        }
    );
    println!(
        "  title patterns: {}  (case-insensitive)",
        f.title_patterns.join("  ")
    );
    println!("  labels:         {}", f.labels.join(", "));
    println!(
        "  excluded repos: {}",
        if f.excluded_repos.is_empty() {
            "(none)".into()
        } else {
            f.excluded_repos.join(", ")
        }
    );
}

fn print_feed(c: &FeedCheck) {
    println!("  feed: {}  (found via {})", c.url, c.found_via);
    println!(
        "  test fetch ok: \"{}\", {} entries; latest:",
        c.title, c.entries
    );
    for (ts, t) in &c.latest {
        let d = ts
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "????-??-??".into());
        println!("    {d}  {}", crate::util::truncate(t, 90));
    }
}

fn pick_feed_interactive(cfg: &Config, flag_url: Option<&str>) -> Result<String> {
    let mut found: Vec<FeedCheck> = Vec::new();
    for u in flag_url
        .into_iter()
        .chain(Some(cfg.blog.feed_url.as_str()).filter(|u| !u.is_empty()))
    {
        if let Ok(c) = blog::check_feed(u, "config") {
            found.push(c);
        }
    }
    if found.is_empty() {
        println!("  discovering feed at {} ...", cfg.blog.site);
        match blog::discover(&cfg.blog.site) {
            Ok(v) => found = v,
            Err(e) => println!("  {e:#}"),
        }
    }
    loop {
        for c in &found {
            print_feed(c);
        }
        let mut options: Vec<String> = found.iter().map(|c| format!("Use {}", c.url)).collect();
        options.push("Enter a feed URL manually".into());
        options.push("Skip the blog".into());
        let pick = cancelled(Select::new("Blog feed:", options.clone()).raw_prompt())?;
        if pick.index < found.len() {
            return Ok(found[pick.index].url.clone());
        }
        if pick.index == options.len() - 1 {
            return Ok(String::new());
        }
        let u = cancelled(Text::new("Feed URL (RSS or Atom):").prompt())?;
        match blog::check_feed(u.trim(), "manual") {
            Ok(c) => found = vec![c],
            Err(e) => println!("  {e:#}"),
        }
    }
}
