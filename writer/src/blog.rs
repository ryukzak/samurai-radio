//! Blog collector: discover a site's RSS/Atom feed, fetch it, normalize entries to events.

use crate::event::{Event, Kind, Source, stable_id};
use crate::util::{one_line, truncate};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use regex::Regex;
use std::io::Read;
use std::time::Duration;

const USER_AGENT: &str = "samurai-radio-writer/0.1";
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Plain HTTP GET, body as text. Rust-only (ureq + rustls).
pub fn http_get(url: &str) -> Result<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .user_agent(USER_AGENT)
        .redirects(5)
        .build();
    let resp = agent
        .get(url)
        .call()
        .with_context(|| format!("GET {url}"))?;
    let mut body = String::new();
    resp.into_reader()
        .take(MAX_BYTES)
        .read_to_string(&mut body)
        .with_context(|| format!("read {url}"))?;
    Ok(body)
}

fn origin(site: &str) -> String {
    let re = Regex::new(r"^(https?://[^/]+)").unwrap();
    re.captures(site)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| site.trim_end_matches('/').to_string())
}

fn absolutize(site: &str, href: &str) -> String {
    let href = href.trim().replace("&amp;", "&");
    if href.starts_with("http://") || href.starts_with("https://") {
        href
    } else if let Some(rest) = href.strip_prefix("//") {
        format!("https://{rest}")
    } else if href.starts_with('/') {
        format!("{}{href}", origin(site))
    } else {
        format!("{}/{href}", site.trim_end_matches('/'))
    }
}

/// Feed URLs advertised by `<link rel="alternate" type="application/rss+xml|atom+xml">`.
pub fn feed_links_in_html(site: &str, html: &str) -> Vec<String> {
    let tag = Regex::new(r"(?is)<link\b[^>]*>").unwrap();
    let attr = Regex::new(r#"(?is)([a-z:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap();
    let mut out = Vec::new();
    for t in tag.find_iter(html) {
        let (mut rel, mut ty, mut href) = (String::new(), String::new(), String::new());
        for c in attr.captures_iter(t.as_str()) {
            let v = c
                .get(2)
                .or(c.get(3))
                .map(|m| m.as_str())
                .unwrap_or("")
                .to_string();
            match c[1].to_ascii_lowercase().as_str() {
                "rel" => rel = v.to_ascii_lowercase(),
                "type" => ty = v.to_ascii_lowercase(),
                "href" => href = v,
                _ => {}
            }
        }
        let is_feed = ty.contains("rss+xml") || ty.contains("atom+xml");
        if rel.split_whitespace().any(|r| r == "alternate") && is_feed && !href.is_empty() {
            let u = absolutize(site, &href);
            if !out.contains(&u) {
                out.push(u);
            }
        }
    }
    out
}

pub const COMMON_FEED_PATHS: &[&str] = &[
    "/rss.xml",
    "/feed.xml",
    "/atom.xml",
    "/blog/rss.xml",
    "/feed",
    "/blog/feed",
    "/index.xml",
    "/rss",
];

/// A feed that was found and test-fetched.
#[derive(Debug, Clone)]
pub struct FeedCheck {
    pub url: String,
    pub title: String,
    pub entries: usize,
    pub latest: Vec<(Option<DateTime<Utc>>, String)>,
    /// "link rel=alternate" or "common path".
    pub found_via: &'static str,
}

/// Test-fetch one feed URL and summarize it.
pub fn check_feed(url: &str, found_via: &'static str) -> Result<FeedCheck> {
    let body = http_get(url)?;
    let feed = feed_rs::parser::parse(body.as_bytes())
        .with_context(|| format!("{url} is not an RSS/Atom feed"))?;
    let mut latest: Vec<_> = feed
        .entries
        .iter()
        .map(|e| {
            (
                e.published.or(e.updated),
                e.title
                    .as_ref()
                    .map(|t| one_line(&t.content))
                    .unwrap_or_default(),
            )
        })
        .collect();
    latest.sort_by_key(|x| std::cmp::Reverse(x.0));
    latest.truncate(3);
    Ok(FeedCheck {
        url: url.to_string(),
        title: feed.title.map(|t| t.content).unwrap_or_default(),
        entries: feed.entries.len(),
        latest,
        found_via,
    })
}

/// Discover feeds for a site: advertised `<link rel=alternate>` first, then common paths.
/// Every returned feed parsed successfully. Duplicates by final content are not merged.
pub fn discover(site: &str) -> Result<Vec<FeedCheck>> {
    let mut found = Vec::new();
    let mut tried = Vec::new();
    if let Ok(html) = http_get(site) {
        for u in feed_links_in_html(site, &html) {
            tried.push(u.clone());
            if let Ok(c) = check_feed(&u, "link rel=alternate") {
                found.push(c);
            }
        }
    }
    if found.is_empty() {
        for p in COMMON_FEED_PATHS {
            let u = format!("{}{p}", origin(site));
            if tried.contains(&u) {
                continue;
            }
            if let Ok(c) = check_feed(&u, "common path") {
                found.push(c);
                break;
            }
        }
    }
    if found.is_empty() {
        bail!("no RSS/Atom feed found at {site}");
    }
    Ok(found)
}

/// Drop tracking query params (`utm_*`) so the URL (and the id) is stable.
pub fn clean_url(u: &str) -> String {
    let Some((base, q)) = u.split_once('?') else {
        return u.to_string();
    };
    let kept: Vec<&str> = q
        .split('&')
        .filter(|kv| !kv.to_ascii_lowercase().starts_with("utm_"))
        .collect();
    if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    }
}

/// Display name of a feed author, never an email. RSS `<author>` is
/// "noreply@x.io (Jane Doe)", which feed-rs reports as name="author", email="... (Jane Doe)".
pub fn author_name(name: &str, email: Option<&str>) -> Option<String> {
    let re = Regex::new(r"\(([^)]+)\)\s*$").unwrap();
    for cand in [Some(name), email].into_iter().flatten() {
        if let Some(c) = re.captures(cand) {
            return Some(c[1].trim().to_string());
        }
    }
    let n = name.trim();
    if n.is_empty() || n.contains('@') || n.eq_ignore_ascii_case("author") {
        None
    } else {
        Some(n.to_string())
    }
}

/// Parse an RSS/Atom document into blog events published at or after `since`.
pub fn parse_feed(xml: &str, since: DateTime<Utc>) -> Result<Vec<Event>> {
    let feed = feed_rs::parser::parse(xml.as_bytes()).context("parse RSS/Atom")?;
    let mut out = Vec::new();
    for e in feed.entries {
        let Some(ts) = e.published.or(e.updated) else {
            continue;
        };
        if ts < since {
            continue;
        }
        let link = e
            .links
            .first()
            .map(|l| clean_url(&l.href))
            .unwrap_or_default();
        // feed-rs synthesizes an id when <guid> is missing; prefer the guid, else the clean link.
        let key = if e.id.is_empty() {
            link.clone()
        } else {
            clean_url(&e.id)
        };
        let title = e
            .title
            .as_ref()
            .map(|t| one_line(&t.content))
            .unwrap_or_default();
        let actor = e
            .authors
            .first()
            .and_then(|p| author_name(&p.name, p.email.as_deref()));
        let summary = e
            .summary
            .as_ref()
            .map(|t| one_line(&strip_tags(&t.content)))
            .filter(|s| !s.is_empty())
            .map(|s| truncate(&s, 400));
        out.push(Event {
            id: stable_id(Source::Blog, Kind::BlogPost, &key),
            source: Source::Blog,
            kind: Kind::BlogPost,
            repo: None,
            actor,
            title,
            url: link,
            ts,
            labels: e.categories.iter().map(|c| c.term.clone()).collect(),
            summary,
        });
    }
    Ok(out)
}

fn strip_tags(s: &str) -> String {
    Regex::new(r"(?s)<[^>]*>")
        .unwrap()
        .replace_all(s, " ")
        .into_owned()
}

/// Keep the first `n` items/entries of a feed document (for small committed fixtures).
pub fn trim_feed(xml: &str, n: usize) -> String {
    let (close, tail) = if xml.contains("</item>") {
        ("</item>", "\n  </channel>\n</rss>\n")
    } else {
        ("</entry>", "\n</feed>\n")
    };
    let mut end = 0;
    for _ in 0..n {
        match xml[end..].find(close) {
            Some(i) => end += i + close.len(),
            None => return xml.to_string(),
        }
    }
    format!("{}{tail}", &xml[..end])
}
