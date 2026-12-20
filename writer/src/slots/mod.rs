//! S2: the program clock and the day slot files (contracts/slots.v1.schema.json,
//! contracts/README.md "Program clock and slots", docs/slots-design.md).
//!
//! - [`clock`]: the `[schedule]` table of config.toml (defaults = the built-in clock), its hash,
//!   and the expansion of one local date into clock slots.
//! - [`day`]: `state/slots-YYYY-MM-DD.json`: the slot types and the one locked read-modify-write
//!   (`flock` on `<file>.lock`, re-read, change, bump `rev`, tmp + rename).
//! - [`plan`]: `radio-writer plan`: fill the slots due soon (policies, news rules, fold), write
//!   their scripts for the voice.
//! - [`oneoff`]: the writer's one-off hard slots (calendar reminders, breaking news).
//! - [`program`]: programs (docs/rundown-design.md Part A): `[[program]]`, the presets,
//!   resolving, dayparts, the expansion of a running program.
//! - [`rundown`]: the pass that keeps a day in step with its program, the calendar (meeting
//!   blocks, before / after jingles) and the talk cap; start and stop.
//! - [`view`]: the rundown as text (`radio-writer program rundown`, the demo).

pub mod clock;
pub mod day;
pub mod oneoff;
pub mod plan;
pub mod program;
pub mod rundown;
pub mod speakers;
pub mod view;

pub use clock::Schedule;
pub use day::{DayFile, Slot};
