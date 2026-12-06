import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const versionFiles = [
  ['Cargo.toml', /^(\[package\]\r?\nname = "codex-switch"\r?\nversion = ")([^"\r\n]+)"/gm],
  ['Cargo.lock', /^(\[\[package\]\]\r?\nname = "codex-switch"\r?\nversion = ")([^"\r\n]+)"/gm],
];

function versionParts(version) {
  if (version.trim() !== version || !/^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/.test(version)) {
    throw new Error('Use a stable version in MAJOR.MINOR.PATCH format.');
  }
  const limits = [255, 255, 65535];
  const values = version.split('.').map(Number);
  if (values.some((value, i) => value > limits[i])) {
    throw new Error('Windows MSI supports versions up to 255.255.65535.');
  }
  return values;
}

function readVersions(directory) {
  const files = versionFiles.map(([name, pattern]) => {
    const path = resolve(directory, name);
    const text = readFileSync(path, 'utf8');
    const [match, extra] = text.matchAll(pattern);
    if (!match || extra) throw new Error('Expected one codex-switch version in ' + name);
    return { name, path, text, version: match[2], start: match.index + match[1].length };
  });
  if (files[0].version !== files[1].version) {
    throw new Error('Cargo.toml and Cargo.lock versions do not match.');
  }
  return files;
}

export function checkTag(tag, directory = root) {
  if (!tag.startsWith('v')) throw new Error('Expected a vMAJOR.MINOR.PATCH tag.');
  versionParts(tag.slice(1));
  const [{ version }] = readVersions(directory);
  if (tag !== 'v' + version) throw new Error('Tag ' + tag + ' does not match Cargo version ' + version + '.');
}

function runGit(directory, ...args) {
  return execFileSync('git', args, { cwd: directory, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] });
}

function requireCleanBranch(git) {
  if (!git('branch', '--show-current').trim()) {
    throw new Error('Check out a branch before preparing a release.');
  }
  if (git('status', '--porcelain', '--untracked-files=all').trim()) {
    throw new Error('Commit or stash existing changes before preparing a release.');
  }
}

function pushCommand(tag) {
  return 'git push --atomic origin HEAD refs/tags/' + tag;
}

export function retagRelease(version, directory = root, git = runGit.bind(null, directory)) {
  const tag = 'v' + version;
  checkTag(tag, directory);
  requireCleanBranch(git);

  const ref = 'refs/tags/' + tag;
  const previous = git('tag', '--list', '--format=%(objectname)', tag).trim();
  if (previous) git('tag', '-d', tag);
  try {
    git('tag', '-a', tag, '-m', 'Release ' + tag, 'HEAD');
  } catch (error) {
    if (!previous) throw error;
    try {
      git('update-ref', ref, previous, '');
    } catch (restoreError) {
      throw new Error('Could not recreate ' + tag + ' or restore it to ' + previous + '.', { cause: restoreError });
    }
    throw new Error('Could not recreate ' + tag + '; the original tag was restored.', { cause: error });
  }
  return pushCommand(tag);
}

export function prepareRelease(version, directory = root, git = runGit.bind(null, directory)) {
  const next = versionParts(version);
  const files = readVersions(directory);
  const previous = versionParts(files[0].version);
  const firstChange = next.findIndex((value, i) => value !== previous[i]);
  if (firstChange === -1 || next[firstChange] < previous[firstChange]) {
    throw new Error('Version must be greater than ' + files[0].version + '.');
  }
  requireCleanBranch(git);
  const tag = 'v' + version;
  if (git('tag', '--list', tag).trim()) throw new Error('Tag already exists: ' + tag);

  for (const { path, text, start, version: old } of files) {
    writeFileSync(path, text.slice(0, start) + version + text.slice(start + old.length));
  }
  git('commit', '--only', '-m', 'release: ' + tag, '--', ...files.map(({ name }) => name));
  try {
    git('tag', '-a', tag, '-m', 'Release ' + tag);
  } catch (error) {
    throw new Error('The release commit was created, but tagging failed. Fix the Git error and tag that commit as ' + tag + '.', { cause: error });
  }
  return pushCommand(tag);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const args = process.argv.slice(2);
    if (args.length === 2 && args[0] === '--check-tag') {
      checkTag(args[1]);
      console.log('Version files match ' + args[1] + '.');
    } else if (args.length === 2 && args[0] === '--retag') {
      const command = retagRelease(args[1]);
      console.log('Local tag recreated at HEAD. Delete the old remote tag manually before running:\n' + command);
    } else if (args.length === 1 && !args[0].startsWith('-')) {
      const command = prepareRelease(args[0]);
      console.log('Version committed and tagged locally. To publish:\n' + command);
    } else {
      console.log('Usage: node tools/release.mjs MAJOR.MINOR.PATCH');
      console.log('       node tools/release.mjs --retag MAJOR.MINOR.PATCH');
      if (args.length && !(args.length === 1 && ['--help', '-h'].includes(args[0]))) process.exitCode = 1;
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
