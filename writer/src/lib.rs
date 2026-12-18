//! Samurai Radio writer.
//!
//! T2a (simplest path): local git history -> [`gitlog`] events -> [`news`] scripts, words by the
//! Claude CLI ([`llm`]) or deterministic templates ([`speak`]).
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
//!
//! T1: setup wizard + GitHub/blog collectors (kept, not used by T2a).
//!
//! Pipeline: collectors (GitHub via the `gh` CLI, blog RSS/Atom) -> [`event::Event`]
//! -> [`filter::Filters`] (never-announce rules) -> [`score::score`] -> SQLite store.

pub mod blog;
pub mod calendar;
pub mod cfgfile;
pub mod collect;
pub mod config;
pub mod desk;
pub mod event;
pub mod filter;
pub mod fixtures;
pub mod gh;
pub mod github;
pub mod gitlog;
pub mod headline;
pub mod lang;
pub mod llm;
pub mod merges;
pub mod news;
pub mod paths;
pub mod people;
pub mod polish;
pub mod preview;
pub mod progress;
pub mod reminder;
pub mod retro;
pub mod routine;
pub mod score;
pub mod settings;
pub mod setup;
pub mod speak;
pub mod status;
pub mod store;
pub mod util;
pub mod watch;
pub mod weather;
pub mod when;
