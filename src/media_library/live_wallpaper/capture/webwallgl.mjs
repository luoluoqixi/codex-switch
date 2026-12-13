function sceneDisplayAt(project, hour) {
  // This workshop scene normally selects its video layer in SceneScript.
  if (String(project.workshopid) !== '3326873240') return undefined;
  const props = project.general?.properties;
  if (props?.timevarying?.value !== true) return undefined;
  const defaults = [5, 9, 16, 19];
  const [morning, day, dusk, night] = ['morningtime', 'daytime', 'dusktime', 'nighttime'].map((key, i) => {
    const raw = props[key]?.value;
    const value = raw === '' || raw == null ? NaN : Number(raw);
    return Number.isInteger(value) && value >= 0 && value <= 23 ? value : defaults[i];
  });
  if (hour > morning && hour <= day) return '0';
  if (hour > day && hour <= dusk) return '1';
  if (hour > dusk && hour <= night) return '2';
  return '3';
}

(async () => {
  const macos = location.protocol === 'codex-wallpaper:';
  const origin = macos ? 'codex-wallpaper://project' : 'https://wallpaper.test';
  const { httpSource, mount } = await import('./webwallgl.js');
  globalThis.wallpaperStartResult = { stage: 'Reading project metadata' };
  const params = new URLSearchParams(location.search);
  const preview = params.has('preview');
  const fps = Number(params.get('fps')) || 30;
  const kind = params.get('kind');
  const entry = new URL(params.get('entry'));
  if (entry.origin !== origin || !['web', 'scene'].includes(kind)) {
    throw new Error('Invalid local wallpaper entry');
  }

  const project = { ...await httpSource(origin).project(AbortSignal.timeout?.(5000)), type: kind };
  let display = macos && kind === 'scene' ? sceneDisplayAt(project, new Date().getHours()) : undefined;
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
    fps,
    renderDpr: preview ? window.devicePixelRatio || 1 : 1,
    autoQuality: preview ? false : undefined,
    videoTexScale: Number(params.get('videoScale')) || 0,
    quality: {
      antiAliasing: params.get('aa') ?? undefined,
      particles: params.get('particles') ?? undefined,
      postProcessing: params.get('post') ?? undefined,
    },
    mountTimeoutMs: 20000,
    // SceneScript is not a security boundary in WebWallGL.
    scripts: false,
    webSandbox: 'strict',
    localAssets: 'off',
    audio: null,
    media: null,
    volume: macos && !preview ? 0 : 1,
    properties: display === undefined ? undefined : { display },
  });
  globalThis.wallpaperPlayer = player;
  let displayTimer;
  if (display !== undefined) {
    displayTimer = setInterval(() => {
      const next = sceneDisplayAt(project, new Date().getHours());
      if (next === display || player.paused) return;
      display = next;
      player.setProperties({ display });
    }, 30000);
  }
  if (macos || preview) {
    const sendToWeb = (op, v) => {
      if (kind === 'web') document.querySelector('#wallpaper iframe')?.contentWindow?.postMessage(
        { __we: 1, op, v }, '*');
    };
    globalThis.wallpaperPlayback = (paused, volume) => {
      if (paused) {
        player.pointerLeave();
        player.pause();
        sendToWeb('setPaused', true);
      } else {
        // Restore volume before resume can reclaim a muted Scene's unloaded tracks.
        player.setVolume(volume);
        // WebWallGL's direct volume setter cannot reach a strict iframe.
        sendToWeb('setVolume', volume);
        if (player.paused) {
          player.resume();
          sendToWeb('setPaused', false);
        }
      }
    };
    globalThis.wallpaperInput = events => {
      for (const { type, x, y, buttons } of events) {
        if (type === 'reset' || x < 0 || y < 0) player.pointerLeave();
        else if (Number.isFinite(x) && Number.isFinite(y)) player.pushPointer(x, y, buttons, 0);
      }
    };
  }
  addEventListener('pagehide', () => {
    clearInterval(displayTimer);
    player.destroy();
  }, { once: true });
  globalThis.wallpaperStartResult = { ready: true };
})().catch(error => {
  globalThis.wallpaperStartResult = { error: String(error?.message ?? error).slice(0, 600) };
});
