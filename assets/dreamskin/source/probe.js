// CDP readiness uses the same reviewed selectors as the renderer and CSS.
(() => {
  const contract = __DREAM_SKIN_SELECTORS_JSON__;
  const hit = key => {
    const selector = contract.selectors.find(entry => entry.key === key)?.selector;
    return selector ? document.querySelector(selector) : null;
  };
  const route = new URLSearchParams(location.search).get('initialRoute') || '';
  const excluded = location.pathname.endsWith('/avatar-overlay-composition-surface.html') ||
    route.startsWith('/avatar-overlay');
  const state = window.__CODEX_DREAM_SKIN_STATE__;
  const styled = state?.styleMode === 'adopted'
    ? document.adoptedStyleSheets.includes(state.styleSheet) : !!state?.styleNode?.isConnected;
  const ready = !!document.body && document.readyState !== 'loading';
  return {
    codex: location.protocol === 'app:' && !excluded && ready && Boolean(
      (hit('shell-main') && hit('left-panel')) || hit('home-route') || hit('settings-panel') ||
      document.querySelector('[data-testid="theme-preview"], [data-testid="app-shell-header-context-menu-surface"]') ||
      location.pathname.endsWith('/index.html')),
    active: !!state && !window.__CODEX_DREAM_SKIN_DISABLED__ && styled,
    revision: state?.revision ?? null,
    excluded,
  };
})()
