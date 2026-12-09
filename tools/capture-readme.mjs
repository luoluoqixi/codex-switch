// 自动生成预览图到 docs 目录, 供 README.md 使用
// node tools/capture-readme.mjs --workshop-row 4
// 仅重拍 Antigravity: node tools/capture-readme.mjs antigravity-language-zh antigravity-themes-zh antigravity-wallpaper-engine-zh

import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const root = fileURLToPath(new URL('../', import.meta.url));
const defaultMaxWidth = '1500';
const jpegMaxBytes = 200_000;
const pages = ['profiles', 'themes', 'wallpaper-engine', 'antigravity-language', 'antigravity-themes', 'antigravity-wallpaper-engine'];
const names = pages.flatMap(page => ['zh', 'en'].map(language => page + '-' + language));
const usage = [
  'Usage: node tools/capture-readme.mjs [options] [screenshot ...]',
  'Screenshot names: ' + names.join(', ') + '. Defaults to all twelve.',
  '  --out-dir PATH       Output directory (default: docs)',
  '  --themes PATH        Themes directory (default: ~/.codex-switch/Themes)',
  '  --workshop PATH      Wallpaper Engine directory (default: auto-detect)',
  '  --workshop-row N     First visible grid row, zero-based (default: 0)',
  '  --max-width N        JPEG width limit (default: ' + defaultMaxWidth + ' px; 0 outputs original PNGs)',
  '  --from-pngs PATH     Compress existing named PNGs instead of capturing again',
  '  JPEGs are limited to ' + jpegMaxBytes / 1000 + ' KB each.',
  '  --help               Show this message',
].join('\n');

function run(command, args, options) {
  const result = spawnSync(command, args, { cwd: root, encoding: 'utf8', ...options });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(command + ' exited with ' + (result.signal ?? result.status));
  return result.stdout;
}

function prepareScreenshot(path, jpeg, maxWidth) {
  const original = readFileSync(path);
  if (original.length < 24 || !original.subarray(0, 8).equals(Buffer.from('89504e470d0a1a0a', 'hex'))) {
    throw new Error('Invalid PNG: ' + path);
  }
  if (maxWidth === 0) return;

  // Use the Windows image encoder so the screenshot tool needs no npm packages.
  const script = `
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    Add-Type -AssemblyName System.Drawing
    $codec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
    $source = [System.Drawing.Image]::FromFile($env:CAPTURE_IMAGE_SOURCE)
    try {
      $width = [int][Math]::Min($source.Width, [long]$env:CAPTURE_IMAGE_WIDTH)
      $limit = [int]$env:CAPTURE_JPEG_MAX_BYTES
      while ($true) {
        $height = [Math]::Max(1, [int][Math]::Round($source.Height * $width / $source.Width))
        $bitmap = [System.Drawing.Bitmap]::new($width, $height, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
        try {
          $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
          try {
            $graphics.Clear([System.Drawing.Color]::White)
            $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
            $graphics.DrawImage($source, 0, 0, $width, $height)
          } finally { $graphics.Dispose() }
          foreach ($quality in 92, 87, 82, 77, 72, 67) {
            $params = [System.Drawing.Imaging.EncoderParameters]::new(1)
            $encoded = [System.IO.MemoryStream]::new()
            try {
              $params.Param[0] = [System.Drawing.Imaging.EncoderParameter]::new([System.Drawing.Imaging.Encoder]::Quality, [long]$quality)
              $bitmap.Save($encoded, $codec, $params)
              if ($encoded.Length -le $limit) {
                [System.IO.File]::WriteAllBytes($env:CAPTURE_IMAGE_DEST, $encoded.ToArray())
                exit 0
              }
            } finally {
              $encoded.Dispose()
              $params.Dispose()
            }
          }
        } finally { $bitmap.Dispose() }
        if ($width -eq 1) { throw 'Could not fit screenshot under its JPEG size limit.' }
        $width = [Math]::Max(1, [int][Math]::Floor($width * 0.85))
      }
    } finally { $source.Dispose() }
  `;
  run('powershell.exe', ['-NoProfile', '-NonInteractive', '-EncodedCommand', Buffer.from(script, 'utf16le').toString('base64')], {
    env: { ...process.env, CAPTURE_IMAGE_SOURCE: path, CAPTURE_IMAGE_DEST: jpeg,
      CAPTURE_IMAGE_WIDTH: String(maxWidth), CAPTURE_JPEG_MAX_BYTES: String(jpegMaxBytes) },
    stdio: ['ignore', 'ignore', 'inherit'],
  });
  console.log('  PNG -> JPEG: ' + Math.round(original.length / 1000) + ' KB -> ' + Math.round(statSync(jpeg).size / 1000) + ' KB');
}

function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      'out-dir': { type: 'string' }, themes: { type: 'string' },
      workshop: { type: 'string' }, 'workshop-row': { type: 'string', default: '0' },
      'max-width': { type: 'string', default: defaultMaxWidth },
      'from-pngs': { type: 'string' },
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
  const maxWidth = Number(values['max-width']);
  if (!/^\d+$/.test(values['max-width']) || !Number.isSafeInteger(maxWidth)) {
    throw new Error('--max-width must be a non-negative integer.');
  }

  const output = values['out-dir'] ? resolve(values['out-dir']) : join(root, 'docs');
  const extension = maxWidth === 0 ? '.png' : '.jpg';
  const staged = mkdtempSync(join(tmpdir(), 'codex-switch-readme-'));
  try {
    if (values['from-pngs']) {
      for (const name of requested) {
        const path = join(staged, name + '.png');
        copyFileSync(resolve(values['from-pngs'], name + '.png'), path);
        prepareScreenshot(path, join(staged, name + '.jpg'), maxWidth);
      }
    } else {
      captureScreenshots(requested, staged, values, maxWidth);
    }
    mkdirSync(output, { recursive: true });
    for (const name of requested) copyFileSync(join(staged, name + extension), join(output, name + extension));
    console.log('Updated ' + output + ' (' + requested.length + (maxWidth === 0 ? ' PNGs).' : ' JPEGs).'));
  } finally {
    rmSync(staged, { recursive: true, force: true });
  }
}

function captureScreenshots(requested, staged, values, maxWidth) {
  console.log('Building isolated screenshot preview...');
  const build = run('cargo', ['test', '--locked', '--bin', 'codex-switch', '--no-run', '--message-format=json-render-diagnostics'], {
    stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 16 * 1024 * 1024,
  });
  const artifact = build.trim().split(/\r?\n/).map(line => JSON.parse(line)).find(message =>
    message.reason === 'compiler-artifact' && message.target.name === 'codex-switch'
    && message.profile.test && message.executable);
  if (!artifact) throw new Error('Cargo did not locate the preview executable.');

  const cleanEnv = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !key.toUpperCase().startsWith('CODEX_SWITCH_PREVIEW_')));
  for (const name of requested) {
    console.log('Capturing ' + name + '...');
    const path = join(staged, name + '.png');
    const env = { ...cleanEnv, CODEX_SWITCH_PREVIEW_PNG: path };
    if (name.endsWith('-en')) env.CODEX_SWITCH_PREVIEW_EN = '1';
    if (name.startsWith('themes-') || name.startsWith('antigravity-themes-')) {
      env.CODEX_SWITCH_PREVIEW_THEMES_DIR = values.themes
        ? resolve(values.themes) : join(homedir(), '.codex-switch', 'Themes');
    }
    if (name.startsWith('wallpaper-engine-') || name.startsWith('antigravity-wallpaper-engine-')) {
      env.CODEX_SWITCH_PREVIEW_WORKSHOP_DIR = values.workshop ? resolve(values.workshop) : '';
      env.CODEX_SWITCH_PREVIEW_WORKSHOP_ROW = values['workshop-row'];
    }
    if (name.startsWith('antigravity-')) {
      // Isolated fixture: Antigravity's session is inert and never connects to a real instance.
      env.CODEX_SWITCH_PREVIEW_TARGET = 'antigravity';
      env.CODEX_SWITCH_PREVIEW_AG_MODE = name.startsWith('antigravity-language-') ? 'language'
        : name.startsWith('antigravity-wallpaper-engine-') ? 'wallpaper-engine' : 'themes';
    }
    run(artifact.executable, ['targets::codex::view::theme_controls::tests::main_panels_visual_smoke', '--exact', '--ignored', '--nocapture'], {
      env, stdio: 'inherit', timeout: 20_000,
    });
    prepareScreenshot(path, join(staged, name + '.jpg'), maxWidth);
  }
}

try {
  main();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
