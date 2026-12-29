//! Selection runtime-witness stage: baseline, support, locality, and language-navigation rules.
//!
//! Composes baseline, support, locality, and language-navigation stages after entrypoint and
//! test-witness multipliers.

pub(crate) mod baseline;
pub(crate) mod language_navigation;
pub(crate) mod locality;
pub(crate) mod support;
