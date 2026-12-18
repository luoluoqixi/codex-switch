//! Application profile store built on top of [`crate::persistence::profiles`].
//!
//! Manages `~/.codex/config.toml` (required) and `~/.codex/auth.json` (optional)
//! or Antigravity config.json, with target-specific validation, editing, and
//! application settings compatibility.
pub(crate) use crate::persistence::settings::{
    AntigravityDefaultTab, CodexDefaultTab, Settings, StartupPage, StartupPreferences,
};
use crate::persistence::{
    files::{read_optional, replace_all, stage},
    paths::application_directory,
    profiles::{ManagedFile, ProfileRepository, ProfileSpec, SwitchOutcome, display_time},
    settings as settings_persistence,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(crate) struct EditorFiles {
    pub config: String,
    pub json: bool,
    pub missing: bool,
    pub auth: Option<Result<String, String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfigFile {
    Config,
    Json,
    Auth,
}

impl ConfigFile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Json => "config.json",
            Self::Config => "config.toml",
            Self::Auth => "auth.json",
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Summary {
    pub model: String,
    pub provider: String,
}

#[derive(Clone)]
pub(crate) struct Profile {
    pub key: String,
    pub name: String,
    pub time: String,
    pub latest_stamp: Option<u128>,
    pub version_count: usize,
    pub summary: Summary,
    pub problem: Option<String>,
    pub is_current: bool,
    pub is_dirty: bool,
    pub versions: Vec<BackupVersion>,
}

#[derive(Clone)]
pub(crate) struct BackupVersion {
    pub id: String,
    pub time: String,
    pub summary: Summary,
    pub problem: Option<String>,
    pub is_current: bool,
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub profiles: Vec<Profile>,
    pub current_name: String,
    pub current: Summary,
    pub has_config: bool,
    pub has_auth: bool,
    pub warning: Option<String>,
    pub settings: Settings,
}

#[derive(Clone)]
pub(crate) struct Store {
    root: PathBuf,
    repo: ProfileRepository,
    shared_settings: Option<PathBuf>,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        let repo = ProfileRepository::new(ProfileSpec {
            backups_dir: root.join("backups"),
            lock_file_name: ".codex-switch.lock".into(),
            files: vec![
                ManagedFile::required(root.join("config.toml"), "config.toml"),
                ManagedFile::optional(root.join("auth.json"), "auth.json"),
            ],
        });
        Self {
            root,
            repo,
            shared_settings: None,
        }
    }

    pub(crate) fn antigravity(&self) -> Self {
        #[cfg(test)]
        let root = self.root.join("antigravity/config");
        #[cfg(not(test))]
        let root = std::env::home_dir()
            .unwrap_or_else(|| self.root.clone())
            .join(".gemini/config");
        let repo = ProfileRepository::new(ProfileSpec {
            backups_dir: root.join("backups"),
            lock_file_name: ".codex-switch.lock".into(),
            files: vec![ManagedFile::required(
                root.join("config.json"),
                "config.json",
            )],
        });
        Self {
            root,
            repo,
            shared_settings: Some(self.settings_path()),
        }
    }

    pub(crate) fn is_antigravity(&self) -> bool {
        self.shared_settings.is_some()
    }

    fn summarize(&self, bytes: &[u8]) -> Result<Summary> {
        if !self.is_antigravity() {
            return summarize(bytes);
        }
        let data: Value = serde_json::from_slice(bytes)
            .ok()
            .filter(Value::is_object)
            .context(crate::tr!("ag.invalid"))?;
        if data["gateway"]["enabled"] != true {
            return Ok(Summary {
                provider: "Google".into(),
                model: crate::tr!("store.default_model").into(),
            });
        }
        let provider = data["gateway"]["url"]
            .as_str()
            .and_then(|url| reqwest::Url::parse(url).ok())
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| crate::tr!("ag.gateway").into());
        Ok(Summary {
            provider,
            model: data["models"]["defaultModelId"]
                .as_str()
                .unwrap_or(crate::tr!("store.default_model"))
                .into(),
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    fn backups(&self) -> PathBuf {
        self.repo.backups_dir().to_path_buf()
    }

    /// Theme and media state belongs to the application directory beside the
    /// default resource libraries, never to the deletable Codex backups.
    /// Earlier releases kept these files under `backups`; move them once.
    pub(crate) fn state_file(&self, name: &str) -> PathBuf {
        let Ok(directory) = application_directory() else {
            return self.backups().join(name);
        };
        let path = directory.join(name);
        let legacy = self.backups().join(name);
        if !path.exists() && legacy.is_file() {
            let moved =
                fs::create_dir_all(&directory).and_then(|()| match fs::rename(&legacy, &path) {
                    Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                        fs::copy(&legacy, &path)
                            .map(|_| ())
                            .and_then(|()| fs::remove_file(&legacy))
                    }
                    result => result,
                });
            if let Err(error) = moved {
                crate::log_warn!(
                    "could not move {} to {}: {error:#}",
                    legacy.display(),
                    path.display()
                );
            }
        }
        path
    }

    pub fn profile_directory(&self, name: &str) -> Result<PathBuf> {
        self.repo.profile_directory(name)
    }

    pub fn version_directory(&self, name: &str, id: &str) -> Result<PathBuf> {
        self.repo.version_directory(name, id)
    }

    pub fn load(&self) -> Result<Snapshot> {
        let files = self.repo.active_files()?;
        let groups = self.repo.groups()?;
        let active_group = self.repo.current_group(&groups, &files)?;
        let mut snapshot = Snapshot {
            settings: self.settings()?,
            has_config: files[0].is_some(),
            has_auth: files.get(1).is_some_and(Option::is_some),
            current_name: active_group
                .clone()
                .unwrap_or_else(|| crate::tr!("store.not_assigned_to_a_profile").into()),
            ..Default::default()
        };
        if let Some(bytes) = &files[0] {
            match self.summarize(bytes) {
                Ok(summary) => snapshot.current = summary,
                Err(_) => {
                    snapshot.warning = if self.is_antigravity() {
                        Some(crate::tr!("ag.invalid").into())
                    } else {
                        Some(
                            crate::tr!(
                                "store.the_current_config_toml_is_invalid_its_original_contents"
                            )
                            .into(),
                        )
                    }
                }
            }
        }
        if files
            .get(1)
            .and_then(Option::as_ref)
            .is_some_and(|bytes| !valid_auth(bytes))
        {
            snapshot.warning = Some(
                crate::tr!("store.the_current_auth_json_is_invalid_its_original_contents").into(),
            );
        }
        let recorded = self.repo.read_state()?;
        for (name, versions) in &groups {
            let latest = versions.first();
            let saved = latest
                .map(|version| self.repo.version_files(version))
                .unwrap_or_else(|| Ok(vec![None; files.len()]));
            let summary = saved
                .as_ref()
                .ok()
                .and_then(|pair| pair[0].as_deref())
                .and_then(|bytes| self.summarize(bytes).ok());
            let problem = match &saved {
                Err(_) => Some(crate::tr!("store.could_not_read_backup_files").into()),
                Ok(_) if latest.is_none() => Some(crate::tr!("store.no_backups").into()),
                Ok(pair) if pair[0].is_none() => Some(
                    if self.is_antigravity() {
                        crate::tr!("ag.missing")
                    } else {
                        crate::tr!("store.missing_config_toml")
                    }
                    .into(),
                ),
                Ok(_) if summary.is_none() => Some(
                    if self.is_antigravity() {
                        crate::tr!("ag.invalid")
                    } else {
                        crate::tr!("store.invalid_config_toml")
                    }
                    .into(),
                ),
                Ok(pair)
                    if pair
                        .get(1)
                        .and_then(Option::as_deref)
                        .is_some_and(|bytes| !valid_auth(bytes)) =>
                {
                    Some(crate::tr!("store.invalid_auth_json").into())
                }
                _ => None,
            };
            let is_current = active_group.as_ref() == Some(name);
            let current_version = if is_current {
                let recorded_id = recorded.as_ref().and_then(|s| s["version"].as_str());
                versions
                    .iter()
                    .find(|v| {
                        Some(v.id.as_str()) == recorded_id
                            && self.repo.version_files(v).is_ok_and(|f| f == files)
                    })
                    .or_else(|| {
                        versions
                            .iter()
                            .find(|v| self.repo.version_files(v).is_ok_and(|f| f == files))
                    })
            } else {
                None
            };
            let history = versions
                .iter()
                .map(|version| {
                    let saved = self.repo.version_files(version);
                    let summary = saved
                        .as_ref()
                        .ok()
                        .and_then(|f| f[0].as_deref())
                        .and_then(|bytes| self.summarize(bytes).ok());
                    let problem = match &saved {
                        Err(_) => Some(crate::tr!("store.could_not_read_backup_files").into()),
                        Ok(f) if f[0].is_none() => {
                            Some(crate::tr!("store.incomplete_backup_files").into())
                        }
                        Ok(_) if summary.is_none() => Some(
                            if self.is_antigravity() {
                                crate::tr!("ag.invalid")
                            } else {
                                crate::tr!("store.invalid_config_toml")
                            }
                            .into(),
                        ),
                        Ok(f)
                            if f.get(1)
                                .and_then(Option::as_deref)
                                .is_some_and(|bytes| !valid_auth(bytes)) =>
                        {
                            Some(crate::tr!("store.invalid_auth_json").into())
                        }
                        _ => None,
                    };
                    BackupVersion {
                        id: version.id.clone(),
                        time: display_time(version.stamp),
                        summary: summary.unwrap_or_default(),
                        problem,
                        is_current: current_version.is_some_and(|v| v.id == version.id),
                    }
                })
                .collect();
            snapshot.profiles.push(Profile {
                key: name.clone(),
                name: name.clone(),
                time: latest
                    .map(|v| display_time(v.stamp))
                    .unwrap_or_else(|| crate::tr!("store.no_versions").into()),
                latest_stamp: latest.map(|v| v.stamp),
                version_count: versions.len(),
                summary: summary.unwrap_or_default(),
                problem,
                is_current,
                is_dirty: is_current && saved.as_ref().ok() != Some(&files),
                versions: history,
            });
        }
        Ok(snapshot)
    }

    pub fn read_config(&self) -> Result<EditorFiles> {
        let _lock = self.repo.lock()?;
        if self.is_antigravity() {
            let raw = read_optional(&self.root.join("config.json"))?;
            return Ok(EditorFiles {
                json: true,
                missing: raw.is_none(),
                config: String::from_utf8(raw.unwrap_or_default()).map_err(|_| {
                    anyhow::anyhow!(crate::tr!("store.invalid_configuration_encoding"))
                })?,
                auth: None,
            });
        }
        let bytes = read_optional(&self.root.join("config.toml"))?.context(crate::tr!(
            "store.config_toml_no_longer_exists_refresh_and_try_again"
        ))?;
        let config = String::from_utf8(bytes).map_err(|_| {
            anyhow::anyhow!(crate::tr!("store.config_toml_is_not_a_valid_utf_8_file"))
        })?;
        let auth = read_optional(&self.root.join("auth.json"))
            .map_err(|err| err.to_string())
            .transpose()
            .map(|result| {
                result.and_then(|bytes| {
                    String::from_utf8(bytes).map_err(|_| crate::tr!("store.auth_utf8").to_string())
                })
            });
        Ok(EditorFiles {
            config,
            auth,
            ..Default::default()
        })
    }

    pub fn save_json(&self, original: Option<&str>, edited: &str) -> Result<String> {
        let parsed: Value = serde_json::from_str(edited).map_err(|e| {
            anyhow::anyhow!(crate::tr!("ag.syntax";line=e.line(),column=e.column()))
        })?;
        anyhow::ensure!(parsed.is_object(), crate::tr!("ag.invalid"));
        self.save_object("config.json", original, edited, crate::tr!("ag.changed"))?;
        Ok(crate::tr!("ag.saved").into())
    }

    pub fn save_auth(&self, original: Option<&str>, edited: &str) -> Result<String> {
        anyhow::ensure!(
            valid_auth(edited.as_bytes()),
            crate::tr!("store.auth_object_required")
        );
        self.save_object(
            "auth.json",
            original,
            edited,
            crate::tr!("store.auth_changed"),
        )?;
        Ok(crate::tr!("store.auth_saved").into())
    }

    fn save_object(
        &self,
        file: &str,
        original: Option<&str>,
        edited: &str,
        changed: &str,
    ) -> Result<()> {
        let _lock = self.repo.lock()?;
        let path = self.root.join(file);
        let staged = stage(&path, edited.as_bytes())?;
        if let Some(original) = original {
            anyhow::ensure!(
                read_optional(&path)?.as_deref() == Some(original.as_bytes()),
                "{changed}"
            );
            staged.persist(&path).map_err(|err| err.error)?;
        } else if let Err(err) = staged.persist_noclobber(&path) {
            if err.error.kind() == io::ErrorKind::AlreadyExists {
                bail!("{changed}");
            }
            return Err(err.error.into());
        }
        Ok(())
    }

    pub fn save_config(&self, original: &str, edited: &str) -> Result<String> {
        if let Err(error) = toml::from_str::<toml::Table>(edited) {
            // Report the location without echoing source lines that may contain credentials.
            let offset = error.span().map_or(0, |span| span.start).min(edited.len());
            let prefix = &edited.as_bytes()[..offset];
            let line = prefix.iter().filter(|&&byte| byte == b'\n').count() + 1;
            let column = String::from_utf8_lossy(
                prefix
                    .rsplit(|&byte| byte == b'\n')
                    .next()
                    .unwrap_or_default(),
            )
            .chars()
            .count()
                + 1;
            bail!(
                crate::tr!("store.invalid_toml_check_the_content_near_line_column"; line = line, column = column)
            );
        }
        let _lock = self.repo.lock()?;
        let path = self.root.join("config.toml");
        anyhow::ensure!(
            read_optional(&path)?.as_deref() == Some(original.as_bytes()),
            crate::tr!("store.config_toml_was_changed_or_deleted_by_another_program")
        );
        replace_all(vec![(path.clone(), edited.as_bytes().to_vec())], |_| {
            if fs::read(&path)? != original.as_bytes() {
                return Err(io::Error::other(crate::tr!(
                    "store.config_toml_changed_before_saving_reopen_it_and_try"
                )));
            }
            Ok(())
        })?;
        Ok(crate::tr!("store.config_toml_saved_reopen_chatgpt_or_start_a_new").into())
    }

    pub fn create_profile(&self, name: &str) -> Result<String> {
        let name = name.trim();
        let limit = self.settings()?.max_versions;
        let files = self.repo.create_profile(name, limit)?;
        Ok(backup_saved_message(name, &files))
    }

    pub fn rename_profile(&self, name: &str, new_name: &str) -> Result<String> {
        self.repo.rename_profile(name, new_name)?;
        Ok(crate::tr!("store.profile_renamed"; name = new_name))
    }

    pub fn backup(&self, name: &str) -> Result<String> {
        let limit = self.settings()?.max_versions;
        let files = self.repo.backup(name, limit)?;
        Ok(backup_saved_message(name, &files))
    }

    pub fn switch(&self, name: &str) -> Result<String> {
        self.switch_to(name, None)
    }

    pub fn switch_version(&self, name: &str, version: &str) -> Result<String> {
        self.switch_to(name, Some(version))
    }

    fn switch_to(&self, name: &str, version: Option<&str>) -> Result<String> {
        let limit = self.settings()?.max_versions;
        match self.repo.switch_to(name, version, limit, |target| {
            if self.is_antigravity() {
                self.summarize(target[0].as_deref().context(crate::tr!("ag.missing"))?)?;
                return Ok(());
            }
            let config = target[0].as_ref().context(crate::tr!(
                "store.the_selected_backup_has_no_config_toml_the_profile"
            ))?;
            summarize(config).map_err(|_| {
                anyhow::anyhow!(crate::tr!(
                    "store.the_selected_backup_s_config_toml_is_invalid_the"
                ))
            })?;
            if let Some(auth) = &target[1]
                && !valid_auth(auth)
            {
                bail!(crate::tr!(
                    "store.the_selected_backup_s_auth_json_is_invalid_the"
                ));
            }
            Ok(())
        })? {
            SwitchOutcome::Reassigned => {
                Ok(crate::tr!("store.the_current_configuration_is_now_assigned_to"; name = name))
            }
            SwitchOutcome::Switched(_) if self.is_antigravity() => {
                Ok(crate::tr!("ag.switched";name=name))
            }
            SwitchOutcome::Switched(selected) => Ok(
                crate::tr!("store.switched_to_reopen_chatgpt_or_start_a_new_conversation"; name = name, arg0 = display_time(selected.stamp)),
            ),
        }
    }

    fn settings_path(&self) -> PathBuf {
        self.shared_settings
            .clone()
            .unwrap_or_else(|| self.backups().join("settings.json"))
    }

    pub(crate) fn initialize_language(&self) -> Result<crate::app::i18n::Language> {
        self.initialize_language_with(crate::app::i18n::Language::detect())
    }

    fn initialize_language_with(
        &self,
        detected: crate::app::i18n::Language,
    ) -> Result<crate::app::i18n::Language> {
        let _lock = self.repo.lock()?;
        settings_persistence::initialize_language(&self.settings_path(), detected)
    }

    fn settings(&self) -> Result<Settings> {
        settings_persistence::read(&self.settings_path())
    }

    pub(crate) fn start_hidden_to_tray(&self, launched_at_login: bool) -> Result<bool> {
        Ok(launched_at_login && self.settings()?.launch_hidden_to_tray)
    }

    pub(crate) fn animation_effects(&self) -> Result<crate::app::animation::AnimationEffects> {
        Ok(self.settings()?.animation_effects)
    }

    pub(crate) fn appearance(&self) -> Result<crate::app::appearance::Appearance> {
        Ok(self.settings()?.appearance)
    }

    pub(crate) fn startup_preferences(&self) -> Result<StartupPreferences> {
        Ok(self.settings()?.startup_preferences())
    }

    pub(crate) fn save_startup_page(&self, page: StartupPage) -> Result<()> {
        let _lock = self.repo.lock()?;
        settings_persistence::save_startup_page(&self.settings_path(), page)
    }

    pub(crate) fn save_codex_default_tab(&self, tab: CodexDefaultTab) -> Result<()> {
        let _lock = self.repo.lock()?;
        settings_persistence::save_codex_default_tab(&self.settings_path(), tab)
    }

    pub(crate) fn save_antigravity_default_tab(&self, tab: AntigravityDefaultTab) -> Result<()> {
        let _lock = self.repo.lock()?;
        settings_persistence::save_antigravity_default_tab(&self.settings_path(), tab)
    }

    pub(crate) fn save_antigravity_localization(
        &self,
        enabled: bool,
        keep_english_labels: bool,
    ) -> Result<()> {
        let _lock = self.repo.lock()?;
        settings_persistence::save_antigravity_localization(
            &self.settings_path(),
            enabled,
            keep_english_labels,
        )
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<String> {
        anyhow::ensure!(
            (1..=1000).contains(&settings.max_versions),
            crate::tr!("store.the_backup_retention_limit_must_be_between_1_and")
        );
        crate::targets::codex::desktop::validate_paths(&settings.app_paths())?;
        crate::targets::antigravity::app::validate_path(&settings.antigravity_app_path)?;
        crate::media_library::wallpaper_app::validate_path(&settings.wallpaper_engine_app_path)?;
        let _lock = self.repo.lock()?;
        settings_persistence::save(&self.settings_path(), self.root(), settings)?;
        self.repo.prune_all_versions_locked(settings.max_versions)?;
        let ag = self.antigravity();
        if ag.backups().is_dir() {
            let _ag_lock = ag.repo.lock()?;
            ag.repo.prune_all_versions_locked(settings.max_versions)?;
        }
        Ok(crate::tr!("store.settings_saved").to_string())
    }

    pub fn delete_version(&self, name: &str, id: &str) -> Result<String> {
        let version = self.repo.delete_version(name, id)?;
        Ok(
            crate::tr!("store.deleted_the_version_of_the_current_configuration_files_were"; name = name, arg0 = display_time(version.stamp)),
        )
    }

    pub fn delete_profiles(&self, names: &[String]) -> Result<String> {
        let deleted = self.repo.delete_profiles(names)?;
        Ok(
            crate::tr!("store.deleted_backup_directories_and_all_their_versions_the_current"; deleted = deleted),
        )
    }
}

fn backup_saved_message(name: &str, files: &[Option<Vec<u8>>]) -> String {
    crate::tr!("store.saved_to"; name = name, arg0 = if files[0].is_none() {
        crate::tr!("store.authentication_file_only")
    } else {
        ""
    })
}

fn summarize(bytes: &[u8]) -> Result<Summary> {
    // Discard parser diagnostics: they may contain source text or credentials.
    let text = std::str::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!(crate::tr!("store.invalid_configuration_encoding")))?;
    let value: toml::Value = toml::from_str(text)
        .map_err(|_| anyhow::anyhow!(crate::tr!("store.invalid_configuration_format")))?;
    Ok(Summary {
        model: value
            .get("model")
            .and_then(toml::Value::as_str)
            .unwrap_or(crate::tr!("store.default_model"))
            .into(),
        provider: value
            .get("model_provider")
            .and_then(toml::Value::as_str)
            .unwrap_or("openai")
            .into(),
    })
}

fn valid_auth(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Value>(bytes).is_ok_and(|value| value.is_object())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn antigravity_switches_complete_files_and_keeps_profiles_separate() {
        let (_dir, codex) = fixture();
        codex.create_profile("Work").unwrap();
        let codex_original = codex.repo.active_files().unwrap();
        let ag = codex.antigravity();
        assert!(!ag.load().unwrap().has_config);
        assert!(ag.read_config().unwrap().missing);
        let first = r#"{"plugins":["a"],"permissions":{"shell":false}}"#;
        let second = r#"{"plugins":["b"],"gateway":{"enabled":true,"url":"https://example.org","apiKey":"test"},"models":{"defaultModelId":"test-model"}}"#;
        ag.save_json(None, first).unwrap();
        fs::write(ag.root.join("auth.json"), "unmanaged").unwrap();
        ag.create_profile("Work").unwrap();
        ag.save_json(Some(first), second).unwrap();
        assert!(ag.load().unwrap().profiles[0].is_dirty);
        ag.create_profile("Relay").unwrap();
        let summary = ag.load().unwrap().current;
        assert_eq!(summary.provider, "example.org");
        assert_eq!(summary.model, "test-model");
        ag.switch("Work").unwrap();
        assert_eq!(ag.read_config().unwrap().config, first);
        let groups = ag.repo.groups().unwrap();
        assert_eq!(groups["Relay"].len(), 2);
        for version in &groups["Relay"] {
            assert!(version.folder.join("config.json").exists());
            assert!(!version.folder.join("auth.json").exists());
        }
        ag.switch_version("Relay", &groups["Relay"][1].id).unwrap();
        assert_eq!(ag.read_config().unwrap().config, second);
        assert_eq!(
            fs::read_to_string(ag.root.join("auth.json")).unwrap(),
            "unmanaged"
        );
        ag.rename_profile("Work", "Home").unwrap();
        assert!(codex.profile_directory("Work").is_ok());
        assert_eq!(codex.repo.active_files().unwrap(), codex_original);
        assert_eq!(codex.load().unwrap().profiles.len(), 1);
    }

    #[test]
    fn antigravity_rejects_invalid_and_stale_writes_and_invalid_backups() {
        let (_dir, codex) = fixture();
        let ag = codex.antigravity();
        ag.save_json(None, "{}").unwrap();
        ag.create_profile("Bad").unwrap();
        let version = &ag.repo.groups().unwrap()["Bad"][0];
        fs::write(version.folder.join("config.json"), "[]").unwrap();
        assert!(ag.switch("Bad").is_err());
        assert!(ag.save_json(None, "{}").is_err());
        assert!(ag.save_json(Some("stale"), "{}").is_err());
        assert!(ag.save_json(Some("{}"), "[]").is_err());
        assert!(
            !ag.save_json(Some("{}"), "{secret")
                .unwrap_err()
                .to_string()
                .contains("secret")
        );
        assert_eq!(ag.read_config().unwrap().config, "{}");
        assert!(ag.load().unwrap().profiles[0].problem.is_some());
    }

    fn fixture() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::new(directory.path().into());
        fs::write(store.root.join("config.toml"), "model = 'original'\n").unwrap();
        fs::write(
            store.root.join("auth.json"),
            r#"{"OPENAI_API_KEY":"fixture-original"}"#,
        )
        .unwrap();
        (directory, store)
    }

    #[test]
    fn editor_creates_auth_only_on_explicit_save_and_preserves_config() {
        let (_dir, store) = fixture();
        let path = store.root.join("auth.json");
        fs::remove_file(&path).unwrap();
        let files = store.read_config().unwrap();
        assert!(files.auth.is_none());
        store
            .save_config(&files.config, "model = 'edited'")
            .unwrap();
        assert!(!path.exists());
        store.save_auth(None, "{}").unwrap();
        let original = store.read_config().unwrap().auth.unwrap().unwrap();
        assert_eq!(original, "{}");
        let edited = r#"{"example":true}"#;
        store.save_auth(Some(&original), edited).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), edited);
        assert_eq!(store.read_config().unwrap().config, "model = 'edited'");
    }

    #[test]
    fn editor_rejects_invalid_auth_and_external_changes() {
        let (_dir, store) = fixture();
        let path = store.root.join("auth.json");
        let original = store.read_config().unwrap().auth.unwrap().unwrap();
        for invalid in ["[]", "private invalid text"] {
            let error = store.save_auth(Some(&original), invalid).unwrap_err();
            assert!(!error.to_string().contains(invalid));
        }
        assert!(store.save_auth(None, "{}").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        fs::write(&path, [0xff]).unwrap();
        assert!(store.read_config().unwrap().auth.unwrap().is_err());
        assert!(store.save_auth(Some(&original), "{}").is_err());
        assert_eq!(fs::read(&path).unwrap(), [0xff]);
        fs::remove_file(&path).unwrap();
        assert!(store.save_auth(Some(&original), "{}").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn repeated_backups_produce_versions_in_one_named_folder() {
        let (_directory, store) = fixture();
        store.create_profile("工作").unwrap();
        store.backup("工作").unwrap();
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.profiles.len(), 1);
        assert_eq!(snapshot.profiles[0].version_count, 2);
        assert_eq!(snapshot.profiles[0].key, "工作");
        let versions = store.repo.groups().unwrap();
        for version in &versions["工作"] {
            assert!(version.folder.join("config.toml").is_file());
            assert!(version.folder.join("auth.json").is_file());
        }
    }

    #[test]
    fn rename_profile_keeps_history_and_dirty_current_version() {
        let (_dir, store) = fixture();
        store.create_profile("Work").unwrap();
        store.backup("Work").unwrap();
        let versions = store.repo.groups().unwrap().remove("Work").unwrap();
        let original = store.repo.active_files().unwrap();
        store.switch_version("Work", &versions[1].id).unwrap();
        fs::write(store.root.join("config.toml"), "model = 'edited'").unwrap();
        let active = store.repo.active_files().unwrap();

        store.rename_profile("Work", "工作配置").unwrap();
        assert!(!store.backups().join("Work").exists());
        assert_eq!(store.repo.active_files().unwrap(), active);
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.current_name, "工作配置");
        assert!(snapshot.profiles[0].is_current && snapshot.profiles[0].is_dirty);
        let state = store.repo.read_state().unwrap().unwrap();
        assert_eq!(state["version"], versions[1].id);
        let groups = store.repo.groups().unwrap();
        assert_eq!(groups["工作配置"].len(), versions.len());
        for (saved, old) in groups["工作配置"].iter().zip(&versions) {
            assert_eq!(saved.id, old.id);
            assert_eq!(store.repo.version_files(saved).unwrap(), original);
        }
    }

    #[test]
    fn rename_profile_allows_case_changes_without_reassigning_identical_copies() {
        let (_dir, store) = fixture();
        store.create_profile("personal").unwrap();
        store.create_profile("Work").unwrap();
        let current = fs::read(store.backups().join("current.json")).unwrap();
        store.rename_profile("personal", "Personal").unwrap();
        assert_eq!(
            fs::read(store.backups().join("current.json")).unwrap(),
            current
        );
        assert!(store.repo.groups().unwrap().contains_key("Personal"));
        assert_eq!(store.load().unwrap().current_name, "Work");
        store.switch("Personal").unwrap();
        assert_eq!(store.load().unwrap().current_name, "Personal");
    }

    #[test]
    fn rename_profile_rejects_collisions_and_invalid_paths_without_moving_files() {
        let (_dir, store) = fixture();
        store.create_profile("Work").unwrap();
        fs::create_dir(store.backups().join("Empty")).unwrap();
        for name in [
            "Empty",
            "../outside",
            ".hidden",
            "CON",
            "current.json",
            "settings.json",
            "",
        ] {
            assert!(store.rename_profile("Work", name).is_err(), "{name}");
        }
        assert!(
            store
                .backups()
                .join("Empty")
                .read_dir()
                .unwrap()
                .next()
                .is_none()
        );
        assert_eq!(store.repo.groups().unwrap()["Work"].len(), 1);
        assert_eq!(store.load().unwrap().current_name, "Work");
    }

    #[cfg(windows)]
    #[test]
    fn rename_profile_rolls_back_if_current_record_cannot_be_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_dir, store) = fixture();
        store.create_profile("Work").unwrap();
        // Allow reads and writes but not replacement of the current marker.
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(store.backups().join("current.json"))
            .unwrap();
        assert!(store.rename_profile("Work", "New").is_err());
        assert!(!store.backups().join("New").exists());
        assert_eq!(store.repo.groups().unwrap()["Work"].len(), 1);
        assert_eq!(store.load().unwrap().current_name, "Work");
    }

    #[test]
    fn identical_copies_have_one_owner_and_switching_changes_it() {
        let (_directory, store) = fixture();
        store.create_profile("官方").unwrap();
        store.create_profile("备用").unwrap();
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.profiles.iter().filter(|p| p.is_current).count(), 1);
        assert_eq!(snapshot.current_name, "备用");
        store.switch("官方").unwrap();
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.current_name, "官方");
        assert_eq!(snapshot.profiles.iter().filter(|p| p.is_current).count(), 1);
        fs::remove_file(store.backups().join("current.json")).unwrap();
        assert_eq!(
            store
                .load()
                .unwrap()
                .profiles
                .iter()
                .filter(|p| p.is_current)
                .count(),
            1
        );
    }

    #[test]
    fn switching_preserves_previous_files_and_restores_the_selected_latest_version() {
        let (_directory, store) = fixture();
        store.create_profile("官方").unwrap();
        fs::write(store.root.join("config.toml"), "model = 'work'\n").unwrap();
        fs::write(
            store.root.join("auth.json"),
            r#"{"OPENAI_API_KEY":"fixture-work"}"#,
        )
        .unwrap();
        store.create_profile("工作").unwrap();
        let before = store.repo.active_files().unwrap();
        store.switch("官方").unwrap();
        assert_eq!(store.load().unwrap().current.model, "original");
        let groups = store.repo.groups().unwrap();
        assert_eq!(groups["工作"].len(), 2);
        assert_eq!(
            store.repo.version_files(&groups["工作"][0]).unwrap(),
            before
        );
        fs::write(store.root.join("config.toml"), "model = 'modified'\n").unwrap();
        assert!(
            store
                .load()
                .unwrap()
                .profiles
                .iter()
                .find(|p| p.name == "官方")
                .unwrap()
                .is_dirty
        );
        store.switch("官方").unwrap();
        assert_eq!(store.load().unwrap().current.model, "original");
        assert!(
            store
                .repo
                .groups()
                .unwrap()
                .contains_key(crate::tr!("store.automatic_backup_before_switching"))
        );
    }

    #[test]
    fn config_only_profile_without_auth_json_can_be_backed_up_and_switched_cleanly() {
        let (_directory, store) = fixture();
        store.create_profile("含认证").unwrap();

        fs::remove_file(store.root.join("auth.json")).unwrap();
        fs::write(store.root.join("config.toml"), "model = 'no-auth'\n").unwrap();
        let saved = store.create_profile("仅配置").unwrap();
        assert!(!saved.contains(crate::tr!("store.authentication_file_missing")));
        let snapshot = store.load().unwrap();
        let config_only = snapshot
            .profiles
            .iter()
            .find(|p| p.name == "仅配置")
            .unwrap();
        assert!(config_only.problem.is_none());
        assert!(config_only.versions[0].problem.is_none());
        assert!(config_only.is_current);
        assert!(!config_only.is_dirty);

        // Switching to a profile with auth.json restores auth.json.
        store.switch("含认证").unwrap();
        assert!(store.root.join("auth.json").is_file());
        assert_eq!(store.load().unwrap().current.model, "original");

        // Switching back to the config-only profile removes stale auth.json cleanly.
        store.switch("仅配置").unwrap();
        assert!(!store.root.join("auth.json").exists());
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.current.model, "no-auth");
        assert!(!snapshot.has_auth);
        let config_only = snapshot
            .profiles
            .iter()
            .find(|p| p.name == "仅配置")
            .unwrap();
        assert!(config_only.is_current);
        assert!(!config_only.is_dirty);
        assert!(config_only.problem.is_none());
    }

    #[test]
    fn invalid_latest_version_does_not_change_current_files_or_expose_content() {
        let (_directory, store) = fixture();
        store.create_profile("损坏").unwrap();
        let original = store.repo.active_files().unwrap();
        let groups = store.repo.groups().unwrap();
        let folder = &groups["损坏"][0].folder;
        fs::remove_file(folder.join("config.toml")).unwrap();
        assert!(store.switch("损坏").is_err());
        assert_eq!(store.repo.active_files().unwrap(), original);
        fs::write(folder.join("config.toml"), "model = 'ok'\n").unwrap();
        fs::write(folder.join("auth.json"), "private invalid json").unwrap();
        assert!(!format!("{:#}", store.switch("损坏").unwrap_err()).contains("private"));
        assert_eq!(store.repo.active_files().unwrap(), original);
        assert!(store.load().unwrap().profiles[0].problem.is_some());
    }

    #[test]
    fn new_folder_names_are_validated_and_never_overwrite_existing_folders() {
        let (_directory, store) = fixture();
        assert!(store.create_profile("../escape").is_err());
        assert!(store.create_profile("CON").is_err());
        assert!(store.create_profile(" ").is_err());
        store.create_profile("官方").unwrap();
        assert!(store.create_profile("官方").is_err());
        assert_eq!(store.repo.groups().unwrap()["官方"].len(), 1);
        assert!(store.backup("不存在").is_err());
    }

    #[test]
    fn refresh_is_read_only_and_partial_current_files_can_be_saved() {
        let directory = tempfile::tempdir().unwrap();
        let missing = Store::new(directory.path().join("missing"));
        assert!(missing.load().unwrap().profiles.is_empty());
        assert!(!missing.root.exists());
        let (_directory, store) = fixture();
        fs::remove_file(store.root.join("config.toml")).unwrap();
        assert!(
            store
                .create_profile("仅认证")
                .unwrap()
                .contains(crate::tr!("store.authentication_file_only"))
        );
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.profiles[0].version_count, 1);
        assert!(snapshot.profiles[0].problem.is_some());
    }

    #[test]
    fn failed_second_or_state_write_rolls_back_previous_replacements() {
        for failure_ix in [1, 2] {
            let (_directory, store) = fixture();
            let before = store.repo.active_files().unwrap();
            let state = store.root.join("current.json");
            let result = replace_all(
                vec![
                    (
                        store.root.join("config.toml"),
                        b"model = 'replacement'".to_vec(),
                    ),
                    (store.root.join("auth.json"), b"{}".to_vec()),
                    (state.clone(), b"{}".to_vec()),
                ],
                |ix| {
                    if ix == failure_ix {
                        Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "injected failure",
                        ))
                    } else {
                        Ok(())
                    }
                },
            );
            assert!(result.is_err());
            assert_eq!(store.repo.active_files().unwrap(), before);
            assert!(!state.exists());
        }
    }

    #[test]
    fn operation_lock_prevents_concurrent_writes() {
        let (_directory, store) = fixture();
        store.create_profile("工作").unwrap();
        let lock = store.repo.lock().unwrap();
        assert!(store.backup("工作").is_err());
        drop(lock);
        assert!(store.backup("工作").is_ok());
    }

    #[test]
    fn first_launch_persists_detected_language_across_system_language_changes() {
        use crate::app::i18n::Language::{English, SimplifiedChinese};
        for detected in [English, SimplifiedChinese] {
            let (_directory, store) = fixture();
            assert_eq!(store.initialize_language_with(detected).unwrap(), detected);
            assert_eq!(store.load().unwrap().settings.language, detected);
            let path = store.backups().join("settings.json");
            let saved = fs::read(&path).unwrap();
            let opposite = if detected == English {
                SimplifiedChinese
            } else {
                English
            };
            assert_eq!(store.initialize_language_with(opposite).unwrap(), detected);
            assert_eq!(fs::read(path).unwrap(), saved);
        }
    }

    #[test]
    fn adding_language_to_existing_settings_preserves_every_other_setting() {
        use crate::app::i18n::Language::SimplifiedChinese;
        let (_directory, store) = fixture();
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        let mut expected = json!({
            "maxVersions": 25,
            "chatgptAppPath": "C:/Apps/ChatGPT.exe",
            "themeDirectory": "D:/Themes",
            "launchAtLogin": true,
            "exitOnClose": true,
            "futureSetting": {"preserve": [1, 2, 3]}
        });
        fs::write(&path, serde_json::to_vec_pretty(&expected).unwrap()).unwrap();
        store.initialize_language_with(SimplifiedChinese).unwrap();
        expected["language"] = json!("zh-CN");
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap(),
            expected
        );
    }

    #[test]
    fn saved_language_overrides_detection_and_unsupported_codes_use_detection() {
        use crate::app::i18n::Language::{English, SimplifiedChinese};
        let (_directory, store) = fixture();
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        fs::write(&path, br#"{"maxVersions":10,"language":"en"}"#).unwrap();
        assert_eq!(
            store.initialize_language_with(SimplifiedChinese).unwrap(),
            English
        );
        fs::write(&path, br#"{"maxVersions":10,"language":"zh-CN"}"#).unwrap();
        assert_eq!(
            store.initialize_language_with(English).unwrap(),
            SimplifiedChinese
        );
        fs::write(
            &path,
            br#"{"maxVersions":10,"language":"unsupported","custom":true}"#,
        )
        .unwrap();
        assert_eq!(store.initialize_language_with(English).unwrap(), English);
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["language"], "en");
        assert_eq!(saved["custom"], true);
    }

    #[test]
    fn invalid_settings_are_not_overwritten_during_language_initialization() {
        let (_directory, store) = fixture();
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        for original in ["{invalid", "[]", "null"] {
            fs::write(&path, original).unwrap();
            assert!(
                store
                    .initialize_language_with(crate::app::i18n::Language::English)
                    .is_err()
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn update_checks_default_on_and_respect_an_existing_preference() {
        let (_directory, store) = fixture();
        assert!(store.settings().unwrap().auto_check_updates);
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        fs::write(&path, br#"{"maxVersions":10}"#).unwrap();
        assert!(store.settings().unwrap().auto_check_updates);
        for enabled in [false, true] {
            fs::write(
                &path,
                serde_json::to_vec(&json!({"maxVersions":10,"autoCheckUpdates":enabled})).unwrap(),
            )
            .unwrap();
            assert_eq!(store.settings().unwrap().auto_check_updates, enabled);
        }
    }

    #[test]
    fn startup_preferences_default_and_migrate_legacy_startup_page() {
        let (_directory, store) = fixture();
        assert_eq!(
            store.startup_preferences().unwrap(),
            StartupPreferences::default()
        );
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        fs::write(&path, br#"{"maxVersions":10}"#).unwrap();
        assert_eq!(
            store.startup_preferences().unwrap(),
            StartupPreferences::default()
        );
        for invalid in [Value::Null, json!(false), json!(42), json!("unknown")] {
            fs::write(
                &path,
                serde_json::to_vec(&json!({
                    "maxVersions": 10,
                    "startupPage": invalid,
                    "codexDefaultTab": invalid,
                    "antigravityDefaultTab": invalid,
                }))
                .unwrap(),
            )
            .unwrap();
            assert_eq!(
                store.startup_preferences().unwrap(),
                StartupPreferences::default()
            );
        }

        // Legacy combined startupPage migrates cleanly to target + default tab.
        fs::write(&path, br#"{"maxVersions":10,"startupPage":"themes"}"#).unwrap();
        assert_eq!(
            store.startup_preferences().unwrap(),
            StartupPreferences {
                startup_page: StartupPage::Codex,
                codex_default_tab: CodexDefaultTab::Themes,
                antigravity_default_tab: AntigravityDefaultTab::Language,
            }
        );
        fs::write(
            &path,
            br#"{"maxVersions":10,"startupPage":"antigravity.themes"}"#,
        )
        .unwrap();
        assert_eq!(
            store.startup_preferences().unwrap(),
            StartupPreferences {
                startup_page: StartupPage::Antigravity,
                codex_default_tab: CodexDefaultTab::Profiles,
                antigravity_default_tab: AntigravityDefaultTab::Themes,
            }
        );
    }

    #[test]
    fn startup_preferences_survive_reopening_and_preserve_other_settings() {
        let (_directory, store) = fixture();
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        for page in StartupPage::ALL {
            for codex_tab in CodexDefaultTab::ALL {
                for ag_tab in AntigravityDefaultTab::ALL {
                    let settings = Settings {
                        startup_page: page,
                        codex_default_tab: codex_tab,
                        antigravity_default_tab: ag_tab,
                        launch_hidden_to_tray: true,
                        ..Default::default()
                    };
                    let mut value = json!({"futureSetting":{"preserve":true}});
                    settings.update_json(&mut value).unwrap();
                    assert_eq!(value["startupPage"], page.code());
                    assert_eq!(value["codexDefaultTab"], codex_tab.code());
                    assert_eq!(value["antigravityDefaultTab"], ag_tab.code());
                    assert_eq!(value["futureSetting"], json!({"preserve":true}));
                    replace_all(
                        vec![(path.clone(), serde_json::to_vec_pretty(&value).unwrap())],
                        |_| Ok(()),
                    )
                    .unwrap();
                    let reopened = Store::new(store.root().to_path_buf());
                    assert_eq!(
                        reopened.startup_preferences().unwrap(),
                        StartupPreferences {
                            startup_page: page,
                            codex_default_tab: codex_tab,
                            antigravity_default_tab: ag_tab,
                        }
                    );
                    let loaded = reopened.settings().unwrap();
                    assert!(!loaded.launch_at_login);
                    assert!(loaded.launch_hidden_to_tray);
                    assert_eq!(loaded.max_versions, settings.max_versions);
                }
            }
        }
    }

    #[test]
    fn startup_and_default_tab_shortcuts_change_only_their_own_setting() {
        let (_directory, store) = fixture();
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        let mut settings = json!({"maxVersions": 12, "unknown": {"preserve": true}});
        fs::write(&path, serde_json::to_vec(&settings).unwrap()).unwrap();

        store.save_startup_page(StartupPage::Antigravity).unwrap();
        settings["startupPage"] = json!("antigravity");
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            settings
        );

        store
            .save_codex_default_tab(CodexDefaultTab::Themes)
            .unwrap();
        settings["codexDefaultTab"] = json!("themes");
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            settings
        );

        store
            .save_antigravity_default_tab(AntigravityDefaultTab::Themes)
            .unwrap();
        settings["antigravityDefaultTab"] = json!("themes");
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            settings
        );
    }

    #[test]
    fn background_playback_defaults_on_and_survives_reopening() {
        let (_directory, store) = fixture();
        assert!(store.settings().unwrap().background_playback);
        for enabled in [false, true] {
            let settings = Settings {
                background_playback: enabled,
                ..store.settings().unwrap()
            };
            store.save_settings(&settings).unwrap();
            let loaded = Store::new(store.root().to_path_buf()).settings().unwrap();
            assert_eq!(loaded.background_playback, enabled);
            assert_eq!(
                loaded.video_progress_interval,
                settings.video_progress_interval
            );
        }
    }

    #[test]
    fn wallpaper_performance_defaults_to_balanced_and_survives_reopening() {
        use crate::media_library::quality::{
            SceneAntialiasing, SceneDetail, WallpaperPerformance, WallpaperQuality,
        };
        let (_directory, store) = fixture();
        let initial = store.settings().unwrap();
        assert_eq!(
            initial.wallpaper_performance,
            WallpaperPerformance::default()
        );
        let performance = WallpaperPerformance {
            quality: WallpaperQuality::Original,
            fps: Some(24),
            particles: Some(SceneDetail::Low),
            post_processing: None,
            video_texture_percent: Some(0),
            antialiasing: Some(SceneAntialiasing::Msaa4),
        };
        store
            .save_settings(&Settings {
                wallpaper_performance: performance,
                ..initial
            })
            .unwrap();
        let loaded = Store::new(store.root().to_path_buf()).settings().unwrap();
        assert_eq!(loaded.wallpaper_performance, performance);
    }

    #[test]
    fn video_progress_interval_defaults_and_rejects_invalid_values() {
        let (_directory, store) = fixture();
        assert_eq!(
            store.settings().unwrap().video_progress_interval,
            Duration::from_secs(1)
        );
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        fs::write(&path, br#"{"maxVersions":10}"#).unwrap();
        assert_eq!(
            store.settings().unwrap().video_progress_interval,
            Duration::from_secs(1)
        );
        for invalid in [
            Value::Null,
            json!(false),
            json!("0.5"),
            json!(-1),
            json!(0),
            json!(0.499),
            json!(1e100),
        ] {
            fs::write(
                &path,
                serde_json::to_vec(&json!({
                    "maxVersions": 10, "videoProgressIntervalSeconds": invalid,
                }))
                .unwrap(),
            )
            .unwrap();
            assert_eq!(
                store.settings().unwrap().video_progress_interval,
                Duration::from_secs(1)
            );
        }
        for invalid in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -1.,
            0.,
            0.499,
            1e100,
        ] {
            assert!(Settings::parse_video_progress_interval(invalid).is_none());
        }
        let invalid = Settings {
            video_progress_interval: Duration::from_millis(499),
            ..Default::default()
        };
        let mut value = json!({"futureSetting": true});
        assert!(invalid.update_json(&mut value).is_err());
        assert_eq!(value, json!({"futureSetting": true}));
    }

    #[test]
    fn video_progress_interval_survives_reopening_at_and_above_minimum() {
        let (_directory, store) = fixture();
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        for seconds in [0.5, 0.75, 1., 1.25, 2., 30.] {
            let interval = Settings::parse_video_progress_interval(seconds).unwrap();
            let settings = Settings {
                video_progress_interval: interval,
                max_versions: 25,
                ..Default::default()
            };
            let mut value = json!({"futureSetting": true});
            settings.update_json(&mut value).unwrap();
            assert_eq!(value["videoProgressIntervalSeconds"], seconds);
            assert_eq!(value["futureSetting"], true);
            replace_all(
                vec![(path.clone(), serde_json::to_vec_pretty(&value).unwrap())],
                |_| Ok(()),
            )
            .unwrap();
            let loaded = Store::new(store.root().to_path_buf()).settings().unwrap();
            assert_eq!(loaded.video_progress_interval, interval);
            assert_eq!(loaded.max_versions, 25);
        }
    }

    #[test]
    fn animation_defaults_to_system_for_legacy_and_invalid_settings() {
        use crate::app::animation::AnimationEffects;
        let (_directory, store) = fixture();
        assert_eq!(store.animation_effects().unwrap(), AnimationEffects::System);
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        fs::write(&path, br#"{"maxVersions":10}"#).unwrap();
        assert_eq!(store.animation_effects().unwrap(), AnimationEffects::System);
        for invalid in [Value::Null, json!(false), json!(42), json!("unknown")] {
            fs::write(
                &path,
                serde_json::to_vec(&json!({"maxVersions":10,"animationEffects":invalid})).unwrap(),
            )
            .unwrap();
            assert_eq!(store.animation_effects().unwrap(), AnimationEffects::System);
        }
    }

    #[test]
    fn animation_preferences_survive_reopening_without_losing_other_settings() {
        use crate::app::animation::AnimationEffects;
        use crate::app::appearance::Appearance;
        let (_directory, store) = fixture();
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        fs::write(&path, r#"{"maxVersions":10}"#).unwrap();
        assert!(store.settings().unwrap().antigravity_settings_theme);
        assert!(!store.settings().unwrap().wallpaper_preview_hover_only);
        assert!(
            store
                .settings()
                .unwrap()
                .wallpaper_engine_app_path
                .is_empty()
        );
        assert_eq!(store.appearance().unwrap(), Appearance::System);
        for (effects, appearance) in [
            (AnimationEffects::Enabled, Appearance::Dark),
            (AnimationEffects::Disabled, Appearance::Light),
            (AnimationEffects::System, Appearance::System),
        ] {
            let settings = Settings {
                animation_effects: effects,
                appearance,
                video_progress_interval: Duration::from_millis(1250),
                background_playback: false,
                wallpaper_performance: Default::default(),
                startup_page: StartupPage::Antigravity,
                codex_default_tab: CodexDefaultTab::Themes,
                antigravity_default_tab: AntigravityDefaultTab::Themes,
                max_versions: 25,
                language: crate::app::i18n::Language::English,
                chatgpt_app_path: "C:/Apps/ChatGPT.exe".into(),
                antigravity_app_path: "C:/Apps/Antigravity.exe".into(),
                antigravity_use_proxy: true,
                antigravity_localization_enabled: false,
                antigravity_keep_english_labels: false,
                theme_directory: "D:/Themes".into(),
                theme_image_directory: "D:/Pictures".into(),
                theme_video_directory: "D:/Videos".into(),
                wallpaper_engine_directory: "D:/SteamLibrary".into(),
                wallpaper_engine_app_path: "D:/Apps/wallpaper64.exe".into(),
                antigravity_settings_theme: false,
                gif_fps: 8,
                wallpaper_preview_hover_only: true,
                launch_at_login: true,
                launch_hidden_to_tray: true,
                exit_on_close: true,
                auto_check_updates: false,
            };
            let mut value = json!({"futureSetting":{"preserve":true},"codexAppPath":"obsolete"});
            settings.update_json(&mut value).unwrap();
            assert_eq!(value["animationEffects"], effects.code());
            assert_eq!(value["appearance"], appearance.code());
            assert_eq!(value["futureSetting"], json!({"preserve":true}));
            assert!(value.get("codexAppPath").is_none());
            // Exercise the production serializer and atomic writer in a temp
            // directory without registering real system login items.
            replace_all(
                vec![(path.clone(), serde_json::to_vec_pretty(&value).unwrap())],
                |_| Ok(()),
            )
            .unwrap();
            let reopened = Store::new(store.root().to_path_buf());
            assert_eq!(reopened.animation_effects().unwrap(), effects);
            assert_eq!(reopened.appearance().unwrap(), appearance);
            let loaded = reopened.settings().unwrap();
            assert_eq!(loaded.startup_page, settings.startup_page);
            assert_eq!(loaded.codex_default_tab, settings.codex_default_tab);
            assert_eq!(
                loaded.antigravity_default_tab,
                settings.antigravity_default_tab
            );
            assert_eq!(
                loaded.video_progress_interval,
                settings.video_progress_interval
            );
            assert_eq!(loaded.max_versions, settings.max_versions);
            assert_eq!(loaded.language, settings.language);
            assert_eq!(loaded.chatgpt_app_path, settings.chatgpt_app_path);
            assert_eq!(loaded.theme_directory, settings.theme_directory);
            assert_eq!(loaded.theme_image_directory, settings.theme_image_directory);
            assert_eq!(loaded.theme_video_directory, settings.theme_video_directory);
            assert_eq!(
                loaded.wallpaper_engine_directory,
                settings.wallpaper_engine_directory
            );
            assert!(!loaded.antigravity_settings_theme);
            assert_eq!(loaded.gif_fps, 8);
            assert!(loaded.wallpaper_preview_hover_only);
            assert_eq!(
                loaded.wallpaper_engine_app_path,
                settings.wallpaper_engine_app_path
            );
            assert!(loaded.launch_at_login);
            assert!(loaded.launch_hidden_to_tray);
            assert!(loaded.exit_on_close);
            assert!(!loaded.auto_check_updates);
        }
    }

    #[test]
    fn launch_hidden_to_tray_only_applies_to_login_launches() {
        let (_directory, store) = fixture();
        assert!(!store.start_hidden_to_tray(false).unwrap());
        assert!(!store.start_hidden_to_tray(true).unwrap());
        fs::create_dir_all(store.backups()).unwrap();
        let path = store.backups().join("settings.json");
        for enabled in [false, true] {
            fs::write(
                &path,
                serde_json::to_vec(&json!({"maxVersions":10,"launchHiddenToTray":enabled}))
                    .unwrap(),
            )
            .unwrap();
            assert!(!store.start_hidden_to_tray(false).unwrap());
            assert_eq!(store.start_hidden_to_tray(true).unwrap(), enabled);
        }
    }
}
