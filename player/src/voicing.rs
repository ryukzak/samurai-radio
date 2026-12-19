//! What the voice is doing with the jingles, for the screen: which one is
//! being voiced (by the automatic worker, `status/voice.status.json`, or
//! by a `v` render job), which wait and in what order, which failed.
//! Pure: the studio gathers the facts, this turns them into labels
//! ("queued #2", "⠋ voicing 14 s (≈35 s)", "voiced 0:12",
//! "voice failed: ...") and the header badge ("🎙 voicing 1 · 2 waiting").

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use crate::jingles::{Jingle, Origin};
use crate::status::VoiceWorker;
use crate::timefmt::clock;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// One jingle's voice state.
#[derive(Clone, Debug, PartialEq)]
pub enum Label {
    /// Its audio is there: its length, and whether it is a library item.
    Voiced { seconds: f64, library: bool },
    /// Being voiced: seconds so far, and about how long a render takes.
    Voicing { seconds: u64, estimate: Option<f64> },
    /// Waiting for the worker: its place (1 = next).
    Queued(usize),
    /// The last try failed.
    Failed(String),
    /// Text only, and no worker to voice it.
    TextOnly,
}

impl Label {
    pub fn text(&self) -> String {
        match self {
            Label::Voiced { seconds, library } => format!(
                "voiced {}{}",
                clock(*seconds),
                if *library { " (library)" } else { "" }
            ),
            Label::Voicing { seconds, estimate } => {
                let spin = SPINNER[*seconds as usize % SPINNER.len()];
                match estimate {
                    Some(e) => format!("{spin} voicing {seconds} s (≈{:.0} s)", e.round()),
                    None => format!("{spin} voicing {seconds} s"),
                }
            }
            Label::Queued(n) => format!("queued #{n}"),
            Label::Failed(why) => format!("voice failed: {why}"),
            Label::TextOnly => "text only - press v".into(),
        }
    }
}

/// The voice's work, as the screen shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    /// Script ids being voiced now, with seconds so far.
    pub voicing: HashMap<String, u64>,
    /// Script ids waiting, the next one first.
    pub waiting: Vec<String>,
    /// About how long a render takes (the last one).
    pub estimate: Option<f64>,
    /// Script ids whose last try failed, with why.
    pub failed: HashMap<String, String>,
    /// The automatic worker is running.
    pub worker: bool,
    /// The worker's state is `working` (the header badge shows only then).
    pub working: bool,
}

impl Queue {
    /// `voicing`: what is being voiced now (worker and `v` jobs);
    /// `worker`: the automatic worker's status, if it runs; `failed`:
    /// the failures the studio saw; `own_estimate`: how long our own last
    /// `v` render took.
    pub fn new(
        list: &[Jingle],
        voicing: HashMap<String, u64>,
        worker: Option<&VoiceWorker>,
        failed: &HashMap<String, String>,
        own_estimate: Option<f64>,
        now: DateTime<Utc>,
    ) -> Self {
        let mut failed = failed.clone();
        failed.retain(|id, _| {
            !voicing.contains_key(id)
                && list
                    .iter()
                    .any(|j| j.id == *id && j.origin == Origin::Script && !j.voiced())
        });
        // The worker's order (voice/src/script.rs sort_queue): priority,
        // highest first; then the oldest; then the id. It skips expired
        // scripts and the ones that failed until they change. An idle
        // worker found nothing it will voice: the scripts left are ones it
        // skips (failed before, not voiceable) or newer than its last look,
        // so nothing is shown as queued and the badge hides.
        let busy = worker.is_some_and(|w| w.working);
        let mut waiting: Vec<&Jingle> = if busy {
            list.iter()
                .filter(|j| j.origin == Origin::Script && !j.voiced())
                .filter(|j| !voicing.contains_key(&j.id) && !failed.contains_key(&j.id))
                .filter(|j| j.expires.is_none_or(|e| e > now))
                .collect()
        } else {
            vec![]
        };
        waiting.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(a.created.cmp(&b.created))
                .then(a.id.cmp(&b.id))
        });
        Self {
            waiting: waiting.into_iter().map(|j| j.id.clone()).collect(),
            voicing,
            estimate: worker.and_then(|w| w.last_render_s).or(own_estimate),
            failed,
            worker: worker.is_some(),
            working: worker.is_some_and(|w| w.working),
        }
    }

    pub fn label(&self, j: &Jingle) -> Label {
        // Being voiced again (R) wins over the old audio.
        if let Some(s) = self.voicing.get(&j.id) {
            return Label::Voicing {
                seconds: *s,
                estimate: self.estimate,
            };
        }
        if let Some(seconds) = j.duration() {
            return Label::Voiced {
                seconds,
                library: j.origin == Origin::Library,
            };
        }
        if let Some(why) = self.failed.get(&j.id) {
            return Label::Failed(why.clone());
        }
        match self.waiting.iter().position(|id| *id == j.id) {
            Some(i) => Label::Queued(i + 1),
            None => Label::TextOnly,
        }
    }

    /// "🎙 voicing 1 · 2 waiting" while the worker's state is `working`;
    /// None when it is idle, stopped or absent (a `v` render shows in its
    /// row only).
    pub fn badge(&self) -> Option<String> {
        if !self.working {
            return None;
        }
        match (self.voicing.len(), self.waiting.len()) {
            (0, 0) => None,
            (0, w) => Some(format!("🎙 {w} waiting")),
            (v, 0) => Some(format!("🎙 voicing {v}")),
            (v, w) => Some(format!("🎙 voicing {v} · {w} waiting")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn script(id: &str, priority: u64, created_min: i64) -> Jingle {
        let t0 = DateTime::parse_from_rfc3339("2026-12-18T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        Jingle {
            key: format!("script:{id}"),
            origin: Origin::Script,
            id: id.into(),
            kind: "aside".into(),
            info: crate::kind::KindInfo::of("aside"),
            hand: false,
            sources: vec![],
            title: id.into(),
            text: "text".into(),
            created: Some(t0 + chrono::TimeDelta::minutes(created_min)),
            created_guessed: false,
            voiced_at: None,
            voiced_guessed: false,
            priority,
            expires: Some(t0 + chrono::TimeDelta::hours(6)),
            script: Some(PathBuf::from(format!("{id}.script.json"))),
            segment_json: None,
            ready: None,
            speakers: vec![],
            lines: vec![],
        }
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-18T13:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn worker(current: Option<&str>) -> VoiceWorker {
        VoiceWorker {
            working: current.is_some(),
            current: current.map(String::from),
            seconds: 14,
            queue: 2,
            last_render_s: Some(34.6),
            failed_today: 0,
        }
    }

    #[test]
    fn the_queue_follows_the_workers_order_and_labels_each_jingle() {
        let list = vec![
            script("a-low-new", 30, 20),
            script("b-high", 80, 30),
            script("c-low-old", 30, 10),
            script("d-now", 50, 0),
            script("e-failed", 90, 0),
        ];
        let mut expired = script("f-expired", 99, 0);
        expired.expires = Some(now() - chrono::TimeDelta::minutes(1));
        let mut list = list;
        list.push(expired);
        let w = worker(Some("d-now"));
        let voicing = HashMap::from([("d-now".to_string(), 14)]);
        let failed = HashMap::from([("e-failed".to_string(), "model crashed".to_string())]);
        let q = Queue::new(&list, voicing, Some(&w), &failed, None, now());
        assert_eq!(q.waiting, ["b-high", "c-low-old", "a-low-new"]);
        let labels: Vec<String> = list.iter().map(|j| q.label(j).text()).collect();
        assert_eq!(
            labels,
            [
                "queued #3",
                "queued #1",
                "queued #2",
                "⠼ voicing 14 s (≈35 s)",
                "voice failed: model crashed",
                "text only - press v",
            ]
        );
        assert_eq!(q.badge().as_deref(), Some("🎙 voicing 1 · 3 waiting"));
    }

    #[test]
    fn without_a_worker_text_only_waits_for_v_and_the_badge_hides() {
        let list = vec![script("a", 50, 0), script("b", 50, 1)];
        let q = Queue::new(&list, HashMap::new(), None, &HashMap::new(), None, now());
        assert_eq!(q.label(&list[0]), Label::TextOnly);
        assert_eq!(q.badge(), None, "idle: no badge");
        // A `v` render: voicing, with our own last render as the estimate.
        let voicing = HashMap::from([("b".to_string(), 3)]);
        let q = Queue::new(&list, voicing, None, &HashMap::new(), Some(12.2), now());
        assert_eq!(q.label(&list[1]).text(), "⠸ voicing 3 s (≈12 s)");
        assert_eq!(q.badge(), None, "no worker working: no badge");
        // An idle worker while a `v` render runs: still no badge.
        let mut w = worker(None);
        w.last_render_s = None;
        let voicing = HashMap::from([("b".to_string(), 3)]);
        let q = Queue::new(&list, voicing, Some(&w), &HashMap::new(), None, now());
        assert_eq!(q.badge(), None, "idle worker: no badge");
        // An idle worker with nothing to do: no badge.
        let mut w = worker(None);
        w.last_render_s = None;
        let q = Queue::new(&[], HashMap::new(), Some(&w), &HashMap::new(), None, now());
        assert_eq!(q.badge(), None);
        // An idle worker and scripts it does not take (failed before this
        // player started, not voiceable): not queued, no badge.
        let q = Queue::new(
            &list,
            HashMap::new(),
            Some(&w),
            &HashMap::new(),
            None,
            now(),
        );
        assert_eq!(q.badge(), None, "idle worker: no badge");
        assert_eq!(q.label(&list[0]), Label::TextOnly);
        // A failure is forgotten while it is voiced again.
        let mut w = worker(Some("a"));
        w.last_render_s = None;
        let failed = HashMap::from([("a".to_string(), "x".to_string())]);
        let voicing = HashMap::from([("a".to_string(), 1)]);
        let q = Queue::new(&list, voicing, Some(&w), &failed, None, now());
        assert!(q.failed.is_empty());
        assert_eq!(q.label(&list[0]).text(), "⠙ voicing 1 s");
        assert_eq!(q.badge().as_deref(), Some("🎙 voicing 1 · 1 waiting"));
    }
}
