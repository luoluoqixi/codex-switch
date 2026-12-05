//! A per-operation cancellation handle, independent of the library mutex.
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

#[derive(Clone, Default)]
pub(crate) struct VideoApply(Arc<AtomicU8>);

pub(super) const BEGIN: &str = r#"(() => {
  const active = window.__CODEX_DREAM_SKIN_STATE__;
  window.__CODEX_SWITCH_VIDEO_APPLY__ = { cancelled: false,
    previousBlob: active?.localFileBlob, previousIdentity: active?.localFileIdentity };
  return true;
})()"#;

pub(super) const CANCEL: &str = r#"(() => {
  const operation = window.__CODEX_SWITCH_VIDEO_APPLY__;
  if (!operation) return false;
  operation.cancelled = true;
  if (operation.generation && window.__CODEX_SWITCH_THEME_GENERATION__ === operation.generation)
    window.__CODEX_SWITCH_THEME_GENERATION__ = 'cancelled:' + operation.generation;
  operation.abort?.();
  const state = window.__CODEX_DREAM_SKIN_STATE__;
  if (operation.generation && state?.revision === operation.generation) {
    operation.installed = true;
    if (!operation.updated) state.cleanup?.();
  }
  const staged = window.__CODEX_SWITCH_VIDEO_TRANSFER__;
  if (staged?.url) URL.revokeObjectURL(staged.url);
  delete window.__CODEX_SWITCH_VIDEO_TRANSFER__;
  // The CDP caller clears a newly installed renderer when this returns true.
  // In-place edits instead keep the player alive for the previous payload's rollback.
  return operation.installed === true && !operation.updated;
})()"#;

pub(super) const FINISH: &str = "delete window.__CODEX_SWITCH_VIDEO_APPLY__; true";
pub(super) const RESTORE: &str = "if (window.__CODEX_SWITCH_VIDEO_APPLY__) window.__CODEX_SWITCH_VIDEO_APPLY__.restoring = true; true";

#[derive(Debug)]
pub(crate) struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::tr!("media.video_cancelled"))
    }
}
impl std::error::Error for Cancelled {}

impl VideoApply {
    pub(crate) fn cancel(&self) {
        let _ = self
            .0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire);
    }
    pub(crate) fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) == 1
    }
    pub(crate) fn check(&self) -> anyhow::Result<()> {
        if self.cancelled() {
            Err(Cancelled.into())
        } else {
            Ok(())
        }
    }
    pub(super) fn finish(&self) -> anyhow::Result<()> {
        self.0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| Cancelled.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_is_shared_but_never_leaks_to_another_operation() {
        let first = VideoApply::default();
        first.clone().cancel();
        assert!(first.check().unwrap_err().is::<Cancelled>());
        assert!(first.finish().is_err());
        let next = VideoApply::default();
        next.finish().unwrap();
        next.cancel();
        assert!(!next.cancelled());
    }
}
