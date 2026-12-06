(() => {
  // Advance wallpaper animation on the same ticks as native frame capture.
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

    // WebWallGL controls HTML media elements; Web Audio graphs need an output gain too.
    const Context = window.AudioContext ?? window.webkitAudioContext;
    if (!Context || !window.AudioNode || !window.AudioDestinationNode) return;
    const { connect, disconnect } = AudioNode.prototype;
    const outputs = new WeakMap();
    const gains = new Set();
    let volume = 0;

    AudioNode.prototype.connect = function (destination, ...ports) {
      if (!(destination instanceof AudioDestinationNode) || !(this.context instanceof Context)
          || destination !== this.context.destination) return connect.call(this, destination, ...ports);
      let gain = outputs.get(destination);
      if (!gain) {
        gain = this.context.createGain();
        gain.gain.value = volume;
        connect.call(gain, destination);
        outputs.set(destination, gain);
        gains.add(new WeakRef(gain));
      }
      connect.call(this, gain, ...ports);
      return destination;
    };
    AudioNode.prototype.disconnect = function (...args) {
      const gain = outputs.get(args[0]);
      if (gain) args[0] = gain;
      return disconnect.apply(this, args);
    };

    window.addEventListener('message', event => {
      const message = event.data;
      if (event.source !== window.parent || message?.__we !== 1 || message.op !== 'setVolume'
          || !Number.isFinite(message.v)) return;
      volume = Math.max(0, Math.min(1, message.v));
      for (const reference of gains) {
        const gain = reference.deref();
        if (gain) gain.gain.value = volume;
        else gains.delete(reference);
      }
      for (let i = 0; i < frames.length; i++) frames[i].postMessage(message, '*');
    });
  }
})();
