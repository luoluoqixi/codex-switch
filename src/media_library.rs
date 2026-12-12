//! Local media discovery, preferences, and external wallpaper tool integration.
pub(crate) use preview::ThemePreview;
pub(crate) mod import;
pub(crate) mod library_order;
pub(crate) mod live_wallpaper;
pub(crate) mod paths;
mod preview;
pub(crate) mod quality;
pub(crate) mod tabs;
pub(crate) mod theme_catalog;
pub(crate) mod theme_document;
pub(crate) mod theme_items;
pub(crate) mod theme_package;
pub(crate) mod thumbnail_cache;
pub(crate) mod thumbnail_view;
pub(crate) mod ui;
mod video_metadata;
pub(crate) mod wallpaper_app;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MediaMode {
    #[default]
    Themes,
    Images,
    Videos,
    WallpaperEngine,
    All,
}

impl MediaMode {
    pub(crate) const TABS: [Self; 5] = [
        Self::All,
        Self::Themes,
        Self::Images,
        Self::Videos,
        Self::WallpaperEngine,
    ];
    pub(crate) const ALL: [Self; 4] = [
        Self::Themes,
        Self::Images,
        Self::Videos,
        Self::WallpaperEngine,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => crate::tr!("media.all"),
            Self::Themes => crate::tr!("media.themes"),
            Self::Images => crate::tr!("media.images"),
            Self::Videos => crate::tr!("media.videos"),
            Self::WallpaperEngine => "Wallpaper Engine",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Images => "imageSources",
            Self::Videos => "videoSources",
            _ => "steamSources",
        }
    }
}
/// Sorted references to the original catalogs. Rebuild after scans and reordering.
#[derive(Clone, Debug)]
pub(crate) struct LibraryItem {
    pub mode: MediaMode,
    pub index: usize,
    pub id: String,
}
impl LibraryItem {
    pub fn collect(
        themes: &[theme_catalog::ThemeEntry],
        media: &MediaSnapshot,
        order: library_order::LibraryOrder,
        filter: tabs::TypeFilter,
    ) -> Vec<Self> {
        let mut items = Vec::new();
        if filter.matches(MediaMode::Themes, "") {
            for (index, t) in themes.iter().enumerate() {
                items.push((
                    Self {
                        mode: MediaMode::Themes,
                        index,
                        id: t.id.clone(),
                    },
                    &t.name,
                    t.modified,
                    t.created,
                ));
            }
        }
        for mode in [
            MediaMode::Images,
            MediaMode::Videos,
            MediaMode::WallpaperEngine,
        ] {
            for (index, m) in media.entries(mode).iter().enumerate() {
                if !filter.matches(mode, &m.kind) {
                    continue;
                }
                items.push((
                    Self {
                        mode,
                        index,
                        id: m.id(),
                    },
                    &m.name,
                    m.modified,
                    m.created,
                ));
            }
        }
        order.sort(&mut items, |(item, name, modified, created)| {
            (name, &item.id, *modified, *created)
        });
        items.into_iter().map(|(item, ..)| item).collect()
    }
    pub fn neighbors<'a>(
        items: &'a [Self],
        active: Option<&str>,
        supported: impl Fn(&Self) -> bool,
    ) -> (Option<&'a Self>, Option<&'a Self>) {
        let pos = items.iter().position(|i| Some(i.id.as_str()) == active);
        let prev = items[..pos.unwrap_or(items.len())]
            .iter()
            .rev()
            .find(|i| supported(i));
        let next = items[pos.map_or(0, |i| i + 1)..]
            .iter()
            .find(|i| supported(i));
        (prev, next)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FramingMode {
    #[default]
    Cover,
    Contain,
    Stretch,
}

impl FramingMode {
    pub(crate) const ALL: [Self; 3] = [Self::Cover, Self::Contain, Self::Stretch];

    fn key(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Contain => "contain",
            Self::Stretch => "stretch",
        }
    }
}

/// Fractions refer to the current Codex viewport and zoom is applied after fitting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Framing {
    pub mode: FramingMode,
    pub flip_horizontal: bool,
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}
impl Default for Framing {
    fn default() -> Self {
        Self {
            mode: FramingMode::Cover,
            flip_horizontal: false,
            zoom: 1.,
            x: 0.5,
            y: 0.5,
        }
    }
}
impl Framing {
    pub(crate) fn from_json(v: &Value) -> Self {
        let bounded = |key: &str, default: f32, min: f32, max: f32| {
            v[key]
                .as_f64()
                .filter(|n| n.is_finite() && *n >= f64::from(min) && *n <= f64::from(max))
                .map_or(default, |n| n as f32)
        };
        Self {
            mode: FramingMode::ALL
                .into_iter()
                .find(|mode| v["mode"] == mode.key())
                .unwrap_or_default(),
            flip_horizontal: v["flipHorizontal"].as_bool().unwrap_or(false),
            zoom: bounded("zoom", 1., 1., 3.),
            x: bounded("x", 0.5, 0., 1.),
            y: bounded("y", 0.5, 0., 1.),
        }
    }
    pub(crate) fn json(self) -> Value {
        json!({"mode": self.mode.key(),
            "flipHorizontal": self.flip_horizontal,
            "zoom": self.zoom.clamp(1., 3.),
            "x": self.x.clamp(0., 1.),
            "y": self.y.clamp(0., 1.)})
    }
}

/// Optional full styling of one media item: a `theme.json` extension object
/// and a `theme.css` replacement, stored outside the media's own directory.
#[derive(Clone, PartialEq)]
pub(crate) struct MediaStyle {
    pub full_ui: bool,
    pub json: Value,
    pub css: Option<String>,
}

#[derive(Clone)]
pub(crate) struct MediaEntry {
    pub path: PathBuf,
    pub name: String,
    pub kind: String,
    pub preview: Option<ThemePreview>,
    pub dimensions: Option<(u32, u32)>,
    pub bytes: Option<u64>,
    pub modified: u128,
    pub created: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiveWallpaperKind {
    Web,
    Scene,
}

impl MediaEntry {
    pub(crate) fn id(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
    pub(crate) fn can_apply(&self, mode: MediaMode) -> bool {
        self.can_adjust(mode)
    }
    pub(crate) fn live_kind(&self, mode: MediaMode) -> Option<LiveWallpaperKind> {
        if !cfg!(any(windows, target_os = "macos")) || mode != MediaMode::WallpaperEngine {
            return None;
        }
        match self.kind.as_str() {
            "web" => Some(LiveWallpaperKind::Web),
            "scene" => Some(LiveWallpaperKind::Scene),
            _ => None,
        }
    }
    pub(crate) fn can_adjust(&self, mode: MediaMode) -> bool {
        matches!(mode, MediaMode::Images | MediaMode::Videos)
            || (mode == MediaMode::WallpaperEngine && self.kind == "video")
            || self.live_kind(mode).is_some()
    }
    pub(crate) fn playback_path(&self, mode: MediaMode) -> Result<PathBuf> {
        ensure!(
            self.can_adjust(mode),
            "This wallpaper has no adjustable image or video file"
        );
        if self.live_kind(mode).is_some() {
            Ok(self.path.clone())
        } else if mode == MediaMode::WallpaperEngine {
            wallpaper_video(&self.path)
        } else {
            Ok(self.path.clone())
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct MediaSnapshot {
    pub images: Vec<MediaEntry>,
    pub videos: Vec<MediaEntry>,
    pub wallpapers: Vec<MediaEntry>,
    pub sources: BTreeMap<String, Vec<PathBuf>>,
    pub default_sources: BTreeMap<String, Vec<PathBuf>>,
    file_sources: BTreeMap<String, Vec<PathBuf>>,
    pub framing: BTreeMap<String, Framing>,
    pub warnings: BTreeMap<String, Vec<String>>,
}
impl MediaSnapshot {
    pub(crate) fn entries(&self, mode: MediaMode) -> &[MediaEntry] {
        match mode {
            MediaMode::Images => &self.images,
            MediaMode::Videos => &self.videos,
            MediaMode::WallpaperEngine => &self.wallpapers,
            _ => &[],
        }
    }
    pub(crate) fn sources(&self, mode: MediaMode) -> &[PathBuf] {
        self.sources.get(mode.key()).map_or(&[], Vec::as_slice)
    }
    pub(crate) fn default_sources(&self, mode: MediaMode) -> &[PathBuf] {
        self.default_sources
            .get(mode.key())
            .map_or(&[], Vec::as_slice)
    }
    pub(crate) fn file_sources(&self, mode: MediaMode) -> &[PathBuf] {
        self.file_sources.get(mode.key()).map_or(&[], Vec::as_slice)
    }
    pub(crate) fn warnings(&self, mode: MediaMode) -> &[String] {
        self.warnings.get(mode.key()).map_or(&[], Vec::as_slice)
    }
    pub(crate) fn framing(&self, path: &Path) -> Framing {
        self.framing
            .get(&framing_key(path))
            .copied()
            .unwrap_or_default()
    }
    pub(crate) fn remember_framing(&mut self, path: &Path, framing: Framing) {
        let key = framing_key(path);
        if framing == Framing::default() {
            self.framing.remove(&key);
        } else {
            self.framing.insert(key, framing);
        }
    }
}

#[derive(Clone)]
pub(crate) struct MediaLibrary {
    path: PathBuf,
}
impl MediaLibrary {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }
    fn read(&self) -> Result<Value> {
        Ok(
            match crate::persistence::state_file::read(
                &self.path,
                crate::persistence::state_file::DEFAULT_MAX_BYTES,
            )? {
                Value::Null => json!({}),
                value => value,
            },
        )
    }
    fn save(&self, value: &Value) -> Result<()> {
        crate::persistence::state_file::write(&self.path, value)
    }
    pub(crate) fn set_source(&self, mode: MediaMode, path: PathBuf, add: bool) -> Result<()> {
        if add {
            self.update_sources(mode, None, Some(path))
        } else {
            self.update_sources(mode, Some(&path), None)
        }
    }
    pub(crate) fn replace_source(
        &self,
        mode: MediaMode,
        previous: &Path,
        path: PathBuf,
    ) -> Result<()> {
        self.update_sources(mode, Some(previous), Some(path))
    }
    fn update_sources(
        &self,
        mode: MediaMode,
        remove: Option<&Path>,
        add: Option<PathBuf>,
    ) -> Result<()> {
        // Validate a replacement before removing the old source, then persist once.
        let add = add
            .map(|path| -> Result<PathBuf> {
                let path = fs::canonicalize(path)?;
                ensure!(path.is_dir(), "Select a directory");
                Ok(path)
            })
            .transpose()?;
        let mut raw = self.read()?;
        ensure!(raw.is_object(), "Invalid media library settings");
        let mut sources: Vec<PathBuf> = raw[mode.key()]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect();
        if let Some(path) = remove {
            sources.retain(|p| path_key(p) != path_key(path));
        }
        if let Some(path) = add
            && !sources.iter().any(|p| path_key(p) == path_key(&path))
        {
            sources.push(path);
        }
        raw[mode.key()] = json!(sources);
        self.save(&raw)
    }
    pub(crate) fn save_framing(&self, path: &Path, framing: Framing) -> Result<()> {
        let mut raw = self.read()?;
        ensure!(raw.is_object(), "Invalid media library settings");
        if !raw["framing"].is_object() {
            raw["framing"] = json!({});
        }
        let key = framing_key(path);
        let frames = raw["framing"]
            .as_object_mut()
            .expect("framing is an object");
        // Accept records written by earlier versions with Windows extended paths.
        frames.retain(|saved, _| framing_key(Path::new(saved)) != key);
        if framing != Framing::default() {
            frames.insert(key, framing.json());
        }
        self.save(&raw)
    }
    /// Full styling of one media item, keyed exactly like its framing so both
    /// settings expire together when the file moves or is renamed. The style
    /// sheet lives in a sibling `media-styles` directory; the preferences file
    /// only keeps the small JSON document and the full-style switch.
    pub(crate) fn style(&self, path: &Path) -> Result<Option<MediaStyle>> {
        let raw = self.read()?;
        let key = framing_key(path);
        let record = raw["styles"][&key].as_object();
        let css = fs::read_to_string(self.style_sheet(&key))
            .ok()
            .filter(|css| !css.trim().is_empty());
        let Some(record) = record else {
            return Ok(css.map(|css| MediaStyle {
                css: Some(css),
                json: json!({}),
                full_ui: false,
            }));
        };
        Ok(Some(MediaStyle {
            full_ui: record
                .get("fullUi")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            json: record
                .get("json")
                .and_then(Value::as_object)
                .map(|json| Value::Object(json.clone()))
                .unwrap_or_else(|| json!({})),
            css,
        }))
    }
    pub(crate) fn save_full_ui(&self, path: &Path, full_ui: bool) -> Result<()> {
        let mut raw = self.read()?;
        self.update_style(&mut raw, path, |record| record["fullUi"] = json!(full_ui))
    }
    pub(crate) fn save_style(&self, path: &Path, json: &Value, css: &str) -> Result<()> {
        let mut raw = self.read()?;
        let key = framing_key(path);
        let sheet = self.style_sheet(&key);
        if css.trim().is_empty() {
            let _ = fs::remove_file(&sheet);
        } else {
            let parent = sheet.parent().context("Missing media styles directory")?;
            fs::create_dir_all(parent)?;
            crate::persistence::files::replace_all(vec![(sheet, css.as_bytes().to_vec())], |_| {
                Ok(())
            })?;
        }
        self.update_style(&mut raw, path, |record| record["json"] = json.clone())
    }
    /// Media deletions and a reset to defaults remove the stored style as well.
    pub(crate) fn forget_styles(&self, paths: &[PathBuf]) -> Result<()> {
        let mut raw = self.read()?;
        if !raw["styles"].is_object() {
            return Ok(());
        }
        let styles = raw["styles"].as_object_mut().expect("styles is an object");
        for path in paths {
            let key = framing_key(path);
            styles.retain(|saved, _| framing_key(Path::new(saved)) != key);
            let _ = fs::remove_file(self.style_sheet(&key));
        }
        self.save(&raw)
    }
    fn update_style(
        &self,
        raw: &mut Value,
        path: &Path,
        update: impl FnOnce(&mut Value),
    ) -> Result<()> {
        ensure!(raw.is_object(), "Invalid media library settings");
        if !raw["styles"].is_object() {
            raw["styles"] = json!({});
        }
        let key = framing_key(path);
        let styles = raw["styles"].as_object_mut().expect("styles is an object");
        // Accept records written by earlier versions with Windows extended paths.
        let mut record = styles
            .iter()
            .find(|(saved, _)| framing_key(Path::new(saved)) == key)
            .map(|(_, record)| record.clone())
            .unwrap_or_else(|| json!({}));
        styles.retain(|saved, _| framing_key(Path::new(saved)) != key);
        update(&mut record);
        let empty = record["fullUi"] != true
            && record["json"]
                .as_object()
                .is_none_or(|json| json.is_empty())
            && !self.style_sheet(&key).exists();
        if empty {
            styles.remove(&key);
        } else {
            styles.insert(key, record);
        }
        self.save(raw)
    }
    fn style_sheet(&self, key: &str) -> PathBuf {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(key.as_bytes());
        self.path
            .with_file_name("media-styles")
            .join(format!("{digest:x}.css"))
    }
    /// Validate the whole batch against the configured library before deleting anything.
    pub(crate) fn deletion_paths(
        &self,
        mode: MediaMode,
        configured: &str,
        paths: &[PathBuf],
    ) -> Result<Vec<PathBuf>> {
        ensure!(
            matches!(mode, MediaMode::Images | MediaMode::Videos),
            crate::tr!("media.delete_unmanaged")
        );
        ensure!(!paths.is_empty(), crate::tr!("media.select_first"));
        let raw = self.read()?;
        let primary = default_directory(mode, configured)?;
        let legacy = paths::compatibility_roots(resource_folder(mode), &primary);
        let mut roots = vec![primary];
        roots.extend(
            raw[mode.key()]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(PathBuf::from),
        );
        let roots: Vec<_> = roots
            .into_iter()
            .filter_map(|path| fs::canonicalize(path).ok())
            .collect();
        let mut validated = Vec::new();
        let mut seen = BTreeSet::new();
        for path in paths {
            let meta = fs::symlink_metadata(path)
                .with_context(|| crate::tr!("media.delete_failed"; path = path.display()))?;
            ensure!(
                meta.is_file() && !is_link(&meta),
                crate::tr!("media.delete_invalid"; path = path.display())
            );
            let path = fs::canonicalize(path)?;
            ensure!(
                !paths::in_compatibility_root(&path, &legacy),
                crate::tr!("theme_editor.read_only_library")
            );
            ensure!(
                roots.iter().any(|root| path.starts_with(root))
                    && if mode == MediaMode::Images {
                        image_extension(&path)
                    } else {
                        video_extension(&path)
                    },
                crate::tr!("media.delete_invalid"; path = path.display())
            );
            if seen.insert(path_key(&path)) {
                validated.push(path);
            }
        }
        Ok(validated)
    }
    pub(crate) fn scan(
        &self,
        image_root: &str,
        video_root: &str,
        wallpaper_root: &str,
    ) -> Result<MediaSnapshot> {
        let roots = if wallpaper_root.trim().is_empty() {
            default_wallpaper_libraries()
        } else {
            vec![std::path::absolute(
                wallpaper_root.trim().trim_matches('"'),
            )?]
        };
        let mut snapshot = self.scan_with_steam(image_root, video_root, roots)?;
        if !wallpaper_root.trim().is_empty() {
            let root = workshop_directory(Path::new(wallpaper_root.trim().trim_matches('"')));
            snapshot
                .default_sources
                .insert(MediaMode::WallpaperEngine.key().into(), vec![root.clone()]);
            if !root.is_dir() {
                snapshot
                    .warnings
                    .entry(MediaMode::WallpaperEngine.key().into())
                    .or_default()
                    .push(crate::tr!("media.source_unavailable"; path = root.display()));
            }
        }
        Ok(snapshot)
    }
    fn scan_with_steam(
        &self,
        image_root: &str,
        video_root: &str,
        mut steam: Vec<PathBuf>,
    ) -> Result<MediaSnapshot> {
        let raw = self.read()?;
        ensure!(raw.is_object(), "Invalid media library settings");
        let mut snapshot = MediaSnapshot::default();
        for mode in [
            MediaMode::Images,
            MediaMode::Videos,
            MediaMode::WallpaperEngine,
        ] {
            let sources = raw[mode.key()]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                .collect();
            snapshot.sources.insert(mode.key().into(), sources);
        }
        if let Some(frames) = raw["framing"].as_object() {
            for (key, value) in frames {
                snapshot
                    .framing
                    .insert(framing_key(Path::new(key)), Framing::from_json(value));
            }
        }
        for (mode, configured) in [
            (MediaMode::Images, image_root),
            (MediaMode::Videos, video_root),
        ] {
            let default = default_directory(mode, configured)?;
            snapshot
                .default_sources
                .insert(mode.key().into(), vec![default.clone()]);
            let mut roots = vec![(default.clone(), configured.trim().is_empty())];
            roots.extend(
                snapshot
                    .sources(mode)
                    .iter()
                    .cloned()
                    .map(|root| (root, false)),
            );
            roots.extend(
                paths::compatibility_roots(resource_folder(mode), &default)
                    .into_iter()
                    .map(|root| (root, true)),
            );
            let mut entries = Vec::new();
            let mut seen = BTreeSet::new();
            let mut file_sources = Vec::new();
            for (root, optional) in roots {
                // Use the same canonical paths as the entries when filtering by source.
                let resolved = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
                if file_sources.contains(&resolved) {
                    continue;
                }
                file_sources.push(resolved.clone());
                if optional && !root.exists() {
                    continue;
                }
                if let Err(error) = scan_files(&resolved, mode, &mut seen, &mut entries) {
                    snapshot
                        .warnings
                        .entry(mode.key().into())
                        .or_default()
                        .push(format!("{}: {error:#}", root.display()));
                }
            }
            snapshot
                .file_sources
                .insert(mode.key().into(), file_sources);
            sort_entries(&mut entries);
            if mode == MediaMode::Images {
                snapshot.images = entries;
            } else {
                snapshot.videos = entries;
            }
        }
        let defaults = unique_paths(
            library_paths(&steam)
                .iter()
                .map(|root| workshop_directory(root))
                .filter(|root| root.is_dir()),
        );
        snapshot
            .default_sources
            .insert(MediaMode::WallpaperEngine.key().into(), defaults);
        let extra = snapshot.sources(MediaMode::WallpaperEngine).to_vec();
        for root in &extra {
            if !workshop_directory(root).is_dir() {
                snapshot
                    .warnings
                    .entry(MediaMode::WallpaperEngine.key().into())
                    .or_default()
                    .push(crate::tr!("media.source_unavailable"; path = root.display()));
            }
        }
        steam.extend(extra);
        snapshot.wallpapers = scan_wallpapers(
            &steam,
            snapshot
                .warnings
                .entry(MediaMode::WallpaperEngine.key().into())
                .or_default(),
        );
        Ok(snapshot)
    }
}

pub(crate) fn default_directory(mode: MediaMode, configured: &str) -> Result<PathBuf> {
    paths::resource_directory(resource_folder(mode), configured)
}

fn resource_folder(mode: MediaMode) -> &'static str {
    if mode == MediaMode::Videos {
        "ThemeVideos"
    } else {
        "ThemeImages"
    }
}

fn path_key(path: &Path) -> String {
    let path = fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_owned())
        .to_string_lossy()
        .into_owned();
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path
    }
}

fn unique_paths(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    paths
        .into_iter()
        .filter(|path| seen.insert(path_key(path)))
        .collect()
}
// Image preferences are keyed only by the absolute path, never by metadata or contents.
pub(crate) fn framing_key(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let key = absolute.to_string_lossy();
    if cfg!(windows) {
        let key = key
            .strip_prefix(r"\\?\UNC\")
            .map(|key| format!(r"\\{key}"))
            .unwrap_or_else(|| key.strip_prefix(r"\\?\").unwrap_or(&key).to_owned());
        key.replace('/', "\\").to_lowercase()
    } else {
        key.into_owned()
    }
}
pub(crate) fn image_extension(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp"
    )
}
pub(crate) fn video_extension(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "mp4" | "webm" | "mkv" | "mov" | "m4v" | "avi"
    )
}
fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    ensure!(file.metadata()?.len() <= max, "File exceeds the size limit");
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "File exceeds the size limit");
    Ok(bytes)
}
fn scan_files(
    root: &Path,
    mode: MediaMode,
    seen: &mut BTreeSet<String>,
    entries: &mut Vec<MediaEntry>,
) -> Result<()> {
    let mut pending = vec![root.to_owned()];
    // Iterate directories without following junctions/symlinks. A broken source cannot block the others.
    let mut visited = 0;
    let mut problem = None;
    while let Some(directory) = pending.pop() {
        visited += 1;
        ensure!(
            visited <= 10000 && entries.len() < 50000,
            "Media library scan limit reached"
        );
        let children = match fs::read_dir(directory) {
            Ok(children) => children,
            Err(error) => {
                problem = Some(error);
                continue;
            }
        };
        for item in children {
            ensure!(entries.len() < 50000, "Media library scan limit reached");
            let item = match item {
                Ok(item) => item,
                Err(error) => {
                    problem = Some(error);
                    continue;
                }
            };
            let meta = match fs::symlink_metadata(item.path()) {
                Ok(meta) => meta,
                Err(error) => {
                    problem = Some(error);
                    continue;
                }
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                pending.push(item.path());
                continue;
            }
            let path = item.path();
            let supported = if mode == MediaMode::Images {
                image_extension(&path)
            } else {
                video_extension(&path)
            };
            if !meta.is_file() || !supported || !seen.insert(path_key(&path)) {
                continue;
            }
            let path = match fs::canonicalize(path) {
                Ok(path) => path,
                Err(error) => {
                    problem = Some(error);
                    continue;
                }
            };
            let preview = Some(ThemePreview::from_file(path.clone()).for_library(mode));
            entries.push(MediaEntry {
                bytes: (mode == MediaMode::Videos).then_some(meta.len()),
                modified: crate::media_library::library_order::timestamp(meta.modified()),
                created: crate::media_library::library_order::timestamp(meta.created()),
                dimensions: (mode == MediaMode::Videos)
                    .then(|| video_metadata::dimensions(&path))
                    .flatten(),
                name: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                kind: extension(&path).to_uppercase(),
                path,
                preview,
            });
        }
    }
    problem.map_or(Ok(()), |error| Err(error.into()))
}
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}
fn sort_entries(entries: &mut [MediaEntry]) {
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
}
fn steam_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(key) = windows_registry::CURRENT_USER.open(r"Software\Valve\Steam")
            && let Ok(path) = key.get_string("SteamPath")
        {
            paths.push(PathBuf::from(path));
        }
        paths.extend([
            PathBuf::from(r"C:\Program Files (x86)\Steam"),
            PathBuf::from(r"C:\Program Files\Steam"),
        ]);
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            paths.push(PathBuf::from(home).join(if cfg!(target_os = "macos") {
                "Library/Application Support/Steam"
            } else {
                ".local/share/Steam"
            }));
        }
    }
    unique_paths(paths)
}
fn default_wallpaper_libraries() -> Vec<PathBuf> {
    #[allow(unused_mut)]
    let mut paths = steam_paths();
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        paths.insert(0, wallpaper_machine_library(Path::new(&home)));
    }
    unique_paths(paths)
}

#[cfg(any(target_os = "macos", test))]
fn wallpaper_machine_library(home: &Path) -> PathBuf {
    home.join("Library/Application Support/WallpaperMachine/Library")
}

fn library_paths(source: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths: Vec<_> = source.to_vec();
    for root in source {
        if let Ok(bytes) = read_bounded(&root.join("steamapps/libraryfolders.vdf"), 1024 * 1024) {
            // Only quoted path values matter; don't execute or interpret any VDF content.
            let tokens: Vec<_> = String::from_utf8_lossy(&bytes)
                .split('"')
                .skip(1)
                .step_by(2)
                .map(str::to_owned)
                .collect();
            for pair in tokens.windows(2) {
                if pair[0] == "path" {
                    paths.push(PathBuf::from(pair[1].replace("\\\\", "\\")));
                }
            }
        }
    }
    unique_paths(paths)
}

#[cfg(windows)]
pub(crate) fn wallpaper_engine_executable() -> Option<PathBuf> {
    find_wallpaper_engine_executable(&steam_paths())
}

#[cfg(windows)]
fn find_wallpaper_engine_executable(steam: &[PathBuf]) -> Option<PathBuf> {
    library_paths(steam)
        .into_iter()
        .filter(|library| library.is_absolute())
        .flat_map(|library| {
            let directory = library.join("steamapps/common/wallpaper_engine");
            [
                directory.join("wallpaper64.exe"),
                directory.join("wallpaper32.exe"),
            ]
        })
        .find(|path| path.is_file())
}

fn scan_wallpapers(source: &[PathBuf], warnings: &mut Vec<String>) -> Vec<MediaEntry> {
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for library in library_paths(source) {
        let root = workshop_directory(&library);
        let items = match fs::read_dir(&root) {
            Ok(items) => items,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                warnings.push(format!("{}: {error}", root.display()));
                continue;
            }
        };
        for item in items.flatten() {
            let path = item.path();
            let id = item.file_name().to_string_lossy().into_owned();
            // Wallpaper Machine's bundled demo is not a supported workshop wallpaper.
            if id == "starter-aurora" && root.ends_with("WallpaperMachine/Library") {
                continue;
            }
            let result = (|| -> Result<Option<MediaEntry>> {
                let meta = fs::symlink_metadata(&path)?;
                if !meta.is_dir() || is_link(&meta) {
                    return Ok(None);
                }
                let bytes = read_bounded(&path.join("project.json"), 1024 * 1024)?;
                let raw: Value = serde_json::from_slice(
                    bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
                )?;
                let kind = raw["type"].as_str().unwrap_or_default().to_lowercase();
                if !matches!(kind.as_str(), "video" | "scene" | "web") {
                    return Ok(None);
                }
                // One project is one wallpaper; never list the scene's embedded loop videos.
                let declared_file =
                    raw["file"]
                        .as_str()
                        .unwrap_or(if kind == "scene" { "scene.pkg" } else { "" });
                let media = match safe_child(&path, declared_file) {
                    // Published scenes can retain their unpacked entry in project.json.
                    Err(error)
                        if kind == "scene"
                            && declared_file != "scene.pkg"
                            && error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                                error.kind() == std::io::ErrorKind::NotFound
                            }) =>
                    {
                        safe_child(&path, "scene.pkg")?
                    }
                    result => result?,
                };
                if !media.is_file() {
                    return Ok(None);
                }
                let preview = raw["preview"]
                    .as_str()
                    .and_then(|name| safe_child(&path, name).ok())
                    .filter(|p| p.is_file())
                    .or_else(|| {
                        ["preview.jpg", "preview.png", "preview.gif"]
                            .iter()
                            .filter_map(|name| safe_child(&path, name).ok())
                            .find(|p| p.is_file())
                    })
                    .map(|path| {
                        ThemePreview::from_file(path).for_library(MediaMode::WallpaperEngine)
                    });
                let path = fs::canonicalize(&path)?;
                let metadata = fs::metadata(path.join("project.json"))?;
                Ok(Some(MediaEntry {
                    bytes: if kind == "video" {
                        fs::metadata(&media).ok().map(|meta| meta.len())
                    } else {
                        None
                    },
                    modified: crate::media_library::library_order::timestamp(metadata.modified()),
                    created: crate::media_library::library_order::timestamp(
                        fs::metadata(&path).and_then(|meta| meta.created()),
                    ),
                    dimensions: (kind == "video")
                        .then(|| video_metadata::dimensions(&media))
                        .flatten(),
                    name: raw["title"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&id)
                        .trim()
                        .into(),
                    path,
                    kind,
                    preview,
                }))
            })();
            match result {
                Ok(Some(entry)) if seen.insert(path_key(&entry.path)) => entries.push(entry),
                // Steam keeps empty/unsubscribed or partially downloaded workshop folders.
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) => {}
                Err(error) => warnings.push(format!("{}: {error:#}", path.display())),
                _ => {}
            }
        }
    }
    sort_entries(&mut entries);
    entries
}
fn workshop_directory(library: &Path) -> PathBuf {
    let workshop = library.join("steamapps/workshop/content/431960");
    if library.file_name().is_some_and(|n| n == "431960") {
        return library.to_owned();
    }
    // Steam roots contain steamapps; Wallpaper Machine and manually selected
    // project collections store project directories immediately below the root.
    if workshop.is_dir()
        || library.join("steamapps").is_dir()
        || library.file_name().is_some_and(|name| name == "Steam")
    {
        workshop
    } else {
        library.to_owned()
    }
}
/// Resolve the project's declared video again at application time. Never play
/// an embedded scene asset or follow a project file outside its own directory.
pub(crate) fn wallpaper_video(project: &Path) -> Result<PathBuf> {
    let path = wallpaper_entry(project, "video")?;
    ensure!(video_extension(&path), "Unsupported wallpaper video file");
    Ok(path)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn wallpaper_web(project: &Path) -> Result<PathBuf> {
    let path = wallpaper_entry(project, "web")?;
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")),
        "The Web wallpaper must declare a local HTML file"
    );
    Ok(path)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn wallpaper_scene(project: &Path) -> Result<PathBuf> {
    let raw = wallpaper_manifest(project, "scene")?;
    let file = raw["file"].as_str().unwrap_or("scene.pkg");
    let path = if Path::new(file)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pkg"))
    {
        safe_child(project, file)?
    } else {
        // Workshop manifests often keep the original unpacked scene.json entry.
        safe_child(project, "scene.pkg").context("Scene wallpaper does not contain a scene.pkg")?
    };
    ensure!(
        path.is_file(),
        "Wallpaper Engine Scene package is not a file"
    );
    Ok(path)
}

fn wallpaper_manifest(project: &Path, kind: &str) -> Result<Value> {
    let bytes = read_bounded(&project.join("project.json"), 1024 * 1024)?;
    let raw: Value =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
    ensure!(
        raw["type"]
            .as_str()
            .is_some_and(|value| value.eq_ignore_ascii_case(kind)),
        "Wallpaper Engine project is not of type {kind}"
    );
    Ok(raw)
}

fn wallpaper_entry(project: &Path, kind: &str) -> Result<PathBuf> {
    let manifest = wallpaper_manifest(project, kind)?;
    let path = safe_child(project, manifest["file"].as_str().unwrap_or_default())?;
    ensure!(path.is_file(), "Wallpaper Engine entry is not a file");
    Ok(path)
}

fn safe_child(root: &Path, relative: &str) -> Result<PathBuf> {
    let relative = PathBuf::from(relative.replace('\\', "/"));
    ensure!(
        !relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Invalid wallpaper media path"
    );
    let path = fs::canonicalize(root.join(relative))?;
    ensure!(
        path.starts_with(fs::canonicalize(root)?),
        "Wallpaper media escaped its project"
    );
    Ok(path)
}

#[cfg(test)]
mod tests;
