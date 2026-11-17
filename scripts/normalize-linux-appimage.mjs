import fs from 'node:fs/promises';
import {createReadStream} from 'node:fs';
import crypto from 'node:crypto';
import os from 'node:os';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const hash = async file => {
  const digest = crypto.createHash('sha256');
  for await (const bytes of createReadStream(file)) digest.update(bytes);
  return digest.digest('hex');
};
function run(binary, args, cwd, env = {}) {
  const result = spawnSync(binary, args, {cwd, env:{...process.env, ...env}, encoding:'utf8', maxBuffer:32 * 1024 * 1024});
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${path.basename(binary)} failed (${result.status}): ${(result.stderr || result.stdout || '').slice(-16000)}`);
  return result.stdout.trim();
}
async function filesUnder(directory) {
  const files = [];
  for (const item of await fs.readdir(directory, {withFileTypes:true})) {
    const file = path.join(directory, item.name);
    if (item.isDirectory()) files.push(...await filesUnder(file));
    else files.push(file);
  }
  return files;
}
export async function refreshRuntimeManifest(manifestPath, lock) {
  const directory = path.dirname(manifestPath);
  const manifest = JSON.parse(await fs.readFile(manifestPath, 'utf8'));
  if (manifest.platform !== 'linux' || manifest.arch !== 'x64' || manifest.commit !== lock.commit || manifest.recipeVersion !== lock.recipeVersion) {
    throw new Error('AppImage inference runtime does not match the pinned Linux build.');
  }
  if (!manifest.files || !Object.keys(manifest.files).length) throw new Error('AppImage runtime manifest has no file inventory.');
  const changes = [];
  for (const relative of Object.keys(manifest.files)) {
    const file = path.resolve(directory, relative);
    const resolved = await fs.realpath(file);
    if (!relative || path.isAbsolute(relative) || !file.startsWith(directory + path.sep) || !resolved.startsWith(await fs.realpath(directory) + path.sep) || !(await fs.lstat(file)).isFile()) {
      throw new Error(`Unsafe AppImage runtime manifest path: ${relative}`);
    }
    const sha256 = await hash(file);
    if (manifest.files[relative] !== sha256) changes.push(relative);
    manifest.files[relative] = sha256;
  }
  // linuxdeploy changes ELF RUNPATH during packaging. Only the inventory hashes
  // change here; engine pin, backend, architecture and fallback metadata remain.
  await fs.writeFile(manifestPath, JSON.stringify(manifest, null, 2) + '\n');
  return changes;
}
/** The image inventory is bound into Rust at compile time. Unlike llama's
 * inventory it must remain byte-identical; undo ELF rewriting instead. */
export async function restoreImageRuntime(directory, source, lock) {
  for (const root of [directory, source]) {
    if (!(await fs.lstat(root)).isDirectory()) throw new Error('Invalid AppImage image runtime directory.');
  }
  const manifestName = 'runtime-manifest.json';
  const manifestFile = path.join(source, manifestName);
  const metadata = await fs.lstat(manifestFile);
  if (!metadata.isFile() || metadata.size > 8192) throw new Error('Invalid source image runtime manifest.');
  const manifestBytes = await fs.readFile(manifestFile);
  const manifest = JSON.parse(manifestBytes);
  const names = ['LICENSE', 'THIRD-PARTY-NOTICES.txt', 'cpu/sd-cli', 'vulkan/sd-cli'];
  if (manifest.schema !== 1 || manifest.platform !== 'linux' || manifest.arch !== 'x64'
      || manifest.commit !== lock.commit || manifest.recipeVersion !== lock.recipeVersion
      || !manifest.files || Object.keys(manifest.files).length !== names.length
      || !names.every(name => /^[a-f0-9]{64}$/.test(manifest.files[name] || ''))) {
    throw new Error('Source image runtime does not match the pinned complete Linux build.');
  }
  const packagedManifest = path.join(directory, manifestName);
  if (!(await fs.lstat(packagedManifest)).isFile()
      || !(await fs.readFile(packagedManifest)).equals(manifestBytes)) {
    throw new Error('AppImage image runtime manifest differs from the compiled source inventory.');
  }
  const declared = new Set([...names, manifestName, '.gitkeep']);
  for (const file of await filesUnder(directory)) {
    if (!declared.has(path.relative(directory, file))) throw new Error('AppImage image runtime contains an unexpected file.');
  }
  const verified = [];
  for (const name of names) {
    for (const root of [source, directory]) {
      const file = path.join(root, name);
      const metadata = await fs.lstat(file);
      if (!metadata.isFile() || metadata.size === 0 || metadata.size > 128 * 1024 ** 2
          || !(await fs.realpath(file)).startsWith(await fs.realpath(root) + path.sep)) {
        throw new Error(`Unsafe AppImage image runtime file: ${name}`);
      }
    }
    const file = path.join(source, name);
    if (await hash(file) !== manifest.files[name]) throw new Error(`Source image runtime integrity check failed: ${name}`);
    const mode = (await fs.stat(file)).mode & 0o777;
    const changed = await hash(path.join(directory, name)) !== manifest.files[name]
      || name.endsWith('/sd-cli') && ((await fs.stat(path.join(directory, name))).mode & 0o777) !== mode;
    if (changed && !name.endsWith('/sd-cli')) throw new Error(`AppImage changed image runtime metadata: ${name}`);
    verified.push({name, changed, mode});
  }
  const changes = [];
  for (const {name, changed, mode} of verified) {
    const target = path.join(directory, name);
    if (changed) { await fs.copyFile(path.join(source, name), target); changes.push(name); }
    if (name.endsWith('/sd-cli')) await fs.chmod(target, mode);
    if (await hash(target) !== manifest.files[name]) throw new Error(`Cannot restore the compiled image runtime: ${name}`);
  }
  return changes;
}
async function verifyRuntimeManifest(manifestPath, expected) {
  const manifest = JSON.parse(await fs.readFile(manifestPath, 'utf8'));
  if (JSON.stringify(manifest) !== JSON.stringify(expected)) throw new Error('Repacked AppImage runtime metadata changed.');
  for (const [relative, sha256] of Object.entries(manifest.files)) {
    if (await hash(path.join(path.dirname(manifestPath), relative)) !== sha256) throw new Error(`Repacked AppImage runtime hash is stale: ${relative}`);
  }
}
async function snapshot(directory) {
  const result = {};
  for (const file of (await filesUnder(directory)).sort()) {
    const stat = await fs.lstat(file);
    result[path.relative(directory, file)] = stat.isSymbolicLink()
      ? {link:await fs.readlink(file)}
      : {sha256:await hash(file), mode:stat.mode & 0o7777};
  }
  return result;
}
async function findAppimagetool(temporary, explicit, toolsDirectory) {
  if (explicit) return path.resolve(explicit);
  const cache = toolsDirectory || path.join(process.env.XDG_CACHE_HOME || path.join(os.homedir(), '.cache'), 'tauri');
  const candidates = (await fs.readdir(cache)).filter(name => name === 'linuxdeploy-plugin-appimage.AppImage' || /^linuxdeploy-.*\.AppImage$/.test(name)).sort((a,b) => Number(b.startsWith('linuxdeploy-plugin')) - Number(a.startsWith('linuxdeploy-plugin')));
  for (const [index, name] of candidates.entries()) {
    const extraction = path.join(temporary, `builder-${index}`);
    await fs.mkdir(extraction);
    run(path.join(cache, name), ['--appimage-extract'], extraction);
    const tool = (await filesUnder(path.join(extraction, 'squashfs-root'))).find(file => path.basename(file) === 'appimagetool');
    if (tool) return tool;
  }
  throw new Error('Cannot locate appimagetool in the Tauri builder cache. Refusing to download or substitute a different packager.');
}
export function verifyRuntimePrefix(original, packed) {
  if (original.length !== packed.length || original.subarray(0, 6).toString('hex') !== '7f454c460201') throw new Error('Invalid AppImage ELF64 runtime prefix.');
  const sections = Number(original.readBigUInt64LE(40));
  const entrySize = original.readUInt16LE(58);
  const count = original.readUInt16LE(60);
  const namesIndex = original.readUInt16LE(62);
  if (entrySize < 64 || !count || namesIndex >= count || sections + entrySize * count > original.length) throw new Error('Invalid AppImage ELF section table.');
  const namesHeader = sections + entrySize * namesIndex;
  const namesOffset = Number(original.readBigUInt64LE(namesHeader + 24));
  let digest;
  for (let index = 0; index < count; ++index) {
    const section = sections + entrySize * index;
    const nameOffset = namesOffset + original.readUInt32LE(section);
    const end = original.indexOf(0, nameOffset);
    if (original.toString('utf8', nameOffset, end) === '.digest_md5') {
      digest = {start:Number(original.readBigUInt64LE(section + 24)), size:Number(original.readBigUInt64LE(section + 32))};
    }
  }
  if (!digest || digest.size !== 16 || digest.start + digest.size > original.length) throw new Error('Original AppImage runtime has no valid MD5 metadata section.');
  for (let index = 0; index < original.length; ++index) {
    if (original[index] !== packed[index] && (index < digest.start || index >= digest.start + digest.size)) throw new Error('AppImage repack changed the original runtime loader.');
  }
}
async function normalize(file, options, lock, imageLock) {
  file = path.resolve(file);
  const temporary = await fs.mkdtemp(path.join(path.dirname(file), '.normalize-appimage-'));
  try {
    const originalMode = (await fs.stat(file)).mode & 0o7777;
    await fs.chmod(file, originalMode | 0o100);
    const extracted = path.join(temporary, 'original');
    await fs.mkdir(extracted);
    run(file, ['--appimage-extract'], extracted);
    const appdir = path.join(extracted, 'squashfs-root');
    const before = await snapshot(appdir);
    const manifests = Object.keys(before).filter(relative => relative.endsWith('/runtimes/runtime-manifest.json'));
    if (manifests.length !== 1) throw new Error(`Expected one runtime manifest inside AppImage, found ${manifests.length}.`);
    const changedRuntimeFiles = await refreshRuntimeManifest(path.join(appdir, manifests[0]), lock);
    const imageManifests = Object.keys(before).filter(relative => relative.endsWith('/image-runtime/runtime-manifest.json'));
    if (imageManifests.length !== 1) throw new Error(`Expected one image runtime manifest inside AppImage, found ${imageManifests.length}.`);
    const imageDirectory = path.dirname(imageManifests[0]);
    const changedImages = await restoreImageRuntime(path.join(appdir, imageDirectory),
      path.join(root, 'src-tauri/resources/image-runtime'), imageLock);
    const permittedChanges = new Set([manifests[0], ...changedImages.map(name => path.join(imageDirectory, name))]);
    const after = await snapshot(appdir);
    for (const relative of Object.keys(before)) {
      if (!permittedChanges.has(relative) && JSON.stringify(before[relative]) !== JSON.stringify(after[relative])) throw new Error(`Normalization changed an unexpected AppImage file: ${relative}`);
    }
    const expectedManifest = JSON.parse(await fs.readFile(path.join(appdir, manifests[0]), 'utf8'));
    const offset = Number(run(file, ['--appimage-offset'], temporary));
    if (!Number.isSafeInteger(offset) || offset <= 0 || offset >= (await fs.stat(file)).size) throw new Error('Invalid original AppImage runtime offset.');
    const runtime = path.join(temporary, 'original-runtime');
    let originalPrefix;
    const source = await fs.open(file, 'r');
    try {
      const prefix = Buffer.alloc(offset);
      const {bytesRead} = await source.read(prefix, 0, offset, 0);
      if (bytesRead !== offset) throw new Error('Cannot read original AppImage runtime.');
      originalPrefix = prefix;
      await fs.writeFile(runtime, prefix);
    } finally { await source.close(); }
    const tool = await findAppimagetool(temporary, options.appimagetool, options.toolsDirectory);
    const output = path.join(temporary, 'normalized.AppImage');
    run(tool, ['--no-appstream', '--comp', 'zstd', '--runtime-file', runtime, appdir, output], path.dirname(tool), {ARCH:'x86_64', APPIMAGE_EXTRACT_AND_RUN:'1', NO_STRIP:'1'});
    await fs.chmod(output, originalMode | 0o100);
    if (Number(run(output, ['--appimage-offset'], temporary)) !== offset) throw new Error('AppImage runtime prefix size changed.');
    const packed = await fs.open(output, 'r');
    try {
      const prefix = Buffer.alloc(offset);
      if ((await packed.read(prefix, 0, offset, 0)).bytesRead !== offset) throw new Error('Cannot read repacked AppImage runtime.');
      verifyRuntimePrefix(originalPrefix, prefix);
    } finally { await packed.close(); }
    const check = path.join(temporary, 'verification');
    await fs.mkdir(check);
    run(output, ['--appimage-extract'], check);
    const verified = path.join(check, 'squashfs-root');
    if (JSON.stringify(after) !== JSON.stringify(await snapshot(verified))) throw new Error('AppImage packager changed files after manifest normalization.');
    await verifyRuntimeManifest(path.join(verified, manifests[0]), expectedManifest);
    await fs.rename(output, file);
    console.log(`AppImage runtime inventories verified: ${path.basename(file)} (${changedRuntimeFiles.length} text hashes refreshed; ${changedImages.length} image executables restored to compiled inventory).`);
  } finally {
    await fs.rm(temporary, {recursive:true, force:true});
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.platform !== 'linux' || process.arch !== 'x64') throw new Error('AppImage normalization requires native Linux x64.');
  const args = process.argv.slice(2);
  const options = {};
  const files = [];
  for (let i = 0; i < args.length; ++i) {
    if (args[i] === '--appimagetool') options.appimagetool = args[++i];
    else if (args[i] === '--tools-dir') options.toolsDirectory = args[++i];
    else if (args[i] === '--lock') options.lock = args[++i];
    else if (args[i].startsWith('--')) throw new Error(`Unknown argument: ${args[i]}`);
    else files.push(args[i]);
  }
  if (!files.length) files.push(...(await filesUnder(path.join(root, 'src-tauri/target/release/bundle/appimage'))).filter(file => file.endsWith('.AppImage')));
  if (!files.length) throw new Error('No AppImage package found to normalize.');
  const lock = JSON.parse(await fs.readFile(options.lock || path.join(root, 'runtime.lock.json'), 'utf8'));
  const imageLock = JSON.parse(await fs.readFile(path.join(root, 'image.runtime.lock.json'), 'utf8'));
  for (const file of files) await normalize(file, options, lock, imageLock);
}
