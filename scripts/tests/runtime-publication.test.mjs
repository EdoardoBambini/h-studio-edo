import test from 'node:test';
import assert from 'node:assert/strict';
import {lookupRuntimeRelease, publishRuntimeModules, verifyModuleAssets} from '../publish-runtime-modules.mjs';

const tag = 'runtime-b12167-r4-policy-v1';
const expected = ['linux', 'win32'].map(platform => ({name: `hstudio-vulkan-policy-${platform}-x64.tar.gz`, path: `/checked/${platform}.tar.gz`, size: 123, sha256: platform === 'linux' ? 'a'.repeat(64) : 'b'.repeat(64)}));
const release = draft => ({tag_name: tag, draft, prerelease: false, assets: expected.map(file => ({name: file.name, size: file.size, digest: `sha256:${file.sha256}`}))});

test('runtime lookup resolves a draft through its release ID', () => {
  const apiUrl = 'https://api.github.com/repos/owner/repo/releases/123';
  const calls = [];
  const draft = release(true);
  const command = args => {
    calls.push(args);
    return args[0] === 'release' ? `${apiUrl}\n` : JSON.stringify(draft);
  };
  assert.deepEqual(lookupRuntimeRelease(command, tag), draft);
  assert.deepEqual(calls, [['release', 'view', tag, '--json', 'apiUrl', '--jq', '.apiUrl'], ['api', apiUrl]]);
  assert.equal(lookupRuntimeRelease(() => { throw Object.assign(new Error(), {stderr: 'release not found\n'}); }, tag), null);
});

test('runtime publication requires both exact asset names, lengths and digests', () => {
  verifyModuleAssets(release(false), expected, {tag, draft: false});
  for (const changed of [null, {...release(false), tag_name: 'wrong'}, {...release(false), draft: true}, {...release(false), prerelease: true}, {...release(false), assets: []}, {...release(false), assets: [...release(false).assets, release(false).assets[0]]}])
    assert.throws(() => verifyModuleAssets(changed, expected, {tag, draft: false}));
  for (const change of [{name: 'wrong'}, {size: 124}, {digest: 'sha256:wrong'}]) {
    const modified = release(false); Object.assign(modified.assets[0], change);
    assert.throws(() => verifyModuleAssets(modified, expected, {tag, draft: false}));
  }
});

test('partial upload stays a draft and retry repairs it before publication', async () => {
  let saved = null; const calls = [];
  const command = async args => {
    calls.push(args);
    if (args[1] === 'create') saved = {...release(true), assets: []};
    if (args[1] === 'upload') { saved = {...release(true), assets: release(true).assets.slice(0, 1)}; throw Error('Upload interrupted'); }
  };
  const base = {tag, commit: 'c'.repeat(40), expected, lookup: async () => saved, log: () => {}};
  await assert.rejects(publishRuntimeModules({...base, command}), /interrupted/);
  assert.equal(saved.draft, true); assert.ok(!calls.some(args => args[1] === 'edit'));
  calls.length = 0;
  await publishRuntimeModules({...base, command: async args => {
    calls.push(args);
    if (args[1] === 'upload') saved = release(true);
    if (args[1] === 'edit') saved = release(false);
  }});
  assert.deepEqual(calls.map(args => args[1]), ['upload', 'edit']);
  verifyModuleAssets(saved, expected, {tag, draft: false});
});

test('immutable published modules are reused only after exact verification', async () => {
  const args = {tag, commit: 'c'.repeat(40), expected, lookup: async () => release(false), command: async () => assert.fail('Published release must not be changed'), log: () => {}};
  await publishRuntimeModules(args);
  await assert.rejects(publishRuntimeModules({...args, lookup: async () => ({...release(false), assets: []})}), /exact native archives/);
});

test('a successful command with incomplete uploaded assets never publishes', async () => {
  let writes = 0;
  await assert.rejects(publishRuntimeModules({tag, commit: 'c'.repeat(40), expected,
    lookup: async () => ({...release(true), assets: []}), log: () => {},
    command: async args => { writes++; assert.equal(args[1], 'upload'); },
  }), /exact native archives/);
  assert.equal(writes, 1);
});
