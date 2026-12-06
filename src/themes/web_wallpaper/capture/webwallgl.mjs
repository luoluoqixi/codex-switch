(async () => {
  const macos = location.protocol === 'codex-wallpaper:';
  const origin = macos ? 'codex-wallpaper://project' : 'https://wallpaper.test';
  const { httpSource, mount } = globalThis.WebWallGL;
  globalThis.wallpaperStartResult = { stage: 'Reading project metadata' };
  const params = new URLSearchParams(location.search);
  const kind = params.get('kind');
  const entry = new URL(params.get('entry'));
  if (entry.origin !== origin || !['web', 'scene'].includes(kind)) {
    throw new Error('Invalid local wallpaper entry');
  }

  const project = { ...await httpSource(origin).project(AbortSignal.timeout?.(5000)), type: kind };
  const source = kind === 'scene'
    ? {
        key: origin,
        project: async () => project,
        async scenePkg(signal) {
          const response = await fetch(entry, { signal });
          if (!response.ok) throw new Error('Could not read the local Scene package');
          return response.arrayBuffer();
        },
      }
    : { key: origin, project: async () => project, webEntry: async () => ({ url: entry.href }) };

  globalThis.wallpaperStartResult = { stage: 'Mounting ' + kind + ' project' };
  const player = await mount(document.getElementById('wallpaper'), {
    source,
    fps: 30,
    renderDpr: 1,
    mountTimeoutMs: 20000,
    // SceneScript is not a security boundary in WebWallGL.
    scripts: false,
    webSandbox: 'strict',
    localAssets: 'off',
    audio: null,
    media: null,
    volume: macos ? 0 : 1,
  });
  globalThis.wallpaperPlayer = player;
  if (macos) {
    globalThis.wallpaperVolume = volume => {
      player.setVolume(volume);
      // WebWallGL's direct volume setter cannot reach a strict iframe.
      document.querySelector('#wallpaper iframe')?.contentWindow?.postMessage(
        { __we: 1, op: 'setVolume', v: volume }, '*');
    };
    globalThis.wallpaperInput = events => {
      for (const { type, x, y, buttons } of events) {
        if (type === 'reset' || x < 0 || y < 0) player.pointerLeave();
        else if (Number.isFinite(x) && Number.isFinite(y)) player.pushPointer(x, y, buttons, 0);
      }
    };
  }
  addEventListener('pagehide', () => player.destroy(), { once: true });
  globalThis.wallpaperStartResult = { ready: true };
})().catch(error => {
  globalThis.wallpaperStartResult = { error: String(error?.message ?? error).slice(0, 600) };
});
