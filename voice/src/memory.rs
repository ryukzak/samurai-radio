//! Memory of the voice worker: when to let the TTS model go.
//!
//! The Metal buffer pool of the model grows with the lengths it renders and is only given back
//! when the model and its device are dropped. On a 16 GB Mac that pushes everything into swap,
//! so the long-running worker releases the model by policy (`[voice] model_release`):
//!
//! - idle: no script waiting for `idle_unload_secs` -> drop the model (the next script reloads it,
//!   about 2 s);
//! - guard: after a render the process footprint is over `max_memory_gb` -> drop it right away.
//!
//! `auto` picks by the machine's RAM ([`tier`]). The footprint is the kernel's `phys_footprint`
//! (what Activity Monitor calls Memory), read with `proc_pid_rusage`.

use std::time::{Duration, Instant};

pub const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// `[voice] model_release`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    /// By the machine's RAM ([`tier`]).
    Auto,
    /// Only the idle unload.
    Idle,
    /// Only the memory guard.
    Guard,
    /// Keep the model loaded (the old behaviour).
    Never,
}

impl Release {
    pub const CHOICES: [&'static str; 4] = ["auto", "idle", "guard", "never"];

    pub fn parse(s: &str) -> Option<Release> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Release::Auto),
            "idle" => Some(Release::Idle),
            "guard" => Some(Release::Guard),
            "never" => Some(Release::Never),
            _ => None,
        }
    }
}

/// What `auto` does on a machine with `ram_gb` of RAM: (idle seconds, memory limit in GB).
pub fn tier(ram_gb: f64) -> (Option<u64>, Option<f64>) {
    if ram_gb <= 16.5 {
        (Some(60), Some(4.0))
    } else if ram_gb <= 32.5 {
        (Some(300), Some(8.0))
    } else {
        (None, Some(12.0))
    }
}

/// The idle time `idle` mode uses when neither the user nor the tier names one.
pub const IDLE_FALLBACK_SECS: u64 = 300;
/// The limit `guard` mode uses when neither the user nor the tier names one.
pub const LIMIT_FALLBACK_GB: f64 = 8.0;

/// The policy in effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Policy {
    pub mode: Release,
    /// Unload after this long with nothing to render (None: never for being idle).
    pub idle: Option<Duration>,
    /// Unload after a render that leaves the footprint above this (None: no guard).
    pub limit_bytes: Option<u64>,
    /// The machine's RAM it was decided for.
    pub ram_gb: f64,
}

/// Decide the policy: `mode` and the user's `idle_unload_secs` / `max_memory_gb` (None = not set)
/// on a machine with `ram_gb`. In `auto` the tier decides, and a value the user set wins (and
/// turns that part on even where the tier has it off).
pub fn resolve(
    mode: Release,
    ram_gb: f64,
    user_idle_secs: Option<f64>,
    user_limit_gb: Option<f64>,
) -> Policy {
    let (tier_idle, tier_limit) = tier(ram_gb);
    let user_idle = user_idle_secs.map(|s| s.max(0.0).round() as u64);
    let (idle, limit) = match mode {
        Release::Auto => (user_idle.or(tier_idle), user_limit_gb.or(tier_limit)),
        Release::Idle => (
            Some(user_idle.or(tier_idle).unwrap_or(IDLE_FALLBACK_SECS)),
            None,
        ),
        Release::Guard => (
            None,
            Some(user_limit_gb.or(tier_limit).unwrap_or(LIMIT_FALLBACK_GB)),
        ),
        Release::Never => (None, None),
    };
    Policy {
        mode,
        idle: idle.map(Duration::from_secs),
        limit_bytes: limit.map(|g| (g * GB) as u64),
        ram_gb,
    }
}

impl Policy {
    /// `16 GB machine -> auto: unload after 60 s idle, limit 4 GB`.
    pub fn describe(&self) -> String {
        let mode = Release::CHOICES[match self.mode {
            Release::Auto => 0,
            Release::Idle => 1,
            Release::Guard => 2,
            Release::Never => 3,
        }];
        let mut parts = vec![];
        if let Some(d) = self.idle {
            parts.push(match d.as_secs() {
                0 => "unload right after each render".to_string(),
                s => format!("unload after {s} s idle"),
            });
        }
        if let Some(b) = self.limit_bytes {
            let g = b as f64 / GB;
            parts.push(if (g - g.round()).abs() < 0.05 {
                format!("limit {:.0} GB", g)
            } else {
                format!("limit {g:.1} GB")
            });
        }
        if parts.is_empty() {
            parts.push("keep the model loaded".into());
        }
        format!(
            "{:.0} GB machine -> {mode}: {}",
            self.ram_gb,
            parts.join(", ")
        )
    }

    /// Whether the model should go now, `idle_for` after the queue went empty.
    pub fn idle_due(&self, idle_for: Duration) -> bool {
        self.idle.is_some_and(|d| idle_for >= d)
    }
}

/// `3.2 GB` (one decimal).
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GB)
}

/// The machine's RAM in GB (`sysctl hw.memsize`).
pub fn ram_gb() -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        let mut v: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        // SAFETY: the name is NUL-terminated, `v` and `len` are valid for the size we pass.
        let r = unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut v as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if r == 0 && v > 0 {
            return Some(v as f64 / GB);
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        let s = std::fs::read_to_string("/proc/meminfo").ok()?;
        let kb: f64 = s
            .lines()
            .find(|l| l.starts_with("MemTotal:"))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()?;
        Some(kb * 1024.0 / GB)
    }
}

/// RAM for the policy: the real one, or 16 GB (the cautious tier) when it cannot be read.
pub fn ram_gb_or_default() -> f64 {
    ram_gb().unwrap_or(16.0)
}

/// This process's physical footprint in bytes: `phys_footprint` (macOS, includes the Metal
/// buffers), else the resident size from `ps`.
pub fn footprint_bytes() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: an all-zero rusage_info_v2 is a valid value; the kernel fills it in.
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::proc_pid_rusage(
                libc::getpid(),
                libc::RUSAGE_INFO_V2,
                (&mut info as *mut libc::rusage_info_v2).cast(),
            )
        };
        if r == 0 && info.ri_phys_footprint > 0 {
            return Some(info.ri_phys_footprint);
        }
    }
    rss_from_ps()
}

fn rss_from_ps() -> Option<u64> {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    let kb: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    Some(kb * 1024)
}

/// The model slot of the worker: loaded on demand, dropped by the policy. Generic so the
/// decisions are tested with a stub engine.
pub struct Slot<E> {
    engine: Option<E>,
    /// When the queue was last seen empty after work (None: busy, or never idle yet).
    idle_since: Option<Instant>,
}

impl<E> Default for Slot<E> {
    fn default() -> Self {
        Slot {
            engine: None,
            idle_since: None,
        }
    }
}

/// Why the model was let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Idle(Duration),
    OverLimit { footprint: u64, limit: u64 },
}

impl<E> Slot<E> {
    pub fn loaded(&self) -> bool {
        self.engine.is_some()
    }

    /// The engine, loading it first when it is not there. Returns whether it was loaded now.
    pub fn get_or_load(
        &mut self,
        load: impl FnOnce() -> anyhow::Result<E>,
    ) -> anyhow::Result<(&mut E, bool)> {
        self.idle_since = None;
        let fresh = self.engine.is_none();
        if fresh {
            self.engine = Some(load()?);
        }
        Ok((self.engine.as_mut().expect("loaded"), fresh))
    }

    /// The queue is empty at `now`: start the idle clock (once) and say whether the model is
    /// due to go.
    pub fn idle_check(&mut self, policy: &Policy, now: Instant) -> Option<Why> {
        let since = *self.idle_since.get_or_insert(now);
        let idle_for = now.saturating_duration_since(since);
        (self.loaded() && policy.idle_due(idle_for)).then_some(Why::Idle(idle_for))
    }

    /// After a render: whether the footprint is over the guard's limit.
    pub fn guard_check(&self, policy: &Policy, footprint: Option<u64>) -> Option<Why> {
        match (self.loaded(), policy.limit_bytes, footprint) {
            (true, Some(limit), Some(f)) if f > limit => Some(Why::OverLimit {
                footprint: f,
                limit,
            }),
            _ => None,
        }
    }

    /// Drop the engine (and with it every model tensor, clone prompt and the Metal device with
    /// its buffer pool). Returns whether there was one.
    pub fn unload(&mut self) -> bool {
        let had = self.engine.take();
        let was = had.is_some();
        drop(had);
        was
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_by_ram() {
        assert_eq!(tier(8.0), (Some(60), Some(4.0)));
        assert_eq!(tier(16.0), (Some(60), Some(4.0)));
        assert_eq!(tier(24.0), (Some(300), Some(8.0)));
        assert_eq!(tier(32.0), (Some(300), Some(8.0)));
        assert_eq!(tier(64.0), (None, Some(12.0)));
        assert_eq!(tier(128.0), (None, Some(12.0)));
    }

    #[test]
    fn parse_modes() {
        assert_eq!(Release::parse("auto"), Some(Release::Auto));
        assert_eq!(Release::parse(" IDLE "), Some(Release::Idle));
        assert_eq!(Release::parse("guard"), Some(Release::Guard));
        assert_eq!(Release::parse("never"), Some(Release::Never));
        assert_eq!(Release::parse("sometimes"), None);
    }

    #[test]
    fn auto_by_machine_and_user_overrides() {
        let p = resolve(Release::Auto, 16.0, None, None);
        assert_eq!(p.idle, Some(Duration::from_secs(60)));
        assert_eq!(p.limit_bytes, Some((4.0 * GB) as u64));
        assert_eq!(
            p.describe(),
            "16 GB machine -> auto: unload after 60 s idle, limit 4 GB"
        );
        let p = resolve(Release::Auto, 32.0, None, None);
        assert_eq!(
            (p.idle, p.limit_bytes),
            (Some(Duration::from_secs(300)), Some((8.0 * GB) as u64))
        );
        let p = resolve(Release::Auto, 64.0, None, None);
        assert_eq!((p.idle, p.limit_bytes), (None, Some((12.0 * GB) as u64)));
        assert_eq!(p.describe(), "64 GB machine -> auto: limit 12 GB");
        // The user's values win, and turn their part on where the tier has it off.
        let p = resolve(Release::Auto, 16.0, Some(0.0), Some(6.0));
        assert_eq!(
            (p.idle, p.limit_bytes),
            (Some(Duration::ZERO), Some((6.0 * GB) as u64))
        );
        assert!(p.describe().contains("unload right after each render"));
        let p = resolve(Release::Auto, 64.0, Some(120.0), None);
        assert_eq!(p.idle, Some(Duration::from_secs(120)));
    }

    #[test]
    fn forced_modes() {
        let p = resolve(Release::Idle, 16.0, None, Some(2.0));
        assert_eq!(
            (p.idle, p.limit_bytes),
            (Some(Duration::from_secs(60)), None)
        );
        let p = resolve(Release::Idle, 64.0, None, None);
        assert_eq!(p.idle, Some(Duration::from_secs(IDLE_FALLBACK_SECS)));
        let p = resolve(Release::Guard, 16.0, Some(10.0), None);
        assert_eq!((p.idle, p.limit_bytes), (None, Some((4.0 * GB) as u64)));
        let p = resolve(Release::Guard, 64.0, None, Some(20.0));
        assert_eq!(p.limit_bytes, Some((20.0 * GB) as u64));
        let p = resolve(Release::Never, 8.0, Some(1.0), Some(1.0));
        assert_eq!((p.idle, p.limit_bytes), (None, None));
        assert_eq!(p.describe(), "8 GB machine -> never: keep the model loaded");
    }

    /// A stand-in for the model: counts its drops.
    struct Stub(std::rc::Rc<std::cell::Cell<u32>>);
    impl Drop for Stub {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn slot_idle_timer_and_guard_with_a_stub_engine() {
        let drops = std::rc::Rc::new(std::cell::Cell::new(0));
        let loads = std::cell::Cell::new(0);
        let load = || {
            loads.set(loads.get() + 1);
            Ok(Stub(drops.clone()))
        };
        let p = resolve(Release::Auto, 16.0, None, None);
        let mut s: Slot<Stub> = Slot::default();
        let t0 = Instant::now();
        // Idle with nothing loaded: nothing to drop.
        assert_eq!(s.idle_check(&p, t0), None);
        let (_, fresh) = s.get_or_load(load).unwrap();
        assert!(fresh);
        let (_, fresh) = s.get_or_load(load).unwrap();
        assert!(!fresh, "loaded once, kept between renders");
        assert_eq!(loads.get(), 1);
        // The idle clock starts when the queue is first seen empty, not before.
        assert_eq!(s.idle_check(&p, t0), None);
        assert_eq!(s.idle_check(&p, t0 + Duration::from_secs(59)), None);
        // Work in between restarts the clock.
        s.get_or_load(load).unwrap();
        let t1 = t0 + Duration::from_secs(59);
        assert_eq!(s.idle_check(&p, t1), None);
        assert_eq!(s.idle_check(&p, t1 + Duration::from_secs(30)), None);
        assert_eq!(
            s.idle_check(&p, t1 + Duration::from_secs(60)),
            Some(Why::Idle(Duration::from_secs(60)))
        );
        assert!(s.unload());
        assert_eq!(drops.get(), 1, "the engine is really dropped");
        assert!(!s.loaded());
        assert!(!s.unload());
        assert_eq!(s.idle_check(&p, t1 + Duration::from_secs(600)), None);
        // The next script reloads.
        let (_, fresh) = s.get_or_load(load).unwrap();
        assert!(fresh);
        assert_eq!(loads.get(), 2);
        // Guard: under the limit keeps it, over drops it.
        assert_eq!(s.guard_check(&p, Some((3.9 * GB) as u64)), None);
        assert_eq!(s.guard_check(&p, None), None, "unknown footprint keeps it");
        assert_eq!(
            s.guard_check(&p, Some((8.3 * GB) as u64)),
            Some(Why::OverLimit {
                footprint: (8.3 * GB) as u64,
                limit: (4.0 * GB) as u64
            })
        );
        // never: neither fires.
        let n = resolve(Release::Never, 16.0, None, None);
        assert_eq!(s.guard_check(&n, Some(u64::MAX)), None);
        assert_eq!(s.idle_check(&n, t1 + Duration::from_secs(86_400)), None);
        // idle 0: the first empty poll after a render lets it go.
        let z = resolve(Release::Auto, 16.0, Some(0.0), None);
        s.get_or_load(load).unwrap();
        assert_eq!(s.idle_check(&z, t1), Some(Why::Idle(Duration::ZERO)));
        drop(s);
        assert_eq!(drops.get(), 2);
    }

    #[test]
    fn footprint_and_ram_are_sane() {
        let f = footprint_bytes().expect("footprint");
        assert!(f > 1024 * 1024, "at least a MB: {f}");
        assert!(f < 64 * 1024 * 1024 * 1024, "under 64 GB: {f}");
        let r = rss_from_ps().expect("ps rss");
        assert!(r > 1024 * 1024, "{r}");
        let ram = ram_gb().expect("hw.memsize");
        assert!((1.0..=4096.0).contains(&ram), "{ram}");
        // Growing the heap shows in the footprint.
        let before = footprint_bytes().unwrap();
        let v = std::hint::black_box(vec![1u8; 256 * 1024 * 1024]);
        let after = footprint_bytes().unwrap();
        assert_eq!(std::hint::black_box(&v)[1234], 1);
        assert!(after > before + 200 * 1024 * 1024, "{before} -> {after}");
        drop(v);
    }
}
