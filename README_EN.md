# Codex Switch

[简体中文](./README.md)

A local Codex configuration and background manager built with Rust and GPUI Kit for Windows and macOS. Back up and switch accounts, providers, and models, or customize Codex with theme packs, images, videos, and supported Wallpaper Engine projects.

<img src="./docs/profiles-en.png" alt="Profiles with three isolated demo configurations" width="1000" />

## Download and get started

Get an installer from [GitHub Releases](https://github.com/luoluoqixi/codex-switch/releases/latest):

| Platform | Installer |
| --- | --- |
| Windows x64 | [MSI](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-windows.msi) |
| macOS (Apple Silicon and Intel) | [DMG](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-macos.dmg) |

### First launch on macOS (“damaged” or unidentified developer warning)

The current release workflow does not use Apple Developer ID signing or Apple notarization. macOS may block a downloaded app on first launch. If you see “Codex Switch.app is damaged and can’t be opened. You should move it to the Trash.” or a similar warning, follow the steps below. The warning alone does not establish whether the files are actually damaged.

If the same DMG opens when built locally but fails after being uploaded to GitHub and downloaded through a browser, this is commonly related to the `com.apple.quarantine` attribute added during download, which triggers macOS security checks.

1. Open the DMG, drag `Codex Switch.app` into Applications (`/Applications`), and launch it from there.
2. If macOS cannot verify the developer or check for malicious software, try launching once, then go to **System Settings → Privacy & Security** and choose **Open Anyway** for this app, if available.
3. If the “damaged” warning persists, **only if you downloaded the app from this repository’s GitHub Releases and trust it**, open Terminal and run:

   ```sh
   xattr -dr com.apple.quarantine "/Applications/Codex Switch.app"
   open "/Applications/Codex Switch.app"
   ```

   The first command recursively removes only this app’s download quarantine attribute; it does not verify or repair file integrity. If you installed it elsewhere, replace the path in both commands and keep the quotes around paths containing spaces.

If you get `No such file or directory`, check that the app has been copied to the specified location. If it still will not launch, delete that copy and download it again from Releases. If the problem persists, open an issue with your macOS version, app version, and the full warning.

For Apple’s explanation of these warnings and Open Anyway, see [Safely open apps on your Mac](https://support.apple.com/en-us/102445).

### Get started

1. In Profiles, create a named backup of your current `config.toml` and `auth.json`.
2. Select another profile and switch, or double-click it. After confirmation, your current files are backed up before switching.
3. Open Themes, choose a library, and double-click a background or use its Apply button. Themes require a local Codex debugging connection; open or reopen Codex through this tool if disconnected.

The default configuration directory is `.codex` in your home directory. To manage another location, launch with `codex-switch --codex-dir "configuration directory"`.

## Profile management

- **Named backups:** View providers, models, and current status; sort by name or backup time. Context menus, batch deletion, and folder shortcuts are available.
- **Version history:** View, restore, or delete individual versions. The latest 10 are kept by default; change the limit in Settings.
- **Configuration editor:** A separate TOML editor with syntax highlighting, search, and validation, plus an option to open an external editor.
- **App controls:** View ChatGPT status, open, close, restart, or reveal the installation folder. Closing and restarting require confirmation.
- **Tray menu:** Show the main window, switch profiles and themes, import themes, open related folders, and control ChatGPT.

## Themes and media libraries

The theme page contains four libraries:

| Library | Sources and support | Available actions |
| --- | --- | --- |
| Themes | DreamSkin packages imported from ZIPs or background images, or placed in the theme folder manually | Apply, edit themes (details, colors, CSS), open folder, batch delete |
| Images | Static PNG, JPEG, WebP, and BMP images | Apply, adjust framing, edit style, open folder, batch delete source files |
| Videos | MP4, WebM, MKV, MOV, M4V, AVI; playback depends on Codex codecs | Apply, adjust framing, edit style, mute, open folder, batch delete source files |
| Wallpaper Engine | Existing Steam Workshop projects and Wallpaper Machine libraries on macOS; supports Video, Web, and Scene on Windows and macOS | Filter by type, apply, adjust framing, edit style, open folder; no deletion or multi-select |

<img src="./docs/themes-en.png" alt="Theme library grid and background effect controls" width="1000" />

<details>
<summary>View the Wallpaper Engine library</summary>

<img src="./docs/wallpaper-engine-en.png" alt="Wallpaper Engine grid and type filter" width="1000" />

</details>

### Browse, sort, and delete

- Drop a theme ZIP or background image into Themes to import it. Drop images or videos into their respective library to copy them to its default folder without overwriting existing files. Images and Videos can also be filtered by source folder.
- All four libraries share list/grid views and item sizing. Grid is the default. The view, independent list/grid sizes, and sort order persist across restarts.
- Sort by name A–Z/Z–A, modified newest/oldest first, or created newest/oldest first. Theme modification time comes from `theme.json`, Wallpaper Engine from `project.json`; creation time comes from the theme/project folder. Ordinary media uses file timestamps. Unavailable timestamps appear last.
- Locate current background switches to the applied background’s library, selects it, and scrolls it into view. The library subtab also follows the background at startup; the main startup page follows Settings.
- In Images and Videos, choose Select to enter multi-select mode, select all, clear selection, or batch delete. The context menu can delete a single item. With the list focused, Ctrl/Command+A selects all, Space toggles a checkbox, and Delete requests deletion.
- **Deleting images or videos permanently deletes the source files after confirmation.** If an affected file is in use, its background is turned off first. Removing a source folder only stops scanning it. Wallpaper Engine resources remain externally managed and have no deletion action here.
- Video cards in Videos and Wallpaper Engine show the original resolution and file size in hover details, list rows, and tooltips. Sizes are labeled MB and calculated using 1024² bytes; unavailable metadata is omitted.

### Manage sources

Themes, Images, and Videos default to `Themes`, `ThemeImages`, and `ThemeVideos` under `~/.codex-switch/`. Change their default locations in Settings; Images and Videos also offer Manage sources to add, remove, change, and open additional source folders. The default source can be changed but not removed. Scans include subfolders and deduplicate overlapping sources.

Windows also scans the same folder names beside the executable as read-only sources. macOS retains read-only access to the legacy folders under `~/Library/Application Support/Codex Switch/`, but does not automatically scan beside the executable. Existing files do not need to be moved. Changes to an active theme that cannot be written can be applied temporarily until switching themes or exiting.

Wallpaper Engine projects are discovered through Steam installations and `libraryfolders.vdf`. macOS also reads `~/Library/Application Support/WallpaperMachine/Library` automatically. You can set a default theme library folder or add sources. Discovery supports video, web, scene, and project folders with nonnumeric names.

On macOS, “Open Wallpaper Engine” discovers and launches Wallpaper Machine. If it is not installed, an in-app dialog provides a download link. The optional Wallpaper Engine application path overrides automatic app discovery only for this launch button, independently of the theme library folder.

Video, Scene, and Web playback controls include a pause/resume icon button, placed before the progress bar for videos. Manual pauses preserve the current frame and remain paused when switching windows. Scene and Web wallpapers have no fixed duration, so they do not show a seek bar.

Background playback is enabled by default, including video audio when a full-screen Codex window is on another desktop. In Settings → Performance, turn on “Pause wallpapers in the background” to reduce background work: playback pauses while the window is hidden and resumes when visible. This never overrides a manual pause.

### Wallpaper Engine Web and Scene

On Windows and macOS, apply Web and Scene projects directly from the library. The bundled WebWallGL player runs in WebView2 on Windows and WKWebView on macOS. Web wallpapers use a sandboxed iframe; Scene wallpapers read a local `.pkg` file. Both send rendered frames to Codex without opening a visible window or changing its CSP. If WebView2 cannot start on Windows, the error dialog links to [Microsoft's official download and update page](https://developer.microsoft.com/microsoft-edge/webview2/#download). Other background modes do not require WebView2.

In Settings → Performance, choose a 540p, 720p, 1080p, or 4K quality preset and set the frame rate limit to 15, 20, 24, 30, 45, or 60 FPS. The default is Balanced (720p at 30 FPS). Scene projects also offer separate controls for particles, post-processing, video texture scaling, and antialiasing. Saving a render setting that affects the active wallpaper reloads it.

These wallpapers receive mouse hover and clicks, support framing saved per project, and share mute and volume with the video library. A Web wallpaper can retain its hover state when the pointer leaves. Remote resources, shared Wallpaper Engine assets, and SceneScript are unavailable, so some projects may render incompletely.

### Effects and framing

<img src="./docs/codex.jpg" alt="Codex desktop with a custom background applied" width="1000" />

- **Full theme styling is off by default.** Wallpaper mode preserves native Codex colors, fonts, and layout, and omits custom theme CSS. Theme packages, images, videos, and every Wallpaper Engine type (Video, Web, and Scene) can enable full styling. Themes share one switch; each image, video, and wallpaper keeps its own and maintains its `theme.json` extension fields and `theme.css` through Edit style…. These are stored under `~/.codex-switch/` instead of beside the media file and expire when the file is moved or renamed.
- Panel transparency and background intensity are independent: panels range from opaque (0%) to transparent (100%), and backgrounds from hidden (0%) to their original intensity (100%). Sliders apply on release. Effects and full-styling preferences persist locally across backgrounds and restarts without modifying theme packages.
- Transparency-only changes update the existing renderer directly, without rereading artwork or rebuilding theme styles or the player. Changing full theme styling still reapplies the theme.
- The editor has only Details and `theme.css` tabs. Name, background, appearance, safe area, task mode, focus, and the ten palette colors (background, panel, accent, text, and so on; picked with a color picker, and cleared with × to derive the value from the wallpaper) are edited directly on the Details tab, while `theme.json` is maintained by the app. Reset discards unsaved edits and returns a theme package to its saved files, or an image, video, or wallpaper to the default colors and style sheet.
- Adjust framing supports Fill window / Show entire frame, zoom, horizontal and vertical positioning, and horizontal flip. Switching fit preserves all three slider values.
- Selecting a fit or releasing a slider saves automatically. **The applied background updates immediately; adjusting an inactive background only saves its settings and does not switch backgrounds.** Editing an inactive theme also only saves that theme’s files.
- Image/video adjustments follow only the file path and survive restarts or replacement at the same path. Reset framing removes that path’s record. Theme package adjustments are stored in the package’s `theme.json`.
- Videos are muted by default. Unmute to adjust volume independently (0–100%, default 100%); releasing the slider saves and applies it. Videos and Wallpaper Engine share mute and volume preferences across restarts. Sound may be blocked by Codex’s autoplay policy.
- Use “Mute all wallpapers” in the main window menu or the tray menu to turn off sound for all wallpapers at once.
- Framing, transparency, mute and volume edits reuse the current video player and playback position. Changing the video file or recovering failed playback reloads the player.
- Seek using the current video's progress slider or adjust speed from 0.1× to 3.0× in 0.1× steps. Progress refreshes once per second by default; Settings can lower the interval to 0.5 seconds. Playback position is not persisted.

The theme editor provides basic parameters, JSON/CSS editing, a folder shortcut, and autosave enabled by default. Text saves about one second after typing stops; choices save when changed, and sliders on release. Only the currently applied theme is reapplied after editing.

### Thumbnail cache

Themes, images, and videos cache previews on disk as needed. Images are reduced to fit 480 × 320; changing the card size does not regenerate them. Video previews use platform thumbnail providers and show a placeholder when no decoder is available. Wallpaper Engine reads project previews directly without a disk cache. GIF previews play automatically by default; change this to hover-only in Settings → Performance.

Rebuild thumbnails clears and regenerates the current library’s cache. Settings can open the cache folder, clear all thumbnail caches, or calculate disk usage. Cache operations preserve originals; cleared previews regenerate as you browse.

The top-right refresh button and Ctrl+R (⌘R on macOS) / F5 refresh the current panel: profiles on the configuration page, or resources in the active theme/media library.

## Settings and local data

Settings includes language, startup page, appearance (Follow system / Light / Dark), animations (Follow system / On / Off), launch at login, hide to tray, close behavior, application paths, and library folders. Appearance and animations both follow the system by default. Press Ctrl+S (⌘S on macOS) in Settings to save. Main window size is saved after resizing stops and restored next time; Settings can reset it. Separate windows share GPUI Kit title bars.

On first launch, Chinese system locales use Simplified Chinese; other locales use English. Later launches use the saved choice. Configuration and library state are stored locally:

| Data | Default location |
| --- | --- |
| Current Codex configuration | `~/.codex/config.toml` and `~/.codex/auth.json` |
| Backups and settings | `backups/` under the configuration directory, including `settings.json` and the configuration backups |
| Theme and media state | `theme-state.json`, `theme-view.json`, `media-library.json`, and `window-state.json` under `~/.codex-switch/`; each write keeps the previous valid document as a `.bak` copy that is restored automatically if a file is damaged |
| Media full styles | A `theme.css` per media path under `~/.codex-switch/media-styles/`; the matching `theme.json` extension fields live in `media-library.json` |
| Resource libraries (Windows and macOS) | `Themes/`, `ThemeImages/`, and `ThemeVideos/` under `~/.codex-switch/` |
| Windows thumbnail cache | `%LOCALAPPDATA%/codex-switch/Cache/thumbnails/` |
| macOS thumbnail cache | `~/Library/Caches/codex-switch/thumbnails/` |

`~` is your home directory. With `--codex-dir`, configuration backups and `settings.json` follow that directory, while theme and media state stay under `~/.codex-switch/`. State files that earlier releases kept under `backups/` move there automatically on first launch. Images, videos, and theme packages remain in their respective source folders.

## Compatibility and video performance

Themes use a local CDP debugging connection. Windows detects existing ports owned by Codex, including Dynamic Skin’s default port. If disconnected, open or reopen Codex through this tool. Multiple theme managers controlling the same session can overwrite each other.

The default `DirectFile` mode lets Codex create a Blob URL from the original file and play it on a loop. It does not need a full-file transfer before playback, and Codex Switch imposes no file size threshold. Adjusting an unchanged video can reuse the existing source.

- H.264 MP4 and VP9 WebM are recommended. Other codecs depend on Codex.
- If Codex blocks autoplay with sound, the video starts muted. Click or press a key inside Codex to let it retry at the saved volume without losing playback position. Web and Scene audio comes from the background renderer.
- Developers can change `VIDEO_PLAYBACK` to `ChunkedCdp` to send 1 MiB chunks over CDP before playback. Only this mode asks for confirmation when switching to a video above 512 MiB. You can still continue.
- Cancel apply interrupts transfer or playback waits and restores the previous theme selection. It keeps the video and saved adjustments.
- The transport does not write a complete temporary video copy or put originals in the thumbnail cache. Chromium manages Blob storage, so memory-only storage is not guaranteed.

## Development and packaging

The project uses Rust. The commands below use nightly, as does the release workflow. Windows requires an MSVC build environment, and macOS requires the Xcode Command Line Tools.

```sh
cargo +nightly run
cargo +nightly clippy --bin codex-switch --tests -- -D warnings
cargo +nightly test --bin codex-switch
cargo +nightly build --release
```

Use an isolated configuration directory for development:

```sh
cargo +nightly run -- --codex-dir "test configuration directory"
```

Package with cargo-bundle:

```sh
cargo install cargo-bundle --version 0.12.0 --locked
# Windows
cargo +nightly bundle --release --format wxsmsi
# macOS
cargo +nightly bundle --release
open "target/release/bundle/osx/Codex Switch.app"
```

`cargo build --release` only creates an executable. Use the packaging command to produce a macOS `.app` bundle.

### Publish a release

Commit the changes you want to release, make sure the current branch has a clean working tree, then pass the new version to the Node.js script:

```sh
node tools/release.mjs 1.0.0
```

The script updates `Cargo.toml` and `Cargo.lock`, commits the version bump, creates the `v1.0.0` tag, and prints the push command for you to run. Pushing the tag triggers GitHub Actions. Once both the Windows x64 MSI and universal macOS DMG (Apple Silicon and Intel) are built, the workflow creates a Release with generated notes and both installers. The macOS package is not notarized.

To rebuild a failed release under the same version, commit the fix, make sure the working tree is clean, and run:

```sh
node tools/release.mjs --retag 1.0.0
```

The script verifies that both version files contain `1.0.0`, deletes the local `v1.0.0` tag if it exists, and recreates it at the current commit. It does not change version files or create a commit. Delete the old remote tag by hand if it exists, then run the printed push command.

## Credits and maintenance

Theme support originated from [Codex Dream Skin](https://github.com/Fei-Away/Codex-Dream-Skin) and integrates the shared renderer, newer Codex compatibility, and wallpaper mode from [Codex Dynamic Skin](https://github.com/CCDawn/Codex-Dynamic-Skin).

- [DreamSkin gallery](https://dreamskin.cc/gallery)
- [Renderer migration and maintenance notes](./docs/theme-renderer-migration.md) (Chinese)
- [WebWallGL, Mediabunny, and we-scene licenses and source](./assets/webwallgl/README.md) (also available under `assets/webwallgl` in the Windows installation folder)
- [License](./LICENSE)
