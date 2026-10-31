import assert from 'node:assert/strict';
import {mkdtemp, mkdir, readFile, writeFile, symlink, rm} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {createHash} from 'node:crypto';
import test from 'node:test';
import {refreshRuntimeManifest, verifyRuntimePrefix} from '../normalize-linux-appimage.mjs';

const lock = {commit:'pinned-engine',recipeVersion:3};
async function fixture(work) {
  const temporary = await mkdtemp(path.join(os.tmpdir(), 'ld-appimage-manifest-'));
  try {
    const directory = path.join(temporary, 'runtimes');
    await mkdir(path.join(directory, 'cpu'), {recursive:true});
    await writeFile(path.join(directory, 'llama-server'), 'packaged-vulkan-elf');
    await writeFile(path.join(directory, 'cpu/llama-server'), 'packaged-cpu-elf');
    const manifest = {platform:'linux',arch:'x64',...lock,backend:'vulkan',fallback:{backend:'cpu',executable:'cpu/llama-server'},files:{'llama-server':'before-linuxdeploy','cpu/llama-server':'before-linuxdeploy'}};
    const file = path.join(directory, 'runtime-manifest.json');
    await writeFile(file, JSON.stringify(manifest));
    await work({temporary,directory,file,manifest});
  } finally { await rm(temporary, {recursive:true,force:true}); }
}
test('packaging refreshes declared hashes while retaining engine and fallback identity', async () => fixture(async ({file,directory,manifest}) => {
  assert.deepEqual(await refreshRuntimeManifest(file, lock), ['llama-server','cpu/llama-server']);
  const normalized = JSON.parse(await readFile(file,'utf8'));
  const {files: oldFiles, ...identity} = manifest;
  const {files, ...resultIdentity} = normalized;
  assert.deepEqual(resultIdentity, identity);
  for (const name of Object.keys(oldFiles)) assert.equal(files[name], createHash('sha256').update(await readFile(path.join(directory,name))).digest('hex'));
}));
test('wrong engine identity is rejected rather than normalized', async () => fixture(async ({file}) => {
  await assert.rejects(refreshRuntimeManifest(file, {...lock,commit:'different'}), /pinned/);
}));
test('manifest cannot read traversal paths or symlinks outside runtime resources', async () => fixture(async ({file,directory,temporary,manifest}) => {
  await writeFile(path.join(temporary,'outside'), 'outside');
  for (const relative of ['../outside','linked']) {
    if (relative === 'linked') await symlink(path.join(temporary,'outside'),path.join(directory,'linked'));
    await writeFile(file, JSON.stringify({...manifest, files:{[relative]:'old'}}));
    await assert.rejects(refreshRuntimeManifest(file,lock), /Unsafe/);
  }
}));

test('repacking may refresh AppImage digest metadata but cannot replace runtime loader code', () => {
  const original = Buffer.alloc(512);
  Buffer.from('7f454c460201','hex').copy(original);
  original.writeBigUInt64LE(128n,40);
  original.writeUInt16LE(64,58);
  original.writeUInt16LE(2,60);
  original.writeUInt16LE(0,62);
  original.writeBigUInt64LE(300n,128+24);
  original.writeUInt32LE(1,192);
  original.writeBigUInt64LE(400n,192+24);
  original.writeBigUInt64LE(16n,192+32);
  original.write('\0.digest_md5\0',300);
  const packed = Buffer.from(original);
  packed.fill(42,400,416);
  verifyRuntimePrefix(original,packed);
  packed[64]=1;
  assert.throws(() => verifyRuntimePrefix(original,packed), /loader/);
});
