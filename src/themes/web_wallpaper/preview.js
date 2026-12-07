const params = new URLSearchParams(location.search);
const labels = globalThis.previewLabels;
const stage = document.getElementById('wallpaper');
const status = document.getElementById('status');
const controls = document.getElementById('preview-controls');
const windowsHost = globalThis.chrome?.webview;
status.textContent = labels.loading;

function showError(label = labels.failed) {
  status.textContent = label;
  status.hidden = false;
}

function bindFullscreen(autoHideControls = false) {
  const macHost = globalThis.webkit?.messageHandlers?.previewFullscreen;
  if (!windowsHost && !macHost) return;
  const button = document.getElementById('fullscreen');
  let fullscreen = false;
  function sync(enabled) {
    fullscreen = enabled;
    document.body.classList.toggle('live-fullscreen', fullscreen && autoHideControls);
    button.title = fullscreen ? labels.exitFullscreen : labels.fullscreen;
    button.setAttribute('aria-label', button.title);
    document.getElementById('enter-fullscreen').toggleAttribute('hidden', fullscreen);
    document.getElementById('exit-fullscreen').toggleAttribute('hidden', !fullscreen);
  }
  function request(enabled) {
    (windowsHost ?? macHost).postMessage(enabled);
  }
  sync(false);
  if (windowsHost) {
    windowsHost.addEventListener('message', ({ data }) => {
      if (typeof data === 'boolean') sync(data);
    });
  } else {
    globalThis.previewFullscreenChanged = sync;
  }
  button.addEventListener('click', () => request(!fullscreen));
  window.addEventListener('keydown', event => {
    if (fullscreen && event.key === 'Escape') {
      event.preventDefault();
      request(false);
    }
  }, true);
  button.hidden = false;
}

function showVideo(source) {
  const video = document.createElement('video');
  video.controls = true;
  video.autoplay = true;
  video.loop = true;
  video.disablePictureInPicture = true;
  if (windowsHost) {
    video.controlsList.add('nofullscreen');
    bindFullscreen();
    controls.classList.add('video-controls');
    controls.hidden = false;
  }
  video.addEventListener('loadeddata', () => { status.hidden = true; });
  video.addEventListener('error', () => showError(labels.videoFailed));
  video.src = source;
  stage.append(video);
}

function showImage(source) {
  const image = new Image();
  image.alt = '';
  image.draggable = false;
  stage.classList.add('image-preview');
  let scale = 1;
  let x = 0;
  let y = 0;
  let drag;

  const clamp = (value, limit) => Math.min(limit, Math.max(-limit, value));
  function fit() {
    return Math.min(stage.clientWidth / image.naturalWidth, stage.clientHeight / image.naturalHeight);
  }
  function render() {
    if (!image.naturalWidth) return;
    const ratio = fit();
    x = clamp(x, Math.max(0, (image.naturalWidth * ratio * scale - stage.clientWidth) / 2));
    y = clamp(y, Math.max(0, (image.naturalHeight * ratio * scale - stage.clientHeight) / 2));
    image.style.transform = 'translate(' + x + 'px, ' + y + 'px) scale(' + scale + ')';
    stage.style.cursor = drag ? 'grabbing' : scale > 1 ? 'grab' : '';
  }
  function zoom(factor, clientX, clientY) {
    if (!image.naturalWidth || !fit()) return;
    const bounds = stage.getBoundingClientRect();
    const next = Math.min(Math.max(8, 1 / fit()), Math.max(1, scale * factor));
    const ratio = next / scale;
    const px = clientX - bounds.left - bounds.width / 2;
    const py = clientY - bounds.top - bounds.height / 2;
    x = px - (px - x) * ratio;
    y = py - (py - y) * ratio;
    scale = next;
    render();
  }
  stage.addEventListener('wheel', event => {
    event.preventDefault();
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? stage.clientHeight : 1;
    zoom(Math.exp(clamp(-event.deltaY * unit * .002, .5)), event.clientX, event.clientY);
  }, { passive: false });
  globalThis.previewImageMagnify = (delta, px, py) => zoom(Math.exp(delta), px, py);
  stage.addEventListener('pointerdown', event => {
    if (event.button !== 0 || scale === 1 || drag) return;
    drag = event;
    stage.setPointerCapture(event.pointerId);
    render();
  });
  stage.addEventListener('pointermove', event => {
    if (event.pointerId !== drag?.pointerId) return;
    x += event.clientX - drag.clientX;
    y += event.clientY - drag.clientY;
    drag = event;
    render();
  });
  stage.addEventListener('lostpointercapture', event => {
    if (event.pointerId !== drag?.pointerId) return;
    drag = undefined;
    render();
  });
  stage.addEventListener('dblclick', () => {
    scale = 1;
    x = y = 0;
    render();
  });
  window.addEventListener('resize', render);
  image.addEventListener('load', () => { status.hidden = true; });
  image.addEventListener('error', () => showError());
  image.src = source;
  stage.append(image);
}

async function loadScript(source) {
  await new Promise((resolve, reject) => {
    const script = document.createElement('script');
    script.onload = resolve;
    script.onerror = reject;
    script.src = source;
    document.head.append(script);
  });
}

async function showLive() {
  const playback = document.getElementById('playback');
  const sound = document.getElementById('sound');
  const volume = document.getElementById('volume');
  const host = windowsHost;
  let paused = false;
  let muted = false;
  let previousVolume = Number(volume.value);

  function label(button, text) {
    button.setAttribute('aria-label', text);
    button.title = text;
  }

  function sync() {
    const level = Number(volume.value);
    label(playback, paused ? labels.play : labels.pause);
    label(sound, muted ? labels.unmute : labels.mute);
    document.getElementById('play').toggleAttribute('hidden', !paused);
    document.getElementById('pause').toggleAttribute('hidden', paused);
    document.getElementById('volume-on').toggleAttribute('hidden', muted);
    document.getElementById('volume-off').toggleAttribute('hidden', !muted);
    if (host) {
      host.postMessage({ muted: muted || paused, volume: level });
    }
    globalThis.wallpaperPlayback?.(paused, host ? (muted ? 0 : 1) : (muted ? 0 : level / 100));
  }

  volume.setAttribute('aria-label', labels.volume);
  volume.title = labels.volume;
  playback.hidden = sound.hidden = volume.hidden = false;
  bindFullscreen(true);
  controls.hidden = false;
  sync();
  await loadScript('./webwallgl.js');
  await loadScript('./player.js');
  const deadline = performance.now() + 23000;
  while (!globalThis.wallpaperStartResult?.ready) {
    if (globalThis.wallpaperStartResult?.error || performance.now() >= deadline) {
      showError();
      return;
    }
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  status.hidden = true;
  sync();
  playback.disabled = sound.disabled = volume.disabled = false;
  playback.addEventListener('click', () => {
    paused = !paused;
    sync();
  });
  sound.addEventListener('click', () => {
    muted = !muted;
    if (!muted && Number(volume.value) === 0) volume.value = previousVolume;
    sync();
  });
  volume.addEventListener('input', () => {
    const level = Number(volume.value);
    muted = level === 0;
    if (level > 0) previousVolume = level;
    sync();
  });
}

if (params.has('video')) {
  showVideo(params.get('video'));
} else if (params.has('image')) {
  showImage(params.get('image'));
} else {
  showLive().catch(() => showError());
}
