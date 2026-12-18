//! Application-level settings persistence. Target-specific validation and
//! locking remain the responsibility of the caller so `persistence` stays free
//! of any target module dependency.
use super::files::{read_optional, replace_all};
use crate::media_library::quality::WallpaperPerformance;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StartupPage {
    #[default]
    Codex,
    Antigravity,
}

impl StartupPage {
    pub(crate) const ALL: [Self; 2] = [Self::Codex, Self::Antigravity];

    pub(crate) fn from_code(code: &str) -> Self {
        match code {
            "antigravity" | "antigravity.language" | "antigravity.themes" => Self::Antigravity,
            _ => Self::Codex,
        }
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CodexDefaultTab {
    #[default]
    Profiles,
    Themes,
}

impl CodexDefaultTab {
    pub(crate) const ALL: [Self; 2] = [Self::Profiles, Self::Themes];

    pub(crate) fn from_code(code: &str) -> Self {
        match code {
            "themes" | "codex.themes" => Self::Themes,
            _ => Self::Profiles,
        }
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Profiles => "profiles",
            Self::Themes => "themes",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Profiles => crate::tr!("view.profiles_tab"),
            Self::Themes => crate::tr!("view.themes_tab"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AntigravityDefaultTab {
    Profiles,
    #[default]
    Language,
    Themes,
}

impl AntigravityDefaultTab {
    pub(crate) const ALL: [Self; 3] = [Self::Profiles, Self::Language, Self::Themes];

    pub(crate) fn from_code(code: &str) -> Self {
        match code {
            "profiles" | "antigravity.profiles" => Self::Profiles,
            "themes" | "antigravity.themes" => Self::Themes,
            _ => Self::Language,
        }
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Profiles => "profiles",
            Self::Language => "language",
            Self::Themes => "themes",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Profiles => crate::tr!("view.profiles_tab"),
            Self::Language => crate::tr!("antigravity.tab_language"),
            Self::Themes => crate::tr!("antigravity.tab_themes"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StartupPreferences {
    pub startup_page: StartupPage,
    pub codex_default_tab: CodexDefaultTab,
    pub antigravity_default_tab: AntigravityDefaultTab,
}

#[derive(Clone)]
pub(crate) struct Settings {
    pub language: crate::app::i18n::Language,
    pub appearance: crate::app::appearance::Appearance,
    pub animation_effects: crate::app::animation::AnimationEffects,
    pub video_progress_interval: Duration,
    pub background_playback: bool,
    pub wallpaper_performance: WallpaperPerformance,
    pub startup_page: StartupPage,
    pub codex_default_tab: CodexDefaultTab,
    pub antigravity_default_tab: AntigravityDefaultTab,
    pub max_versions: usize,
    pub chatgpt_app_path: String,
    pub antigravity_app_path: String,
    pub antigravity_use_proxy: bool,
    pub antigravity_localization_enabled: bool,
    pub antigravity_keep_english_labels: bool,
    pub theme_directory: String,
    pub theme_image_directory: String,
    pub theme_video_directory: String,
    pub wallpaper_engine_directory: String,
    pub wallpaper_engine_app_path: String,
    pub antigravity_settings_theme: bool,
    pub gif_fps: u8,
    pub wallpaper_preview_hover_only: bool,
    pub launch_at_login: bool,
    pub launch_hidden_to_tray: bool,
    pub exit_on_close: bool,
    pub auto_check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: crate::app::i18n::Language::detect(),
            appearance: crate::app::appearance::Appearance::default(),
            animation_effects: crate::app::animation::AnimationEffects::default(),
            video_progress_interval: Self::DEFAULT_VIDEO_PROGRESS_INTERVAL,
            background_playback: true,
            wallpaper_performance: Default::default(),
            startup_page: StartupPage::default(),
            codex_default_tab: CodexDefaultTab::default(),
            antigravity_default_tab: AntigravityDefaultTab::default(),
            max_versions: 10,
            chatgpt_app_path: String::new(),
            antigravity_app_path: String::new(),
            antigravity_use_proxy: false,
            antigravity_localization_enabled: false,
            antigravity_keep_english_labels: false,
            theme_directory: String::new(),
            theme_image_directory: String::new(),
            theme_video_directory: String::new(),
            wallpaper_engine_directory: String::new(),
            wallpaper_engine_app_path: String::new(),
            antigravity_settings_theme: true,
            gif_fps: Self::DEFAULT_GIF_FPS,
            wallpaper_preview_hover_only: false,
            launch_at_login: false,
            launch_hidden_to_tray: false,
            exit_on_close: false,
            auto_check_updates: true,
        }
    }
}

impl Settings {
    pub(crate) const DEFAULT_GIF_FPS: u8 = 12;
    pub(crate) const GIF_FRAME_RATES: [u8; 6] = [5, 8, 10, 12, 15, 20];
    pub(crate) const DEFAULT_VIDEO_PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
    const MIN_VIDEO_PROGRESS_INTERVAL: Duration = Duration::from_millis(500);

    pub(crate) fn parse_video_progress_interval(seconds: f64) -> Option<Duration> {
        if seconds < Self::MIN_VIDEO_PROGRESS_INTERVAL.as_secs_f64() {
            return None;
        }
        Duration::try_from_secs_f64(seconds).ok()
    }

    pub fn app_paths(&self) -> [String; 1] {
        [self.chatgpt_app_path.clone()]
    }

    pub(crate) fn startup_preferences(&self) -> StartupPreferences {
        StartupPreferences {
            startup_page: self.startup_page,
            codex_default_tab: self.codex_default_tab,
            antigravity_default_tab: self.antigravity_default_tab,
        }
    }

    pub(crate) fn from_json(value: &Value) -> Result<Self> {
        let count = value["maxVersions"]
            .as_u64()
            .context(crate::tr!("store.invalid_backup_retention_limit"))?;
        anyhow::ensure!(
            (1..=1000).contains(&count),
            crate::tr!("store.the_backup_retention_limit_must_be_between_1_and")
        );
        let raw_startup = value["startupPage"].as_str().unwrap_or_default();
        let codex_default_tab = match value["codexDefaultTab"].as_str() {
            Some(code) => CodexDefaultTab::from_code(code),
            None if matches!(raw_startup, "themes" | "codex.themes") => CodexDefaultTab::Themes,
            None => CodexDefaultTab::default(),
        };
        let antigravity_default_tab = match value["antigravityDefaultTab"].as_str() {
            Some(code) => AntigravityDefaultTab::from_code(code),
            None if raw_startup == "antigravity.themes" => AntigravityDefaultTab::Themes,
            None => AntigravityDefaultTab::default(),
        };
        Ok(Self {
            language: value["language"]
                .as_str()
                .and_then(crate::app::i18n::Language::from_code)
                .unwrap_or_else(crate::app::i18n::Language::detect),
            appearance: crate::app::appearance::Appearance::from_code(
                value["appearance"].as_str().unwrap_or_default(),
            ),
            animation_effects: crate::app::animation::AnimationEffects::from_code(
                value["animationEffects"].as_str().unwrap_or_default(),
            ),
            startup_page: StartupPage::from_code(raw_startup),
            codex_default_tab,
            antigravity_default_tab,
            video_progress_interval: value["videoProgressIntervalSeconds"]
                .as_f64()
                .and_then(Self::parse_video_progress_interval)
                .unwrap_or(Self::DEFAULT_VIDEO_PROGRESS_INTERVAL),
            background_playback: value["backgroundPlayback"].as_bool().unwrap_or(true),
            wallpaper_performance: WallpaperPerformance::from_json(
                &value["wallpaperQuality"],
                &value["wallpaperPerformance"],
            ),
            max_versions: count as usize,
            chatgpt_app_path: value["chatgptAppPath"].as_str().unwrap_or_default().into(),
            antigravity_app_path: value["antigravityAppPath"]
                .as_str()
                .unwrap_or_default()
                .into(),
            antigravity_use_proxy: value["antigravityUseProxy"].as_bool().unwrap_or(false),
            antigravity_localization_enabled: value["antigravityLocalizationEnabled"]
                .as_bool()
                .unwrap_or(false),
            antigravity_keep_english_labels: value["antigravityKeepEnglishLabels"]
                .as_bool()
                .unwrap_or(false),
            theme_directory: value["themeDirectory"].as_str().unwrap_or_default().into(),
            theme_image_directory: value["themeImageDirectory"]
                .as_str()
                .unwrap_or_default()
                .into(),
            theme_video_directory: value["themeVideoDirectory"]
                .as_str()
                .unwrap_or_default()
                .into(),
            wallpaper_engine_directory: value["wallpaperEngineDirectory"]
                .as_str()
                .unwrap_or_default()
                .into(),
            antigravity_settings_theme: value["antigravitySettingsTheme"].as_bool().unwrap_or(true),
            gif_fps: value["gifFps"]
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .filter(|v| Self::GIF_FRAME_RATES.contains(v))
                .unwrap_or(Self::DEFAULT_GIF_FPS),
            wallpaper_preview_hover_only: value["wallpaperPreviewHoverOnly"]
                .as_bool()
                .unwrap_or(false),
            wallpaper_engine_app_path: value["wallpaperEngineAppPath"]
                .as_str()
                .unwrap_or_default()
                .into(),
            launch_at_login: value["launchAtLogin"].as_bool().unwrap_or(false),
            launch_hidden_to_tray: value["launchHiddenToTray"].as_bool().unwrap_or(false),
            exit_on_close: value["exitOnClose"].as_bool().unwrap_or(false),
            auto_check_updates: value["autoCheckUpdates"].as_bool().unwrap_or(true),
        })
    }

    pub(crate) fn update_json(&self, value: &mut Value) -> Result<()> {
        anyhow::ensure!(
            self.video_progress_interval >= Self::MIN_VIDEO_PROGRESS_INTERVAL,
            crate::tr!("settings_window.video_progress_interval_invalid")
        );
        let object = value
            .as_object_mut()
            .context(crate::tr!("store.invalid_global_settings_format"))?;
        object.remove("codexAppPath");
        object.insert("maxVersions".into(), json!(self.max_versions));
        object.insert("language".into(), json!(self.language.code()));
        object.insert("appearance".into(), json!(self.appearance.code()));
        object.insert(
            "animationEffects".into(),
            json!(self.animation_effects.code()),
        );
        object.insert("startupPage".into(), json!(self.startup_page.code()));
        object.insert(
            "codexDefaultTab".into(),
            json!(self.codex_default_tab.code()),
        );
        object.insert(
            "antigravityDefaultTab".into(),
            json!(self.antigravity_default_tab.code()),
        );
        object.insert("backgroundPlayback".into(), json!(self.background_playback));
        object.insert(
            "wallpaperQuality".into(),
            json!(self.wallpaper_performance.quality.code()),
        );
        object.insert(
            "wallpaperPerformance".into(),
            self.wallpaper_performance.overrides_json(),
        );
        object.insert(
            "videoProgressIntervalSeconds".into(),
            json!(self.video_progress_interval.as_secs_f64()),
        );
        object.insert("chatgptAppPath".into(), json!(self.chatgpt_app_path));
        object.insert(
            "antigravityAppPath".into(),
            json!(self.antigravity_app_path),
        );
        object.insert(
            "antigravityUseProxy".into(),
            json!(self.antigravity_use_proxy),
        );
        object.insert(
            "antigravityLocalizationEnabled".into(),
            json!(self.antigravity_localization_enabled),
        );
        object.insert(
            "antigravityKeepEnglishLabels".into(),
            json!(self.antigravity_keep_english_labels),
        );
        object.insert("themeDirectory".into(), json!(self.theme_directory));
        object.insert(
            "themeImageDirectory".into(),
            json!(self.theme_image_directory),
        );
        object.insert(
            "themeVideoDirectory".into(),
            json!(self.theme_video_directory),
        );
        object.insert(
            "wallpaperEngineDirectory".into(),
            json!(self.wallpaper_engine_directory),
        );
        object.insert(
            "wallpaperEngineAppPath".into(),
            json!(self.wallpaper_engine_app_path),
        );
        object.insert(
            "wallpaperPreviewHoverOnly".into(),
            json!(self.wallpaper_preview_hover_only),
        );
        object.insert(
            "antigravitySettingsTheme".into(),
            json!(self.antigravity_settings_theme),
        );
        object.insert("gifFps".into(), json!(self.gif_fps));
        object.insert("launchAtLogin".into(), json!(self.launch_at_login));
        object.insert(
            "launchHiddenToTray".into(),
            json!(self.launch_hidden_to_tray),
        );
        object.insert("exitOnClose".into(), json!(self.exit_on_close));
        object.insert("autoCheckUpdates".into(), json!(self.auto_check_updates));
        Ok(())
    }
}

pub(crate) fn read(path: &Path) -> Result<Settings> {
    let Some(bytes) = read_optional(path)? else {
        return Ok(Settings::default());
    };
    let value: Value = serde_json::from_slice(&bytes)
        .context(crate::tr!("store.invalid_global_settings_format"))?;
    Settings::from_json(&value)
}

pub(crate) fn initialize_language(
    path: &Path,
    detected: crate::app::i18n::Language,
) -> Result<crate::app::i18n::Language> {
    let mut value = read_optional(path)?
        .map(|bytes| serde_json::from_slice::<Value>(&bytes))
        .transpose()
        .context(crate::tr!("store.invalid_global_settings_format"))?
        .unwrap_or_else(|| json!({"maxVersions": 10}));
    anyhow::ensure!(
        value.is_object(),
        crate::tr!("store.invalid_global_settings_format")
    );
    if let Some(language) = value["language"]
        .as_str()
        .and_then(crate::app::i18n::Language::from_code)
    {
        return Ok(language);
    }
    // Migrate only the language preference. Startup must not register login
    // items, prune backups, or replace any other existing setting.
    value["language"] = json!(detected.code());
    replace_all(
        vec![(path.to_path_buf(), serde_json::to_vec_pretty(&value)?)],
        |_| Ok(()),
    )?;
    Ok(detected)
}

fn update_setting_field(path: &Path, key: &str, field_value: Value) -> Result<()> {
    let mut value = read_optional(path)?
        .map(|bytes| serde_json::from_slice::<Value>(&bytes))
        .transpose()
        .context(crate::tr!("store.invalid_global_settings_format"))?
        .unwrap_or_else(|| json!({}));
    let object = value
        .as_object_mut()
        .context(crate::tr!("store.invalid_global_settings_format"))?;
    object.insert(key.into(), field_value);
    replace_all(
        vec![(path.to_path_buf(), serde_json::to_vec_pretty(&value)?)],
        |_| Ok(()),
    )
}

pub(crate) fn save_startup_page(path: &Path, page: StartupPage) -> Result<()> {
    update_setting_field(path, "startupPage", json!(page.code()))
}

pub(crate) fn save_codex_default_tab(path: &Path, tab: CodexDefaultTab) -> Result<()> {
    update_setting_field(path, "codexDefaultTab", json!(tab.code()))
}

pub(crate) fn save_antigravity_default_tab(path: &Path, tab: AntigravityDefaultTab) -> Result<()> {
    update_setting_field(path, "antigravityDefaultTab", json!(tab.code()))
}

pub(crate) fn save_antigravity_localization(
    path: &Path,
    enabled: bool,
    keep_english_labels: bool,
) -> Result<()> {
    let mut value = read_optional(path)?
        .map(|bytes| serde_json::from_slice::<Value>(&bytes))
        .transpose()
        .context(crate::tr!("store.invalid_global_settings_format"))?
        .unwrap_or_else(|| json!({"maxVersions": 10}));
    let object = value
        .as_object_mut()
        .context(crate::tr!("store.invalid_global_settings_format"))?;
    object.entry("maxVersions").or_insert_with(|| json!(10));
    object.insert("antigravityLocalizationEnabled".into(), json!(enabled));
    object.insert(
        "antigravityKeepEnglishLabels".into(),
        json!(keep_english_labels),
    );
    replace_all(
        vec![(path.to_path_buf(), serde_json::to_vec_pretty(&value)?)],
        |_| Ok(()),
    )
}

pub(crate) fn save(path: &Path, startup_root: &Path, settings: &Settings) -> Result<()> {
    anyhow::ensure!(
        (1..=1000).contains(&settings.max_versions),
        crate::tr!("store.the_backup_retention_limit_must_be_between_1_and")
    );
    crate::media_library::wallpaper_app::validate_path(&settings.wallpaper_engine_app_path)?;
    // Keep unknown keys so future global settings can evolve independently.
    let mut value = read_optional(path)?
        .map(|bytes| serde_json::from_slice::<Value>(&bytes))
        .transpose()
        .context(crate::tr!("store.invalid_global_settings_format"))?
        .unwrap_or_else(|| json!({}));
    settings.update_json(&mut value)?;
    let bytes = serde_json::to_vec_pretty(&value)?;
    let startup = crate::app::startup::apply(settings.launch_at_login, startup_root)?;
    if let Err(error) = replace_all(vec![(path.to_path_buf(), bytes)], |_| Ok(())) {
        let Some(startup) = startup else {
            return Err(error);
        };
        if let Err(rollback) = startup.rollback() {
            bail!(
                crate::tr!("store.could_not_save_settings_could_not_restore_startup_settings"; error = format!("{:#}", error), rollback = format!("{:#}", rollback))
            );
        }
        return Err(error).context(crate::tr!(
            "store.settings_were_not_saved_startup_settings_were_restored"
        ));
    }
    // Apply only after persistence succeeds, including when backup pruning
    // subsequently fails. Later errors and the refreshed snapshot use it.
    crate::app::i18n::set_language(settings.language);
    Ok(())
}
