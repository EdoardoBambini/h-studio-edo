import assert from 'node:assert/strict';
import test from 'node:test';
import {mkdtemp, writeFile, symlink, rm} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {fileHash, runtimeFile, verifyTailscaleRuntime} from '../tailscale-runtime.mjs';
const lock = {version:'1.0.0', commit:'a'.repeat(40), recipeVersion:1};
const options = {platform:'darwin', arch:'arm64'};
async function fixture(work) {
  const root = await mkdtemp(path.join(os.tmpdir(), 'llama-deck-network-'));
  try {
    const files = {};
    for (const name of ['tailscale', 'tailscaled', 'LICENSE']) {
      await writeFile(path.join(root, name), name);
      files[name] = await fileHash(path.join(root, name));
    }
    const manifest = {schema:1, platform:'darwin', arch:'arm64', ...lock, files};
    const save = () => writeFile(path.join(root, 'runtime-manifest.json'), JSON.stringify(manifest));
    await save(); await work(root, manifest, save);
  } finally { await rm(root, {recursive:true, force:true}); }
}
test('pinned networking resources verify and tampered binaries or manifests fail', async () => fixture(async(root, manifest, save) => {
  assert.equal((await verifyTailscaleRuntime(root, lock, options)).version, lock.version);
  await writeFile(path.join(root, 'tailscaled'), 'modified');
  await assert.rejects(verifyTailscaleRuntime(root, lock, options), /verification failed/);
  await writeFile(path.join(root, 'tailscaled'), 'tailscaled');
  manifest.commit = 'b'.repeat(40); await save();
  await assert.rejects(verifyTailscaleRuntime(root, lock, options), /does not match/);
}));
test('networking verification rejects omitted executables and escaping paths', async() => fixture(async(root, manifest, save) => {
  delete manifest.files.tailscale; await save();
  await assert.rejects(verifyTailscaleRuntime(root, lock, options), /missing tailscale/);
  for (const relative of ['../other', '/absolute', 'dir/../file', 'dir\\file', 'dir//file', 'dir/./file']) assert.throws(() => runtimeFile(root, relative), /Invalid/);
}));
test('networking verification rejects symlink binaries and unsupported mac architecture', async() => fixture(async(root) => {
  await rm(path.join(root, 'tailscale')); await symlink('tailscaled', path.join(root, 'tailscale'));
  await assert.rejects(verifyTailscaleRuntime(root, lock, options), /verification failed/);
  await assert.rejects(verifyTailscaleRuntime(root, lock, {platform:'darwin',arch:'x64'}), /Apple silicon/);
  assert.equal(await verifyTailscaleRuntime(root, lock, {platform:'linux',arch:'x64'}), null);
}));
