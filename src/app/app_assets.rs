use gpui_kit::{AssetSource, Result, SharedString, assets};
use std::borrow::Cow;

assets::icon_assets!(
    ExtraIcons,
    [
        Star,
        StarFill,
        FilePen,
        FileUp,
        Power,
        Save,
        ArrowLeftRight,
        FolderClock,
        FolderPen,
        Image,
        LayoutGrid,
        LocateFixed,
        List,
        ListChecks,
        MessageSquare,
        CircleQuestionMark,
        SkipBack,
        SkipForward,
        Undo2,
        SlidersHorizontal,
        Trash,
        RotateCcw,
        Volume2,
        VolumeX,
        Settings,
        X
    ]
);

pub(super) const CODEX_ICON: &str = "targets/codex.png";
pub(super) const ANTIGRAVITY_ICON: &str = "targets/antigravity.png";
pub(crate) const WALLPAPER_ENGINE_ICON: &str = "targets/wallpaper-engine.png";
pub(crate) const DREAMSKIN_ICON: &str = "targets/dreamskin.png";

// The originals are icon-codex-light.png in ChatGPT.app, icon.icns in Antigravity.app,
// the app icon extracted from wallpaper64.exe, and the dreamskin.cc site icon.
const TARGET_ICONS: [(&str, &[u8]); 4] = [
    (CODEX_ICON, include_bytes!("../../assets/targets/codex.png")),
    (
        ANTIGRAVITY_ICON,
        include_bytes!("../../assets/targets/antigravity.png"),
    ),
    (
        WALLPAPER_ENGINE_ICON,
        include_bytes!("../../assets/targets/wallpaper-engine.png"),
    ),
    (
        DREAMSKIN_ICON,
        include_bytes!("../../assets/targets/dreamskin.png"),
    ),
];

pub(crate) struct AppAssets;

/// Also give unbundled `cargo run` processes the application's Dock icon.
#[cfg(target_os = "macos")]
pub(crate) fn set_macos_application_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(include_bytes!("../../assets/icon-macos.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: A non-nil image is supplied on the main thread. AppKit retains it.
        unsafe {
            NSApplication::sharedApplication(main_thread).setApplicationIconImage(Some(&image));
        }
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = TARGET_ICONS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.extend(
            TARGET_ICONS
                .iter()
                .map(|(name, _)| *name)
                .filter(|name| name.starts_with(path))
                .map(SharedString::from),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::assets::IconName;

    #[test]
    fn extra_icons_are_bundled() {
        for icon in [
            IconName::Star,
            IconName::StarFill,
            IconName::LocateFixed,
            IconName::RotateCcw,
            IconName::X,
            IconName::CircleQuestionMark,
            IconName::SkipBack,
            IconName::SkipForward,
            IconName::Undo2,
            IconName::Volume2,
            IconName::VolumeX,
            IconName::Settings,
            IconName::Eye,
            IconName::ArrowLeftRight,
            IconName::SlidersHorizontal,
            IconName::FolderOpen,
            IconName::FolderPen,
            IconName::ListChecks,
            IconName::MessageSquare,
            IconName::Check,
        ] {
            let bytes = AppAssets.load(icon.path().as_ref()).unwrap().unwrap();
            assert!(String::from_utf8_lossy(&bytes).contains("<svg"));
        }
    }

    #[test]
    fn target_icons_are_embedded_pngs() {
        let assets = AppAssets.list("targets/").unwrap();
        assert_eq!(assets.len(), 4);
        for path in assets {
            let bytes = AppAssets.load(path.as_ref()).unwrap().unwrap();
            let icon =
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
            assert_eq!((icon.width(), icon.height()), (96, 96));
            assert!(icon.color().has_alpha());
        }
    }
}
