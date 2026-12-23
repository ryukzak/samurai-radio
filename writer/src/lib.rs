//! Samurai Radio writer.
//!
//! T2a (simplest path): local git history -> [`gitlog`] events -> [`news`] scripts, words by a
//! language model ([`llm`]: the local model by default since L4, or the Claude CLI) or
//! deterministic templates ([`speak`]).
//!
//! T2b: [`watch`] worker (seen state, rate limit, roundups), [`settings`] descriptor and
//! live reload of `$RADIO_HOME/config.toml` (T3b: the one writer config; the old `writer.toml`
//! and `config/writer.toml` are read only by its one-shot migration), [`status`] file.
//!
//! W1: [`progress`] (JSON-lines protocol, exit codes, SIGTERM cancel) and [`desk`] (`kinds`,
//! `measure`) for the player's Writer desk.
//!
//! CAL: [`calendar`] reminders (EventKit behind a trait, `[writer.calendar]`) and the
//! [`reminder`] jingle.
//! W3: [`sources`] (the desk's inbox: git, GitHub, CI items with scores, `used_in`, the
//! `inbox/items.json` cache), [`inbox`] (seen/archived marks) and [`compose`] (`git-news --from`
//! items, `regenerate`).
//!
//! S2: [`slots`]: the program clock, the day slot files and `plan` (fill slots ahead).
//!
//! T1: setup wizard + GitHub/blog collectors (kept, not used by T2a).
//!
//! Pipeline: collectors (GitHub via the `gh` CLI, blog RSS/Atom) -> [`event::Event`]
//! -> [`filter::Filters`] (never-announce rules) -> [`score::score`] -> SQLite store.

pub mod blog;
pub mod calendar;
pub mod cast;
pub mod cfgfile;
pub mod collect;
pub mod compose;
pub mod config;
pub mod desk;
pub mod duet;
pub mod eval;
pub mod event;
pub mod filter;
pub mod fixtures;
pub mod focus;
pub mod gh;
pub mod github;
pub mod gitlog;
pub mod headline;
pub mod inbox;
pub mod lang;
pub mod length;
pub mod llm;
pub mod merges;
pub mod news;
pub mod numbers;
pub mod paths;
pub mod people;
pub mod polish;
pub mod preview;
pub mod progress;
pub mod progwords;
pub mod prompts;
pub mod reminder;
pub mod retro;
pub mod routine;
pub mod score;
pub mod script;
pub mod settings;
pub mod setup;
pub mod slots;
pub mod sources;
pub mod speak;
pub mod status;
pub mod store;
pub mod subproc;
pub mod util;
pub mod watch;
pub mod weather;
pub mod when;
