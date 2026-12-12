// Freeze only the wallpaper, never the application UI. The dialog's own panels
// still paint their normal theme colors above this isolated background.
function settingsSnapshot(host) {
  const selector = '.settings-modal-backdrop > .settings-modal-container[role="dialog"]';
  const source = host?.querySelector(':scope > video, :scope > img, :scope > canvas');
  let dialog, frame;

  function clear() {
    if (!frame) return;
    dialog.removeAttribute('data-codex-switch-snapshot');
    frame.remove();
    frame.width = frame.height = 0;
    frame = null;
  }

  function capture() {
    if (!dialog?.isConnected || frame || !source?.isConnected) return;
    if (source instanceof HTMLVideoElement && source.readyState < 2) return;
    if (source instanceof HTMLCanvasElement && !source.dataset.frameReady) return;
    const width = source.videoWidth ?? source.naturalWidth ?? source.width;
    const height = source.videoHeight ?? source.naturalHeight ?? source.height;
    if (!width || !height) return;
    const scale = Math.min(1, 1920 / Math.max(width, height));
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(width * scale));
    canvas.height = Math.max(1, Math.round(height * scale));
    try {
      canvas.getContext('2d').drawImage(source, 0, 0, canvas.width, canvas.height);
    } catch { return; }
    canvas.className = 'codex-switch-ag-settings-frame';
    canvas.setAttribute('aria-hidden', 'true');
    dialog.prepend(canvas);
    dialog.setAttribute('data-codex-switch-snapshot', '');
    frame = canvas;
  }

  function sync(records) {
    if (!source || (dialog?.isConnected && frame?.parentNode === dialog)) return;
    if (!dialog && records && !records.some(record => Array.from(record.addedNodes).some(node =>
      node.nodeType === 1 && (node.matches(selector) || node.querySelector(selector))))) return;
    clear();
    dialog = document.querySelector(selector);
    capture();
  }

  const ready = source instanceof HTMLVideoElement ? 'loadeddata' :
    source instanceof HTMLImageElement ? 'load' : 'codex-switch-first-frame';
  source?.addEventListener(ready, capture);
  sync();
  return {
    sync,
    dispose() {
      source?.removeEventListener(ready, capture);
      clear();
      dialog = null;
    },
  };
}
