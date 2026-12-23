//! Restart on merge (G3, contracts/README.md "Live station"): the station
//! supervisor (`make station`) writes `$RADIO_HOME/control/restart.json`
//! when a new build is ready. The player polls it every second; on it, it
//! saves where it is (a marker, `state/player-restart.json`, player-private,
//! plus the usual resume point and schedule), fades the music out, deletes
//! the request and exits with [`EXIT_CODE`]. The supervisor starts the new
//! build; it reads the marker, resumes the same audio at the same spot with
//! a fade-in and shows "back on air after update <sha>" for [`BANNER_FOR`].

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::station::{Out, Station};

/// The exit code that tells the supervisor "start me again (new build)".
pub const EXIT_CODE: u8 = 75;
/// How often the request file is looked for.
pub const POLL_EVERY: Duration = Duration::from_secs(1);
/// The music fades out this long before the player exits.
pub const FADE_OUT: Duration = Duration::from_millis(1000);
/// And back in this long after the restart.
pub const FADE_IN: Duration = Duration::from_millis(1500);
/// How long the "back on air after update" banner stays.
pub const BANNER_FOR: Duration = Duration::from_secs(10);
/// A request that comes while a jingle is on air waits this long for it
/// to end (AIR-1); then the jingle is cut and re-queued. Plus [`FADE_OUT`]
/// it stays under the supervisor's RESTART_WAIT (10 s).
pub const HOLD_FOR_JINGLE: Duration = Duration::from_secs(7);
/// A marker older than this is stale (the player was not restarted by the
/// station, or long ago): it is ignored.
pub const MARKER_MAX_AGE: u64 = 600;

/// How the player ended its run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    /// The listener quit.
    Quit,
    /// The station asked for a restart (exit [`EXIT_CODE`]).
    Restart,
}

/// `control/restart.json` (written by integration/station.sh).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub commit: String,
}

/// `$RADIO_HOME/control/restart.json`.
pub fn request_path() -> PathBuf {
    crate::home::radio_home()
        .join("control")
        .join("restart.json")
}

/// `$RADIO_HOME/state/player-restart.json`.
pub fn marker_path() -> PathBuf {
    crate::home::radio_home()
        .join("state")
        .join("player-restart.json")
}

/// The first 7 characters of a commit id.
pub fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// Polls the request file every [`POLL_EVERY`].
pub struct Watch {
    pub path: PathBuf,
    next: Instant,
    /// A request was seen (it is answered once).
    pub seen: bool,
}

impl Watch {
    pub fn new(path: PathBuf, now: Instant) -> Self {
        Self {
            path,
            next: now,
            seen: false,
        }
    }

    /// The request, the first time it is there (an unreadable or half
    /// file still counts: the supervisor asked).
    pub fn poll(&mut self, now: Instant) -> Option<Request> {
        if self.seen || now < self.next {
            return None;
        }
        self.next = now + POLL_EVERY;
        let bytes = std::fs::read(&self.path).ok()?;
        self.seen = true;
        Some(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// The request is answered: delete it (the supervisor waits for that).
    pub fn done(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What the player saves before a restart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub v: u32,
    pub commit: String,
    #[serde(default)]
    pub reason: String,
    /// What was playing: the episode's (or the single URL's) address.
    pub url: String,
    #[serde(default)]
    pub episode: Option<u32>,
    pub position_seconds: f64,
    pub saved_at_unix: u64,
    /// The listener had paused: start paused again (AIR-4).
    #[serde(default)]
    pub paused: bool,
    /// The listener had muted: start muted again.
    #[serde(default)]
    pub muted: bool,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Marker {
    pub fn new(req: &Request, url: &str, episode: Option<u32>, position: f64) -> Self {
        Self {
            v: 1,
            commit: req.commit.clone(),
            reason: req.reason.clone(),
            url: url.to_string(),
            episode,
            position_seconds: (position.max(0.) * 10.).round() / 10.,
            saved_at_unix: unix_now(),
            paused: false,
            muted: false,
        }
    }

    /// Where to start again: a little before the saved spot.
    pub fn start_at(&self) -> f64 {
        (self.position_seconds - crate::state::REWIND).max(0.)
    }

    /// "back on air after update abc1234".
    pub fn banner(&self) -> String {
        if self.commit.is_empty() {
            "back on air after update".into()
        } else {
            format!("back on air after update {}", short(&self.commit))
        }
    }
}

pub fn save_marker(path: &Path, marker: &Marker) -> Result<()> {
    let mut json = serde_json::to_vec(marker)?;
    json.push(b'\n');
    crate::home::write_atomically(path, &json)
        .with_context(|| format!("cannot write {}", path.display()))
}

/// Reads and deletes the marker; None if there is none, it is broken, or
/// it is older than [`MARKER_MAX_AGE`].
pub fn take_marker(path: &Path) -> Option<Marker> {
    let bytes = std::fs::read(path).ok()?;
    let _ = std::fs::remove_file(path);
    let m: Marker = serde_json::from_slice(&bytes).ok()?;
    let fresh = unix_now().saturating_sub(m.saved_at_unix) <= MARKER_MAX_AGE;
    (m.v == 1 && m.position_seconds.is_finite() && fresh).then_some(m)
}

/// A restart that was asked for and is fading out.
pub struct Pending {
    pub request: Request,
    pub exit_at: Instant,
}

/// Answers a restart request: saves the marker (what plays, where:
/// `position` is the music mpv's, else the app's) and starts the fade-out.
/// The caller saves its resume point, carries out the outs, and when
/// `exit_at` comes calls [`Watch::done`] and exits with [`EXIT_CODE`].
pub fn begin(
    station: &mut Station,
    position: Option<f64>,
    request: Request,
    marker: &Path,
    now: Instant,
) -> (Pending, Vec<Out>) {
    let app = &station.app;
    let mut m = Marker::new(
        &request,
        &app.episode().url,
        (!app.single_url).then(|| app.episode().number),
        position.unwrap_or(app.position),
    );
    m.paused = station.is_paused();
    m.muted = station.muted;
    let saved = save_marker(marker, &m);
    let mut outs = station.fade_out_for_restart(&request.commit, now, FADE_OUT);
    if let Err(e) = saved {
        station.say(format!("{e:#}"));
    }
    outs.push(Out::Log(serde_json::json!({
        "event": "restart_saved",
        "url": m.url,
        "episode": m.episode,
        "position_seconds": m.position_seconds,
        "marker": marker.display().to_string(),
    })));
    (
        Pending {
            request,
            exit_at: now + FADE_OUT,
        },
        outs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tests::temp_dir;

    #[test]
    fn the_request_is_seen_once_per_second_and_deleted_when_done() {
        let dir = temp_dir("restart-watch");
        let path = dir.join("control").join("restart.json");
        let t0 = Instant::now();
        let mut w = Watch::new(path.clone(), t0);
        assert_eq!(w.poll(t0), None, "no file yet");
        crate::home::write_atomically(
            &path,
            br#"{"v":1,"reason":"merge","commit":"0123456789abcdef","requested_at":"2026-12-18T12:00:00Z"}"#,
        )
        .unwrap();
        assert_eq!(
            w.poll(t0 + Duration::from_millis(500)),
            None,
            "polls every 1 s"
        );
        let r = w.poll(t0 + Duration::from_millis(1000)).expect("seen");
        assert_eq!((r.reason.as_str(), short(&r.commit)), ("merge", "0123456"));
        assert_eq!(w.poll(t0 + Duration::from_secs(5)), None, "answered once");
        assert!(path.exists(), "kept until the fade is over");
        w.done();
        assert!(!path.exists(), "deleted: the supervisor sees it was taken");
        // A broken file still counts as a request.
        std::fs::write(&path, "{").unwrap();
        let mut w = Watch::new(path.clone(), t0);
        assert_eq!(w.poll(t0), Some(Request::default()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_marker_round_trips_once_and_goes_stale() {
        let dir = temp_dir("restart-marker");
        let path = dir.join("state").join("player-restart.json");
        let req = Request {
            reason: "merge".into(),
            commit: "abcdef0123".into(),
        };
        let m = Marker::new(&req, "/tmp/tone.wav", Some(80), 125.46);
        save_marker(&path, &m).unwrap();
        let back = take_marker(&path).expect("fresh");
        assert_eq!(back, m);
        assert_eq!(back.position_seconds, 125.5);
        assert_eq!(back.start_at(), 125.5 - crate::state::REWIND);
        assert_eq!(back.banner(), "back on air after update abcdef0");
        assert!(
            !path.exists(),
            "taken: a later plain start is not a restart"
        );
        assert_eq!(take_marker(&path), None);
        let mut old = m.clone();
        old.saved_at_unix -= MARKER_MAX_AGE + 5;
        save_marker(&path, &old).unwrap();
        assert_eq!(take_marker(&path), None, "stale");
        std::fs::write(&path, "junk").unwrap();
        assert_eq!(take_marker(&path), None, "broken");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mute_survives_the_update() {
        let dir = temp_dir("restart-muted");
        let path = dir.join("state").join("player-restart.json");
        let mut m = Marker::new(&Request::default(), "/tmp/tone.wav", None, 3.);
        m.muted = true;
        save_marker(&path, &m).unwrap();
        assert!(take_marker(&path).expect("fresh").muted);
        // A marker from an older build has no "muted": not muted.
        let mut v: serde_json::Value = serde_json::to_value(&m).unwrap();
        v.as_object_mut().unwrap().remove("muted");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, v.to_string()).unwrap();
        assert!(!take_marker(&path).expect("fresh").muted);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
