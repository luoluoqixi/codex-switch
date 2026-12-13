# WebWallGL

Windows WebView2 and macOS WKWebView load these two offline ES modules.
The Rust player stages them with .js extensions for JavaScript MIME handling.
No npm install or bundling step is required.

| Component in the browser bundle | License | Corresponding source |
| --- | --- | --- |
| WebWallGL 3.2.0 | [MIT](./LICENSE) | [Published source](https://github.com/oneincase/webwallgl/tree/d30a6d1bd230a93258fbdc279e05b88b714e58d4), [npm release](https://www.npmjs.com/package/webwallgl/v/3.2.0) |
| Mediabunny 1.56.0 | [MPL-2.0](./LICENSE-Mediabunny.txt) | [Published source](https://github.com/Vanilagy/mediabunny/tree/533c857a313b15f98af24ad916eeda27204c38ce), [source archive](https://github.com/Vanilagy/mediabunny/archive/533c857a313b15f98af24ad916eeda27204c38ce.tar.gz) |
| we-scene (vendored by WebWallGL) | [MIT](./LICENSE-we-scene.txt) | [Source shipped in WebWallGL 3.2.0](https://github.com/oneincase/webwallgl/tree/d30a6d1bd230a93258fbdc279e05b88b714e58d4/renderer/vendor/we-scene) |

Upstream npm files (SHA-256 before local changes):

- webwallgl@3.2.0: webwallgl.mjs (2099b1d5b43bbd63d484b964e10ed1b9dd3ae24458ad9448294dd7c38428a589)
- mediabunny@1.56.0: dist/bundles/mediabunny.mjs (9377f507596dd6e30dbdceb1517f28c8b77ba97c47405f07bb073fe1d9faa0ca)

Mediabunny is unmodified. When updating WebWallGL, preserve the relative
Mediabunny import, start recovery only on requested playback, and let Scene
manage texture visibility and pause/resume. Check a scene with mutually exclusive
video layers at startup, after pause/resume, across a loop and after a layer switch.
