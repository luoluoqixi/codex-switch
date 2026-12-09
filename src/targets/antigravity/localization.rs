//! Embedded `Antigravity-Hans` overlay scripts, custom translation rules, and
//! CDP injection / probe / restore script builders.
use super::target::TargetKind;
use crate::persistence::files;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, path::Path};

pub(crate) const MAIN_OVERLAY_JS: &str =
    include_str!("../../../assets/antigravity-hans/antigravity-hans-overlay.js");
pub(crate) const SWARM_OVERLAY_JS: &str =
    include_str!("../../../assets/antigravity-hans/swarm-overlay.js");
const UPSTREAM_JSON: &str = include_str!("../../../assets/antigravity-hans/upstream.json");

const HOST_HIDE_UI_STYLE_ID: &str = "codex-switch-hans-hide-ui";
const MAX_CUSTOM_TRANSLATION_BYTES: usize = 64 * 1024;
const MAX_CUSTOM_TRANSLATION_ENTRIES: usize = 2000;
const MAX_CUSTOM_TRANSLATION_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpstreamInfo {
    pub(crate) repository: String,
    pub(crate) version: String,
    pub(crate) commit_short: String,
    pub(crate) overlay_fingerprint: String,
}

pub(crate) fn upstream_info() -> UpstreamInfo {
    let parsed: Value = serde_json::from_str(UPSTREAM_JSON).unwrap_or(Value::Null);
    let repository = parsed["repository"]
        .as_str()
        .unwrap_or("https://github.com/yuexps/Antigravity-Hans")
        .to_owned();
    let version = parsed["version"].as_str().unwrap_or("unknown").to_owned();
    let commit_short = parsed["commit"]
        .as_str()
        .map(|s| s.chars().take(8).collect())
        .unwrap_or_else(|| "unknown".to_owned());
    let overlay_fingerprint = sha256_prefix_16(MAIN_OVERLAY_JS.as_bytes());
    UpstreamInfo {
        repository,
        version,
        commit_short,
        overlay_fingerprint,
    }
}

/// A single custom translation rule (`source = target`, or empty `target` to
/// keep the original English text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CustomTranslation {
    pub(crate) source: String,
    pub(crate) target: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CustomTranslationStats {
    pub(crate) total: usize,
    pub(crate) translated: usize,
    pub(crate) kept_english: usize,
}

/// Parse custom translation rules using the exact format of `Antigravity-Hans`:
/// - Blank lines and `#` comments are ignored.
/// - `source = target` (or full-width `＝`) overrides translation.
/// - `source` alone (or empty right side) keeps the original English phrase.
/// - Case-insensitive duplicates are overridden by later lines (up to 2000 rules).
pub(crate) fn parse_custom_translations(raw: &str) -> Vec<CustomTranslation> {
    let mut entries: Vec<CustomTranslation> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for line in raw.lines() {
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (source, target) = if let Some(pos) = line.find(['=', '＝']) {
            let sep_len = line[pos..].chars().next().map_or(1, char::len_utf8);
            (line[..pos].trim(), line[pos + sep_len..].trim())
        } else {
            (line, "")
        };
        if source.is_empty()
            || source.chars().count() > MAX_CUSTOM_TRANSLATION_CHARS
            || target.chars().count() > MAX_CUSTOM_TRANSLATION_CHARS
        {
            continue;
        }
        let key = source.to_lowercase();
        if let Some(&slot) = index.get(&key) {
            entries[slot].target = target.to_owned();
            continue;
        }
        if entries.len() >= MAX_CUSTOM_TRANSLATION_ENTRIES {
            continue;
        }
        index.insert(key, entries.len());
        entries.push(CustomTranslation {
            source: source.to_owned(),
            target: target.to_owned(),
        });
    }
    entries
}

pub(crate) fn custom_translation_stats(rules: &[CustomTranslation]) -> CustomTranslationStats {
    let kept_english = rules.iter().filter(|rule| rule.target.is_empty()).count();
    let total = rules.len();
    CustomTranslationStats {
        total,
        translated: total.saturating_sub(kept_english),
        kept_english,
    }
}

pub(crate) fn load_custom_translations_text(path: &Path) -> Result<String> {
    match fs::read(path) {
        Ok(bytes) => {
            anyhow::ensure!(
                bytes.len() <= MAX_CUSTOM_TRANSLATION_BYTES,
                "Custom translations file exceeds 64 KiB limit"
            );
            String::from_utf8(bytes).context("Custom translations file is not valid UTF-8")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).with_context(|| format!("Could not read {}", path.display())),
    }
}

pub(crate) fn save_custom_translations_text(path: &Path, text: &str) -> Result<()> {
    let normalized = text.replace("\r\n", "\n");
    anyhow::ensure!(
        normalized.len() <= MAX_CUSTOM_TRANSLATION_BYTES,
        "Custom translations exceed 64 KiB limit"
    );
    files::replace_all(vec![(path.to_path_buf(), normalized.into_bytes())], |_| {
        Ok(())
    })
    .with_context(|| format!("Could not save {}", path.display()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalizationConfig {
    pub(crate) keep_english_labels: bool,
    pub(crate) custom_rules: Vec<CustomTranslation>,
}

impl LocalizationConfig {
    /// Content fingerprint covering the embedded overlay, host options, and
    /// custom rules. Any change invalidates the in-page fingerprint and causes
    /// `engine.js` to restore originals and re-translate cleanly in place.
    pub(crate) fn main_fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(MAIN_OVERLAY_JS.as_bytes());
        hasher.update(b"\0host-hide-ui:v1\0keep-en:");
        hasher.update(if self.keep_english_labels { b"1" } else { b"0" });
        for rule in &self.custom_rules {
            hasher.update(b"\0");
            hasher.update(rule.source.as_bytes());
            hasher.update(b"=");
            hasher.update(rule.target.as_bytes());
        }
        hex_prefix_16(&hasher.finalize())
    }

    pub(crate) fn swarm_fingerprint(&self) -> String {
        sha256_prefix_16(SWARM_OVERLAY_JS.as_bytes())
    }

    pub(crate) fn fingerprint_for(&self, kind: &TargetKind) -> String {
        match kind {
            TargetKind::MainPage { .. } | TargetKind::DataPage => self.main_fingerprint(),
            TargetKind::SwarmFrame { .. } => self.swarm_fingerprint(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TargetProbeState {
    pub(crate) installed: bool,
    pub(crate) matches_fingerprint: bool,
    pub(crate) has_cleanup: bool,
}

impl TargetProbeState {
    pub(crate) fn from_cdp_value(value: &Value) -> Self {
        Self {
            installed: value["installed"].as_bool().unwrap_or(false),
            matches_fingerprint: value["matches"].as_bool().unwrap_or(false),
            has_cleanup: value["hasCleanup"].as_bool().unwrap_or(false),
        }
    }
}

pub(crate) fn probe_state_expression(expected_fingerprint: &str) -> String {
    let fp = serde_json::to_string(expected_fingerprint).unwrap_or_else(|_| "\"\"".into());
    format!(
        "(() => ({{ \
            installed: window.__antigravityZhPatchInstalled === true && window.__observedDocument === document, \
            matches: window.__antigravityZhPatchInstalled === true && window.__observedDocument === document && window.__antigravityZhPatchFingerprint === {fp}, \
            hasCleanup: typeof window.__antigravityZhExitAndRestore === 'function' || typeof window.__antigravityZhPatchCleanup === 'function' \
        }}))()"
    )
}

pub(crate) fn build_injection_script(kind: &TargetKind, config: &LocalizationConfig) -> String {
    match kind {
        TargetKind::MainPage { origin } => {
            let body = build_main_body(config);
            let quoted_origin = serde_json::to_string(origin).unwrap_or_else(|_| "\"\"".into());
            format!("(() => {{\n  if (location.origin !== {quoted_origin}) return;\n{body}\n}})()")
        }
        TargetKind::DataPage => {
            let body = build_main_body(config);
            format!("(() => {{\n  if (location.protocol !== 'data:') return;\n{body}\n}})()")
        }
        TargetKind::SwarmFrame { host } => {
            let fp = serde_json::to_string(&config.swarm_fingerprint())
                .unwrap_or_else(|_| "\"\"".into());
            let quoted_host = serde_json::to_string(host).unwrap_or_else(|_| "\"\"".into());
            format!(
                "(() => {{\n\
  if (location.protocol !== 'plugin:' || location.hostname !== {quoted_host} || (location.pathname !== '/' && location.pathname !== '')) return;\n\
  window.__antigravityZhPatchRequestedFingerprint = {fp};\n\
{SWARM_OVERLAY_JS}\n\
}})()"
            )
        }
    }
}

fn build_main_body(config: &LocalizationConfig) -> String {
    let info = upstream_info();
    let fp = serde_json::to_string(&config.main_fingerprint()).unwrap_or_else(|_| "\"\"".into());
    let version = serde_json::to_string(&info.version).unwrap_or_else(|_| "\"\"".into());
    let custom_pairs: Vec<[&str; 2]> = config
        .custom_rules
        .iter()
        .map(|rule| [rule.source.as_str(), rule.target.as_str()])
        .collect();
    let custom_json = serde_json::to_string(&json!(custom_pairs)).unwrap_or_else(|_| "[]".into());
    let keep_en = if config.keep_english_labels { "1" } else { "0" };
    let style_id = serde_json::to_string(HOST_HIDE_UI_STYLE_ID).unwrap();

    // Hide Hans's in-app floating/titlebar controls before the overlay mounts
    // so language management lives cleanly inside Codex Switch without modifying
    // the upstream overlay bundle.
    format!(
        "  window.__antigravityZhPatchRequestedFingerprint = {fp};\n\
  window.__antigravityHansVersion = {version};\n\
  window.__antigravityZhCustom = {custom_json};\n\
  try {{\n\
    window.localStorage?.setItem('antigravityHansLang', 'zh');\n\
    window.localStorage?.setItem('antigravityHansEnglishLabels', '{keep_en}');\n\
  }} catch (_e) {{}}\n\
  (() => {{\n\
    const id = {style_id};\n\
    let style = document.getElementById(id);\n\
    if (!style) {{\n\
      style = document.createElement('style');\n\
      style.id = id;\n\
      (document.head || document.documentElement)?.appendChild(style);\n\
    }}\n\
    style.textContent = '[data-agy-hans-ui]{{display:none!important;pointer-events:none!important;}}';\n\
  }})();\n\
{MAIN_OVERLAY_JS}"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestoreOutcome {
    Restored,
    AlreadyClean,
    DirtyNoCleanup,
}

pub(crate) fn restore_expression() -> String {
    let style_id = serde_json::to_string(HOST_HIDE_UI_STYLE_ID).unwrap();
    format!(
        "(() => {{\n\
  document.getElementById({style_id})?.remove();\n\
  if (typeof window.__antigravityZhExitAndRestore === 'function') {{\n\
    window.__antigravityZhExitAndRestore();\n\
    return 'restored';\n\
  }}\n\
  if (typeof window.__antigravityZhPatchCleanup === 'function') {{\n\
    window.__antigravityZhPatchCleanup();\n\
    window.__antigravityZhPatchInstalled = false;\n\
    delete window.__antigravityZhPatchFingerprint;\n\
    return 'restored';\n\
  }}\n\
  if (window.__antigravityZhPatchInstalled === true && window.__observedDocument === document) {{\n\
    return 'dirty';\n\
  }}\n\
  return 'clean';\n\
}})()"
    )
}

pub(crate) fn parse_restore_outcome(value: &Value) -> RestoreOutcome {
    match value.as_str() {
        Some("restored") => RestoreOutcome::Restored,
        Some("clean") => RestoreOutcome::AlreadyClean,
        _ => RestoreOutcome::DirtyNoCleanup,
    }
}

fn sha256_prefix_16(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_prefix_16(&digest)
}

fn hex_prefix_16(digest: &[u8]) -> String {
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_overlays_and_metadata_are_present() {
        let info = upstream_info();
        assert!(!info.version.is_empty());
        assert_eq!(info.overlay_fingerprint.len(), 16);
        assert!(MAIN_OVERLAY_JS.contains("__antigravityZhPatchInstalled"));
        assert!(MAIN_OVERLAY_JS.contains("__antigravityZhExitAndRestore"));
        assert!(SWARM_OVERLAY_JS.contains("__antigravityZhPatchCleanup"));
    }

    #[test]
    fn parses_custom_translations_matching_hans_semantics() {
        let raw = "\u{feff}# comment\n\n  Auto  \nDefault = 默认\nfull＝全角\nauto = 自动覆盖\nKeepMe =\n";
        let rules = parse_custom_translations(raw);
        assert_eq!(
            rules,
            vec![
                CustomTranslation {
                    source: "Auto".into(),
                    target: "自动覆盖".into(),
                },
                CustomTranslation {
                    source: "Default".into(),
                    target: "默认".into(),
                },
                CustomTranslation {
                    source: "full".into(),
                    target: "全角".into(),
                },
                CustomTranslation {
                    source: "KeepMe".into(),
                    target: String::new(),
                },
            ]
        );
        assert_eq!(
            custom_translation_stats(&rules),
            CustomTranslationStats {
                total: 4,
                translated: 3,
                kept_english: 1,
            }
        );
    }

    #[test]
    fn fingerprint_changes_when_preferences_or_custom_rules_change() {
        let base = LocalizationConfig::default();
        let with_keep_en = LocalizationConfig {
            keep_english_labels: true,
            custom_rules: Vec::new(),
        };
        let with_custom = LocalizationConfig {
            keep_english_labels: false,
            custom_rules: vec![CustomTranslation {
                source: "Settings".into(),
                target: "偏好".into(),
            }],
        };
        assert_ne!(base.main_fingerprint(), with_keep_en.main_fingerprint());
        assert_ne!(base.main_fingerprint(), with_custom.main_fingerprint());
        assert_ne!(
            with_keep_en.main_fingerprint(),
            with_custom.main_fingerprint()
        );
    }

    #[test]
    fn injection_script_includes_origin_guard_and_host_ui_hiding() {
        let config = LocalizationConfig {
            keep_english_labels: true,
            custom_rules: vec![CustomTranslation {
                source: "Turbo".into(),
                target: String::new(),
            }],
        };
        let script = build_injection_script(
            &TargetKind::MainPage {
                origin: "https://127.0.0.1:10150".into(),
            },
            &config,
        );
        assert!(script.contains("location.origin !== \"https://127.0.0.1:10150\""));
        assert!(script.contains("codex-switch-hans-hide-ui"));
        assert!(script.contains("antigravityHansEnglishLabels', '1'"));
        assert!(script.contains("[\"Turbo\",\"\"]"));
    }
}
