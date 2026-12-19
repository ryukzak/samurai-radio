//! T3: `radio-writer retro`, a look back at the day or the week (kind `retro`, with `covers`).
//! Counts the period's git events by kind, picks a few highlights and the people who committed,
//! and writes one ~30 s script; claude words with a template fallback, a team-language phrase by
//! the usual chance.

use crate::gitlog::{GitEvent, GitKind, Repo};
use crate::news::{Byline, Covers, Gen, KIND_RETRO, PRIORITY_RETRO, Script, Source, ts, words_for};
use crate::speak::{self, capital, join_and};
use anyhow::Result;
use chrono::{DateTime, Datelike, Duration, Local, NaiveTime, TimeZone, Utc};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Period {
    Day,
    Week,
}

impl Period {
    pub fn label(self) -> &'static str {
        match self {
            Period::Day => "today",
            Period::Week => "this week",
        }
    }
}

/// The period's name: `covers.label` ("today", "on Tuesday", "this week", "last week",
/// "the week of December 7") and how the announcer says it after "a look back at" ("today",
/// "Tuesday", "this week", "last week", "the week of December 7").
pub fn labels(period: Period, from: DateTime<Utc>, today: chrono::NaiveDate) -> (String, String) {
    let day = from.with_timezone(&Local).date_naive();
    match period {
        Period::Day if day == today => ("today".into(), "today".into()),
        Period::Day => {
            let wd = day.format("%A").to_string();
            (format!("on {wd}"), wd)
        }
        Period::Week => {
            let this_monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
            let l = if day >= this_monday {
                "this week".to_string()
            } else if day >= this_monday - Duration::days(7) {
                "last week".to_string()
            } else {
                format!("the week of {}", day.format("%B %-d"))
            };
            (l.clone(), l)
        }
    }
}

/// Start of the local day (or of the local week, Monday) that holds `now`; the period ends at `now`.
pub fn bounds(period: Period, now: DateTime<Utc>) -> (DateTime<Utc>, DateTime<Utc>) {
    let l = now.with_timezone(&Local);
    let day = match period {
        Period::Day => l.date_naive(),
        Period::Week => l.date_naive() - Duration::days(l.weekday().num_days_from_monday() as i64),
    };
    let start = Local
        .from_local_datetime(&day.and_time(NaiveTime::MIN))
        .earliest()
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(now - Duration::days(1));
    (start, now)
}

/// What happened in the period, ready to be said.
#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub merges: usize,
    pub tags: usize,
    pub new_branches: usize,
    pub worktrees: usize,
    /// Non-merge commits on every branch.
    pub commits: usize,
    /// Spoken highlights: what the merges brought, the releases marked.
    pub highlights: Vec<String>,
    /// Raw titles of the highlighted events (for `sources`).
    pub titles: Vec<String>,
    /// People who committed, most commits first.
    pub people: Vec<String>,
}

impl Summary {
    pub fn is_quiet(&self) -> bool {
        self.merges + self.tags + self.new_branches + self.worktrees + self.commits == 0
    }

    /// "three merges into the main line, 14 commits and one new branch".
    pub fn counts_phrase(&self) -> String {
        let n = |k: usize, one: &str, many: &str| match k {
            0 => None,
            1 => Some(format!("one {one}")),
            k => Some(format!("{} {many}", speak::number(k))),
        };
        let parts: Vec<String> = [
            n(
                self.merges,
                "merge into the main line",
                "merges into the main line",
            ),
            n(self.tags, "release", "releases"),
            n(self.commits, "commit", "commits"),
            n(self.new_branches, "new branch", "new branches"),
            n(self.worktrees, "new workbench", "new workbenches"),
        ]
        .into_iter()
        .flatten()
        .collect();
        join_and(&parts)
    }
}

fn highlight(e: &GitEvent) -> Option<String> {
    match e.kind {
        GitKind::Merge => {
            let who = speak::speak_subject(e);
            Some(match speak::highlights(e, 1).first() {
                Some(h) => format!("{who} came in with {h}"),
                None => format!("{who} was merged"),
            })
        }
        GitKind::Tag => Some(format!("{} was released", speak::speak_subject(e))),
        _ => None,
    }
}

/// `people`: spoken names, most commits first; `commits`: non-merge commits in the period.
pub fn summarize(events: &[GitEvent], people: Vec<String>, commits: usize) -> Summary {
    let mut s = Summary::default();
    for e in events {
        match e.kind {
            GitKind::Merge => s.merges += 1,
            GitKind::Tag => s.tags += 1,
            GitKind::NewBranch => s.new_branches += 1,
            GitKind::Worktree => s.worktrees += 1,
            GitKind::Commits => {}
        }
    }
    s.commits = commits;
    // Events come best first: the biggest merges and releases lead.
    for e in events {
        if s.highlights.len() == 4 {
            break;
        }
        if let Some(h) = highlight(e) {
            s.highlights.push(h);
            s.titles.push(e.title.clone());
        }
    }
    s.people = people.into_iter().take(6).collect();
    s
}

pub fn retro_id(period: Period, from: DateTime<Utc>) -> String {
    let l = from.with_timezone(&Local);
    match period {
        Period::Day => format!("retro-day-{}", l.format("%Y%m%d")),
        Period::Week => {
            let w = l.iso_week();
            format!("retro-week-{}-w{:02}", w.year(), w.week())
        }
    }
}

pub fn template(period: Period, s: &Summary, label: &str) -> String {
    let span = match period {
        Period::Day => "day",
        Period::Week => "week",
    };
    if s.is_quiet() {
        return format!(
            "And now, a look back at {label} on Samurai Radio ... A quiet {span} in the Samurai \
             workshop: not a single commit on the books. The tubes are warm, and there is always \
             tomorrow. Back to the music!"
        );
    }
    let mut t = format!(
        "And now, a look back at {label} on Samurai Radio! In the Samurai workshop: {}.",
        s.counts_phrase()
    );
    if !s.highlights.is_empty() {
        t.push_str(&format!(
            " ... The headlines: {}.",
            join_and(&s.highlights[..s.highlights.len().min(2)])
        ));
    }
    if !s.people.is_empty() {
        t.push_str(&format!(
            " ... At the workbench: {}.",
            crate::people::crew_phrase(&s.people)
        ));
    }
    t.push_str(&format!(" A fine {span}'s work! Back to the music."));
    capital(&t)
}

pub fn prompt(s: &Summary, target: f64, label: &str) -> String {
    let mut facts = format!("- In numbers: {}.", s.counts_phrase());
    if !s.highlights.is_empty() {
        facts.push_str(&format!("\n- Headlines: {}.", s.highlights.join("; ")));
    }
    if !s.people.is_empty() {
        facts.push_str(&format!(
            "\n- People who committed (first names, most commits first): {}.",
            s.people.join(", ")
        ));
    }
    if s.is_quiet() {
        facts = "- Nothing was committed at all: a quiet period.".into();
    }
    format!(
        "Write a look back at {label} for Samurai Radio, at most {words} words ({target} seconds \
         read aloud), about the Samurai workshop's code repository (the workshop is where Samurai \
         Radio itself is being built by its player, voice and writer tracks).\n\
         Facts for {label}:\n{facts}\n\
         Open like a 1930s newsreader (\"And now, a look back at {label}\"), give the numbers in \
         one brisk sentence, tell one or two headlines in plain words a listener understands, \
         thank the people by first name (at most three, then \"and friends\"; not in every \
         sentence; never invent names), and close by handing back to the music. {no_flash}",
        words = words_for(target),
        no_flash = crate::routine::NO_FLASH,
    )
}

/// T3e: the template headline: "This week in review: 3 merges, 1 release, 14 commits".
pub fn headline(covers_label: &str, s: &Summary) -> String {
    let label = speak::capital(covers_label.strip_prefix("on ").unwrap_or(covers_label));
    if s.is_quiet() {
        return format!("{label}: a quiet spell in the workshop");
    }
    let n = |k: usize, one: &str, many: &str| match k {
        0 => None,
        1 => Some(format!("1 {one}")),
        k => Some(format!("{k} {many}")),
    };
    let parts: Vec<String> = [
        n(s.merges, "merge", "merges"),
        n(s.tags, "release", "releases"),
        n(s.commits, "commit", "commits"),
        n(s.new_branches, "new branch", "new branches"),
    ]
    .into_iter()
    .flatten()
    .collect();
    // As many counts as fit whole: never "4 commits, 2 new".
    let c: Vec<String> = (1..=parts.len())
        .rev()
        .map(|k| format!("{label} in review: {}", parts[..k].join(", ")))
        .collect();
    crate::headline::first_fit(&c)
}

/// The retro script for `from..to`, from already summarised facts.
pub fn retro_script(
    g: &Gen,
    period: Period,
    s: &Summary,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    now: DateTime<Utc>,
) -> (Script, Byline) {
    let target = g.target_seconds.unwrap_or(crate::length::RETRO_SECONDS);
    let id = retro_id(period, from);
    let (covers_label, spoken) = labels(period, from, Local::now().date_naive());
    let w = g.text(
        &prompt(s, target, &spoken),
        target,
        template(period, s, &spoken),
        g.phrase_for(&id),
        &[],
    );
    let text = crate::news::no_flash(w.text.clone());
    let summary = if s.is_quiet() {
        "a quiet period, no commits".to_string()
    } else {
        s.counts_phrase()
    };
    let mut sources = vec![Source {
        kind: "git".into(),
        title: format!("{covers_label} summary: {summary}"),
    }];
    sources.extend(s.titles.iter().map(|t| Source {
        kind: "git".into(),
        title: t.clone(),
    }));
    let script = Script {
        v: 1,
        id,
        kind: KIND_RETRO.into(),
        priority: PRIORITY_RETRO,
        created_at: ts(now),
        expires_at: ts(now
            + match period {
                Period::Day => Duration::days(1),
                Period::Week => Duration::days(3),
            }),
        target_seconds: target,
        text,
        sources,
        routine: None,
        covers: Some(Covers {
            from: ts(from),
            to: ts(to),
            label: covers_label.clone(),
        }),
        air_asap: false,
        origin: None,
        title: w.headline(&headline(&covers_label, s)),
    };
    (script, w.byline())
}

/// Read the repo for the period that ends at `now`, and build the retro script.
pub fn retro(
    g: &Gen,
    repo: &Path,
    period: Period,
    now: DateTime<Utc>,
) -> Result<(Script, Byline, Summary)> {
    let (from, to) = bounds(period, now);
    let r = Repo::open(repo)?;
    let events = r.events(from, to)?;
    let (people, commits) = r.authors(from, to)?;
    let s = summarize(&events, g.people.names_of(&people), commits);
    let (script, origin) = retro_script(g, period, &s, from, to, Utc::now().max(now));
    Ok((script, origin, s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_quiet_template() {
        let s = Summary {
            merges: 3,
            commits: 14,
            new_branches: 1,
            ..Default::default()
        };
        assert_eq!(
            s.counts_phrase(),
            "three merges into the main line, 14 commits, and one new branch"
        );
        let q = Summary::default();
        assert!(q.is_quiet());
        assert!(template(Period::Week, &q, "this week").contains("A quiet week"));
    }

    #[test]
    fn past_periods_are_named_by_their_day() {
        let at = |s: &str| {
            Local
                .from_local_datetime(
                    &chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap(),
                )
                .unwrap()
                .with_timezone(&Utc)
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(); // a Friday
        assert_eq!(
            labels(Period::Day, at("2026-12-18 00:00"), today),
            ("today".into(), "today".into())
        );
        assert_eq!(
            labels(Period::Day, at("2026-12-15 00:00"), today),
            ("on Tuesday".into(), "Tuesday".into())
        );
        assert_eq!(
            labels(Period::Week, at("2026-12-14 00:00"), today).0,
            "this week"
        );
        assert_eq!(
            labels(Period::Week, at("2026-12-07 00:00"), today).0,
            "last week"
        );
        assert_eq!(
            labels(Period::Week, at("2026-11-30 00:00"), today).0,
            "the week of November 30"
        );
    }

    #[test]
    fn week_starts_on_monday() {
        let now = Utc::now();
        let (from, to) = bounds(Period::Week, now);
        assert_eq!(to, now);
        let l = from.with_timezone(&Local);
        assert_eq!(l.weekday(), chrono::Weekday::Mon);
        assert!(now - from < Duration::days(8));
        let (d, _) = bounds(Period::Day, now);
        assert!(d >= from && now - d < Duration::hours(25));
    }
}
