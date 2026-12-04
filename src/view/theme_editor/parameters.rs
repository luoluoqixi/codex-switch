use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(super) enum ParameterKind {
    Appearance,
    SafeArea,
    TaskMode,
}

impl ParameterKind {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::SafeArea => "safeArea",
            Self::TaskMode => "taskMode",
        }
    }

    pub(super) fn values(self) -> &'static [&'static str] {
        match self {
            Self::Appearance => &["auto", "light", "dark"],
            Self::SafeArea => &["auto", "left", "right", "center", "none"],
            Self::TaskMode => &["auto", "full", "ambient", "banner", "off"],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ThemeParameters {
    appearance: Option<String>,
    safe_area: Option<String>,
    task_mode: Option<String>,
    pub(super) focus_x: String,
    pub(super) focus_y: String,
}

impl ThemeParameters {
    pub(super) fn from_json(raw: &Value) -> Self {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let focus = |value: &Value| match value {
            Value::Null => String::new(),
            Value::String(value) => value.clone(),
            value => value.to_string(),
        };
        Self {
            appearance: text(&raw["appearance"]),
            safe_area: text(&raw["art"]["safeArea"]),
            task_mode: text(&raw["art"]["taskMode"]),
            focus_x: focus(&raw["art"]["focusX"]),
            focus_y: focus(&raw["art"]["focusY"]),
        }
    }

    pub(super) fn selected(&self, kind: ParameterKind) -> Option<&str> {
        match kind {
            ParameterKind::Appearance => self.appearance.as_deref(),
            ParameterKind::SafeArea => self.safe_area.as_deref(),
            ParameterKind::TaskMode => self.task_mode.as_deref(),
        }
    }

    pub(super) fn set_selected(&mut self, kind: ParameterKind, value: Option<String>) {
        match kind {
            ParameterKind::Appearance => self.appearance = value,
            ParameterKind::SafeArea => self.safe_area = value,
            ParameterKind::TaskMode => self.task_mode = value,
        }
    }

    pub(super) fn apply(&self, raw: &mut Value) -> anyhow::Result<()> {
        let original = Self::from_json(raw);
        let mut updated = raw.clone();
        for kind in [
            ParameterKind::Appearance,
            ParameterKind::SafeArea,
            ParameterKind::TaskMode,
        ] {
            let value = self.selected(kind);
            if value == original.selected(kind) {
                continue;
            }
            if let Some(value) = value {
                anyhow::ensure!(
                    kind.values().contains(&value),
                    "Invalid {}: {value}",
                    kind.key()
                );
            }
            let object = match kind {
                ParameterKind::Appearance => updated
                    .as_object_mut()
                    .ok_or_else(|| anyhow::anyhow!(crate::tr!("theme_editor.json_object")))?,
                _ => art_object(&mut updated)?,
            };
            if let Some(value) = value {
                object.insert(kind.key().into(), Value::String(value.into()));
            } else {
                object.remove(kind.key());
            }
        }
        for (key, value, before) in [
            ("focusX", &self.focus_x, &original.focus_x),
            ("focusY", &self.focus_y, &original.focus_y),
        ] {
            if value == before {
                continue;
            }
            let value = value.trim();
            let number = if value.is_empty() {
                None
            } else {
                Some(
                    value
                        .parse::<f64>()
                        .ok()
                        .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
                        .ok_or_else(|| {
                            anyhow::anyhow!(crate::tr!("theme_editor.focus_range"; field = key))
                        })?,
                )
            };
            let art = art_object(&mut updated)?;
            if let Some(number) = number {
                art.insert(key.into(), json!(number));
            } else {
                art.remove(key);
            }
        }
        *raw = updated;
        Ok(())
    }
}

fn art_object(raw: &mut Value) -> anyhow::Result<&mut serde_json::Map<String, Value>> {
    if raw["art"].is_null() {
        raw["art"] = json!({});
    }
    raw["art"]
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!(crate::tr!("theme_editor.art_object")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_parameters_preserve_missing_custom_and_legacy_values() {
        for mut raw in [
            json!({}),
            json!({
                "appearance": "none",
                "art": {"safeArea": "future-value", "taskMode": "custom", "focusX": "0.25", "other": true},
                "custom": {"nested": 42}
            }),
        ] {
            let before = raw.clone();
            ThemeParameters::from_json(&raw).apply(&mut raw).unwrap();
            assert_eq!(raw, before);
        }
    }

    #[test]
    fn edits_use_the_renderer_art_schema_and_keep_unrelated_fields() {
        let mut raw = json!({"art": {"other": true}, "palette": {"text": "#fff"}});
        let mut parameters = ThemeParameters::from_json(&raw);
        parameters.set_selected(ParameterKind::Appearance, Some("dark".into()));
        parameters.set_selected(ParameterKind::SafeArea, Some("right".into()));
        parameters.set_selected(ParameterKind::TaskMode, Some("banner".into()));
        parameters.focus_x = "0.25".into();
        parameters.focus_y = "1".into();
        parameters.apply(&mut raw).unwrap();
        assert_eq!(raw["appearance"], "dark");
        assert_eq!(raw["art"]["safeArea"], "right");
        assert_eq!(raw["art"]["taskMode"], "banner");
        assert_eq!(raw["art"]["focusX"].as_f64(), Some(0.25));
        assert_eq!(raw["art"]["focusY"].as_f64(), Some(1.0));
        assert!(raw["art"]["other"].as_bool().unwrap());
        assert!(raw["palette"].is_object());
        parameters.set_selected(ParameterKind::SafeArea, None);
        parameters.focus_x.clear();
        parameters.apply(&mut raw).unwrap();
        assert!(raw["art"].get("safeArea").is_none());
        assert!(raw["art"].get("focusX").is_none());
    }

    #[test]
    fn invalid_focus_or_art_does_not_partially_apply_other_edits() {
        for value in ["-0.1", "1.01", "NaN", "inf", "not-a-number"] {
            let mut raw = json!({"appearance": "auto"});
            let before = raw.clone();
            let mut parameters = ThemeParameters::from_json(&raw);
            parameters.appearance = Some("light".into());
            parameters.focus_x = value.into();
            assert!(parameters.apply(&mut raw).is_err());
            assert_eq!(raw, before);
        }
        let mut raw = json!({"art": "custom"});
        let mut parameters = ThemeParameters::from_json(&raw);
        parameters.safe_area = Some("left".into());
        assert!(parameters.apply(&mut raw).is_err());
        assert_eq!(raw["art"], "custom");
    }
}
