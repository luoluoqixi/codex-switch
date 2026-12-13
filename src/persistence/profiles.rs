//! Generic named profile backup and switching repository.
//!
//! Each target (Codex, Antigravity, future agents) supplies a [`ProfileSpec`]
//! describing its managed files, which files are optional, and where backups
//! live. The repository handles locking, timestamped immutable versions,
//! ownership tracking, pre-switch automatic backups, rollback-safe switching,
//! pruning, and safe deletion.
use super::files::{FileChange, apply_all, read_optional, replace_all, stage};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, Utc};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug)]
pub(crate) struct ManagedFile {
    pub(crate) active_path: PathBuf,
    pub(crate) backup_name: String,
    pub(crate) optional: bool,
}

impl ManagedFile {
    pub(crate) fn required(active_path: PathBuf, backup_name: impl Into<String>) -> Self {
        Self {
            active_path,
            backup_name: backup_name.into(),
            optional: false,
        }
    }

    pub(crate) fn optional(active_path: PathBuf, backup_name: impl Into<String>) -> Self {
        Self {
            active_path,
            backup_name: backup_name.into(),
            optional: true,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ProfileSpec {
    pub(crate) backups_dir: PathBuf,
    pub(crate) lock_file_name: String,
    pub(crate) files: Vec<ManagedFile>,
}

#[derive(Clone, Debug)]
pub(crate) struct StoredVersion {
    pub(crate) id: String,
    pub(crate) folder: PathBuf,
    pub(crate) stamp: u128,
}

pub(crate) enum SwitchOutcome {
    Reassigned,
    Switched(StoredVersion),
}

#[derive(Clone)]
pub(crate) struct ProfileRepository {
    spec: ProfileSpec,
}

impl ProfileRepository {
    pub(crate) fn new(spec: ProfileSpec) -> Self {
        Self { spec }
    }

    pub(crate) fn backups_dir(&self) -> &Path {
        &self.spec.backups_dir
    }

    pub(crate) fn lock(&self) -> Result<File> {
        fs::create_dir_all(self.backups_dir())
            .context(crate::tr!("store.could_not_create_the_backup_directory"))?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.backups_dir().join(&self.spec.lock_file_name))
            .context(crate::tr!("store.could_not_create_the_operation_lock"))?;
        file.try_lock().context(crate::tr!(
            "store.another_configuration_operation_is_in_progress_try_again_later"
        ))?;
        Ok(file)
    }

    pub(crate) fn profile_directory(&self, name: &str) -> Result<PathBuf> {
        validate_name(name)?;
        let path = self.backups_dir().join(name);
        let metadata = fs::symlink_metadata(&path).context(crate::tr!(
            "store.the_profile_directory_no_longer_exists_refresh_the_list"
        ))?;
        if !metadata.is_dir() || metadata.is_symlink() {
            bail!(crate::tr!(
                "store.invalid_profile_directory_refresh_the_list"
            ));
        }
        Ok(path)
    }

    pub(crate) fn version_directory(&self, name: &str, id: &str) -> Result<PathBuf> {
        anyhow::ensure!(
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()),
            crate::tr!("store.invalid_backup_version_id")
        );
        let folder = self.profile_directory(name)?;
        let path = folder.join(id);
        let metadata = fs::symlink_metadata(&path).context(crate::tr!(
            "store.the_backup_version_no_longer_exists_refresh_and_try"
        ))?;
        anyhow::ensure!(
            metadata.is_dir() && !metadata.is_symlink(),
            crate::tr!("store.invalid_backup_version_directory")
        );
        let parent = fs::canonicalize(&folder)
            .context(crate::tr!("store.could_not_verify_the_profile_directory"))?;
        let resolved = fs::canonicalize(&path)
            .context(crate::tr!("store.could_not_verify_the_version_directory"))?;
        anyhow::ensure!(
            resolved.parent() == Some(parent.as_path()),
            crate::tr!("store.the_backup_version_directory_is_outside_the_expected_location")
        );
        Ok(path)
    }

    pub(crate) fn groups(&self) -> Result<BTreeMap<String, Vec<StoredVersion>>> {
        let mut groups = BTreeMap::new();
        let entries = match fs::read_dir(self.backups_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(groups),
            Err(error) => {
                return Err(error).context(crate::tr!("store.could_not_read_the_backup_directory"));
            }
        };
        for entry in entries {
            let entry = entry.context(crate::tr!("store.could_not_read_the_profile_directory"))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !entry.file_type()?.is_dir()
                || name.starts_with('.')
                || validate_name(&name).is_err()
            {
                continue;
            }
            let mut versions = Vec::new();
            for version in fs::read_dir(entry.path()).context(crate::tr!(
                "store.could_not_read_the_profile_s_backup_versions"
            ))? {
                let version = version?;
                let id = version.file_name().to_string_lossy().into_owned();
                if !version.file_type()?.is_dir()
                    || id.is_empty()
                    || !id.bytes().all(|b| b.is_ascii_digit())
                {
                    continue;
                }
                if let Ok(stamp) = id.parse::<u128>() {
                    versions.push(StoredVersion {
                        id,
                        folder: version.path(),
                        stamp,
                    });
                }
            }
            versions.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.id.cmp(&a.id)));
            groups.insert(name, versions);
        }
        Ok(groups)
    }

    pub(crate) fn active_files(&self) -> Result<Vec<Option<Vec<u8>>>> {
        self.spec
            .files
            .iter()
            .map(|file| read_optional(&file.active_path))
            .collect()
    }

    pub(crate) fn version_files(&self, version: &StoredVersion) -> Result<Vec<Option<Vec<u8>>>> {
        self.spec
            .files
            .iter()
            .map(|file| read_optional(&version.folder.join(&file.backup_name)))
            .collect()
    }

    pub(crate) fn has_required_files(&self, files: &[Option<Vec<u8>>]) -> bool {
        self.spec
            .files
            .iter()
            .zip(files)
            .all(|(spec, content)| spec.optional || content.is_some())
    }

    // Only one folder owns the active configuration. Identical copies elsewhere
    // never acquire a second active marker; content matching is only a fallback.
    pub(crate) fn current_group(
        &self,
        groups: &BTreeMap<String, Vec<StoredVersion>>,
        files: &[Option<Vec<u8>>],
    ) -> Result<Option<String>> {
        if files.iter().all(Option::is_none) {
            return Ok(None);
        }
        let state = self.read_state()?;
        if state
            .as_ref()
            .is_some_and(|s| s["profile"].as_str() == Some(""))
        {
            return Ok(None);
        }
        if let Some(name) = state.as_ref().and_then(|value| value["profile"].as_str())
            && groups.contains_key(name)
        {
            return Ok(Some(name.into()));
        }
        let mut matches = Vec::new();
        if self.has_required_files(files) {
            for (name, versions) in groups {
                if let Some(version) = versions.iter().find(|version| {
                    self.version_files(version)
                        .is_ok_and(|saved| saved == files)
                }) {
                    matches.push((version.stamp, name));
                }
            }
        }
        matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        Ok(matches.first().map(|(_, name)| (*name).clone()))
    }

    pub(crate) fn create_profile(
        &self,
        name: &str,
        max_versions: usize,
    ) -> Result<Vec<Option<Vec<u8>>>> {
        let name = name.trim();
        validate_new_name(name)?;
        let _lock = self.lock()?;
        let files = self.active_files()?;
        ensure_any_backup_file(&files)?;
        let folder = self.backups_dir().join(name);
        fs::create_dir(&folder).context(crate::tr!(
            "store.could_not_create_the_profile_directory_the_name_may"
        ))?;
        self.save_current_locked(name, &files, max_versions)?;
        Ok(files)
    }

    pub(crate) fn rename_profile(&self, name: &str, new_name: &str) -> Result<()> {
        validate_new_name(new_name)?;
        let _lock = self.lock()?;
        let source = self.profile_directory(name)?;
        if name == new_name {
            return Ok(());
        }
        let target = self.backups_dir().join(new_name);
        // A case-only edit can resolve to the source on Windows and macOS.
        // Never replace a different entry, even an empty directory or a link.
        match fs::symlink_metadata(&target) {
            Ok(meta) => anyhow::ensure!(
                meta.is_dir()
                    && !meta.is_symlink()
                    && fs::canonicalize(&source)? == fs::canonicalize(&target)?,
                crate::tr!("store.profile_name_taken")
            ),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context(crate::tr!("store.rename_failed")),
        }

        // Only the owning profile changes current.json. Keep its exact version,
        // including when the active files have unsaved edits.
        let state_path = self.backups_dir().join("current.json");
        let pending = if let Some(mut state) = self.read_state()?
            && state["profile"].as_str() == Some(name)
        {
            state["profile"] = json!(new_name);
            Some(stage(&state_path, &serde_json::to_vec_pretty(&state)?)?)
        } else {
            None
        };
        fs::rename(&source, &target).context(crate::tr!("store.rename_failed"))?;
        if let Some(pending) = pending
            && let Err(error) = pending.persist(state_path)
        {
            fs::rename(&target, &source)
                .with_context(|| crate::tr!("store.rename_rollback_failed"; name = new_name))?;
            return Err(error.error).context(crate::tr!("store.rename_failed"));
        }
        Ok(())
    }

    pub(crate) fn backup(&self, name: &str, max_versions: usize) -> Result<Vec<Option<Vec<u8>>>> {
        let _lock = self.lock()?;
        self.profile_directory(name)?;
        let files = self.active_files()?;
        ensure_any_backup_file(&files)?;
        self.save_current_locked(name, &files, max_versions)?;
        Ok(files)
    }

    fn save_current_locked(
        &self,
        name: &str,
        files: &[Option<Vec<u8>>],
        max_versions: usize,
    ) -> Result<()> {
        let version = self.save_version_locked(name, files, max_versions)?;
        if self.active_files()? != files {
            bail!(crate::tr!(
                "store.the_backup_was_saved_but_the_current_files_also"
            ));
        }
        self.write_state(name, &version).context(crate::tr!(
            "store.the_backup_was_saved_but_the_current_profile_record"
        ))?;
        Ok(())
    }

    pub(crate) fn switch_to(
        &self,
        name: &str,
        version: Option<&str>,
        max_versions: usize,
        validate_target: impl FnOnce(&[Option<Vec<u8>>]) -> Result<()>,
    ) -> Result<SwitchOutcome> {
        let _lock = self.lock()?;
        self.profile_directory(name)?;
        let groups = self.groups()?;
        let selected = groups
            .get(name)
            .and_then(|versions| match version {
                Some(id) => versions.iter().find(|v| v.id == id),
                None => versions.first(),
            })
            .context(crate::tr!(
                "store.the_backup_version_no_longer_exists_refresh_and_try"
            ))?
            .clone();
        let target = self.version_files(&selected)?;
        validate_target(&target)?;
        anyhow::ensure!(
            self.has_required_files(&target),
            crate::tr!("store.incomplete_backup_files")
        );
        let old = self.active_files()?;
        // Switching between identical copies still changes the owning folder.
        if old == target {
            self.write_state(name, &selected.id)?;
            return Ok(SwitchOutcome::Reassigned);
        }
        let current_group = self.current_group(&groups, &old)?;
        let auto_backup = if old.iter().any(Option::is_some) {
            let mut previous = current_group
                .unwrap_or_else(|| crate::tr!("store.automatic_backup_before_switching").into());
            if previous == name {
                previous = if name == crate::tr!("store.automatic_backup_before_switching") {
                    crate::tr!("store.recovery_backup_before_switching")
                } else {
                    crate::tr!("store.automatic_backup_before_switching")
                }
                .into();
            }
            let folder = self.backups_dir().join(&previous);
            if !folder.try_exists()? {
                fs::create_dir(&folder).context(crate::tr!(
                    "store.could_not_create_the_automatic_backup_directory"
                ))?;
            }
            let version = self.save_version_locked(&previous, &old, max_versions)?;
            Some(format!("{previous}/{version}"))
        } else {
            None
        };
        if self.active_files()? != old {
            bail!(crate::tr!(
                "store.the_current_configuration_changed_before_switching_refresh_and_try"
            ));
        }
        let mut changes = Vec::with_capacity(self.spec.files.len() + 1);
        for (spec_file, content) in self.spec.files.iter().zip(target) {
            match content {
                Some(bytes) => {
                    if let Some(parent) = spec_file.active_path.parent() {
                        fs::create_dir_all(parent).with_context(|| {
                            crate::tr!("store.could_not_create_the_backup_directory")
                        })?;
                    }
                    changes.push(FileChange::Write(spec_file.active_path.clone(), bytes));
                }
                None => {
                    changes.push(FileChange::Remove(spec_file.active_path.clone()));
                }
            }
        }
        changes.push(FileChange::Write(
            self.backups_dir().join("current.json"),
            self.state_bytes(name, &selected.id)?,
        ));
        apply_all(changes, |_| Ok(())).with_context(|| match &auto_backup {
            Some(path) => crate::tr!("store.switch_failed_the_previous_files_are_kept_in_backups"; path = path),
            None => crate::tr!("store.switch_failed").into(),
        })?;
        Ok(SwitchOutcome::Switched(selected))
    }

    pub(crate) fn delete_version(&self, name: &str, id: &str) -> Result<StoredVersion> {
        let _lock = self.lock()?;
        let parent = self.profile_directory(name)?;
        let groups = self.groups()?;
        let version = groups
            .get(name)
            .and_then(|versions| versions.iter().find(|v| v.id == id))
            .context(crate::tr!(
                "store.the_backup_version_no_longer_exists_refresh_and_try"
            ))?
            .clone();
        remove_managed_directory(&version.folder, &parent)?;
        // The active files remain in place, even when their saved copy is deleted.
        Ok(version)
    }

    pub(crate) fn delete_profiles(&self, names: &[String]) -> Result<usize> {
        let _lock = self.lock()?;
        anyhow::ensure!(
            !names.is_empty(),
            crate::tr!("store.select_the_backup_directories_to_delete")
        );
        let names: BTreeSet<_> = names.iter().collect();
        // Resolve all targets before beginning a batch; each removal also checks
        // the managed root and rejects links in remove_managed_directory.
        for name in &names {
            self.profile_directory(name)?;
        }
        let mut deleted = 0;
        let mut failures = Vec::new();
        for name in names {
            match self.delete_profile_locked(name) {
                Ok(()) => deleted += 1,
                Err(error) => failures.push(format!("{name}：{error:#}")),
            }
        }
        if !failures.is_empty() {
            bail!(
                crate::tr!("store.deleted_directories_these_could_not_be_deleted_refresh_and"; deleted = deleted, arg0 = failures.join("；"))
            );
        }
        Ok(deleted)
    }

    fn delete_profile_locked(&self, name: &str) -> Result<()> {
        let folder = self.profile_directory(name)?;
        remove_managed_directory(&folder, self.backups_dir())?;
        if self
            .read_state()?
            .as_ref()
            .and_then(|s| s["profile"].as_str())
            == Some(name)
        {
            // An explicit unassigned state prevents identical copies from taking ownership.
            self.write_state("", "").context(crate::tr!(
                "store.the_backup_directory_was_deleted_but_its_current_profile"
            ))?;
        }
        Ok(())
    }

    pub(crate) fn prune_all_versions_locked(&self, limit: usize) -> Result<()> {
        for name in self.groups()?.keys() {
            self.prune_versions_locked(name, limit).context(crate::tr!(
                "store.settings_were_saved_but_old_versions_could_not_be"
            ))?;
        }
        Ok(())
    }

    fn prune_versions_locked(&self, name: &str, limit: usize) -> Result<()> {
        let folder = self.profile_directory(name)?;
        if let Some(versions) = self.groups()?.get(name) {
            for version in versions.iter().skip(limit) {
                remove_managed_directory(&version.folder, &folder)?;
            }
        }
        Ok(())
    }

    fn state_bytes(&self, name: &str, version: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&json!({
            "schemaVersion": 2, "profile": name, "version": version,
            "updatedAt": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        }))?)
    }

    pub(crate) fn write_state(&self, name: &str, version: &str) -> Result<()> {
        replace_all(
            vec![(
                self.backups_dir().join("current.json"),
                self.state_bytes(name, version)?,
            )],
            |_| Ok(()),
        )
    }

    pub(crate) fn read_state(&self) -> Result<Option<Value>> {
        Ok(read_optional(&self.backups_dir().join("current.json"))?
            .and_then(|bytes| serde_json::from_slice(&bytes).ok()))
    }

    fn save_version_locked(
        &self,
        name: &str,
        files: &[Option<Vec<u8>>],
        max_versions: usize,
    ) -> Result<String> {
        ensure_any_backup_file(files)?;
        let folder = self.profile_directory(name)?;
        let pending = tempfile::Builder::new()
            .prefix(".pending-")
            .tempdir_in(&folder)
            .context(crate::tr!("store.could_not_prepare_the_backup_directory"))?;
        for (spec_file, bytes) in self.spec.files.iter().zip(files) {
            if let Some(bytes) = bytes {
                let path = pending.path().join(&spec_file.backup_name);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)
                        .context(crate::tr!("store.could_not_save_backup_files"))?;
                }
                stage(&path, bytes)?
                    .persist_noclobber(&path)
                    .map_err(|error| error.error)
                    .context(crate::tr!("store.could_not_save_backup_files"))?;
            }
        }
        let newest = self
            .groups()?
            .get(name)
            .and_then(|v| v.first())
            .map_or(0, |v| v.stamp);
        let mut stamp = millis(SystemTime::now()).max(newest.saturating_add(1));
        loop {
            let version = stamp.to_string();
            let path = folder.join(&version);
            if path.try_exists()? {
                stamp += 1;
                continue;
            }
            fs::rename(pending.path(), &path)
                .context(crate::tr!("store.could_not_finalize_the_backup_version"))?;
            self.prune_versions_locked(name, max_versions)
                .context(crate::tr!(
                    "store.the_backup_was_saved_but_old_versions_could_not"
                ))?;
            return Ok(version);
        }
    }
}

// Only remove a real, direct child of the expected managed directory. In
// particular, never recurse into a junction or symbolic link outside backups.
fn remove_managed_directory(path: &Path, parent: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .context(crate::tr!("store.the_backup_directory_no_longer_exists"))?;
    anyhow::ensure!(
        metadata.is_dir() && !metadata.is_symlink(),
        crate::tr!("store.refusing_to_delete_a_link_or_invalid_directory")
    );
    let resolved_parent = fs::canonicalize(parent).context(crate::tr!(
        "store.could_not_verify_the_backup_root_directory"
    ))?;
    let resolved = fs::canonicalize(path).context(crate::tr!(
        "store.could_not_verify_the_backup_directory_to_delete"
    ))?;
    anyhow::ensure!(
        resolved.parent() == Some(resolved_parent.as_path()),
        crate::tr!("store.the_backup_directory_is_outside_the_expected_location_deletion")
    );
    fs::remove_dir_all(path).context(crate::tr!(
        "store.could_not_delete_the_backup_check_directory_permissions"
    ))
}

fn ensure_any_backup_file(files: &[Option<Vec<u8>>]) -> Result<()> {
    if files.iter().all(Option::is_none) {
        bail!(crate::tr!("store.no_config_toml_or_auth_json_was_found_to"));
    }
    Ok(())
}

fn validate_new_name(name: &str) -> Result<()> {
    validate_name(name)?;
    anyhow::ensure!(
        !name.eq_ignore_ascii_case("current.json") && !name.eq_ignore_ascii_case("settings.json"),
        crate::tr!("store.profile_name_taken")
    );
    Ok(())
}

pub(crate) fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() || name.starts_with('.') || name != sanitize_name(name) {
        bail!(crate::tr!(
            "store.enter_a_name_of_up_to_80_characters_paths"
        ));
    }
    Ok(())
}

fn sanitize_name(input: &str) -> String {
    let replaced: String = input
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut name = replaced
        .trim_end_matches(['.', ' '])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        name = "default".into();
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        name.insert(stem.len(), '_');
    }
    name.chars().take(80).collect()
}

fn millis(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub(crate) fn display_time(ms: u128) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(DateTime::from_timestamp_millis)
        .map(|date| {
            date.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| crate::tr!("store.unknown_time").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_repository_supports_mixed_required_and_optional_files_and_clean_switching() {
        let dir = tempfile::tempdir().unwrap();
        let active_dir = dir.path().join("agent");
        fs::create_dir_all(&active_dir).unwrap();
        let settings_path = active_dir.join("settings.json");
        let token_path = active_dir.join("token.json");
        let extra_path = active_dir.join("extra.toml");
        let repo = ProfileRepository::new(ProfileSpec {
            backups_dir: dir.path().join("backups"),
            lock_file_name: ".agent.lock".into(),
            files: vec![
                ManagedFile::required(settings_path.clone(), "settings.json"),
                ManagedFile::optional(token_path.clone(), "token.json"),
                ManagedFile::optional(extra_path.clone(), "extra.toml"),
            ],
        });

        // Profile A has required + one optional file.
        fs::write(&settings_path, r#"{"mode":"a"}"#).unwrap();
        fs::write(&token_path, r#"{"token":"secret-a"}"#).unwrap();
        repo.create_profile("A", 10).unwrap();

        // Profile B has only the required file (optional files omitted).
        fs::write(&settings_path, r#"{"mode":"b"}"#).unwrap();
        fs::remove_file(&token_path).unwrap();
        repo.create_profile("B", 10).unwrap();

        // Switch from B (no token) -> A (has token): restores token.
        repo.switch_to("A", None, 10, |_| Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(&settings_path).unwrap(),
            r#"{"mode":"a"}"#
        );
        assert_eq!(
            fs::read_to_string(&token_path).unwrap(),
            r#"{"token":"secret-a"}"#
        );
        assert!(!extra_path.exists());

        // Switch from A (has token) -> B (no token): removes stale token while preserving A in backup.
        repo.switch_to("B", None, 10, |_| Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(&settings_path).unwrap(),
            r#"{"mode":"b"}"#
        );
        assert!(!token_path.exists());
        let groups = repo.groups().unwrap();
        assert_eq!(groups["A"].len(), 2);
        assert_eq!(
            repo.version_files(&groups["A"][0]).unwrap(),
            vec![
                Some(br#"{"mode":"a"}"#.to_vec()),
                Some(br#"{"token":"secret-a"}"#.to_vec()),
                None,
            ]
        );
        // Removing current.json still recognizes B via content matching even with optional None files.
        fs::remove_file(repo.backups_dir().join("current.json")).unwrap();
        let active = repo.active_files().unwrap();
        assert_eq!(
            repo.current_group(&groups, &active).unwrap().as_deref(),
            Some("B")
        );
    }

    #[test]
    fn failed_apply_after_optional_removal_restores_removed_file() {
        let dir = tempfile::tempdir().unwrap();
        let required = dir.path().join("config.toml");
        let optional = dir.path().join("auth.json");
        fs::write(&required, "old").unwrap();
        fs::write(&optional, "secret").unwrap();
        let result = apply_all(
            vec![
                FileChange::Write(required.clone(), b"new".to_vec()),
                FileChange::Remove(optional.clone()),
                FileChange::Write(dir.path().join("current.json"), b"{}".to_vec()),
            ],
            |ix| {
                if ix == 2 {
                    Err(io::Error::new(io::ErrorKind::PermissionDenied, "fail"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&required).unwrap(), "old");
        assert_eq!(fs::read_to_string(&optional).unwrap(), "secret");
    }
}
