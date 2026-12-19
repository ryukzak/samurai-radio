//! The words of the program routines (docs/rundown-design.md P6.7): sign-on, sign-off, the
//! "what's on later" tease, and the meeting pair: the reminder before a meeting block ("the
//! music takes a rest") and the welcome back after it ("nice to see you again"). Each has a
//! template (several original wordings, picked by the slot id so a day does not repeat itself)
//! and a claude prompt whose facts (times, titles) must survive verbatim. A hidden meeting
//! title is never in a template, a prompt or a script: it is "a meeting".

use crate::numbers::cardinal;
use crate::prompts::{NO_FLASH, about_length};
use crate::routine::spoken_time;
use chrono::{NaiveDateTime, Timelike, Weekday};
use sha2::{Digest, Sha256};

pub const SIGN_ON_SECONDS: f64 = 30.0;
pub const SIGN_OFF_SECONDS: f64 = 20.0;
pub const TEASE_SECONDS: f64 = 15.0;
pub const BEFORE_SECONDS: f64 = 12.0;
pub const AFTER_SECONDS: f64 = 10.0;

fn pick<'a>(key: &str, from: &'a [&'a str]) -> &'a str {
    let h = Sha256::digest(key.as_bytes());
    from[h[0] as usize % from.len()]
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// "two o'clock" from a local time; exact to the minute ("sixteen minutes past ten"), so a
/// meeting at 10:16 is never announced as "a quarter past ten".
pub fn clock(t: NaiveDateTime) -> String {
    let (h, m) = (t.hour(), t.minute());
    if m % 5 == 0 {
        return spoken_time(h, m);
    }
    let hour = |h: u32| crate::routine::HOURS[(h % 12) as usize];
    let minutes = |n: u32| match n {
        1 => "one minute".to_string(),
        n => format!("{} minutes", cardinal(n as u64)),
    };
    if m < 30 {
        format!("{} past {}", minutes(m), hour(h))
    } else {
        format!("{} to {}", minutes(60 - m), hour(h + 1))
    }
}

/// "A, B and C".
fn list(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        n => format!("{}, and {}", v[..n - 1].join(", "), v[n - 1]),
    }
}

/// A meeting as the announcer names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Meeting {
    /// `None` = hidden: "a meeting" / "one more meeting".
    pub title: Option<String>,
    pub starts: NaiveDateTime,
}

/// "the Sprint review at two o'clock" / "one more at half past four".
fn meeting_phrases(ms: &[Meeting]) -> Vec<String> {
    ms.iter()
        .enumerate()
        .map(|(i, m)| match &m.title {
            Some(t) => format!("{t} at {}", clock(m.starts)),
            None if i == 0 => format!("a meeting at {}", clock(m.starts)),
            None => format!("one more at {}", clock(m.starts)),
        })
        .collect()
}

fn greeting(t: NaiveDateTime) -> &'static str {
    match t.hour() {
        0..=11 => "Good morning",
        12..=16 => "Good afternoon",
        _ => "Good evening",
    }
}

// ---------------------------------------------------------------- sign-on

pub struct SignOn<'a> {
    pub id: &'a str,
    pub program: &'a str,
    pub at: NaiveDateTime,
    /// Today's meetings from the sign-on to the program's end.
    pub meetings: Vec<Meeting>,
}

const SIGN_ON_OPEN: [&str; 3] = [
    "{greet}, this is Samurai Radio, and the {program} is on the air.",
    "{greet}, friends! Samurai Radio here, and the {program} begins right now.",
    "{greet} and welcome to the {program} on Samurai Radio.",
];

fn meetings_line(ms: &[Meeting]) -> String {
    let p = meeting_phrases(ms);
    match ms.len() {
        0 => "No meetings on the books, so settle in with the music.".into(),
        1 => format!("One meeting on the books: {}.", p[0]),
        n => format!(
            "{} meetings on the books: {}.",
            cap(&cardinal(n as u64)),
            list(&p)
        ),
    }
}

impl SignOn<'_> {
    pub fn template(&self) -> String {
        let open = pick(self.id, &SIGN_ON_OPEN)
            .replace("{greet}", greeting(self.at))
            .replace("{program}", self.program);
        format!("{open} {}", meetings_line(&self.meetings))
    }

    pub fn required(&self) -> Vec<String> {
        let mut r: Vec<String> = self.meetings.iter().map(|m| clock(m.starts)).collect();
        r.extend(self.meetings.iter().filter_map(|m| m.title.clone()));
        r
    }

    pub fn prompt(&self) -> String {
        let ms = if self.meetings.is_empty() {
            "There are no meetings today; say so in passing.".to_string()
        } else {
            format!(
                "Name today's meetings, exactly as listed, with their times said exactly as \
                 written: {}. A meeting listed without a name is simply \"a meeting\" or \"one \
                 more\": do not invent a name or a topic for it.",
                meeting_phrases(&self.meetings).join("; ")
            )
        };
        format!(
            "Write the sign-on of Samurai Radio's program \"{}\", {}. Greet the listener \
             (\"{}\") and say the program is on the air. {ms} Warm, 1930s radio style. {NO_FLASH}",
            self.program,
            about_length(SIGN_ON_SECONDS),
            greeting(self.at)
        )
    }
}

// ---------------------------------------------------------------- sign-off

pub struct SignOff<'a> {
    pub id: &'a str,
    pub program: &'a str,
    pub weekday: Weekday,
    /// `after_end = "stop"`: the music stops too.
    pub music_stops: bool,
}

const SIGN_OFF: [&str; 3] = [
    "That's the {program} on Samurai Radio. {music}; see you {when}, folks!",
    "And so the {program} comes to a close here on Samurai Radio. {music}; until {when}, friends!",
    "This has been the {program} on Samurai Radio. {music}; see you {when}!",
];

impl SignOff<'_> {
    fn when(&self) -> &'static str {
        match self.weekday {
            Weekday::Fri | Weekday::Sat => "Monday",
            _ => "tomorrow",
        }
    }

    fn music(&self) -> &'static str {
        if self.music_stops {
            "The music takes a bow too"
        } else {
            "The music plays on"
        }
    }

    pub fn template(&self) -> String {
        pick(self.id, &SIGN_OFF)
            .replace("{program}", self.program)
            .replace("{music}", self.music())
            .replace("{when}", self.when())
    }

    pub fn prompt(&self) -> String {
        format!(
            "Write the sign-off of Samurai Radio's program \"{}\", {}. Say the program is over, \
             that {}, and goodbye until {}. Warm, 1930s radio style. {NO_FLASH}",
            self.program,
            about_length(SIGN_OFF_SECONDS),
            self.music().to_lowercase(),
            self.when()
        )
    }
}

// ---------------------------------------------------------------- tease

/// One thing coming up: "your Sprint review at two", "the weather at three".
#[derive(Debug, Clone, PartialEq)]
pub struct Later {
    pub what: String,
    pub at: NaiveDateTime,
}

pub struct Tease<'a> {
    pub id: &'a str,
    pub items: Vec<Later>,
}

const TEASE_OPEN: [&str; 3] = [
    "Coming up later on Samurai Radio:",
    "Stay tuned, friends! Later on Samurai Radio:",
    "A look at what's ahead on Samurai Radio:",
];

impl Tease<'_> {
    fn phrases(&self) -> Vec<String> {
        self.items
            .iter()
            .map(|l| format!("{} at {}", l.what, clock(l.at)))
            .collect()
    }

    pub fn template(&self) -> String {
        format!("{} {}.", pick(self.id, &TEASE_OPEN), list(&self.phrases()))
    }

    pub fn required(&self) -> Vec<String> {
        self.items.iter().map(|l| clock(l.at)).collect()
    }

    pub fn prompt(&self) -> String {
        format!(
            "Write a short \"coming up later\" tease for Samurai Radio, {}. Mention exactly these, \
             with the times said exactly as written: {}. A meeting without a name is \"a \
             meeting\": do not invent one. {NO_FLASH}",
            about_length(TEASE_SECONDS),
            self.phrases().join("; ")
        )
    }
}

// ---------------------------------------------------------------- meeting reminder

pub struct Before<'a> {
    pub id: &'a str,
    /// `None` = hidden.
    pub title: Option<String>,
    /// "in five minutes".
    pub when: String,
    pub starts: NaiveDateTime,
    /// "in the Kyoto room", "on the video line" or "".
    pub place: String,
    /// The sign-off is folded in (the meeting runs past the program's end).
    pub sign_off: Option<String>,
}

const REST: [&str; 4] = [
    "The music takes a rest; see you after the meeting!",
    "We'll keep the record player quiet while you're in there. See you after!",
    "The band takes five while you meet; we'll be right here when you're done.",
    "Samurai Radio goes quiet for the duration. Good luck in there!",
];

impl Before<'_> {
    pub fn template(&self) -> String {
        let subject = self
            .title
            .clone()
            .unwrap_or_else(|| "Your next meeting".into());
        let place = if self.place.is_empty() {
            String::new()
        } else {
            format!(", {}", self.place)
        };
        let end = match &self.sign_off {
            Some(p) => format!("That's the {p} on Samurai Radio for today; enjoy your meeting!"),
            None => pick(self.id, &REST).to_string(),
        };
        format!(
            "Attention, Samurai Radio listeners! {subject} begins {}, at {}{place}. {end}",
            self.when,
            clock(self.starts)
        )
    }

    pub fn required(&self) -> Vec<String> {
        let mut r = vec![clock(self.starts)];
        if let Some(t) = &self.title {
            r.push(t.clone());
        }
        r
    }

    pub fn prompt(&self) -> String {
        let what = match &self.title {
            Some(t) => format!(
                "the meeting \"{t}\" begins {}, at {}. Say the meeting's name exactly as \"{t}\"",
                self.when,
                clock(self.starts)
            ),
            None => format!(
                "their next meeting begins {}, at {}. Call it simply \"a meeting\" or \"your next \
                 meeting\"; do not invent a name or a topic for it",
                self.when,
                clock(self.starts)
            ),
        };
        let place = if self.place.is_empty() {
            "Do not mention where it is.".to_string()
        } else {
            format!("Mention that it is {}.", self.place)
        };
        let end = match &self.sign_off {
            Some(p) => format!(
                "The program \"{p}\" ends during the meeting: close it here too, a goodbye for \
                 today."
            ),
            None => "Then say the music takes a rest during the meeting and the station will be \
                     here after it."
                .to_string(),
        };
        format!(
            "Write a meeting reminder for Samurai Radio, {}. Tell the listener that {what}, and \
             say the time exactly as \"{}\". {place} {end} Period style. {NO_FLASH}",
            about_length(BEFORE_SECONDS),
            clock(self.starts)
        )
    }
}

// ---------------------------------------------------------------- welcome back

pub struct After<'a> {
    pub id: &'a str,
    /// Hard jingles that waited for the meeting's end ("one merge came in").
    pub waited_merges: usize,
    pub waited_other: usize,
    /// The next news slot, local.
    pub next_news: Option<NaiveDateTime>,
}

const WELCOME: [&str; 5] = [
    "And we're back! Nice to see you again, folks.",
    "Welcome back, friends! Good to have you with us again.",
    "There you are! Nice to see you again; the music picks up right where it left off.",
    "Back on the air, and glad you're here again!",
    "Well, hello again! Samurai Radio is glad to have you back.",
];

impl After<'_> {
    fn waited(&self) -> Option<String> {
        let n = |k: usize, one: &str, many: &str| {
            if k == 1 {
                format!("one {one}")
            } else {
                format!("{} {many}", cardinal(k as u64))
            }
        };
        match (self.waited_merges, self.waited_other) {
            (0, 0) => None,
            (m, 0) => Some(format!(
                "{} came in while you were away",
                n(m, "merge", "merges")
            )),
            (0, o) => Some(format!("{} waited for you", n(o, "bulletin", "bulletins"))),
            (m, o) => Some(format!(
                "{} and {} waited for you",
                n(m, "merge", "merges"),
                n(o, "bulletin", "bulletins")
            )),
        }
    }

    pub fn template(&self) -> String {
        let mut t = pick(self.id, &WELCOME).to_string();
        if let Some(w) = self.waited() {
            t.push_str(&format!(" {}; it's coming right up.", cap(&w)));
        }
        if let Some(n) = self.next_news {
            t.push_str(&format!(" The next news is at {}.", clock(n)));
        }
        t
    }

    pub fn required(&self) -> Vec<String> {
        self.next_news.map(clock).into_iter().collect()
    }

    pub fn prompt(&self) -> String {
        let mut facts = vec![];
        if let Some(w) = self.waited() {
            facts.push(format!("{w} and airs right after this"));
        }
        if let Some(n) = self.next_news {
            facts.push(format!(
                "the next news is at {}: say it exactly so",
                clock(n)
            ));
        }
        let facts = if facts.is_empty() {
            String::new()
        } else {
            format!(" Also say: {}.", facts.join("; "))
        };
        format!(
            "Write a \"welcome back\" for Samurai Radio, {}: the listener just came back from a \
             meeting and the music returns. Say it is nice to see them again, in your own words. \
             Never name the meeting or guess what it was about.{facts} Warm, 1930s radio style. \
             {NO_FLASH}",
            about_length(AFTER_SECONDS)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn t(h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2027, 1, 8)
            .unwrap()
            .and_hms_opt(h, m, 0)
            .unwrap()
    }

    #[test]
    fn sign_on_names_meetings_and_hides_hidden_titles() {
        let s = SignOn {
            id: "x",
            program: "Workday",
            at: t(9, 0),
            meetings: vec![
                Meeting {
                    title: Some("Sprint review".into()),
                    starts: t(14, 0),
                },
                Meeting {
                    title: None,
                    starts: t(16, 30),
                },
            ],
        };
        let w = s.template();
        assert!(w.starts_with("Good morning"), "{w}");
        assert!(w.contains("Two meetings on the books: Sprint review at two o'clock, and one more at half past four."), "{w}");
        assert!(s.prompt().contains("Sprint review at two o'clock"));
    }

    #[test]
    fn welcome_back_varies_and_never_names_the_meeting() {
        let ids = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let texts: std::collections::BTreeSet<String> = ids
            .iter()
            .map(|id| {
                After {
                    id,
                    waited_merges: 0,
                    waited_other: 0,
                    next_news: None,
                }
                .template()
            })
            .collect();
        assert!(texts.len() >= 3, "{texts:?}");
        let a = After {
            id: "x",
            waited_merges: 1,
            waited_other: 0,
            next_news: Some(t(15, 30)),
        };
        let w = a.template();
        assert!(w.contains("One merge came in while you were away"), "{w}");
        assert!(w.contains("half past three"), "{w}");
    }

    #[test]
    fn reminder_with_the_sign_off_folded_in() {
        let b = Before {
            id: "x",
            title: None,
            when: "in five minutes".into(),
            starts: t(17, 50),
            place: String::new(),
            sign_off: Some("Workday".into()),
        };
        let w = b.template();
        assert!(
            w.contains("Your next meeting begins in five minutes, at ten to six."),
            "{w}"
        );
        assert!(
            w.contains("That's the Workday on Samurai Radio for today"),
            "{w}"
        );
    }
}
