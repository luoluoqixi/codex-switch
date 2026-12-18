# Codex Switch

[简体中文](./README.md)

A local configuration, Chinese localization, and background manager for Codex and Antigravity, built with Rust and GPUI Kit for Windows and macOS. Back up and switch Codex accounts, providers, and models; share theme packs, images, videos, and Wallpaper Engine wallpapers (Video, Web, and Scene) between both desktop apps; and enable a dynamically translated Chinese interface in Antigravity.

<img src="./docs/profiles-en.jpg" alt="Profiles with three isolated demo configurations" width="1000" />

## Download and get started

Get an installer from [GitHub Releases](https://github.com/luoluoqixi/codex-switch/releases/latest):

| Platform | Installer |
| --- | --- |
| Windows x64 | [MSI](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-windows.msi) |
| macOS (Apple Silicon and Intel) | [DMG](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-macos.dmg) |

### First launch on macOS (“damaged” or unidentified developer warning)

The current release workflow does not use Apple Developer ID signing or Apple notarization. macOS may block a downloaded app on first launch. If you see “Codex Switch.app is damaged and can’t be opened. You should move it to the Trash.” or a similar warning, follow the steps below. The warning alone does not establish whether the files are actually damaged.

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

1. Use the left sidebar to switch between Codex and Antigravity. For Codex, create a named backup of your current `config.toml` and `auth.json` in Profiles.
2. Select another profile and switch, or double-click it. After confirmation, your current files are backed up before switching.
3. Open Themes, choose a library, and double-click a background or use its Apply button. Themes require a local debugging connection to the app; open or reopen Codex or Antigravity through this tool if disconnected.
4. For Antigravity, enable the Chinese interface on the Interface language page, and choose shared themes, images, videos, or Wallpaper Engine wallpapers on the Themes page. See [Antigravity](#antigravity) below.

The default configuration directory is `.codex` in your home directory. To manage another location, launch with `codex-switch --codex-dir "configuration directory"`.

## Profile management

- **Named backups:** View providers, models, and current status; sort by name or backup time. Context menus, batch deletion, and folder shortcuts are available.
- **Version history:** View, restore, or delete individual versions. The latest 10 are kept by default; change the limit in Settings.
- **Configuration editor:** The Visual tab opens first. Edit default and review models, reasoning effort, web search, feature flags, providers and headers. Edit advanced fields in `config.toml`. Both tabs share a draft. Save or press Ctrl+S (⌘S on macOS) to write the current file. Save `auth.json` separately.
- **Fetch models** uses the draft URL, token and headers only when clicked. Codex uses a same-origin `model_catalog_url` or appends `/models` to `base_url`. Antigravity uses `/v1beta/models` or `/v1/models` according to the protocol. Use HTTPS for remote servers. HTTP is supported for loopback addresses. Manual model entry remains available.
- **Protect your keys.** Configurations and backups can contain plaintext tokens. Keep them private and out of version control.
- **App controls:** View ChatGPT status, open, close, restart, or reveal the installation folder. Closing and restarting require confirmation.
- **Tray menu:** Show the main window, mute all wallpapers, open Settings, and access separate `Codex` and `Antigravity` submenus. The `Codex` submenu controls ChatGPT, switches profiles, opens the configuration directory, and switches themes, images, videos, and Wallpaper Engine wallpapers.

## Antigravity

<img src="./docs/antigravity.png" alt="Antigravity interface preview" width="1000" />

Click the Antigravity icon in the left sidebar to open its page. The header shows its running status and debugging port, with controls to open, close, restart with debugging enabled, or reveal the installation folder. Closing and restarting require confirmation. Restarting can automatically detect the local proxy when enabled in Settings, and preserves the original user data directory, sign-in, and workspaces.

- **Profiles** supports named backups, history, restore and tray switching. Each switch backs up the current file and replaces the entire `~/.gemini/config/config.json`, including plugins and permissions. Google sign-in credentials stay separate. Restart Antigravity manually after saving or switching.
- **Visual editing** lets you enable the gateway, enter its URL, API key, protocol (`genai` by default or `openai`) and headers, fetch or add models, and select a default. Disabling the gateway keeps the settings. Administrator policies or existing `AGY_LLM_GATEWAY_*` environment variables may override the file.
- **Interface language:** Bundles [Antigravity-Hans](https://github.com/yuexps/Antigravity-Hans) for dynamic Chinese translation. Already translated instances are detected at startup. The switch takes effect immediately, and turning it off restores English in each window. You can keep option names in English, customize translations (`original = translation` overrides a translation; `original` alone forces English), and restore the original English text with one click. Antigravity's built-in floating translation control is hidden; manage translation here.
- **Themes:** Shares Codex's libraries, source management, sorting, and thumbnail cache, including Wallpaper Engine Video, Web, and Scene projects. Layout and keyboard controls match Codex: arrow keys to navigate, Enter to apply, Delete to delete, Space to toggle selection, Ctrl/Command+A to select all, and F2 to edit or adjust framing. Antigravity saves its active background and effects separately, with panel transparency, background intensity, blur, input transparency, and playback controls (previous/next, pause, seeking, speed, and volume).
- **Synchronization:** Importing or deleting images, videos, or themes in either app's page immediately refreshes the other page's lists and tray menu.
- **Tray menu:** The `Antigravity` submenu can restart or close the app, toggle the Chinese interface, and switch themes, images, videos, and Wallpaper Engine wallpapers, including turning themes off.
- Web and Scene animated wallpapers work on both Windows and macOS using the same rendering approach as Codex.

<img src="./docs/antigravity-language-en.jpg" alt="Antigravity interface language page" width="1000" />

<img src="./docs/antigravity-themes-en.jpg" alt="Antigravity theme page sharing the Codex media libraries" width="1000" />

<details>
<summary>View Antigravity's Wallpaper Engine library</summary>

<img src="./docs/antigravity-wallpaper-engine-en.jpg" alt="Antigravity Wallpaper Engine library" width="1000" />

</details>

## Themes and media libraries

The theme page contains four libraries:

| Library | Sources and support | Available actions |
| --- | --- | --- |
| Themes | DreamSkin packages imported from ZIPs or background images, or placed in the theme folder manually | Apply, edit themes (details, colors, CSS), open folder, batch delete |
| Images | Static PNG, JPEG, WebP, and BMP images | Apply, adjust framing, edit style, open folder, batch delete source files |
| Videos | MP4, WebM, MKV, MOV, M4V, AVI; playback depends on Codex codecs | Apply, adjust framing, edit style, mute, open folder, batch delete source files |
| Wallpaper Engine | Existing Steam Workshop projects and Wallpaper Machine libraries on macOS; supports Video, Web, and Scene on Windows and macOS | Filter by type, apply, adjust framing, edit style, open folder; no deletion or multi-select |

<img src="./docs/themes-en.jpg" alt="Theme library grid and background effect controls" width="1000" />

<details>
<summary>View the Wallpaper Engine library</summary>

<img src="./docs/wallpaper-engine-en.jpg" alt="Wallpaper Engine grid and type filter" width="1000" />

</details>

### Browse, sort, and delete

- Drop a theme ZIP or background image into Themes to import it, or drop images or videos into their respective library. You can also choose files with the toolbar's Import… button. Files are copied to the library's default folder without overwriting existing files. Images and Videos can be filtered by source folder. Download themes in the Themes library opens the [DreamSkin gallery](https://dreamskin.cc/gallery).
- All four libraries share list/grid views and a size slider. Grid is the default. The view, independent list/grid sizes, and sort order persist across restarts. Hover over the question mark beside the library title for drag-and-drop import tips.
- Sort by name A–Z/Z–A, modified newest/oldest first, or created newest/oldest first. Theme modification time comes from `theme.json`, Wallpaper Engine from `project.json`; creation time comes from the theme/project folder. Ordinary media uses file timestamps. Unavailable timestamps appear last.
- Locate current background switches to the applied background's library, selects it, and scrolls it into view. Turn off theme restores the default appearance. The library subtab also follows the background at startup.
- In Themes, Images, and Videos, click the Select icon to the left of the size slider to enter multi-select mode. It becomes a checkmark (Done), and a Select all / Deselect all toggle appears. Batch deletion and single-item deletion from the context menu are available. With the list focused, Ctrl/Command+A selects all, Space toggles a checkbox, Delete requests deletion, Enter applies, and F2 edits or adjusts framing.
- The context-menu action is labeled Apply consistently in all four libraries.
- **Deleting images or videos permanently deletes the source files after confirmation.** If an affected file is in use, its background is turned off first. Removing a source folder only stops scanning it. Wallpaper Engine resources remain externally managed and have no deletion action here.
- Video cards in Videos and Wallpaper Engine show the original resolution and file size in hover details, list rows, and tooltips. Sizes are labeled MB and calculated using 1024² bytes; unavailable metadata is omitted.

### Manage sources

Themes, Images, and Videos default to `Themes`, `ThemeImages`, and `ThemeVideos` under `~/.codex-switch/`. Change their default locations in Settings; Images and Videos also offer Manage sources to add, remove, change, and open additional source folders. The default source can be changed but not removed. Scans include subfolders and deduplicate overlapping sources.

Windows also scans the same folder names beside the executable as read-only sources. macOS retains read-only access to the legacy folders under `~/Library/Application Support/Codex Switch/`, but does not automatically scan beside the executable. Existing files do not need to be moved. Changes to an active theme that cannot be written can be applied temporarily until switching themes or exiting.

Wallpaper Engine projects are discovered through Steam installations and `libraryfolders.vdf`. macOS also reads `~/Library/Application Support/WallpaperMachine/Library` automatically. You can set a default theme library folder or add sources. Discovery supports video, web, scene, and project folders with nonnumeric names.

On macOS, “Open Wallpaper Engine” discovers and launches Wallpaper Machine. If it is not installed, an in-app dialog provides a download link. The optional Wallpaper Engine application path overrides automatic app discovery only for this launch button, independently of the theme library folder.

Video, Scene, and Web playback controls sit on the right of the bottom action bar: previous/next wallpaper, pause/resume, and volume (hover for 0.1 seconds to open the volume popup; click to mute). Videos also provide a speed button and progress bar. The speed button shows Speed at the default rate or the current rate, such as 1.2×; the popup includes a reset to 1.0×. Manual pauses preserve the current frame and remain paused when switching windows. Scene and Web wallpapers have no fixed duration, so they do not show a seek bar.

Background playback is enabled by default, including video audio when a full-screen Codex window is on another desktop. In Settings → Performance, turn on “Pause wallpapers in the background” to reduce background work: playback pauses while the window is hidden and resumes when visible. This never overrides a manual pause.

### Wallpaper Engine Web and Scene

On Windows and macOS, apply Web and Scene projects directly from the library. The bundled WebWallGL player runs in WebView2 on Windows and WKWebView on macOS. Web wallpapers use a sandboxed iframe; Scene wallpapers read a local `.pkg` file. Both send rendered frames to Codex without opening a visible window or changing its CSP. If WebView2 cannot start on Windows, the error dialog links to [Microsoft's official download and update page](https://developer.microsoft.com/microsoft-edge/webview2/#download). Other background modes do not require WebView2.

In Settings → Performance, choose a 540p, 720p, 1080p, or 4K quality preset and set the frame rate limit to 15, 20, 24, 30, 45, or 60 FPS. The default is Balanced (720p at 30 FPS). Scene projects also offer separate controls for particles, post-processing, video texture scaling, and antialiasing. Saving a render setting that affects the active wallpaper reloads it.

These wallpapers receive mouse hover and clicks, support framing saved per project, and share mute and volume with the video library. A Web wallpaper can retain its hover state when the pointer leaves. Remote resources, shared Wallpaper Engine assets, and SceneScript are unavailable, so some projects may render incompletely.

### Effects and framing

<img src="./docs/codex.jpg" alt="Codex desktop with a custom background applied" width="1000" />

- **Full theme styling is off by default.** Wallpaper mode preserves native Codex colors, fonts, and layout, and omits custom theme CSS. Theme packages, images, videos, and every Wallpaper Engine type (Video, Web, and Scene) can enable full styling. Themes share one switch; each image, video, and wallpaper keeps its own and maintains its `theme.json` extension fields and `theme.css` through Edit style…. These are stored under `~/.codex-switch/` instead of beside the media file and expire when the file is moved or renamed.
- Compact buttons show the current panel transparency, background intensity, blur, and input transparency values (such as Panel 100%). Click to open a slider; input transparency includes default and scrolled-up states. Scroll over a button to fine-tune values (±5% for panels and backgrounds, ±1px for blur); changes apply about 0.5 seconds after scrolling stops. Panels range from opaque (0%) to transparent (100%), and backgrounds from hidden (0%) to their original intensity (100%). Sliders apply on release. Effects and full-styling preferences persist locally across backgrounds and restarts without modifying theme packages.
- Transparency-only changes update the existing renderer directly, without rereading artwork or rebuilding theme styles or the player. Changing full theme styling still reapplies the theme.
- The editor has only Details and `theme.css` tabs. Name, background, appearance, safe area, task mode, focus, and the ten palette colors (background, panel, accent, text, and so on; picked with a color picker, and cleared with × to derive the value from the wallpaper) are edited directly on the Details tab, while `theme.json` is maintained by the app. Reset discards unsaved edits and returns a theme package to its saved files, or an image, video, or wallpaper to the default colors and style sheet.
- Adjust framing supports Fill window / Show entire frame, zoom, horizontal and vertical positioning, and horizontal flip. Switching fit preserves all three slider values.
- Selecting a fit or releasing a slider saves automatically. **The applied background updates immediately; adjusting an inactive background only saves its settings and does not switch backgrounds.** Editing an inactive theme also only saves that theme’s files.
- Image/video adjustments follow only the file path and survive restarts or replacement at the same path. Reset framing removes that path’s record. Theme package adjustments are stored in the package’s `theme.json`.
- Videos are muted by default. Unmute to adjust volume independently (0–100%, default 100%); releasing the slider saves and applies it. Videos and Wallpaper Engine share mute and volume preferences across restarts. Sound may be blocked by Codex’s autoplay policy.
- Hover over the speaker icon at the bottom left of the main window to adjust global volume, or click it to toggle mute. A shortcut at the top right controls the same global mute setting. Global volume multiplies each wallpaper's own volume. The tray menu also offers Mute all wallpapers to turn off sound for all wallpapers at once.
- Framing, transparency, mute and volume edits reuse the current video player and playback position. Changing the video file or recovering failed playback reloads the player.
- Seek using the current video's progress slider or adjust speed from 0.1× to 3.0× in 0.1× steps. Progress refreshes once per second by default; Settings can lower the interval to 0.5 seconds. Playback position is not persisted.

The theme editor provides basic parameters, JSON/CSS editing, a folder shortcut, and autosave enabled by default. Text saves about one second after typing stops; choices save when changed, and sliders on release. Only the currently applied theme is reapplied after editing.

### Thumbnail cache

Themes, images, and videos cache previews on disk as needed. Images are reduced to fit 480 × 320; changing the card size does not regenerate them. Video previews use platform thumbnail providers and show a placeholder when no decoder is available. Wallpaper Engine reads project previews directly without a disk cache. GIF previews play automatically by default; change this to hover-only in Settings → Performance.

In Settings → Cache, open the cache folder, clear all thumbnail caches, calculate disk usage, or rebuild all thumbnails. Cache operations preserve originals; cleared previews regenerate as you browse.

The top-right refresh button and Ctrl+R (⌘R on macOS) / F5 refresh the current panel: profiles on the configuration page, or resources in the active theme/media library. Antigravity's refresh button refreshes its current tab.

## Settings and local data

Settings includes Chinese/English language, appearance (Follow system / Light / Dark), startup page, each app's default tab, animations (Follow system / On / Off), launch at login, hide to tray, close behavior, application paths (including Antigravity), local proxy, and library folders. The startup page can be Codex or Antigravity; right-click its sidebar icon to set it quickly. Default tabs (Profiles / Themes for Codex; Profiles / Interface language / Themes for Antigravity) determine the tab shown when first entering that page after launch, and can be set by right-clicking the tab. Returning to a page during the same session preserves its last active tab. Appearance and animations follow the system by default. Press Ctrl+S (⌘S on macOS) in Settings to save. Main window size is saved after resizing stops and restored next time; Settings can reset it. Separate windows share GPUI Kit title bars.

On first launch, Chinese system locales use Simplified Chinese; other locales use English. Later launches use the saved choice. Configuration and library state are stored locally:

| Data | Default location |
| --- | --- |
| Current Codex configuration | `~/.codex/config.toml` and `~/.codex/auth.json` |
| Backups and settings | `backups/` under the configuration directory, including `settings.json` and the configuration backups |
| Theme and media state | `theme-state.json`, `theme-view.json`, `media-library.json`, and `window-state.json` under `~/.codex-switch/`; each write keeps the previous valid document as a `.bak` copy that is restored automatically if a file is damaged |
| Antigravity configuration and backups | `~/.gemini/config/config.json` and `~/.gemini/config/backups/` |
| Antigravity state | `antigravity-theme-state.json`, `antigravity-theme-view.json`, and `antigravity-custom-translations.txt` under `~/.codex-switch/` |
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
node tools/release.mjs 1.1.0
```

The script updates `Cargo.toml` and `Cargo.lock`, commits the version bump, creates the `v1.1.0` tag, and prints the push command for you to run. Pushing the tag triggers GitHub Actions. Once both the Windows x64 MSI and universal macOS DMG (Apple Silicon and Intel) are built, the workflow creates a Release with generated notes and both installers. The macOS package is not notarized.

To rebuild a failed release under the same version, commit the fix, make sure the working tree is clean, and run:

```sh
node tools/release.mjs --retag 1.1.0
```

The script verifies that both version files contain `1.1.0`, deletes the local `v1.1.0` tag if it exists, and recreates it at the current commit. It does not change version files or create a commit. Delete the old remote tag by hand if it exists, then run the printed push command.

## Credits and maintenance

Theme support originated from [Codex Dream Skin](https://github.com/Fei-Away/Codex-Dream-Skin) and integrates the shared renderer, newer Codex compatibility, and wallpaper mode from [Codex Dynamic Skin](https://github.com/CCDawn/Codex-Dynamic-Skin). Antigravity's Chinese localization comes from [Antigravity-Hans](https://github.com/yuexps/Antigravity-Hans).

- [DreamSkin gallery](https://dreamskin.cc/gallery)
- [Renderer migration and maintenance notes](./docs/theme-renderer-migration.md) (Chinese)
- [WebWallGL, Mediabunny, and we-scene licenses and source](./assets/webwallgl/README.md) (also available under `assets/webwallgl` in the Windows installation folder)
- [License](./LICENSE)
