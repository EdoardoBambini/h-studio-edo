import assert from 'node:assert/strict';
import test from 'node:test';
import {nsisLiteral, payloadScript} from '../test-runtime-nsis.mjs';

test('NSIS payload literals preserve Windows paths without interpreting script variables', () => {
  assert.equal(nsisLiteral('C:\\User $name\\runtime'), 'C:\\User $$name\\runtime');
  assert.equal(nsisLiteral('a"b'), 'a$\\"b');
  assert.throws(() => nsisLiteral('directory\nSectionEnd'), /control characters/);
});

test('NSIS probe uses solid LZMA and extracts only beside its disposable installer', () => {
  const script = payloadScript('C:\\folder with spaces\\runtimes');
  assert.match(script, /^Unicode true\nSetCompressor \/SOLID lzma\n/);
  assert.ok(script.includes('File /r "C:\\folder with spaces\\runtimes\\*"'));
  assert.ok(script.includes('SetOutPath "$EXEDIR\\extracted\\runtimes"'));
  assert.ok(script.includes('RequestExecutionLevel user'));
  assert.doesNotMatch(script, /^\s*(?:WriteReg\w*|CreateShortCut|Exec(?:Wait|Shell)?|Delete|RMDir)\b/m);
});
