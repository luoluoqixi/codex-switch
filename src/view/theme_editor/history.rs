use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EditField {
    Name,
    Image,
    Css,
    Color(usize),
}

pub(super) struct History<T> {
    current: Option<T>,
    previous: VecDeque<T>,
    group: Option<(EditField, Instant)>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            current: None,
            previous: VecDeque::new(),
            group: None,
        }
    }
}

impl<T: Clone + PartialEq> History<T> {
    pub(super) fn replace_current(&mut self, value: T) {
        self.current = Some(value);
    }

    pub(super) fn record(&mut self, value: T, field: Option<EditField>, now: Instant) -> bool {
        if self.current.as_ref() == Some(&value) {
            return false;
        }
        let group = field.is_some_and(|field| {
            self.group.is_some_and(|(last, at)| {
                field == last && now.duration_since(at) < Duration::from_secs(1)
            })
        });
        if let Some(previous) = self.current.replace(value)
            && !group
        {
            if self.previous.len() == 32 {
                self.previous.pop_front();
            }
            self.previous.push_back(previous);
        }
        self.group = field.map(|field| (field, now));
        true
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.previous.is_empty()
    }

    pub(super) fn undo(&mut self) -> Option<T> {
        let value = self.previous.pop_back()?;
        self.current = Some(value.clone());
        self.group = None;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_coalesces_per_field_and_undo_does_not_add_a_history_entry() {
        let mut history = History::default();
        let now = Instant::now();
        history.replace_current(("old", "original CSS", false));
        assert!(history.record(("n", "original CSS", false), Some(EditField::Name), now));
        assert!(history.record(
            ("new", "original CSS", false),
            Some(EditField::Name),
            now + Duration::from_millis(200)
        ));
        assert!(history.record(
            ("new", "edited CSS", false),
            Some(EditField::Css),
            now + Duration::from_millis(300)
        ));
        assert!(history.record(
            ("new", "edited CSS", true),
            None,
            now + Duration::from_millis(400)
        ));
        let restored = history.undo().unwrap();
        assert_eq!(restored, ("new", "edited CSS", false));
        assert!(!history.record(restored, None, now + Duration::from_millis(410)));
        assert_eq!(history.undo(), Some(("new", "original CSS", false)));
        assert_eq!(history.undo(), Some(("old", "original CSS", false)));
        assert!(!history.can_undo());
    }
}
