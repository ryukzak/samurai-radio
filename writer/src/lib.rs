//! Samurai Radio writer, milestone T1: setup wizard + collectors (no LLM yet).
//!
//! Pipeline: collectors (GitHub via the `gh` CLI, blog RSS/Atom) -> [`event::Event`]
//! -> [`filter::Filters`] (never-announce rules) -> [`score::score`] -> SQLite store.

pub mod blog;
pub mod collect;
pub mod config;
pub mod event;
pub mod filter;
pub mod fixtures;
pub mod gh;
pub mod github;
pub mod paths;
pub mod preview;
pub mod score;
pub mod setup;
pub mod store;
pub mod util;
