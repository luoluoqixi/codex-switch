//! Desktop/agent target integrations (Codex, Antigravity, and future targets).
//!
//! Each target owns its application lifecycle, runtime injection/localization,
//! and target-specific UI while reusing shared layers (`app`, `cdp`,
//! `media_library`, `persistence`, `platform`).
pub(crate) mod antigravity;
pub(crate) mod codex;
