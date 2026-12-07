// 自动生成预览图到 docs 目录, 供 README.md 使用
// node tools/capture-readme.mjs --workshop-row 4

import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const root = fileURLToPath(new URL('../', import.meta.url));
const pages = ['profiles', 'themes', 'wallpaper-engine'];
const names = pages.flatMap(page => ['zh', 'en'].map(language => page + '-' + language));
const usage = [
  'Usage: node tools/capture-readme.mjs [options] [screenshot ...]',
  'Screenshot names: ' + names.join(', ') + '. Defaults to all six.',
  '  --out-dir PATH       Output directory (default: docs)',
  '  --themes PATH        Themes directory (default: ~/.codex-switch/Themes)',
  '  --workshop PATH      Wallpaper Engine directory (default: auto-detect)',
  '  --workshop-row N     First visible grid row, zero-based (default: 0)',
  '  --help               Show this message',
].join('\n');

function run(command, args, options) {
  const result = spawnSync(command, args, { cwd: root, encoding: 'utf8', ...options });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(command + ' exited with ' + (result.signal ?? result.status));
  return result.stdout;
}

function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      'out-dir': { type: 'string' }, themes: { type: 'string' },
      workshop: { type: 'string' }, 'workshop-row': { type: 'string', default: '0' },
      help: { type: 'boolean' },
    },
  });
  if (values.help) {
    console.log(usage);
    return;
  }
  if (process.platform !== 'win32') throw new Error('This screenshot tool requires Windows.');
  const requested = positionals.length ? [...new Set(positionals)] : names;
  for (const name of requested) {
    if (!names.includes(name)) throw new Error('Unknown screenshot: ' + name);
  }
  const row = values['workshop-row'];
  if (!/^\d+$/.test(row) || !Number.isSafeInteger(Number(row))) {
    throw new Error('--workshop-row must be a non-negative integer.');
  }

  console.log('Building isolated screenshot preview...');
  const build = run('cargo', ['test', '--locked', '--bin', 'codex-switch', '--no-run', '--message-format=json-render-diagnostics'], {
    stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 16 * 1024 * 1024,
  });
  const artifact = build.trim().split(/\r?\n/).map(line => JSON.parse(line)).find(message =>
    message.reason === 'compiler-artifact' && message.target.name === 'codex-switch'
    && message.profile.test && message.executable);
  if (!artifact) throw new Error('Cargo did not locate the preview executable.');

  const output = values['out-dir'] ? resolve(values['out-dir']) : join(root, 'docs');
  const staged = mkdtempSync(join(tmpdir(), 'codex-switch-readme-'));
  const cleanEnv = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !key.toUpperCase().startsWith('CODEX_SWITCH_PREVIEW_')));
  try {
    for (const name of requested) {
      console.log('Capturing ' + name + '...');
      const path = join(staged, name + '.png');
      const env = { ...cleanEnv, CODEX_SWITCH_PREVIEW_PNG: path };
      if (name.endsWith('-en')) env.CODEX_SWITCH_PREVIEW_EN = '1';
      if (name.startsWith('themes-')) {
        env.CODEX_SWITCH_PREVIEW_THEMES_DIR = values.themes
          ? resolve(values.themes) : join(homedir(), '.codex-switch', 'Themes');
      }
      if (name.startsWith('wallpaper-engine-')) {
        env.CODEX_SWITCH_PREVIEW_WORKSHOP_DIR = values.workshop ? resolve(values.workshop) : '';
        env.CODEX_SWITCH_PREVIEW_WORKSHOP_ROW = row;
      }
      run(artifact.executable, ['view::theme_controls::tests::main_panels_visual_smoke', '--exact', '--ignored', '--nocapture'], {
        env, stdio: 'inherit', timeout: 20_000,
      });
      if (!readFileSync(path).subarray(0, 8).equals(Buffer.from('89504e470d0a1a0a', 'hex'))) {
        throw new Error('Invalid PNG: ' + name);
      }
    }
    mkdirSync(output, { recursive: true });
    for (const name of requested) copyFileSync(join(staged, name + '.png'), join(output, name + '.png'));
    console.log('Updated ' + output + ' (' + requested.length + ' PNGs).');
  } finally {
    rmSync(staged, { recursive: true, force: true });
  }
}

try {
  main();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
