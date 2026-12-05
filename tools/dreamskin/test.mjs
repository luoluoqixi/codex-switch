import { fileURLToPath } from 'node:url';
import { runRendererRuntimeTest } from './renderer-runtime.test.mjs';
import { runIntegrationTests } from './integration.test.mjs';
import { runPlaybackEffectsTests } from './playback-effects.test.mjs';
for (const relative of ['../../assets/dreamskin/', '../../assets/dreamskin/macos/']) {
  try {
    await runRendererRuntimeTest(fileURLToPath(new URL(relative, import.meta.url)));
    await runIntegrationTests(new URL(relative, import.meta.url));
    await runPlaybackEffectsTests(new URL(relative, import.meta.url));
  } catch (error) {
    const lines = text => String(text).split(String.fromCharCode(10));
    console.error(lines(error.message)[0], error.expected ?? '',
      lines(error.stack).filter(line => line.trimStart().startsWith('at ')).slice(0, 3).join(String.fromCharCode(10)));
    process.exitCode = 1;
    break;
  }
}
