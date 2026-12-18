//! The musicforprogramming.net episode list: fetched from its RSS feed,
//! cached in `$RADIO_HOME/cache/mfp.json` for a day, and read from that
//! cache when the network is down.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};

pub const FEED_URL: &str = "https://musicforprogramming.net/rss.xml";
/// How long a cached list counts as fresh.
pub const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const ITUNES_NS: &str = "http://www.itunes.com/dtds/podcast-1.0.dtd";

/// One mix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Episode {
    /// The episode number: 80 for "Episode 80: Nicolas Tilly".
    pub number: u32,
    /// The part of the title after the number: "Nicolas Tilly".
    pub title: String,
    /// The mp3 (the RSS enclosure).
    pub url: String,
    /// The enclosure's size, 0 when the feed does not say.
    pub length_bytes: u64,
    /// `itunes:duration`, in seconds.
    pub duration_seconds: Option<u64>,
}

impl Episode {
    /// "Episode 80: Nicolas Tilly".
    pub fn label(&self) -> String {
        format!("Episode {:02}: {}", self.number, self.title)
    }
}

/// Parses the feed; newest (highest number) first. Items without a number
/// or an http(s) enclosure are skipped.
pub fn parse(xml: &str) -> Result<Vec<Episode>> {
    let doc = roxmltree::Document::parse(xml).context("the feed is not XML")?;
    let mut episodes: Vec<Episode> = doc
        .descendants()
        .filter(|n| n.has_tag_name("item"))
        .filter_map(parse_item)
        .collect();
    if episodes.is_empty() {
        bail!("the feed has no episodes");
    }
    episodes.sort_by_key(|e| std::cmp::Reverse(e.number));
    episodes.dedup_by_key(|e| e.number);
    Ok(episodes)
}

fn parse_item(item: roxmltree::Node) -> Option<Episode> {
    let child = |name: &str, ns: Option<&str>| {
        item.children().find(|c| {
            c.is_element() && c.tag_name().name() == name && c.tag_name().namespace() == ns
        })
    };
    let enclosure = child("enclosure", None)?;
    let url = enclosure.attribute("url")?.trim().to_string();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let length_bytes = enclosure
        .attribute("length")
        .and_then(|l| l.trim().parse().ok())
        .unwrap_or(0);
    let raw_title = child("title", None)
        .and_then(|t| t.text())
        .unwrap_or("")
        .trim();
    let (number, title) = split_title(raw_title).or_else(|| {
        // "…/music_for_programming_80-nicolas_tilly.mp3"
        let number = number_from_url(&url)?;
        Some((number, raw_title.to_string()))
    })?;
    let duration_seconds = child("duration", Some(ITUNES_NS))
        .and_then(|d| d.text())
        .and_then(parse_duration);
    Some(Episode {
        number,
        title,
        url,
        length_bytes,
        duration_seconds,
    })
}

/// "Episode 80: Nicolas Tilly" → (80, "Nicolas Tilly").
fn split_title(title: &str) -> Option<(u32, String)> {
    let rest = title.strip_prefix("Episode")?.trim_start();
    let (number, name) = rest.split_once(':')?;
    Some((number.trim().parse().ok()?, name.trim().to_string()))
}

fn number_from_url(url: &str) -> Option<u32> {
    let file = url.rsplit('/').next()?;
    let rest = file.strip_prefix("music_for_programming_")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// "1:04:07", "64:07" or "3847" → seconds.
pub fn parse_duration(text: &str) -> Option<u64> {
    let mut total = 0u64;
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    for part in parts {
        total = total * 60 + part.trim().parse::<u64>().ok()?;
    }
    Some(total)
}

/// `$RADIO_HOME/cache/mfp.json`.
pub fn default_cache_path() -> PathBuf {
    crate::home::cache_dir().join("mfp.json")
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheFile {
    v: u32,
    source: String,
    fetched_at_unix: u64,
    episodes: Vec<Episode>,
}

/// Where the list came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// Fetched just now.
    Fetched,
    /// A cache younger than a day.
    Cache { age: Duration },
    /// The fetch failed; an older cache stood in.
    StaleCache { age: Duration, error: String },
}

impl Origin {
    pub fn describe(&self) -> String {
        match self {
            Origin::Fetched => "feed: fetched now".into(),
            Origin::Cache { age } => format!("feed: cached {} ago", human_age(*age)),
            Origin::StaleCache { age, .. } => {
                format!("feed: OFFLINE, cache from {} ago", human_age(*age))
            }
        }
    }
}

fn human_age(age: Duration) -> String {
    let s = age.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

#[derive(Clone, Debug)]
pub struct Catalog {
    pub episodes: Vec<Episode>,
    pub origin: Origin,
}

impl Catalog {
    pub fn newest(&self) -> &Episode {
        &self.episodes[0]
    }
    pub fn find(&self, number: u32) -> Option<&Episode> {
        self.episodes.iter().find(|e| e.number == number)
    }
}

/// The episode list: the cache at `cache_path` if it is younger than
/// `max_age`, else a fresh fetch (written back to the cache), else — when
/// the fetch fails — the cache however old it is.
pub fn load(
    cache_path: &Path,
    now: SystemTime,
    max_age: Duration,
    fetch: impl FnOnce() -> Result<String>,
) -> Result<Catalog> {
    let cached = read_cache(cache_path);
    let age_of = |c: &CacheFile| {
        let fetched = UNIX_EPOCH + Duration::from_secs(c.fetched_at_unix);
        now.duration_since(fetched).unwrap_or(Duration::ZERO)
    };
    if let Some(cache) = &cached {
        let age = age_of(cache);
        if age < max_age {
            return Ok(Catalog {
                episodes: cache.episodes.clone(),
                origin: Origin::Cache { age },
            });
        }
    }
    let fetched = fetch().and_then(|xml| parse(&xml));
    match (fetched, cached) {
        (Ok(episodes), _) => {
            let file = CacheFile {
                v: 1,
                source: FEED_URL.into(),
                fetched_at_unix: now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
                episodes: episodes.clone(),
            };
            let json = serde_json::to_vec_pretty(&file)?;
            // A cache we cannot write costs a refetch next time, nothing more.
            if let Err(e) = crate::home::write_atomically(cache_path, &json) {
                eprintln!("radio-player: cannot write {}: {e}", cache_path.display());
            }
            Ok(Catalog {
                episodes,
                origin: Origin::Fetched,
            })
        }
        (Err(error), Some(cache)) => Ok(Catalog {
            origin: Origin::StaleCache {
                age: age_of(&cache),
                error: format!("{error:#}"),
            },
            episodes: cache.episodes,
        }),
        (Err(error), None) => {
            Err(error.context("no episode list: the feed failed and there is no cache"))
        }
    }
}

fn read_cache(path: &Path) -> Option<CacheFile> {
    let bytes = std::fs::read(path).ok()?;
    let cache: CacheFile = serde_json::from_slice(&bytes).ok()?;
    (cache.v == 1 && !cache.episodes.is_empty()).then_some(cache)
}

/// GETs the feed.
pub fn fetch(url: &str) -> Result<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("samurai-radio/0.1")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .into();
    let body = agent
        .get(url)
        .call()
        .with_context(|| format!("cannot fetch {url}"))?
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .with_context(|| format!("cannot read {url}"))?;
    Ok(body)
}

/// The list for the app: default cache path, the real feed.
pub fn load_default() -> Result<Catalog> {
    load(&default_cache_path(), SystemTime::now(), MAX_AGE, || {
        fetch(FEED_URL)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/data/mfp-rss-trimmed.xml");

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("radio-player-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_the_real_feed() {
        let episodes = parse(FIXTURE).unwrap();
        let numbers: Vec<u32> = episodes.iter().map(|e| e.number).collect();
        assert_eq!(numbers, [80, 79, 78, 77, 73, 1]);
        assert_eq!(
            episodes[0],
            Episode {
                number: 80,
                title: "Nicolas Tilly".into(),
                url: "https://datashat.net/music_for_programming_80-nicolas_tilly.mp3".into(),
                length_bytes: 117_804_218,
                duration_seconds: Some(3847),
            }
        );
        assert_eq!(episodes[0].label(), "Episode 80: Nicolas Tilly");
        assert_eq!(episodes[1].duration_seconds, Some(4 * 3600));
        assert_eq!(episodes[4].title, "[in]anace");
        assert_eq!(episodes[5].label(), "Episode 01: Datassette");
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("1:04:07"), Some(3847));
        assert_eq!(parse_duration("64:07"), Some(3847));
        assert_eq!(parse_duration("3847"), Some(3847));
        assert_eq!(parse_duration(" 0:00:05 "), Some(5));
        assert_eq!(parse_duration("1:2:3:4"), None);
        assert_eq!(parse_duration("soon"), None);
        assert_eq!(parse_duration(""), None);
    }

    #[test]
    fn number_from_the_url_when_the_title_has_none() {
        let xml = r#"<rss xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
            <item><title>Special</title>
              <enclosure url="https://datashat.net/music_for_programming_42-x.mp3" length="7" type="audio/mpeg"/></item>
            <item><title>Episode 9: Bad URL</title>
              <enclosure url="file:///etc/passwd" length="7"/></item>
            <item><title>No number at all</title>
              <enclosure url="https://example.com/a.mp3"/></item>
        </channel></rss>"#;
        let episodes = parse(xml).unwrap();
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0].number, 42);
        assert_eq!(episodes[0].title, "Special");
        assert_eq!(episodes[0].length_bytes, 7);
        assert_eq!(episodes[0].duration_seconds, None);
    }

    #[test]
    fn rejects_junk() {
        assert!(parse("<html>").is_err());
        assert!(parse("<rss><channel></channel></rss>").is_err());
    }

    #[test]
    fn fetches_when_there_is_no_cache_then_uses_the_cache() {
        let dir = temp_dir("fresh");
        let path = dir.join("cache/mfp.json");
        let t0 = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let first = load(&path, t0, MAX_AGE, || Ok(FIXTURE.into())).unwrap();
        assert_eq!(first.origin, Origin::Fetched);
        assert_eq!(first.newest().number, 80);
        assert!(path.exists());
        assert!(!dir.join("cache/mfp.json.tmp").exists());

        let later = t0 + Duration::from_secs(3600);
        let second = load(&path, later, MAX_AGE, || panic!("must not fetch")).unwrap();
        assert_eq!(
            second.origin,
            Origin::Cache {
                age: Duration::from_secs(3600)
            }
        );
        assert_eq!(second.episodes, first.episodes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refreshes_a_day_old_cache_and_falls_back_to_it_offline() {
        let dir = temp_dir("stale");
        let path = dir.join("mfp.json");
        let t0 = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        load(&path, t0, MAX_AGE, || Ok(FIXTURE.into())).unwrap();

        let day_later = t0 + MAX_AGE + Duration::from_secs(1);
        let offline = load(&path, day_later, MAX_AGE, || bail!("offline")).unwrap();
        match &offline.origin {
            Origin::StaleCache { age, error } => {
                assert_eq!(*age, MAX_AGE + Duration::from_secs(1));
                assert!(error.contains("offline"));
            }
            other => panic!("expected a stale cache, got {other:?}"),
        }
        assert_eq!(offline.newest().number, 80);

        // Online again: a new feed with one episode replaces the cache.
        let one = FIXTURE.replacen("Episode 80: Nicolas Tilly", "Episode 81: Next One", 1);
        let refreshed = load(&path, day_later, MAX_AGE, || Ok(one)).unwrap();
        assert_eq!(refreshed.origin, Origin::Fetched);
        assert_eq!(refreshed.newest().label(), "Episode 81: Next One");
        let cached = load(&path, day_later, MAX_AGE, || panic!("must not fetch")).unwrap();
        assert_eq!(cached.newest().number, 81);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_feed_that_breaks_keeps_the_old_cache() {
        let dir = temp_dir("broken");
        let path = dir.join("mfp.json");
        let t0 = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        load(&path, t0, MAX_AGE, || Ok(FIXTURE.into())).unwrap();
        let later = t0 + MAX_AGE * 2;
        let catalog = load(&path, later, MAX_AGE, || Ok("<html>oops".into())).unwrap();
        assert!(matches!(catalog.origin, Origin::StaleCache { .. }));
        assert_eq!(catalog.episodes.len(), 6);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_feed_and_no_cache_is_an_error() {
        let dir = temp_dir("none");
        let path = dir.join("mfp.json");
        std::fs::write(&path, "not json").unwrap();
        let err = load(&path, SystemTime::now(), MAX_AGE, || bail!("offline")).unwrap_err();
        assert!(format!("{err:#}").contains("no cache"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
