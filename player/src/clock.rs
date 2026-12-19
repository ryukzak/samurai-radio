//! The wall clock, injected: the UI reads the time through a [`Clock`], so
//! tests can pin it (a screen snapshot taken at 23:59 must not differ from
//! one taken at noon). Monotonic `Instant`s (spinners, double-clicks) are
//! not wall-clock time and stay as they are.

use chrono::{DateTime, Local, Utc};

pub trait Clock: Send + Sync {
    /// Now, in UTC.
    fn utc(&self) -> DateTime<Utc>;

    /// Now, on the local wall clock.
    fn local(&self) -> DateTime<Local> {
        self.utc().with_timezone(&Local)
    }
}

/// The real clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn utc(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// A clock that always says the same time (tests).
#[derive(Clone, Copy, Debug)]
pub struct FixedClock(pub DateTime<Utc>);

impl Clock for FixedClock {
    fn utc(&self) -> DateTime<Utc> {
        self.0
    }
}

impl FixedClock {
    /// Today at `h:m` on the local wall clock (far from midnight for
    /// `h` = 12).
    pub fn today_at(h: u32, m: u32) -> Self {
        let local = Local::now()
            .date_naive()
            .and_hms_opt(h, m, 0)
            .and_then(|t| t.and_local_timezone(Local).earliest())
            .expect("a valid local time");
        Self(local.with_timezone(&Utc))
    }
}
