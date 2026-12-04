// Generate both platform payloads from one vendored renderer and selector contract.
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { cssPredicateManifest } from './css-predicate-cache.mjs';
import { adaptWindowsHomeCss } from './windows-home-css.mjs';
import { adaptWindowsReducedMotionCss } from './windows-motion-css.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../../assets/dreamskin');
const check = process.argv.includes('--check');
if (process.argv.slice(2).some(arg => arg !== '--check')) throw new Error('Unknown argument');
const read = name => fs.readFile(path.join(root, 'source', name), 'utf8');
const contract = JSON.parse(await read('selectors.json'));
if (contract.schema !== 'codex-dream-skin-selectors/1') throw new Error('Unsupported selectors');
const selectors = new Map();
for (const { key, selector } of contract.selectors) {
  if (!key || !selector || selectors.has(key)) throw new Error('Invalid selector contract');
  selectors.set(key, selector);
}
const runtimeContract = {
  schema: contract.schema,
  selectors: contract.selectors.map(({ key, selector, tier, scope, required }) =>
    ({ key, selector, tier, scope, required: Boolean(required) })),
  stableTestids: contract.stableTestids ?? [],
};
const source = await read('renderer-inject.js');
const probe = (await read('probe.js')).replace('__DREAM_SKIN_SELECTORS_JSON__',
  () => JSON.stringify(runtimeContract));
if (check) {
  if (await fs.readFile(path.join(root, 'probe.js'), 'utf8') !== probe) throw new Error('Out of date probe');
} else await fs.writeFile(path.join(root, 'probe.js'), probe);
const css = await read('dream-skin.css');
const shell = await fs.readFile(path.join(here, 'windows-shell.css'), 'utf8');
const expand = css => css.replace(/__DREAM_SELECTOR_([A-Z0-9_]+)__/g, (_, token) => {
  const selector = selectors.get(token.toLowerCase().replaceAll('_', '-'));
  if (!selector) throw new Error(`Unknown selector: ${token}`);
  return selector;
});
for (const platform of ['windows', 'macos']) {
  const expanded = expand(platform === 'windows'
    ? adaptWindowsReducedMotionCss(adaptWindowsHomeCss(css)) + shell : css);
  const substitutions = {
    __DREAM_SKIN_SELECTORS_JSON__: runtimeContract,
    __DREAM_SKIN_CSS_PREDICATES_JSON__: cssPredicateManifest(expanded),
    // Use the reviewed local contract; never fetch or apply a remote profile.
    __DREAM_SKIN_COMPAT_OVERRIDES_JSON__: {},
  };
  let renderer = source;
  for (const [token, value] of Object.entries(substitutions)) {
    if (renderer.split(token).length !== 2) throw new Error(`Invalid template token: ${token}`);
    renderer = renderer.replace(token, () => JSON.stringify(value));
  }
  const dir = platform === 'windows' ? root : path.join(root, platform);
  if (!check) await fs.mkdir(dir, { recursive: true });
  for (const [name, content] of [['renderer-inject.js', renderer], ['dream-skin.css', expanded]]) {
    const output = path.join(dir, name);
    if (check) {
      if (await fs.readFile(output, 'utf8') !== content) throw new Error(`Out of date: ${output}`);
    } else await fs.writeFile(output, content);
  }
  console.log(`${platform}: ${check ? 'verified' : 'generated'}`);
}
