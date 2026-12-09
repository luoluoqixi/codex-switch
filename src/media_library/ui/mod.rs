//! Shared theme & media library UI layer reused across all targets
//! (Codex, Antigravity, and future desktop/agent targets).
//!
//! Keeps 100% of the shared visual geometry, card/row presentation, toolbar
//! widgets, effect sliders, and target capability descriptors in one place with
//! zero reverse dependencies on any specific target module.
pub(crate) mod capabilities;
pub(crate) mod chrome;
pub(crate) mod media_items;
pub(crate) mod theme_editor;
pub(crate) mod transport;
pub(crate) mod view_prefs;
