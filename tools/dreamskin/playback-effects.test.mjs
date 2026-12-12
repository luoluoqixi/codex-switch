import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import vm from 'node:vm';
import { makeFixture, fixture } from './renderer-runtime.test.mjs';

export async function runPlaybackEffectsTests(assetRoot) {
  fixture.template = await fs.readFile(new URL('renderer-inject.js', assetRoot), 'utf8');
  const css = await fs.readFile(new URL('dream-skin.css', assetRoot), 'utf8');
  const rust = await fs.readFile(new URL('../../src/targets/codex/themes/payload.rs', import.meta.url), 'utf8');
  const playbackRust = await fs.readFile(new URL('../../src/targets/codex/themes/playback.rs', import.meta.url), 'utf8');
  const patchTemplate = rust.match(/Some\(format!\(\s*r#"(\(\(\) => .*?const effects = \{value\};.*?)"#\s*\)\)/s)?.[1];
  const playbackTemplate = playbackRust.match(/Ok\(format!\(\s*r#"(.*?)"#\s*\)\)/s)?.[1];
  assert.ok(patchTemplate, 'Test the actual effects patch used by the CDP worker');
  assert.ok(playbackTemplate, 'Test the actual playback query/seek expression');
  const unescape = source => source.replaceAll('{{', '{').replaceAll('}}', '}');
  const patch = value => unescape(patchTemplate).replace('{value}', JSON.stringify(value));
  const playback = (theme = 'fixture', seek = null) => unescape(playbackTemplate)
    .replace('{theme}', JSON.stringify(theme)).replace('{seek}', JSON.stringify(seek));
  const preferences = (userTransparency, opacity) => ({ generation: 'payload-rev', userTransparency, opacity });

  for (const options of [{ initialRoute: '/avatar-overlay' }, { pathname: '/avatar-overlay-composition-surface.html' }]) {
    const f = makeFixture(options);
    assert.equal(vm.runInNewContext(patch(preferences(50, 0.5)), f.context), false);
    assert.equal(f.window.__CODEX_SWITCH_EFFECTS__, undefined, 'Startup overrides respect excluded surfaces');
  }

  for (const ui of ['full', 'wallpaper-only']) {
    for (const adopted of [true, false]) {
      const f = makeFixture({ adopted });
      const evaluate = source => vm.runInNewContext(source, f.context);
      evaluate(f.payloadFor({ ui, userTransparency: 30, media: { opacity: 1 } }, css));
      const state = f.window.__CODEX_DREAM_SKIN_STATE__;
      const art = state.artUrl;
      const style = state.styleSheet || state.styleNode;
      const observers = f.observers.length;
      for (const [panel, opacity] of [[65, 0.4], [0, 0], [100, 1], [30, 0.75]]) {
        assert.equal(evaluate(patch(preferences(panel, opacity))), true);
        assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, state);
        assert.equal(state.artUrl, art, 'Transparency preserves decoded artwork');
        assert.equal(state.styleSheet || state.styleNode, style);
        assert.equal(f.observers.length, observers);
        assert.equal(Number(f.rootStyle.values.get('--ds-user-surface-alpha')), (100 - panel) / 100);
        assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-reveal')), opacity);
        assert.equal(state.config.wallpaperReveal, opacity);
        state.ensure({ root: true });
        assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-reveal')), opacity, 'Maintenance retains effects');
      }
      for (const value of [{ ...preferences(80, 0.1), generation: 'old-theme' }, preferences(-1, 1), preferences(50, 2)]) {
        assert.equal(evaluate(patch(value)), false);
        assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-reveal')), 0.75);
      }
    }
  }

  // Replay the real Rust outer wrapper and config builder. The lightweight
  // startup registration runs while the original script awaits image decode.
  const literal = pattern => {
    const match = rust.match(pattern);
    assert.ok(match, 'Rust payload format remains covered by the replay test');
    return JSON.parse(match[1]);
  };
  const outer = literal(/let mut script = format!\(\s*("(?:[^"\\]|\\.)*"),/s);
  const config = literal(/let config = format!\(\s*("(?:[^"\\]|\\.)*")\s*\);/s);
  const imagePreflight = literal(/format!\(\s*("const picture = (?:[^"\\]|\\.)*"),/s);
  for (const afterDecode of [true, false]) {
    const f = makeFixture();
    f.context.Image = class { async decode() {} };
    const evaluate = source => vm.runInNewContext(source, f.context);
    const theme = { id: 'fixture', appearance: 'auto', ui: 'wallpaper-only', userTransparency: 30, media: { opacity: 1 } };
    const configExpression = unescape(config).replace('{config_json}', JSON.stringify(theme)).replace('{video_url}', '');
    const payload = f.payloadFor(theme, css).replace(JSON.stringify(theme), () => configExpression);
    const defaults = afterDecode ? preferences(30, 1) : preferences(85, 0.3);
    const source = unescape(outer.replace('{}', '"payload-rev"').replace('{}', '"data:image/png;base64,AA=="'))
      .replace('{media_guard}', '').replace('{preflight}', unescape(imagePreflight).replace('{}', '"Decode failed"'))
      .replace('{effect_defaults}', JSON.stringify(defaults)).replace('{payload}', () => payload);
    const installing = evaluate(source);
    if (afterDecode) evaluate(patch(preferences(85, 0.3)));
    await installing;
    assert.equal(Number(f.rootStyle.values.get('--ds-user-surface-alpha')), 0.15);
    assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-reveal')), 0.3, 'Reload/reconnect retains latest preferences');
  }

  {
    const f = makeFixture();
    const evaluate = source => vm.runInNewContext(source, f.context);
    assert.equal(evaluate(playback()), null, 'No player is an unavailable control');
    evaluate(f.payloadFor({ ui: 'wallpaper-only', userTransparency: 30,
      media: { type: 'video', localFile: true, localFileIdentity: 'video-one', fileUrl: 'blob:one' } }, css));
    const media = f.videoElements[0];
    const state = f.window.__CODEX_DREAM_SKIN_STATE__;
    assert.equal(evaluate(playback()), null, 'Wait for metadata before enabling seek');
    media.readyState = 2;
    media.currentTime = 6;
    const current = evaluate(playback());
    assert.equal(current.position, 6);
    assert.equal(current.duration, 30);
    const seek = position => ({ revision: current.revision, identity: current.identity, position });
    const loads = media.loadCount;
    assert.equal(evaluate(playback('fixture', seek(12.5))).position, 12.5);
    assert.equal(evaluate(playback('fixture', seek(-2))).position, 0);
    assert.equal(evaluate(playback('fixture', seek(40))).position, 30);
    media.currentTime = 9;
    assert.equal(evaluate(playback('another-video', seek(10))), null);
    assert.equal(evaluate(playback('fixture', { ...seek(10), revision: 'old-apply' })), null);
    assert.equal(evaluate(playback('fixture', { ...seek(10), identity: 'replaced-file' })), null);
    assert.equal(media.currentTime, 9, 'Stale seeks cannot affect a different apply/file');
    assert.equal(media.loadCount, loads);
    assert.equal(f.videoElements.length, 1);
    assert.equal(evaluate(patch(preferences(60, 0.4))), true);
    assert.equal(media.currentTime, 9, 'Lightweight video effects also preserve progress');
    assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, state);
    assert.equal(media.loadCount, loads);
    media.duration = Infinity;
    assert.equal(evaluate(playback()), null);
    media.duration = 30;
    media.error = { code: 3 };
    assert.equal(evaluate(playback()), null);
    media.error = null;
    state.cleanup();
    assert.equal(evaluate(playback()), null);
  }
  for (const backgroundPlayback of [true, false]) {
    const f = makeFixture();
    const evaluate = source => vm.runInNewContext(source, f.context);
    const theme = { ui: 'wallpaper-only', backgroundPlayback, media: {
      type: 'video', localFile: true, localFileIdentity: 'video-one', fileUrl: 'blob:one', muted: false,
    } };
    evaluate(f.payloadFor(theme, css));
    const state = f.window.__CODEX_DREAM_SKIN_STATE__;
    const media = f.videoElements[0];
    media.tagName = 'VIDEO';
    media.readyState = 2;
    media.videoWidth = 320;
    media.videoHeight = 180;
    media.currentTime = 7;
    await state.playbackReady;
    const loads = media.loadCount;
    f.document.hidden = true;
    f.listeners.get('document:visibilitychange')();
    state.ensure({ root: true });
    assert.equal(media.paused, !backgroundPlayback, 'Background audio/video follows the saved policy');
    assert.equal(f.videoElements.length, 1, 'Visibility changes retain the active decoder');
    assert.equal(media.loadCount, loads, 'Visibility changes never reload the video');
    f.document.hidden = false;
    f.listeners.get('document:visibilitychange')();
    state.ensure({ root: true });
    await state.playbackReady;
    assert.equal(media.paused, false, 'Returning from the background resumes automatic pauses');
    const control = paused => {
      const current = evaluate(playback());
      return { identity: current.identity, revision: current.revision, paused };
    };
    assert.equal(evaluate(playback('fixture', control(true))).paused, true);
    assert.equal(media.paused, true);
    f.document.hidden = true;
    f.listeners.get('document:visibilitychange')();
    state.ensure({ root: true });
    f.document.hidden = false;
    f.listeners.get('document:visibilitychange')();
    state.ensure({ root: true });
    for (const timer of f.intervals.values()) timer.callback();
    assert.equal(media.paused, true, 'Visibility and recovery timers never override a manual pause');
    assert.equal(media.currentTime, 7, 'Pausing retains the current frame');
    assert.equal(evaluate(playback('fixture', { ...control(false), identity: 'stale-file' })), null);
    assert.equal(media.paused, true, 'Stale commands cannot resume a replacement player');
    assert.equal(evaluate(playback('fixture', control(false))).paused, false);
    await state.playbackReady;
    assert.equal(media.paused, false);
    evaluate(f.payloadFor({ ...theme, backgroundPlayback: !backgroundPlayback }, css));
    assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, state, 'Policy updates preserve the player');
    f.document.hidden = true;
    f.listeners.get('document:visibilitychange')();
    state.ensure({ root: true });
    assert.equal(media.paused, backgroundPlayback, 'Policy changes take effect without restarting video');
    assert.equal(media.loadCount, loads);
    assert.equal(media.currentTime, 7);
  }
  for (const backgroundPlayback of [true, false]) {
    for (const focusFirst of [true, false]) {
      const f = makeFixture();
      f.window.navigator = { platform: 'Win32' };
      let nextFrame;
      const create = f.document.createElement.bind(f.document);
      f.document.createElement = tag => {
        const node = create(tag);
        if (tag === 'video') {
          node.requestVideoFrameCallback = fn => { nextFrame = fn; return 1; };
          node.cancelVideoFrameCallback = () => { nextFrame = null; };
        }
        return node;
      };
      let focused = true;
      f.document.hasFocus = () => focused;
      f.context.getComputedStyle = () => ({ opacity: '0.7' });
      vm.runInNewContext(f.payloadFor({ ui: 'wallpaper-only', userTransparency: 100, backgroundPlayback,
        media: { type: 'video', localFile: true, fileUrl: 'blob:one', opacity: 0.7 } }, css), f.context);
      const state = f.window.__CODEX_DREAM_SKIN_STATE__;
      const media = f.videoElements[0];
      Object.assign(media, { tagName: 'VIDEO', readyState: 2, videoWidth: 320, videoHeight: 180, currentTime: 7 });
      media.style.setProperty('opacity', '0.7', 'important');
      await state.playbackReady;
      media.videoWidth = 3840;
      media.videoHeight = 2160;
      const surface = f.canvasElements.at(-1);
      assert.ok(!surface.parentElement);
      nextFrame();
      assert.equal(surface.parentElement, f.document.body);
      assert.equal(surface.width, 3840);
      assert.equal(surface.height, 2160);
      const firstFrame = surface.captured;
      const loads = media.loadCount;
      const canvases = f.canvasElements.length;
      const focus = value => {
        focused = value;
        const type = value ? 'focus' : 'blur';
        f.listeners.get('window:' + type)({ type });
      };
      const hide = value => {
        f.document.hidden = value;
        f.listeners.get('document:visibilitychange')();
      };
      focus(false);
      assert.equal(media.paused, !backgroundPlayback);
      focus(true);
      await state.playbackReady;
      assert.equal(media.paused, false);
      focus(false);
      assert.equal(f.canvasElements.length, canvases, 'Focus changes never capture video');
      hide(true);
      nextFrame();
      assert.equal(surface.captured, firstFrame, 'Hidden callbacks retain the last visible pixels');
      if (backgroundPlayback) media.currentTime = 25;
      if (focusFirst) focus(true); else hide(false);
      assert.equal(media.paused, !backgroundPlayback, 'Either hidden or unfocused still blocks auto-resume');
      if (focusFirst) hide(false); else focus(true);
      await state.playbackReady;
      assert.equal(media.paused, false);
      assert.equal(media.currentTime, backgroundPlayback ? 25 : 7);
      assert.equal(f.nodes.get('codex-dream-skin-media'), media);
      assert.equal(media.loadCount, loads);
      assert.equal(f.canvasElements.length, canvases);
      assert.equal(surface.captured, firstFrame);
      nextFrame();
      assert.notEqual(surface.captured, firstFrame);
      assert.equal(surface.captured.source, media);
      assert.equal(media.style.getPropertyValue('opacity'), '0.7');
      assert.equal(media.style.getPropertyPriority('opacity'), 'important');
      assert.equal(media.style.getPropertyValue('z-index'), '');
      if (focusFirst) {
        surface.getContext = () => null;
        media.videoWidth = 1280;
        Object.defineProperty(surface, 'width', { set() { throw new Error('surface unavailable'); } });
        nextFrame();
        assert.equal(surface.parentElement, null);
        assert.equal(media.paused, false);
      }
      state.cleanup();
      assert.equal(surface.parentElement, null);
      assert.equal(nextFrame, null);
    }
  }
  for (const kind of ['scene', 'web']) {
    const f = makeFixture();
    const evaluate = source => vm.runInNewContext(source, f.context);
    evaluate(f.payloadFor({ id: kind, media: { type: 'web-frames' } }, css));
    const state = f.window.__CODEX_DREAM_SKIN_STATE__;
    const current = evaluate(playback(kind));
    assert.equal(current.seekable, false, 'Live wallpapers do not invent a fixed duration');
    assert.equal(current.paused, false);
    assert.equal(evaluate(playback(kind, { ...current, paused: true })).paused, true);
    assert.equal(state.exchangeWebWallpaper(null).paused, true, 'Pause reaches the native capture renderer');
    state.ensure({ root: true });
    assert.equal(state.exchangeWebWallpaper(null).paused, true);
    assert.equal(evaluate(playback(kind, { ...current, paused: false })).paused, false);
    assert.equal(state.exchangeWebWallpaper(null).paused, false);
    evaluate(f.payloadFor({ id: kind, backgroundPlayback: false, media: { type: 'web-frames' } }, css));
    f.document.hidden = true;
    assert.equal(state.exchangeWebWallpaper(null).paused, true, 'Background saving also pauses live rendering');
    f.document.hidden = false;
    assert.equal(state.exchangeWebWallpaper(null).paused, false);
  }
  console.log(`PASS: lightweight effects and playback controls (${assetRoot.pathname})`);
}
