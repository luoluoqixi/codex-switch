# Codex Switch

A local Codex configuration manager built with Rust and GPUI Kit for Windows and macOS. Switch between accounts, providers, and model configurations, manage backups, and customize themes.

<img src="./docs/screenshot.png" alt="Codex Switch application screenshot" width="1000" />

## Download

Get the latest version from [GitHub Releases](https://github.com/luoluoqixi/codex-switch/releases/latest), or use the direct download links:

| Platform | Download |
| --- | --- |
| Windows | [MSI installer](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-windows.msi) |
| macOS | [DMG installer](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-macos.dmg) |

## Build on Windows

```sh
cargo bundle --release --format wxsmsi
```

## Build on macOS

`cargo build --release` produces a Unix executable. Use `cargo bundle --release` to create the `.app` bundle:

```sh
cargo install cargo-bundle --version 0.12.0 --locked
cargo bundle --release
open "target/release/bundle/osx/Codex Switch.app"
```

## Features

- **Languages:** English and Simplified Chinese. On first launch, Chinese system locales use Simplified Chinese; all other locales use English. Choose a language in Settings and save to apply it immediately. The choice is remembered for future launches.
- **Profile management:** View profiles, their current status, providers, and models. Sort by name or backup time.
- **Backups and switching:** Manage named backups of `config.toml` and `auth.json`. Current files are backed up automatically before switching. Switching profiles and backing up to a different profile require confirmation.
- **Version history:** View, restore, or delete individual backup versions. The latest 10 versions are kept by default; adjust the limit in Settings.
- **Configuration editor:** Edit TOML with syntax highlighting, search, and validation, or open it in an external application.
- **Quick actions:** Context menus, double-click switching, batch deletion, and shortcuts to configuration and backup folders.
- **ChatGPT controls:** View app status, open, close, or restart the app, and reveal its installation location.
- **Tray and settings:** Quickly switch profiles from the tray with confirmation. Keep the tool in the tray, enable launch at login, and configure the ChatGPT path and window closing behavior.
- **DreamSkin themes:** Switch or disable themes, import multiple ZIPs or background images, open the theme folder, and adjust background transparency and full theme styling.

## Themes

Theme support originated from [Codex Dream Skin](https://github.com/Fei-Away/Codex-Dream-Skin) and now integrates the shared renderer from [Codex Dynamic Skin](https://github.com/CCDawn/Codex-Dynamic-Skin), including newer Codex compatibility and wallpaper mode. Download themes from the [DreamSkin gallery](https://dreamskin.cc/gallery), also accessible from the theme gallery button in the main window.

Themes are off by default. Set a theme directory in Settings, or leave it blank to use `Themes` beside the executable on Windows. The macOS app bundle uses `~/Library/Application Support/Codex Switch/Themes` by default.

ZIP import creates a folder using `themeId` from `manifest.json`, found at the archive root or in its first folder whose name does not start with a dot. It skips version and hash checks. Themes extracted manually into the theme directory are also recognized. Select a theme from the dropdown, then use **Effects…** to adjust wallpaper intensity and panel transparency independently, or toggle **Apply full theme styling**. Full styling is off by default. Wallpaper mode preserves native Codex colors, fonts, and layout and omits custom theme CSS. Apply saves the switch and both sliders locally for all themes, including future launches, without changing theme packages. Wallpaper intensity runs from hidden (0%) to the original image (100%); panel transparency runs from opaque (0%) to transparent (100%). Explicit preferences for the previously selected theme migrate from older state files.

See the [renderer migration notes](./docs/theme-renderer-migration.md) (Chinese) for the comparison and maintenance commands.

Themes require a local Codex debugging connection. On Windows, existing ports owned by the identified Codex process are detected, including Dynamic Skin's default port. If no debugging connection exists, open or reopen Codex through this tool. Multiple theme managers controlling the same session may overwrite each other's themes.
