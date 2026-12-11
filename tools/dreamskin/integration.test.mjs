import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import vm from 'node:vm';
import { makeFixture, fixture } from './renderer-runtime.test.mjs';

export async function runIntegrationTests(assetRoot) {
  fixture.template = await fs.readFile(new URL('renderer-inject.js', assetRoot), 'utf8');
  const css = await fs.readFile(new URL('dream-skin.css', assetRoot), 'utf8');
  const rust = await fs.readFile(new URL('../../src/targets/codex/themes/payload.rs', import.meta.url), 'utf8');
  const cleanup = rust.match(/const CLEANUP: &str = r#"(.*?)"#;/s)?.[1];
  assert.ok(cleanup, 'Exercise the actual Rust cleanup script');
  const videoApplyTemplate = rust.match(/script = format!\(\s*r#"(\(\{script\}\)\.then\(async result => .*?)"#\s*\);/s)?.[1];
  assert.ok(videoApplyTemplate, "Exercise the actual Rust local-video completion wrapper");
  const videoApply = payload => videoApplyTemplate.replaceAll("{{", "{").replaceAll("}}", "}")
    .replace("{playback_error}", JSON.stringify("Audible playback failed"))
    .replace("{script}", () => "Promise.resolve(" + payload + ")");
  const probe = await fs.readFile(new URL('../../assets/dreamskin/probe.js', import.meta.url), 'utf8');
  const cancellationSource = await fs.readFile(new URL('../../src/targets/codex/themes/video_apply.rs', import.meta.url), 'utf8');
  const cancellation = Object.fromEntries([...cancellationSource.matchAll(/const (BEGIN|CANCEL): &str = r#"(.*?)"#;/gs)]
    .map(([, name, source]) => [name, source]));
  const preflightBody = rust.match(/format!\(\s*r#"const operation = (.*?)"#,?/s)?.[1];
  const preflightTemplate = preflightBody && 'const operation = ' + preflightBody;
  assert.ok(preflightTemplate, 'Exercise the actual cancellable video preflight');
  const preflight = preflightTemplate.replaceAll('{{', '{').replaceAll('}}', '}')
    .replace('{config_json}', JSON.stringify({ ui: 'wallpaper-only', id: 'fixture',
      media: { type: 'video', localFile: true, localFileIdentity: 'file-one' } }))
    .replace('{message}', JSON.stringify('Could not decode video'));
  {
    let cleaned = 0;
    const revoked = [];
    const blob = {};
    const previous = { revision: 'previous', localFileBlob: blob, localFileIdentity: 'old-file', cleanup() { cleaned++; } };
    const window = { __CODEX_DREAM_SKIN_STATE__: previous };
    const video = { muted: false, preload: '', pause() {}, load() {}, removeAttribute() { this.src = ''; } };
    const context = vm.createContext({ window, document: { createElement() { return video; } },
      setTimeout, clearTimeout, URL: { revokeObjectURL(url) { revoked.push(url); } } });
    const evaluate = source => vm.runInContext(source, context);
    const start = () => evaluate('(async () => { const generation = "next"; window.__CODEX_SWITCH_THEME_GENERATION__ = generation; const _codexSwitchVideoUrl = "blob:new"; ' + preflight + '; return true; })()');
    evaluate(cancellation.BEGIN);
    window.__CODEX_SWITCH_VIDEO_TRANSFER__ = { url: 'blob:new' };
    const pending = start();
    assert.equal(typeof window.__CODEX_SWITCH_VIDEO_APPLY__.abort, 'function');
    evaluate(cancellation.CANCEL);
    await assert.rejects(pending, /cancelled/);
    assert.equal(video.src, '');
    assert.equal(window.__CODEX_SWITCH_VIDEO_TRANSFER__, undefined);
    assert.ok(revoked.includes('blob:new'));
    assert.equal(cleaned, 0, 'Cancelling preflight must preserve the previous renderer');
    assert.equal(window.__CODEX_SWITCH_VIDEO_APPLY__.previousBlob, blob, 'Keep the original Blob available for rollback');
    window.__CODEX_SWITCH_VIDEO_APPLY__.restoring = true;
    const restoring = start();
    video.onloadeddata();
    assert.equal(await restoring, true, 'Rollback can decode the previous video despite the cancelled token');
    evaluate(cancellation.BEGIN);
    const next = start();
    video.onloadeddata();
    assert.equal(await next, true, 'A new operation must not inherit cancellation');
    window.__CODEX_DREAM_SKIN_STATE__ = { revision: 'next', cleanup() { cleaned++; } };
    assert.equal(evaluate(cancellation.CANCEL), true);
    assert.equal(cleaned, 1, 'A newly installed, cancelled renderer must be removed');
  }
  {
    const f = makeFixture();
    const evaluate = source => vm.runInNewContext(source, f.context);
    evaluate(cancellation.BEGIN);
    const operation = f.window.__CODEX_SWITCH_VIDEO_APPLY__;
    operation.generation = 'audible';
    let cleaned = 0;
    f.window.__CODEX_DREAM_SKIN_STATE__ = { revision: 'audible', config: { muted: false },
      playbackReady: new Promise(() => {}), cleanup() { cleaned++; } };
    const pending = evaluate(videoApply('({installed: true, revision: "audible"})'));
    await Promise.resolve();
    assert.equal(typeof operation.abort, 'function');
    evaluate(cancellation.CANCEL);
    await assert.rejects(pending, /Audible playback failed/);
    assert.ok(cleaned > 0, 'Cancelling pending audible playback cleans up its renderer');
  }
  {
    const f = makeFixture();
    const evaluate = source => vm.runInNewContext(source, f.context);
    const blob = new Blob(['fixture'], { type: 'video/mp4' });
    f.window.__CODEX_SWITCH_VIDEO_TRANSFER__ = { blob, url: 'blob:original' };
    const videoTheme = (changes = {}) => ({
      ui: 'wallpaper-only', userTransparency: 30,
      wallpaperFraming: { mode: 'cover', zoom: 1, x: 0.5, y: 0.5 },
      ...changes,
      media: { type: 'video', localFile: true, localFileIdentity: 'file-one',
        fileUrl: 'blob:original', muted: true, volume: 0.75, playbackRate: 3, opacity: 1, ...changes.media },
    });
    let generation = 0;
    const sourceFor = changes => f.payloadFor(videoTheme(changes), css)
      .replaceAll(JSON.stringify('payload-rev'), JSON.stringify(`video-edit-${++generation}`));
    await evaluate(videoApply(sourceFor()));
    const state = f.window.__CODEX_DREAM_SKIN_STATE__;
    const media = f.videoElements[0];
    assert.equal(media.volume, 0.75, 'Initial playback honors saved volume even while muted');
    assert.equal(media.playbackRate, 3, 'A saved speed is applied when the player is created');
    media.readyState = 2;
    media.currentTime = 12.25;
    const loads = media.loadCount;
    const observers = f.observers.length;
    const urlsRevoked = f.revoked.length;
    await evaluate('(async () => { const generation = "edit"; const _codexSwitchVideoUrl = "blob:staged"; ' + preflight + '; return true; })()');
    assert.equal(f.videoElements.length, 1, 'Parameter changes skip the temporary decode player');
    for (const [index, changes] of [
      { wallpaperFraming: { mode: 'contain', zoom: 1.6, x: 0.25, y: 0.8, flipHorizontal: true } },
      { wallpaperFraming: { mode: 'contain', zoom: 1.6, x: 0.25, y: 0.8 } },
      { userTransparency: 65, media: { opacity: 0.4 } },
      { media: { muted: false, volume: 0.35 } },
      { media: { muted: false, volume: 0 } },
      { media: { muted: true, volume: 0.35 } },
      { media: { playbackRate: 0.1 } },
      { media: { playbackRate: 3 } },
      { media: { opacity: 0 } },
      { media: { opacity: 1 } },
    ].entries()) {
      f.window.__CODEX_SWITCH_VIDEO_TRANSFER__ = { blob, url: `blob:staged-${index}` };
      const previousRevision = state.revision;
      const result = await evaluate(videoApply(sourceFor(changes)));
      assert.equal(result.updated, true);
      assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, state);
      assert.equal(state.revision, result.revision, 'The CDP probe sees the newly applied generation');
      assert.notEqual(state.revision, previousRevision);
      assert.equal(state.localFileBlob, blob);
      assert.equal(f.document.getElementById('codex-dream-skin-media'), media);
      assert.equal(f.videoElements.length, 1);
      assert.equal(media.src, 'blob:original');
      assert.equal(media.loadCount, loads);
      assert.equal(media.currentTime, 12.25, 'Framing, transparency, sound and speed edits keep the playhead');
      assert.equal(media.paused, changes.media?.opacity === 0);
      assert.equal(media.muted, changes.media?.muted !== false);
      assert.equal(media.volume, changes.media?.volume ?? 0.75);
      assert.equal(state.config.volume, media.volume);
      assert.equal(state.config.muted, media.muted);
      assert.equal(media.playbackRate, changes.media?.playbackRate ?? 3);
      assert.equal(media.defaultPlaybackRate, media.playbackRate);
      assert.equal(state.config.playbackRate, media.playbackRate);
      assert.equal(f.observers.length, observers, 'Edits keep existing observers and stylesheet ownership');
      assert.ok(f.revoked.includes(`blob:staged-${index}`), 'Unused staged URLs are released');
      if (changes.wallpaperFraming) {
        const flipped = changes.wallpaperFraming.flipHorizontal === true;
        assert.equal(f.rootStyle.values.get('--dream-wallpaper-fit'), 'contain');
        assert.equal(f.rootStyle.values.get('--dream-wallpaper-position'), flipped ? '75% 80%' : '25% 80%');
        assert.equal(f.rootStyle.values.get('--dream-wallpaper-zoom'), '1.6');
        assert.equal(f.attrs.get('data-dream-wallpaper-flip'), flipped ? 'video' : undefined);
        assert.equal(f.rootStyle.values.get('--dream-wallpaper-flip-shift'), flipped ? '-50%' : undefined);
      }
      if (changes.userTransparency) {
        assert.equal(Number(f.rootStyle.values.get('--ds-user-surface-alpha')), 0.35);
        assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-reveal')), 0.4);
      }
    }
    assert.equal(f.revoked.slice(urlsRevoked).includes('blob:original'), false);
    const play = media.play;
    media.play = () => Promise.reject(new Error('Autoplay denied'));
    await assert.rejects(evaluate(videoApply(sourceFor({ media: { muted: false } }))), /Audible playback failed/);
    assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, state, 'A rejected sound edit retains the previous player for rollback');
    media.play = play;
    await evaluate(videoApply(sourceFor({ media: { muted: true, volume: 0.35 } })));
    assert.equal(media.currentTime, 12.25, 'Rolling back a sound edit also preserves progress');
    assert.equal(media.volume, 0.35);
    evaluate(cancellation.BEGIN);
    await evaluate(videoApply(sourceFor()));
    f.window.__CODEX_SWITCH_VIDEO_APPLY__.generation = state.revision;
    assert.equal(evaluate(cancellation.CANCEL), false, 'An in-place cancellation must not request CDP cleanup');
    assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, state, 'Cancelling an in-place edit must not destroy the player');
    delete f.window.__CODEX_SWITCH_VIDEO_APPLY__;
    const changed = evaluate(sourceFor({ media: { localFileIdentity: 'file-two', fileUrl: 'blob:replaced', volume: 3 } }));
    assert.equal(changed.updated, undefined, 'A changed file must get a fresh renderer');
    assert.notEqual(f.window.__CODEX_DREAM_SKIN_STATE__, state);
    assert.equal(f.videoElements.length, 2);
    assert.equal(f.videoElements[1].volume, 1, 'Invalid volume falls back to full volume');
    assert.ok(f.revoked.includes('blob:original'));
    f.videoElements[1].readyState = 2;
    const changedRenderer = evaluate(sourceFor({ media: { localFileIdentity: 'file-two', fileUrl: 'blob:replaced' } })
      .replaceAll('css-rev', 'new-css-rev'));
    assert.equal(changedRenderer.updated, undefined, 'Renderer/style changes still reinstall');
    assert.equal(f.videoElements.length, 3);
  }
  // Every static image painter needs a veil with a matching position/size slot.
  // A media-element-only opacity fix would leave image themes unaffected.
  for (const block of css.split('}')) {
    if (!/background-image:[^;]*var\(--dream-skin-art/.test(block)) continue;
    assert.match(block, /background-image:[^;]*var\(--dream-wallpaper-veil\)/);
    assert.match(block, /background-position:[^;]*center, var\(/);
    assert.match(block, /background-size:[^;]*100% 100%, var\(/);
  }
  for (const ui of ['full', 'wallpaper-only']) {
    const f = makeFixture();
    const evaluate = script => vm.runInNewContext(script, f.context);
    for (const [panel, wallpaper] of [[0, 1], [60, 0.25], [100, 0]]) {
      evaluate(f.payloadFor({ ui, userTransparency: panel, media: { opacity: wallpaper } }, css));
      assert.equal(Number(f.rootStyle.values.get('--ds-user-surface-alpha')), (100 - panel) / 100);
      assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-reveal')), wallpaper);
      assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-cover-alpha')), 1 - wallpaper);
      const state = f.window.__CODEX_DREAM_SKIN_STATE__;
      assert.equal(state.setWallpaperReveal(0.5), 0.5);
      assert.equal(Number(f.rootStyle.values.get('--dream-wallpaper-cover-alpha')), 0.5);
      assert.equal(Number(f.rootStyle.values.get('--ds-user-surface-alpha')), (100 - panel) / 100);
      assert.equal(state.setWallpaperReveal(2), null);
    }
    evaluate(cleanup);
    assert.equal(f.rootStyle.values.has('--dream-wallpaper-cover-alpha'), false);
    assert.equal(f.rootStyle.values.has('--dream-wallpaper-reveal'), false);
  }
  // Sound is opt-in, persists through maintenance, and reports rejected play
  // promises to the Rust apply wrapper instead of silently claiming success.
  for (const playError of [null, "Decoder failed"]) {
    const f = makeFixture({ playError });
    const evaluate = script => vm.runInNewContext(script, f.context);
    const theme = { ui: "wallpaper-only", media: {
      type: "video", localFile: true, fileUrl: "blob:with-audio", muted: false,
    } };
    evaluate(f.payloadFor(theme, css));
    const state = f.window.__CODEX_DREAM_SKIN_STATE__;
    const video = f.videoElements[0];
    assert.equal(video.muted, false);
    assert.equal(video.defaultMuted, false);
    assert.equal(state.config.muted, false);
    assert.equal(await state.playbackReady, !playError);
    assert.equal(state.playbackError, playError);
    state.ensure({ root: true, parts: true });
    assert.equal(video.muted, false, "Maintenance must preserve the sound choice");
    await state.playbackReady;
    evaluate(f.payloadFor({ ...theme, media: { ...theme.media, muted: true } }, css));
    const replacement = f.document.getElementById("codex-dream-skin-media");
    assert.equal(replacement.muted, true);
    assert.equal(replacement.defaultMuted, true);
    assert.equal(video.paused, true);
    evaluate(cleanup);
    // An audible-play failure happens after renderer installation. The wrapper
    // must release that partial install even without a previous background.
    f.window.__CODEX_SWITCH_VIDEO_TRANSFER__ = { url: "blob:audio-apply" };
    const applying = evaluate(videoApply(f.payloadFor({ ...theme, media: {
      ...theme.media, fileUrl: "blob:audio-apply",
    } }, css)));
    if (playError) {
      await assert.rejects(applying, /Audible playback failed/);
      assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, undefined);
      assert.equal(f.document.getElementById("codex-dream-skin-media"), null);
      assert.ok(f.revoked.includes("blob:audio-apply"));
    } else {
      assert.equal((await applying).installed, true);
      assert.equal(f.document.getElementById("codex-dream-skin-media").muted, false);
      evaluate(cleanup);
    }
    assert.equal(f.window.__CODEX_SWITCH_VIDEO_TRANSFER__, undefined);
  }
  {
    let activated = false;
    const f = makeFixture({ playError: video => !video.muted && !activated
      ? Object.assign(new Error('User activation required'), { name: 'NotAllowedError' }) : null });
    const evaluate = source => vm.runInNewContext(source, f.context);
    const theme = { id: 'fixture', ui: 'wallpaper-only', media: { type: 'video', localFile: true,
      fileUrl: 'blob:cold-start', localFileIdentity: 'cold-start', muted: false, volume: 0.6 } };
    f.window.__CODEX_SWITCH_VIDEO_TRANSFER__ = { url: 'blob:cold-start' };
    assert.equal((await evaluate(videoApply(f.payloadFor(theme, css)))).installed, true);
    const state = f.window.__CODEX_DREAM_SKIN_STATE__;
    const video = f.videoElements[0];
    assert.equal(state.config.muted, false, 'Autoplay fallback preserves the preference');
    assert.equal(video.paused, false);
    assert.equal(video.muted, true);
    video.readyState = 2;
    video.currentTime = 12;
    state.updateLocalVideo({ ...theme, media: { ...theme.media, volume: 0.4 } }, 'updated');
    assert.equal(video.muted, true, 'Other controls leave the fallback in place');
    assert.equal(video.volume, 0.4);
    f.listeners.get('window:click')({ isTrusted: false });
    assert.equal(video.muted, true);
    activated = true;
    f.listeners.get('window:keydown')({ isTrusted: true });
    assert.equal(await state.playbackReady, true);
    assert.equal(video.muted, false);
    assert.equal(video.currentTime, 12, 'Restoring audio keeps playback position');
    assert.equal(f.videoElements.length, 1);
    assert.equal(f.listeners.has('window:click'), false);
    evaluate(cleanup);
  }
  // Locally staged files play in a loop, retain a Blob for inexpensive framing
  // changes, and release the decoder and Blob when switching away or Off.
  {
    const f = makeFixture();
    const evaluate = script => vm.runInNewContext(script, f.context);
    const blob = new Blob(['test-video'], { type: 'video/mp4' });
    f.window.__CODEX_SWITCH_VIDEO_TRANSFER__ = { blob, url: 'blob:local-video' };
    evaluate(f.payloadFor({
      ui: 'wallpaper-only', userTransparency: 40,
      media: { type: 'video', localFile: true, fileUrl: 'blob:local-video', localFileIdentity: 'file-one' },
      wallpaperFraming: { mode: 'cover', zoom: 1.5, x: 0.3, y: 0.7 },
    }, css));
    const state = f.window.__CODEX_DREAM_SKIN_STATE__;
    const video = f.videoElements[0];
    assert.equal(video.src, 'blob:local-video');
    assert.equal(video.loop, true);
    assert.equal(video.muted, true);
    assert.equal(video.paused, false);
    assert.equal(state.localFileBlob, blob);
    assert.equal(state.localFileIdentity, 'file-one');
    assert.equal(state.mediaUrl, 'blob:local-video');
    assert.equal(f.rootStyle.values.get('--dream-wallpaper-position'), '30% 70%');
    state.setWallpaperReveal(0);
    assert.equal(video.paused, true);
    state.setWallpaperReveal(1);
    assert.equal(video.paused, false);
    evaluate(f.payloadFor({ ui: 'wallpaper-only' }, css));
    assert.equal(video.paused, true);
    assert.equal(video.src, '');
    assert.equal(video.parentElement, null);
    assert.equal(state.localFileBlob, null);
    assert.ok(f.revoked.includes('blob:local-video'));
    f.window.__CODEX_SWITCH_VIDEO_TRANSFER__ = { url: 'blob:unfinished-video' };
    evaluate(cleanup);
    assert.equal(f.window.__CODEX_SWITCH_VIDEO_TRANSFER__, undefined);
    assert.ok(f.revoked.includes('blob:unfinished-video'));
  }
  for (const adopted of [true, false]) {
    const f = makeFixture({ adopted, headerMissing: true });
    f.document.readyState = 'complete';
    const evaluate = script => vm.runInNewContext(script, f.context);
    evaluate(f.payloadFor({ ui: 'full', userTransparency: 25 }, css));
    assert.equal(evaluate(probe).active, true);
    assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__.scope.level, 'L1');
    evaluate(f.payloadFor({ ui: 'wallpaper-only', userTransparency: 85 }, css));
    assert.equal(f.attrs.get('data-dream-ui'), 'wallpaper-only');
    assert.equal(f.rootStyle.values.has('--ds-text'), false, 'Mode changes must release the full palette');
    assert.equal(Number(f.rootStyle.values.get('--ds-user-surface-alpha')), 0.15);
    evaluate(f.payloadFor({ ui: 'full', userTransparency: 40 }, css));
    assert.equal(f.attrs.get('data-dream-ui'), 'full');
    assert.equal(evaluate(probe).active, true);
    const heartbeat = f.window.__CODEX_DREAM_SKIN_HEARTBEAT__;
    assert.ok(heartbeat);
    assert.equal(evaluate(cleanup), true);
    heartbeat.tick();
    f.flushTimers();
    assert.equal(f.window.__CODEX_DREAM_SKIN_STATE__, undefined);
    assert.equal(f.window.__CODEX_DREAM_SKIN_HEARTBEAT__, undefined);
    assert.equal(f.intervals.size, 0, 'Off must stop both install and revival timers');
    assert.equal(f.attrs.has('data-dream-ui'), false);
    assert.equal(f.rootStyle.values.has('--dream-wallpaper-position'), false);
    assert.equal(evaluate(probe).active, false);
    assert.equal(evaluate(cleanup), true, 'Cleanup must be idempotent');
    // Re-enabling after Off must acquire a fresh lifetime, with no old heartbeat.
    evaluate(f.payloadFor({ ui: 'wallpaper-only' }, css));
    assert.notEqual(f.window.__CODEX_DREAM_SKIN_HEARTBEAT__, heartbeat);
    assert.equal(evaluate(probe).active, true);
  }
  console.log(`PASS: Codex Switch mode/probe/Off integration (${assetRoot.pathname})`);
}
