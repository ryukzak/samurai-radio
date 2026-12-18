//! Human-readable preview of what would be announced: a short summary, then the news grouped
//! by kind (best first), then a one-paragraph note on what was dropped. One renderer for
//! `preview` (live, `--from-db`, `--fixtures`) and the setup wizard's last step.

use crate::collect::Evaluated;
use crate::config::Config;
use crate::event::{Event, Kind};
use crate::score::Scored;
use crate::util::one_line;
use chrono::{DateTime, Utc};
use std::fmt::Write;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// How to render. `Default` is the plain, 100-column, top-5-per-group view.
#[derive(Debug, Clone)]
pub struct Opts {
    /// Terminal width in columns.
    pub width: usize,
    /// ANSI bold/colour.
    pub color: bool,
    /// Show every item, not just the top `per_group` of each kind.
    pub all: bool,
    pub per_group: usize,
    /// List every dropped event (otherwise one summary paragraph).
    pub show_dropped: bool,
    /// Exact score + reason under each item, the repo list, and links.
    pub verbose: bool,
    /// URL under each item.
    pub links: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            width: 100,
            color: false,
            all: false,
            per_group: 5,
            show_dropped: false,
            verbose: false,
            links: false,
        }
    }
}

impl Opts {
    /// Defaults for stdout: width from `COLUMNS` (else the terminal, else 100); colour only
    /// when stdout is a terminal and `NO_COLOR` is unset.
    pub fn for_stdout() -> Self {
        // SAFETY: isatty only inspects the fd.
        let tty = unsafe { libc::isatty(1) } == 1;
        let width = std::env::var("COLUMNS")
            .ok()
            .and_then(|c| c.trim().parse::<usize>().ok())
            .filter(|w| *w > 0)
            .or_else(|| if tty { term_width() } else { None })
            .unwrap_or(100);
        Opts {
            width,
            color: tty && std::env::var_os("NO_COLOR").is_none(),
            ..Opts::default()
        }
    }
}

fn term_width() -> Option<usize> {
    // SAFETY: TIOCGWINSZ fills a plain struct we own.
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) } == 0;
    (ok && ws.ws_col > 0).then_some(ws.ws_col as usize)
}

// ---------- kinds in plain English ----------

/// Group order: the rarest, most radio-worthy kinds first.
const ORDER: [Kind; 9] = [
    Kind::BlogPost,
    Kind::RepoCreated,
    Kind::FirstContribution,
    Kind::Release,
    Kind::MilestoneClosed,
    Kind::PrMerged,
    Kind::Push,
    Kind::Comment,
    Kind::CiRun,
];

/// (heading, singular, plural)
fn names(k: Kind) -> (&'static str, &'static str, &'static str) {
    match k {
        Kind::BlogPost => ("Blog posts", "blog post", "blog posts"),
        Kind::RepoCreated => ("New repos", "new repo", "new repos"),
        Kind::FirstContribution => (
            "First contributions",
            "first contribution",
            "first contributions",
        ),
        Kind::Release => ("Releases", "release", "releases"),
        Kind::MilestoneClosed => ("Closed milestones", "closed milestone", "closed milestones"),
        Kind::PrMerged => ("Merged pull requests", "merged PR", "merged PRs"),
        Kind::Push => ("Pushes", "push", "pushes"),
        Kind::Comment => ("Comments", "comment", "comments"),
        Kind::CiRun => ("CI runs", "CI run", "CI runs"),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

// ---------- small text helpers ----------

/// "45m", "15h", "2d".
fn age(ts: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - ts).num_seconds().max(0);
    if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86400)
    }
}

/// Strength marker for a score in [0, 1].
fn strength(score: f64) -> &'static str {
    if score >= 0.6 {
        "***"
    } else if score >= 0.45 {
        "**"
    } else {
        "*"
    }
}

/// `owner/name` -> `name` when `owner` is a configured org.
fn short_repo(repo: &str, cfg: &Config) -> String {
    match repo.split_once('/') {
        Some((owner, name))
            if cfg
                .github
                .orgs
                .iter()
                .any(|o| o.eq_ignore_ascii_case(owner)) =>
        {
            name.to_string()
        }
        _ => repo.to_string(),
    }
}

/// The title without the prefix the collector adds that the group heading already says.
fn display_title(e: &Event) -> String {
    let t = one_line(&e.title);
    let strip = match e.kind {
        Kind::RepoCreated => t.starts_with("New repo "),
        Kind::FirstContribution => t.starts_with("First contribution from "),
        _ => false,
    };
    if strip && let Some((_, rest)) = t.split_once(": ") {
        return rest.to_string();
    }
    if e.kind == Kind::RepoCreated
        && let Some(name) = t.strip_prefix("New repo ")
    {
        // No description: the repo name alone is the news.
        return name.rsplit('/').next().unwrap_or(name).to_string();
    }
    t
}

/// The person worth naming: not a bot, not the org itself.
fn person(e: &Event) -> Option<String> {
    let a = e.actor.as_deref()?.trim();
    if a.is_empty() || a.to_ascii_lowercase().ends_with("[bot]") {
        return None;
    }
    if let Some(repo) = &e.repo
        && repo
            .split('/')
            .next()
            .is_some_and(|o| o.eq_ignore_ascii_case(a))
    {
        return None;
    }
    Some(a.to_string())
}

// ---------- styling ----------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
    Plain,
    Bold,
    Dim,
    Strong,
}

fn paint(s: &str, st: Style, color: bool) -> String {
    let code = match st {
        _ if !color || s.is_empty() => return s.to_string(),
        Style::Plain => return s.to_string(),
        Style::Bold => "1",
        Style::Dim => "2",
        Style::Strong => "1;32",
    };
    format!("\x1b[{code}m{s}\x1b[0m")
}

// ---------- wrapping ----------

type Words = Vec<(String, Style)>;

/// Word-wrap styled words to `width` display columns. A word is never split unless it alone
/// is wider than the whole line. Returns lines of `(text, style)` runs, without indentation.
fn wrap_words(words: &[(String, Style)], width: usize) -> Vec<Words> {
    let width = width.max(8);
    let mut lines: Vec<Words> = vec![vec![]];
    let mut used = 0usize;
    for (w, st) in words {
        let ww = UnicodeWidthStr::width(w.as_str());
        if ww == 0 {
            continue;
        }
        let need = if used == 0 { ww } else { ww + 1 };
        if used + need <= width {
            let line = lines.last_mut().unwrap();
            if used > 0 {
                line.push((" ".into(), Style::Plain));
            }
            line.push((w.clone(), *st));
            used += need;
            continue;
        }
        if ww <= width {
            lines.push(vec![(w.clone(), *st)]);
            used = ww;
            continue;
        }
        // A single word wider than the line (e.g. a giant token): hard-break by characters.
        if used > 0 {
            lines.push(vec![]);
        }
        let mut chunk = String::new();
        let mut cw = 0;
        for ch in w.chars() {
            let chw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if cw + chw > width && !chunk.is_empty() {
                lines
                    .last_mut()
                    .unwrap()
                    .push((std::mem::take(&mut chunk), *st));
                lines.push(vec![]);
                cw = 0;
            }
            chunk.push(ch);
            cw += chw;
        }
        lines.last_mut().unwrap().push((chunk, *st));
        used = cw;
    }
    lines
}

/// Plain word-wrap of `text` to `width` columns (display width; never splits a word that
/// fits on a line).
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    wrap_words(&words_of(text, Style::Plain), width)
        .into_iter()
        .map(|l| l.into_iter().map(|(s, _)| s).collect())
        .collect()
}

/// Emit `prefix` + wrapped words; continuation lines indented to the prefix's width.
fn emit(o: &mut String, prefix: &str, prefix_w: usize, words: &[(String, Style)], opts: &Opts) {
    let avail = opts.width.saturating_sub(prefix_w).max(20);
    for (i, line) in wrap_words(words, avail).into_iter().enumerate() {
        if i == 0 {
            o.push_str(prefix);
        } else {
            o.push_str(&" ".repeat(prefix_w));
        }
        // Merge runs of one style (a space between two same-style words joins the run), so a
        // bold title is one escape sequence, not one per word.
        let mut runs: Words = vec![];
        for (i, (s, st)) in line.iter().enumerate() {
            let st = if s == " " {
                match (runs.last(), line.get(i + 1)) {
                    (Some((_, a)), Some((_, b))) if a == b => *a,
                    _ => Style::Plain,
                }
            } else {
                *st
            };
            match runs.last_mut() {
                Some((buf, last)) if *last == st => buf.push_str(s),
                _ => runs.push((s.clone(), st)),
            }
        }
        for (s, st) in runs {
            o.push_str(&paint(&s, st, opts.color));
        }
        o.push('\n');
    }
}

/// Each item one unbreakable word, followed by `sep` except the last.
fn unbreakable_list(items: &[String], sep: &str) -> Words {
    let n = items.len();
    items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let w = if i + 1 < n {
                format!("{it}{sep}")
            } else {
                it.clone()
            };
            (w, Style::Plain)
        })
        .collect()
}

fn words_of(text: &str, st: Style) -> Words {
    text.split_whitespace()
        .map(|w| (w.to_string(), st))
        .collect()
}

// ---------- the report ----------

const MARK_W: usize = 3;
const AGE_W: usize = 3;
/// "  *** 15h  " : two spaces, marker, space, age, two spaces.
const INDENT: usize = 2 + MARK_W + 1 + AGE_W + 2;

fn item_words(e: &Event, cfg: &Config) -> Words {
    let mut w: Words = vec![];
    if let Some(r) = &e.repo {
        w.push((format!("{}:", short_repo(r, cfg)), Style::Bold));
    }
    w.extend(words_of(&display_title(e), Style::Plain));
    if let Some(p) = person(e) {
        // "— name" is one unit so the dash never ends a line alone.
        w.push((format!("— {p}"), Style::Dim));
    }
    w
}

fn link_line(o: &mut String, e: &Event, opts: &Opts) {
    if (opts.links || opts.verbose) && !e.url.is_empty() {
        let pad = " ".repeat(INDENT);
        let _ = writeln!(o, "{pad}{}", paint(&e.url, Style::Dim, opts.color));
    }
}

fn item(o: &mut String, s: &Scored, cfg: &Config, now: DateTime<Utc>, opts: &Opts) {
    let e = &s.event;
    let mark = format!("{:<MARK_W$}", strength(s.score));
    let prefix = format!(
        "  {} {:>AGE_W$}  ",
        paint(&mark, Style::Strong, opts.color),
        age(e.ts, now)
    );
    emit(o, &prefix, INDENT, &item_words(e, cfg), opts);
    if opts.verbose {
        let line = format!("score {:.2} · {}", s.score, s.reason);
        let pad = " ".repeat(INDENT);
        let _ = writeln!(o, "{pad}{}", paint(&line, Style::Dim, opts.color));
    }
    link_line(o, e, opts);
}

/// Plain-English bucket for a filter's drop reason: (key, one, many).
fn drop_bucket(why: &str) -> (&'static str, &'static str, &'static str) {
    if why.starts_with("bot author") {
        ("bots", "by a bot", "by bots")
    } else if why.starts_with("title matches") {
        ("titles", "routine title", "routine titles")
    } else if why.starts_with("label") {
        ("labels", "blocked label", "blocked labels")
    } else if why.starts_with("repo ") && why.ends_with("excluded") {
        ("repos", "in an excluded repo", "in excluded repos")
    } else if why.starts_with("event type") {
        ("types", "event type turned off", "event types turned off")
    } else {
        ("other", "other rule", "other rules")
    }
}

/// `title matches "^\\s*chore"` -> `title rule ^\s*chore` (the filter quotes with Debug).
fn plain_reason(why: &str) -> String {
    if let Some(q) = why.strip_prefix("title matches ")
        && let Ok(p) = serde_json::from_str::<String>(q)
    {
        return format!("title rule {p}");
    }
    why.to_string()
}

/// Summary lines: period, sources, counts.
pub fn summary(
    cfg: &Config,
    days: u32,
    now: DateTime<Utc>,
    ev: &Evaluated,
    warnings: &[String],
    opts: &Opts,
) -> String {
    let mut o = String::new();
    let since = now - chrono::Duration::days(days as i64);
    let title = format!(
        "Samurai Radio news preview: last {days} days ({} .. {} UTC)",
        since.format("%b %-d %H:%M"),
        now.format("%b %-d %H:%M")
    );
    emit(&mut o, "", 0, &words_of(&title, Style::Bold), opts);

    let mut src: Vec<String> = vec![];
    if !cfg.github.repos.is_empty() {
        src.push(plural(cfg.github.repos.len(), "repo", "repos"));
    }
    if !cfg.github.orgs.is_empty() && cfg.events.new_repos {
        src.push(format!("new repos in {}", cfg.github.orgs.join(", ")));
    }
    if cfg.blog.enabled && !cfg.blog.feed_url.is_empty() {
        let host = cfg
            .blog
            .feed_url
            .split("://")
            .nth(1)
            .and_then(|r| r.split('/').next())
            .unwrap_or(&cfg.blog.feed_url);
        src.push(format!("blog {host}"));
    }
    if src.is_empty() {
        src.push("none configured (run `radio-writer setup`)".into());
    }
    let label = |s: &str| paint(s, Style::Bold, opts.color);
    emit(
        &mut o,
        &label("Sources: "),
        9,
        &words_of(&src.join(" · "), Style::Plain),
        opts,
    );
    if opts.verbose && !cfg.github.repos.is_empty() {
        let names: Vec<String> = cfg
            .github
            .repos
            .iter()
            .map(|r| short_repo(r, cfg))
            .collect();
        emit(
            &mut o,
            &label("Repos:   "),
            9,
            &words_of(&names.join(", "), Style::Plain),
            opts,
        );
    }
    for w in warnings {
        emit(
            &mut o,
            &label("Warning: "),
            9,
            &words_of(w, Style::Plain),
            opts,
        );
    }

    let mut counts: Vec<String> = vec![];
    for k in ORDER {
        let n = ev.kept.iter().filter(|s| s.event.kind == k).count();
        if n > 0 {
            let (_, one, many) = names(k);
            counts.push(plural(n, one, many));
        }
    }
    let mut news = words_of(
        &format!(
            "{} would be announced, {} dropped{}",
            ev.kept.len(),
            ev.dropped.len(),
            if counts.is_empty() { "." } else { ":" }
        ),
        Style::Plain,
    );
    // "28 releases" stays on one line.
    news.extend(unbreakable_list(&counts, " ·"));
    emit(&mut o, &label("News:    "), 9, &news, opts);
    emit(
        &mut o,
        &label("Key:     "),
        9,
        &words_of(
            "*** strong, ** fair, * weak; then how long ago it happened.",
            Style::Plain,
        ),
        opts,
    );
    o
}

/// The grouped news list and the dropped note.
pub fn render(ev: &Evaluated, cfg: &Config, now: DateTime<Utc>, opts: &Opts) -> String {
    let mut o = String::new();
    if ev.kept.is_empty() {
        let _ = writeln!(o, "\nNothing in this window passed the filters.");
    }
    for kind in ORDER {
        let group: Vec<&Scored> = ev.kept.iter().filter(|s| s.event.kind == kind).collect();
        if group.is_empty() {
            continue;
        }
        let (heading, _, _) = names(kind);
        let h = format!("{heading} ({})", group.len());
        let _ = writeln!(o, "\n{}", paint(&h, Style::Bold, opts.color));
        let shown = if opts.all {
            group.len()
        } else {
            opts.per_group.min(group.len())
        };
        for s in &group[..shown] {
            item(&mut o, s, cfg, now, opts);
        }
        if shown < group.len() {
            let more = format!("… and {} more (use --all)", group.len() - shown);
            let pad = " ".repeat(INDENT);
            let _ = writeln!(o, "{pad}{}", paint(&more, Style::Dim, opts.color));
        }
    }
    render_dropped(&mut o, ev, cfg, now, opts);
    o
}

fn render_dropped(o: &mut String, ev: &Evaluated, cfg: &Config, now: DateTime<Utc>, opts: &Opts) {
    let _ = writeln!(o);
    if ev.dropped.is_empty() {
        let _ = writeln!(o, "{}", paint("Dropped: nothing.", Style::Bold, opts.color));
        return;
    }
    type Bucket<'a> = (
        (&'static str, &'static str, &'static str),
        Vec<&'a (Event, String)>,
    );
    let mut buckets: Vec<Bucket> = vec![];
    for d in &ev.dropped {
        let b = drop_bucket(&d.1);
        match buckets.iter_mut().find(|(k, _)| k.0 == b.0) {
            Some((_, v)) => v.push(d),
            None => buckets.push((b, vec![d])),
        }
    }
    buckets.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.0.cmp(b.0.0)));
    let parts: Vec<String> = buckets
        .iter()
        .map(|((key, one, many), v)| {
            let mut s = plural(v.len(), one, many);
            if *key == "bots" {
                let mut who: Vec<&str> = vec![];
                for (e, _) in v {
                    if let Some(a) = &e.actor {
                        let a = a.trim_end_matches("[bot]");
                        if !who.contains(&a) {
                            who.push(a);
                        }
                    }
                }
                if !who.is_empty() {
                    s.push_str(&format!(" ({})", who.join(", ")));
                }
            }
            s
        })
        .collect();
    let mut words = vec![(format!("Dropped {}:", ev.dropped.len()), Style::Bold)];
    let mut parts = unbreakable_list(&parts, ",");
    if let Some(last) = parts.last_mut() {
        last.0.push('.');
    }
    words.extend(parts);
    if !opts.show_dropped {
        words.extend(words_of("Add --show-dropped to list them.", Style::Dim));
    }
    emit(o, "", 0, &words, opts);
    if !opts.show_dropped {
        return;
    }
    for ((_, _, many), v) in &buckets {
        let h = format!("Dropped: {many} ({})", v.len());
        let _ = writeln!(o, "\n{}", paint(&h, Style::Bold, opts.color));
        for (e, why) in v {
            let prefix = format!("  {:>w$}  ", age(e.ts, now), w = MARK_W + 1 + AGE_W);
            let mut words = item_words(e, cfg);
            if person(e).is_none()
                && let Some(a) = &e.actor
            {
                // Name the bot here: it is why the item was dropped.
                words.push((format!("— {a}"), Style::Dim));
            }
            if opts.verbose || !why.starts_with("bot author") {
                words.extend(words_of(&format!("[{}]", plain_reason(why)), Style::Dim));
            }
            emit(o, &prefix, INDENT, &words, opts);
            link_line(o, e, opts);
        }
    }
}

/// Summary + grouped list + dropped note: the whole `preview` text.
pub fn report(
    cfg: &Config,
    days: u32,
    now: DateTime<Utc>,
    ev: &Evaluated,
    warnings: &[String],
    opts: &Opts,
) -> String {
    let mut o = summary(cfg, days, now, ev, warnings, opts);
    o.push_str(&render(ev, cfg, now, opts));
    o
}

/// Fetch the last `days` live (GitHub via gh, blog via HTTP), filter, score.
/// Nothing is stored. Returns the evaluation and the per-source warnings.
pub fn live(
    cfg: &Config,
    days: u32,
    now: DateTime<Utc>,
) -> anyhow::Result<(Evaluated, Vec<String>)> {
    let since = now - chrono::Duration::days(days as i64);
    let got = crate::collect::collect_all(
        &crate::gh::GhCli,
        &crate::collect::http_feed,
        cfg,
        since,
        since,
    );
    let ev = crate::collect::evaluate(got.events, cfg, now)?;
    Ok((ev, got.warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_measures_display_width() {
        // Cyrillic and accents: 1 column per char; emoji: 2.
        assert_eq!(
            wrap("Привет мир это тест", 10),
            vec!["Привет мир", "это тест"]
        );
        assert_eq!(wrap("café déjà vu", 10), vec!["café déjà", "vu"]);
        assert_eq!(wrap("🎉🎉🎉 party", 7), vec!["🎉🎉🎉", "party"]);
    }

    #[test]
    fn wrap_hard_breaks_only_giant_words() {
        assert_eq!(wrap("abcdefghijkl", 8), vec!["abcdefgh", "ijkl"]);
    }

    #[test]
    fn paint_is_plain_without_color() {
        assert_eq!(paint("x", Style::Bold, false), "x");
        assert_eq!(paint("x", Style::Bold, true), "\x1b[1mx\x1b[0m");
    }
}
