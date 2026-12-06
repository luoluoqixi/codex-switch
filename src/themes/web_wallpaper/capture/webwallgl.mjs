(async () => {
  const origin = 'https://wallpaper.test';
  const { httpSource, mount } = globalThis.WebWallGL;
  globalThis.wallpaperStartResult = { stage: 'Reading project metadata' };
  const params = new URLSearchParams(location.search);
  const kind = params.get('kind');
  const entry = new URL(params.get('entry'));
  if (entry.origin !== origin || !['web', 'scene'].includes(kind)) {
    throw new Error('Invalid local wallpaper entry');
  }

  const project = { ...await httpSource(origin).project(AbortSignal.timeout(5000)), type: kind };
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
    volume: 1,
  });
  globalThis.wallpaperPlayer = player;
  addEventListener('pagehide', () => player.destroy(), { once: true });
  globalThis.wallpaperStartResult = { ready: true };
})().catch(error => {
  globalThis.wallpaperStartResult = { error: String(error?.message ?? error).slice(0, 600) };
});
