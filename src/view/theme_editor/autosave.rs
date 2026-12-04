//! Revision tracking independent of timers and the window lifetime.
pub(super) struct Autosave {
    enabled: bool,
    revision: u64,
    saved_revision: u64,
    ready: bool,
    adjusting: bool,
}

impl Default for Autosave {
    fn default() -> Self {
        Self {
            enabled: true,
            revision: 0,
            saved_revision: 0,
            ready: false,
            adjusting: false,
        }
    }
}

impl Autosave {
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }
    pub(super) fn dirty(&self) -> bool {
        self.revision != self.saved_revision
    }
    pub(super) fn adjusting(&self) -> bool {
        self.adjusting
    }
    pub(super) fn can_save(&self) -> bool {
        self.enabled && self.dirty() && self.ready && !self.adjusting
    }
    pub(super) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.ready = false;
    }
    pub(super) fn changed(&mut self) {
        self.revision += 1;
        self.ready = false;
    }
    pub(super) fn make_ready(&mut self) {
        self.ready = true;
    }
    pub(super) fn set_adjusting(&mut self, adjusting: bool) {
        self.adjusting = adjusting;
    }
    pub(super) fn mark_saved(&mut self, revision: u64) {
        self.saved_revision = revision;
        // Changes made during the write keep their own debounce/readiness.
        if !self.dirty() {
            self.ready = false;
        }
    }
    pub(super) fn stop_retrying(&mut self) {
        self.ready = false;
    }
}

#[cfg(test)]
mod tests {
    use super::Autosave;

    #[test]
    fn typing_and_dragging_wait_for_their_commit_boundary() {
        let mut state = Autosave::default();
        assert!(state.enabled());
        assert!(!state.can_save());
        state.changed();
        assert!(!state.can_save());
        state.make_ready();
        state.changed(); // A subsequent keystroke restarts the debounce.
        assert!(!state.can_save());
        state.set_adjusting(true);
        state.make_ready(); // Even an older expired timer cannot save a drag.
        assert!(!state.can_save());
        state.set_adjusting(false);
        assert!(state.can_save());
    }

    #[test]
    fn an_in_flight_save_does_not_mark_newer_edits_saved() {
        let mut state = Autosave::default();
        state.changed();
        let saving = state.revision();
        state.changed();
        state.mark_saved(saving);
        assert!(state.dirty());
        assert!(!state.can_save());
        state.make_ready();
        assert!(state.can_save());
        state.mark_saved(state.revision());
        assert!(!state.dirty());
        assert!(!state.can_save());
    }

    #[test]
    fn disabling_and_failures_require_a_new_save_request() {
        let mut state = Autosave::default();
        state.changed();
        state.make_ready();
        state.set_enabled(false);
        state.make_ready(); // A late timer is harmless while disabled.
        assert!(!state.can_save());
        state.set_enabled(true);
        assert!(!state.can_save());
        state.make_ready();
        assert!(state.can_save());
        state.stop_retrying();
        assert!(state.dirty());
        assert!(!state.can_save());
    }
}
