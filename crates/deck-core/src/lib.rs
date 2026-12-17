//! Prose Sound Deck core (P0).
//!
//! Deterministic prose analysis: preprocessing, pronunciation, and the P0 signal families.
//! This crate does no file, network or LLM I/O: callers pass text in and get a [`Report`] out.

pub mod analysis;
pub mod catalogue;
pub mod config;
pub mod g2p;
pub mod lexicon;
pub mod mix;
pub mod phon;
pub mod pos;
pub mod preset;
pub mod profile;
pub mod stats;
pub mod text;
pub mod transform;

pub use analysis::{analyze, analyze_with, Report};
pub use config::Config;
pub use lexicon::Lexicon;
pub use text::{QuoteStyle, Stream};
