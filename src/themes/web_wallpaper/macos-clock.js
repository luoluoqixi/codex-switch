(() => {
  // A detached WKWebView suspends its native animation frame callbacks.
  const tickMessage = 'codex-wallpaper-native-frame';
  let nextId = 0;
  let callbacks = new Map();
  let current = callbacks;

  window.requestAnimationFrame = callback => {
    if (typeof callback !== 'function') throw new TypeError('Expected a frame callback');
    const id = ++nextId;
    callbacks.set(id, callback);
    return id;
  };
  window.cancelAnimationFrame = id => {
    callbacks.delete(id);
    current.delete(id);
  };

  const frame = () => {
    const now = performance.now();
    current = callbacks;
    callbacks = new Map();
    for (const callback of current.values()) {
      try { callback(now); }
      catch (error) { console.error(error); }
    }
    current.clear();
    for (let i = 0; i < frames.length; i++) frames[i].postMessage(tickMessage, '*');
  };

  if (window === window.top) {
    window.__codexWallpaperFrame = frame;
  } else {
    window.addEventListener('message', event => {
      if (event.source === window.parent && event.data === tickMessage) frame();
    });
  }
})();
