import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const repository = 'yuexps/Antigravity-Hans';
const overlay = 'resources/antigravity-hans-overlay.js';
const swarmOverlay = 'resources/swarm-overlay.js';
const files = [
  'VERSION',
  overlay,
  swarmOverlay,
  'resources/src/runtime/engine.js',
  'resources/src/runtime/rules.js',
  'resources/src/runtime/swarm.js',
  ...['common', 'settings', 'chat-agent', 'marketplace', 'ide'].map(
    (name) => 'resources/src/dict/' + name + '.json',
  ),
  'resources/src/plugins/swarm.json',
  'resources/src/ide-nls.json',
  'docs/licenses/MICROSOFT-VSCODE-LOC.txt',
];

async function get(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(30_000) });
  if (!response.ok) throw new Error(response.status + ' ' + url);
  return response;
}

async function sync() {
  const { values } = parseArgs({ options: {
    help: { type: 'boolean', short: 'h' },
    repo: { type: 'string' },
    ref: { type: 'string', default: 'HEAD' },
  } });
  if (values.help) {
    console.log('Usage: node tools/sync-antigravity-hans.mjs [--repo LOCAL_CLONE] [--ref TAG_OR_COMMIT]');
    return;
  }

  const git = (...args) => execFileSync('git', ['-C', resolve(values.repo), ...args]);
  const commit = values.repo
    ? git('rev-parse', '--verify', '--end-of-options', values.ref + '^{commit}').toString().trim()
    : (await (await get('https://api.github.com/repos/' + repository + '/commits/'
      + encodeURIComponent(values.ref))).json()).sha;
  if (!/^[\da-f]{40}$/.test(commit)) throw new Error('Invalid upstream commit: ' + commit);

  const output = fileURLToPath(new URL('../vendor/antigravity-hans/', import.meta.url));
  const destination = join(output, commit);
  await mkdir(output, { recursive: true });
  const staging = await mkdtemp(join(output, '.sync-'));
  try {
    const hashes = {};
    for (const file of files) {
      const bytes = values.repo
        ? git('show', commit + ':' + file)
        : Buffer.from(await (await get('https://raw.githubusercontent.com/' + repository + '/'
          + commit + '/' + file)).arrayBuffer());
      if (bytes.length === 0) throw new Error('Empty upstream file: ' + file);
      if (file.endsWith('.json')) JSON.parse(bytes.toString('utf8'));
      hashes[file] = createHash('sha256').update(bytes).digest('hex');
      const target = join(staging, file);
      await mkdir(dirname(target), { recursive: true });
      await writeFile(target, bytes);
    }
    execFileSync(process.execPath, ['--check', join(staging, overlay)], { stdio: 'inherit' });
    execFileSync(process.execPath, ['--check', join(staging, swarmOverlay)], { stdio: 'inherit' });
    const version = (await readFile(join(staging, 'VERSION'), 'utf8')).trim();
    const metadata = JSON.stringify({
      repository: 'https://github.com/' + repository,
      commit,
      version,
      sha256: hashes,
    }, null, 2) + '\n';
    await writeFile(join(staging, 'upstream.json'), metadata);

    try {
      await rename(staging, destination);
    } catch (error) {
      // A repeated or concurrent run can find an already published snapshot.
      if (!['EEXIST', 'ENOTEMPTY', 'EPERM'].includes(error.code)) throw error;
      for (const file of [...files, 'upstream.json']) {
        const existing = await readFile(join(destination, file));
        if (!existing.equals(await readFile(join(staging, file)))) {
          throw new Error('Existing snapshot differs from upstream: ' + join(destination, file));
        }
      }
    }

    // Publish the minimal runtime bundle embedded by Rust into assets/antigravity-hans/.
    const embeddedDir = fileURLToPath(new URL('../assets/antigravity-hans/', import.meta.url));
    await mkdir(embeddedDir, { recursive: true });
    for (const [src, dst] of [
      [overlay, 'antigravity-hans-overlay.js'],
      [swarmOverlay, 'swarm-overlay.js'],
      ['docs/licenses/MICROSOFT-VSCODE-LOC.txt', 'MICROSOFT-VSCODE-LOC.txt'],
      ['upstream.json', 'upstream.json'],
    ]) {
      await writeFile(join(embeddedDir, dst), await readFile(join(destination, src)));
    }
    console.log('Antigravity-Hans ' + version + ' (' + commit + ') → ' + destination + ' + ' + embeddedDir);
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}

sync().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
