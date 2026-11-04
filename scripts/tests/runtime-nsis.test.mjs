import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {nsisLiteral, payloadScript, run} from '../test-runtime-nsis.mjs';

test('NSIS payload literals preserve Windows paths without interpreting script variables', () => {
  assert.equal(nsisLiteral('C:\\User $name\\runtime'), 'C:\\User $$name\\runtime');
  assert.equal(nsisLiteral('a"b'), 'a$\\"b');
  assert.throws(() => nsisLiteral('directory\nSectionEnd'), /control characters/);
});

test('NSIS probe shares the production non-solid override and extracts only beside its disposable installer', async () => {
  const hooks = 'C:\\source\\installer-hooks.nsh';
  const script = payloadScript('C:\\folder with spaces\\runtimes', hooks);
  assert.match(script, /^Unicode true\nSetCompressor \/SOLID lzma\n/);
  assert.ok(script.includes(`!include "${hooks}"`));
  assert.ok(script.includes('File /r "C:\\folder with spaces\\runtimes\\*"'));
  assert.ok(script.includes('SetOutPath "$EXEDIR\\extracted\\runtimes"'));
  assert.ok(script.includes('RequestExecutionLevel user'));
  assert.doesNotMatch(script, /^\s*(?:WriteReg\w*|CreateShortCut|Exec(?:Wait|Shell)?|Delete|RMDir)\b/m);
  const configuration = JSON.parse(await readFile(new URL('../../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
  assert.equal(configuration.bundle.windows.nsis.installerHooks, 'nsis/installer-hooks.nsh');
  const productionHook = await readFile(new URL('../../src-tauri/nsis/installer-hooks.nsh', import.meta.url), 'utf8');
  assert.match(productionHook, /^SetCompressor \/FINAL zlib$/m);
  assert.match(productionHook, /^SetCompressionLevel 6$/m);
  assert.doesNotMatch(productionHook, /SetCompressor[^\n]*\/SOLID/);
});

test('timed out packaging processes are stopped before reporting their original error', async () => {
  let timedOut;
  await assert.rejects(run(process.execPath, ['-e','setInterval(() => {}, 1000)'], {timeout:100}), error => {
    timedOut = error; return error.code === 'ETIMEDOUT' && /process tree was stopped/.test(error.message);
  });
  assert.ok(timedOut.pid > 0);
  assert.throws(() => process.kill(timedOut.pid, 0), error => error.code === 'ESRCH');
});
