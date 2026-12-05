# DreamSkin renderer attribution

The shared renderer, stylesheet, selector contract, and development helpers
are adapted from CCDawn/Codex-Dynamic-Skin v1.9.2 (the local snapshot's
windows/VERSION), a fork of Fei-Away/Codex-Dream-Skin. Codex Switch previously
embedded the original project's v1.5.21 Windows output on both platforms.

- Original: https://github.com/Fei-Away/Codex-Dream-Skin
- Fork: https://github.com/CCDawn/Codex-Dynamic-Skin
- Copyright (c) 2026 Codex Dream Skin Studio contributors. MIT license: LICENSE.

## Sources and generated assets

Edit source/renderer-inject.js, source/dream-skin.css, source/selectors.json,
and source/probe.js. Run node tools/dreamskin/sync.mjs from the repository
root afterward; do not edit generated platform copies.

The generator embeds one selector contract in the renderer and readiness
probe, expands CSS selector tokens, and computes the CSS predicate manifest.
Windows-specific home, shell, and reduced-motion adaptations are compiled
into the files in this directory. macos/ contains the macOS output. Rust
selects the appropriate pair at compile time. The shared probe.js is generated
from the same contract.

Run node tools/dreamskin/sync.mjs --check and node tools/dreamskin/test.mjs
to check generated files and exercise both platform renderers. Node is a
development dependency only; the installed app still loads and applies
themes with Rust.

## Codex Switch integration

Local adaptations default full styling off and store one shared set of effects
preferences across theme switches and app restarts. The selected theme's old
explicit preferences migrate to the shared settings; author mode defaults do
not override the user's choice. Wallpaper intensity and panel transparency
are independent, including for static images. New image imports remain wallpaper-only.
Wallpaper-only omits author CSS and clears stacked opaque surfaces while
retaining native colors, typography, and geometry. Native macOS backing paint
is also cleared. Explicit Off stops the renderer's recovery heartbeat as well
as removing styles. The remote compatibility override is compiled as an empty
map; no remote profile is fetched.

Only renderer assets and their development helpers/tests are vendored. Codex
Switch retains its own Rust theme loading, ZIP extraction, preferences, and
CDP transport. The fork's manager, launcher, Node runtime, gallery, updater,
artwork, video serving, and Wallpaper Engine infrastructure are not included.
Local video files use Codex Switch's Rust CDP chunk transport and a page-owned
Blob, with decode preflight, muted looping, and Blob reuse for effect/framing
changes. File URLs never require upstream scene-stream CSP bypass or reload.
The small localFile/fileUrl renderer bridge is maintained in source/ and
generated for both platforms. Video browsing previews use the app's separate
per-library thumbnail cache and platform thumbnail provider.

See ../../docs/theme-renderer-migration.md for the comparison, integration
choices, and validation limits.
