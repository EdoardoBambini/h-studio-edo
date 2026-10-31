import {createHash} from 'node:crypto';
import {createReadStream} from 'node:fs';
import {lstat, readFile} from 'node:fs/promises';
import path from 'node:path';

export async function fileHash(file) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest('hex');
}
export function runtimeFile(directory, relative) {
  if (typeof relative !== 'string' || !relative || relative.includes('\\') || relative.includes('\0') || relative.split('/').some(part => !part || part === '.' || part === '..')) throw Error('Invalid Tailscale runtime path.');
  const result = path.resolve(directory, relative);
  if (!result.startsWith(path.resolve(directory) + path.sep)) throw Error('Invalid Tailscale runtime path.');
  return result;
}
export async function verifyTailscaleRuntime(directory, lock, {platform = process.platform, arch = process.arch} = {}) {
  if (platform !== 'darwin') return null;
  if (arch !== 'arm64') throw Error('The macOS source build supports Apple silicon.');
  const manifest = JSON.parse(await readFile(path.join(directory, 'runtime-manifest.json'), 'utf8'));
  if (manifest.schema !== 1 || manifest.platform !== platform || manifest.arch !== arch || manifest.commit !== lock.commit || manifest.version !== lock.version || manifest.recipeVersion !== lock.recipeVersion) throw Error('Bundled Tailscale runtime does not match this build.');
  for (const required of ['tailscale', 'tailscaled', 'LICENSE']) if (!manifest.files?.[required]) throw Error(`Tailscale runtime is missing ${required}.`);
  for (const [relative, expected] of Object.entries(manifest.files)) {
    if (typeof expected !== 'string' || !/^[a-f0-9]{64}$/.test(expected)) throw Error('Invalid Tailscale runtime checksum.');
    const file = runtimeFile(directory, relative);
    const stat = await lstat(file);
    if (!stat.isFile() || stat.isSymbolicLink() || stat.size > 128 * 1024 * 1024 || await fileHash(file) !== expected) throw Error(`Tailscale runtime verification failed: ${relative}`);
  }
  return manifest;
}
