# WebWallGL

Vendored standalone browser build from the `webwallgl@3.1.1` npm release, with its
upstream MIT license. Source: https://github.com/oneincase/webwallgl.
The embedded asset is used offline by the Windows WebView2 and macOS WKWebView players.

| Component in the browser bundle | License | Corresponding source |
| --- | --- | --- |
| WebWallGL 3.1.1 | [MIT](./LICENSE) | [Published source](https://github.com/oneincase/webwallgl/tree/fe44b66c3231c626c029d22ae180cb5345bc2772), [npm release](https://www.npmjs.com/package/webwallgl/v/3.1.1) |
| Mediabunny 1.56.0 | [MPL-2.0](./LICENSE-Mediabunny.txt) | [Published source](https://github.com/Vanilagy/mediabunny/tree/533c857a313b15f98af24ad916eeda27204c38ce), [source archive](https://github.com/Vanilagy/mediabunny/archive/533c857a313b15f98af24ad916eeda27204c38ce.tar.gz) |
| we-scene (vendored by WebWallGL) | [MIT](./LICENSE-we-scene.txt) | [Source shipped in WebWallGL 3.1.1](https://github.com/oneincase/webwallgl/tree/fe44b66c3231c626c029d22ae180cb5345bc2772/renderer/vendor/we-scene) |

The standalone browser build inlines Mediabunny. Obtain its Source Code Form
using the source link above. Codex Switch does not modify the distributed JS.

SHA-256 (webwallgl.global.min.js):

    469e79fb50ba2991ce1e26af967ccffb797c8937fa927fce148e9340dae85d43
