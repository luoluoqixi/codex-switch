// CDP readiness uses the same reviewed selectors as the renderer and CSS.
(() => {
  const contract = {"schema":"codex-dream-skin-selectors/1","selectors":[{"key":"shell-main","selector":"main:is(.main-surface, [data-app-shell-main-surface], [class*=\"MainContentSurface\"])","tier":"L1","scope":"all","required":true},{"key":"left-panel","selector":"aside.app-shell-left-panel","tier":"L1","scope":"all","required":true},{"key":"header-tint","selector":"header:is(.app-header-tint, [data-app-shell-header-edge-scroll], [class*=\"_Header_\"], .h-toolbar, .draggable)","tier":"L1","scope":"all","required":false},{"key":"main-content-top-fade","selector":":is(.app-shell-main-content-top-fade, [data-app-shell-main-content-top-fade]:not(:has(*)), [class*=\"MainContentTopFade\"])","tier":"L2","scope":"all","required":false},{"key":"home-icon","selector":"[data-testid=\"home-icon\"]","tier":"L1","scope":"home","required":true},{"key":"home-route","selector":"[role=\"main\"]:has([data-testid=\"home-icon\"])","tier":"L1","scope":"home","required":true},{"key":"home-route-css","selector":"[role=\"main\"]","tier":"L1","scope":"home","required":true},{"key":"home-banners","selector":".home-banners","tier":"L2","scope":"home","required":false},{"key":"composer-chrome","selector":":is(.composer-surface-chrome, [class*=\"ComposerLayoutRoot\"], [data-composer-surface-variant][data-composer-radius-variant])","tier":"L2","scope":"home+thread","required":false},{"key":"composer-toolbar","selector":":is(.composer-surface-chrome [class*=\"_footer_\"], [class*=\"ComposerLayoutRoot\"] [class*=\"ComposerLayoutFooter\"], [data-composer-surface-variant][data-composer-radius-variant] :is([data-composer-footer-responsive], [class*=\"ComposerLayoutFooter\"], [class*=\"_footer_\"]))","tier":"L2","scope":"home+thread","required":false},{"key":"home-utility","selector":":is([class*=\"_homeUtilityBar_\"], [class*=\"_ComposerHomeUtilityBar_\"])","tier":"L2","scope":"home","required":false},{"key":"game-source","selector":"[data-feature=\"game-source\"]","tier":"L2","scope":"home","required":false},{"key":"home-suggestions","selector":".group\\/home-suggestions","tier":"L2","scope":"home","required":false},{"key":"project-selector","selector":".group\\/project-selector","tier":"L2","scope":"home config","required":false},{"key":"markdown","selector":"[class*=\"_markdown\"]","tier":"L2","scope":"thread","required":false},{"key":"thread-surface","selector":".thread-scroll-container","tier":"L2","scope":"thread","required":false},{"key":"floating-dock","selector":"[class*=\"app-shell-panel-background\"]","tier":"L2","scope":"thread","required":false},{"key":"message","selector":":is([data-message-author-role], [data-local-conversation-user-anchor], [data-local-conversation-final-assistant])","tier":"L2","scope":"thread","required":false},{"key":"settings-panel","selector":"[data-settings-panel-slug=\"general-settings\"]","tier":"L2","scope":"settings","required":false},{"key":"appearance-radio","selector":"input[name=\"appearance-theme\"]","tier":"L2","scope":"settings","required":false},{"key":"overlay-menu","selector":"[role=\"menu\"]","tier":"L2","scope":"overlay","required":false},{"key":"overlay-dialog","selector":"[role=\"dialog\"]","tier":"L2","scope":"overlay","required":false},{"key":"overlay-popper","selector":"[data-radix-popper-content-wrapper]","tier":"L2","scope":"overlay","required":false},{"key":"overlay-anchor-card","selector":"[data-anchor-positioning]","tier":"L2","scope":"overlay","required":false}],"stableTestids":["app-shell-header-context-menu-surface","home-icon","theme-preview"]};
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
