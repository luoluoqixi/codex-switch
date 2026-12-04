import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import vm from 'node:vm';
import { makeFixture, fixture } from './renderer-runtime.test.mjs';

export async function runIntegrationTests(assetRoot) {
  fixture.template = await fs.readFile(new URL('renderer-inject.js', assetRoot), 'utf8');
  const css = await fs.readFile(new URL('dream-skin.css', assetRoot), 'utf8');
  const rust = await fs.readFile(new URL('../../src/themes/payload.rs', import.meta.url), 'utf8');
  const cleanup = rust.match(/const CLEANUP: &str = r#"(.*?)"#;/s)?.[1];
  assert.ok(cleanup, 'Exercise the actual Rust cleanup script');
  const probe = await fs.readFile(new URL('../../assets/dreamskin/probe.js', import.meta.url), 'utf8');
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
