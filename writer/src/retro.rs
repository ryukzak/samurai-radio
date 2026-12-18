//! T3: `radio-writer retro`, a look back at the day or the week (kind `retro`, with `covers`).
//! Counts the period's git events by kind, picks a few highlights and the people who committed,
//! and writes one ~30 s script; claude words with a template fallback, a team-language phrase by
//! the usual chance.

use crate::gitlog::{GitEvent, GitKind, Repo};
use crate::news::{Covers, Gen, KIND_RETRO, Origin, PRIORITY_RETRO, Script, Source, ts, words_for};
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

pub fn summarize(events: &[GitEvent], people: Vec<(String, usize)>) -> Summary {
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
    s.commits = people.iter().map(|(_, n)| n).sum();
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
    s.people = people.into_iter().take(6).map(|(n, _)| n).collect();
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

pub fn template(period: Period, s: &Summary) -> String {
    let label = period.label();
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
            join_and(&s.people[..s.people.len().min(4)])
        ));
    }
    t.push_str(&format!(" A fine {span}'s work! Back to the music."));
    capital(&t)
}

pub fn prompt(period: Period, s: &Summary, target: f64) -> String {
    let label = period.label();
    let mut facts = format!("- In numbers: {}.", s.counts_phrase());
    if !s.highlights.is_empty() {
        facts.push_str(&format!("\n- Headlines: {}.", s.highlights.join("; ")));
    }
    if !s.people.is_empty() {
        facts.push_str(&format!(
            "\n- People who committed: {}.",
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
         thank the people by name, and close by handing back to the music.",
        words = words_for(target),
    )
}

/// The retro script for `from..to`, from already summarised facts.
pub fn retro_script(
    g: &Gen,
    period: Period,
    s: &Summary,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    now: DateTime<Utc>,
) -> (Script, Origin) {
    let target = g.target_seconds.unwrap_or(30.0);
    let id = retro_id(period, from);
    let (text, origin) = g.text(
        &prompt(period, s, target),
        target,
        template(period, s),
        g.phrase_for(&id),
        &[],
    );
    let mut sources = vec![Source {
        kind: "git".into(),
        title: format!("{} summary: {}", period.label(), s.counts_phrase()),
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
            label: period.label().into(),
        }),
    };
    (script, origin)
}

/// Read the repo for the period that ends at `now`, and build the retro script.
pub fn retro(
    g: &Gen,
    repo: &Path,
    period: Period,
    now: DateTime<Utc>,
) -> Result<(Script, Origin, Summary)> {
    let (from, to) = bounds(period, now);
    let r = Repo::open(repo)?;
    let events = r.events(from, to)?;
    let people = r.authors(from, to)?;
    let s = summarize(&events, people);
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
        assert!(template(Period::Week, &q).contains("A quiet week"));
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
