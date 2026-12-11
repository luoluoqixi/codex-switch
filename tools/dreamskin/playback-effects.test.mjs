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
    let fixtureNow = 1000;
    f.context.Date = class extends Date { static now() { return fixtureNow; } };
    f.context.getComputedStyle = element => ({ opacity: element.style?.getPropertyValue('opacity') || '1' });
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
    if (backgroundPlayback) {
      assert.ok(state.frozenFrame, 'Full page occlusion captures a frame to mask compositor recovery');
      assert.equal(state.frozenFrame.style.visibility, 'hidden');
    }
    f.document.hidden = false;
    f.listeners.get('document:visibilitychange')();
    if (backgroundPlayback) {
      assert.equal(state.frozenFrame.style.visibility, 'visible',
        'The captured frame covers the first visible compositor frame');
      media.emit('seeked');
      assert.ok(state.frozenFrame, 'The mask remains through the compositor settling interval');
      const compositorSettle = [...f.timers.entries()].find(([, timer]) => timer.delay === 180);
      assert.ok(compositorSettle, 'The mask has a short minimum display interval');
      f.timers.delete(compositorSettle[0]);
      fixtureNow += 180;
      compositorSettle[1].callback();
      assert.equal(state.frozenFrame, undefined, 'A decoded frame removes the temporary mask');
    }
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
  // Exercise the actual freeze path: the generic fixture does not model
  // browser tagName casing or computed styles, so playback tests above skip it.
  for (const [panel, opacity] of [[100, 0.7], [65, 1]]) {
    for (const [inlineOpacity, priority] of [['', ''], [String(opacity), 'important']]) {
      const f = makeFixture();
      const evaluate = source => vm.runInNewContext(source, f.context);
      let focused = true;
      let fixtureNow = 1000;
      f.context.Date = class extends Date { static now() { return fixtureNow; } };
      f.document.hasFocus = () => focused;
      f.context.getComputedStyle = media => ({ opacity: media.style.getPropertyValue('opacity') || String(opacity) });
      evaluate(f.payloadFor({ ui: 'wallpaper-only', userTransparency: panel, backgroundPlayback: false,
        media: { type: 'video', localFile: true, fileUrl: 'blob:one', opacity } }, css));
      const state = f.window.__CODEX_DREAM_SKIN_STATE__;
      let media = f.videoElements[0];
      media.tagName = 'VIDEO';
      media.readyState = 2;
      media.currentTime = 7;
      if (inlineOpacity) media.style.setProperty('opacity', inlineOpacity, priority);
      await state.playbackReady;
      const loads = media.loadCount;
      let expectedInlineOpacity = inlineOpacity;
      let expectedPriority = priority;
      const blur = () => { focused = false; f.listeners.get('window:blur')({ type: 'blur' }); };
      const focus = () => { focused = true; f.listeners.get('window:focus')({ type: 'focus' }); };
      const assertRestored = () => {
        assert.equal(media.style.getPropertyValue('opacity'), expectedInlineOpacity);
        assert.equal(media.style.getPropertyPriority('opacity'), expectedPriority);
        assert.equal(state.restoreFrozenVideoOpacity, undefined);
      };
      for (const event of ['seeked']) {
        blur();
        const frame = state.frozenFrame;
        assert.ok(frame?.parentElement, 'Blur must capture a frame for focus recovery');
        assert.equal(frame.style.visibility, 'hidden', 'A stale frame must not cover background video playback');
        assert.equal(frame.captured.source, media);
        assert.equal(media.paused, true);
        assert.equal(media.style.getPropertyValue('opacity'), inlineOpacity,
          'Blur must leave the live video visible while background playback continues');
        assert.equal(media.style.getPropertyPriority('opacity'), priority);
        blur();
        assert.equal(state.frozenFrame, frame, 'Repeated blur must not overwrite the original opacity');
        focus();
        assert.equal(f.videoElements.at(-1), media, 'A normal focus return must keep the active decoder');
        assert.equal(state.frozenFrame, frame, 'Keep the captured frame until a new video frame arrives');
        assert.equal(frame.style.visibility, 'visible');
        assert.equal(media.style.getPropertyValue('z-index'), '',
          'Focus recovery preserves the wallpaper stacking order');
        assert.equal(media.style.getPropertyValue('opacity'), inlineOpacity);
        assert.equal(media.style.getPropertyPriority('opacity'), priority);
        assert.equal(media.currentTime, 7, 'Normal focus return must preserve playback position');
        assertRestored();
        media.emit('seeked');
        assert.equal(frame.parentElement !== null, true, 'The frame covers compositor settling');
        const settle = [...f.timers.entries()].find(([, timer]) => timer.delay === 180);
        assert.ok(settle);
        f.timers.delete(settle[0]);
        fixtureNow += 180;
        settle[1].callback();
        assert.equal(frame.parentElement, null, 'A decoded frame retires the recovery mask');
        assert.equal(media.style.getPropertyValue('z-index'), '',
          'Video stacking remains unchanged when the mask is removed');
        assert.equal(state.frozenFrame, undefined);
        assert.equal(media.paused, false);
        await state.playbackReady;
      }
      f.document.hidden = true;
      blur();
      f.listeners.get('document:visibilitychange')();
      f.document.hidden = false;
      focus();
      f.listeners.get('document:visibilitychange')();
      assert.equal(f.videoElements.at(-1), media, 'A hidden surface keeps the active decoder');
      assert.equal(media.loadCount, loads, 'Returning from hidden state does not reload the video');
      assert.equal(media.style.getPropertyValue('opacity'), inlineOpacity,
        'Visibility recovery preserves the live video opacity');
      state.cleanup();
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
