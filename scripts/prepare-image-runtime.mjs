#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { chmod, copyFile, lstat, mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { fileHash } from './tailscale-runtime.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const lock = JSON.parse(await readFile(path.join(root, 'image.runtime.lock.json'), 'utf8'));
const resources = path.join(root, 'src-tauri', 'resources');
const directory = path.join(resources, 'image-runtime');
const buildRoot = process.env.GITHUB_ACTIONS === 'true' && process.env.RUNNER_TEMP
  ? path.join(process.env.RUNNER_TEMP, 'hstudio-image-runtime')
  : path.join(root, '.runtime-build', 'images');
const source = path.join(buildRoot, 'stable-diffusion.cpp');
const args = process.argv.slice(2);
const verifyOnly = args.includes('--verify');
const cpuOnly = args.includes('--cpu-only');
const platform = process.platform;
const arch = process.arch;
const windows = platform === 'win32';
const mac = platform === 'darwin';
const supported = mac && arch === 'arm64' || ['linux', 'win32'].includes(platform) && arch === 'x64';
if (!supported) throw Error('The image runtime is available for Linux/Windows x64 and Apple silicon.');
const executable = windows ? 'sd-cli.exe' : 'sd-cli';
const backends = mac ? ['metal'] : cpuOnly ? ['cpu'] : ['cpu', 'vulkan'];
const expectedFiles = ['LICENSE', 'THIRD-PARTY-NOTICES.txt', ...backends.map(backend => `${backend}/${executable}`)];

async function exists(file) {
  try { return (await lstat(file)).isFile(); } catch { return false; }
}
async function verify(target) {
  const metadata = await lstat(path.join(target, 'runtime-manifest.json'));
  if (!metadata.isFile() || metadata.size > 8192) throw Error('Invalid image runtime manifest.');
  const manifest = JSON.parse(await readFile(path.join(target, 'runtime-manifest.json'), 'utf8'));
  if (manifest.schema !== 1 || manifest.commit !== lock.commit || manifest.recipeVersion !== lock.recipeVersion ||
      manifest.platform !== platform || manifest.arch !== arch) throw Error('Bundled image engine does not match this hStudio build.');
  for (const name of expectedFiles) {
    const hash = manifest.files?.[name];
    const file = path.join(target, name);
    const metadata = await lstat(file);
    if (typeof hash !== 'string' || !/^[a-f0-9]{64}$/.test(hash) || !metadata.isFile() || metadata.size === 0 ||
        metadata.size > 128 * 1024 ** 2 || await fileHash(file) !== hash) throw Error(`Image engine integrity verification failed: ${name}`);
  }
  return manifest;
}

function run(command, params, options = {}) {
  const result = spawnSync(command, params, { stdio: 'inherit', windowsHide: true, ...options });
  if (result.error) throw result.error;
  if (result.status !== 0) throw Error(`${command} exited with ${result.status ?? result.signal}.`);
  return result.stdout;
}

async function acquireSource() {
  if (!/^[a-f0-9]{40}$/.test(lock.commit) || lock.repository !== 'https://github.com/leejet/stable-diffusion.cpp.git') {
    throw Error('Invalid stable-diffusion.cpp source pin.');
  }
  await mkdir(source, {recursive: true});
  if (!await exists(path.join(source, '.git', 'HEAD'))) run('git', ['init', '--quiet', source]);
  const config = { cwd: source };
  const current = spawnSync('git', ['rev-parse', 'HEAD'], {...config, encoding:'utf8'}).stdout?.trim();
  if (current !== lock.commit) {
    run('git', ['fetch', '--depth=1', lock.repository, lock.commit], config);
    run('git', ['checkout', '--detach', 'FETCH_HEAD'], config);
  }
  const revision = run('git', ['rev-parse', 'HEAD'], {...config, encoding:'utf8', stdio:['ignore','pipe','inherit']}).trim();
  if (revision !== lock.commit) throw Error('The stable-diffusion.cpp checkout does not match its pin.');
  run('git', ['submodule', 'sync', '--', 'ggml'], config);
  // A repository initialized without an origin needs the upstream HTTPS base
  // for relative submodule URLs. This source currently uses an absolute URL.
  run('git', ['submodule', 'update', '--init', '--depth=1', '--', 'ggml'], config);
  const status = run('git', ['status', '--porcelain', '--untracked-files=all'], {...config, encoding:'utf8', stdio:['ignore','pipe','inherit']});
  if (status.trim()) throw Error('The stable-diffusion.cpp source or its backend submodule has local changes.');
}

async function build(backend, stage) {
  const config = path.join(buildRoot, `build-v${lock.recipeVersion}-${lock.commit.slice(0,12)}-${platform}-${arch}-${backend}`);
  const cmake = [
    '-S', source, '-B', config, '-DCMAKE_BUILD_TYPE=Release',
    '-DSD_BUILD_EXAMPLES=ON', '-DSD_SERVER_BUILD_FRONTEND=OFF', '-DSD_WEBP=OFF', '-DSD_WEBM=OFF',
    '-DSD_BUILD_SHARED_LIBS=OFF', '-DSD_BUILD_SHARED_GGML_LIB=OFF', '-DGGML_BACKEND_DL=OFF',
    '-DGGML_NATIVE=OFF', '-DGGML_OPENMP=OFF', '-DGGML_BUILD_TESTS=OFF', '-DGGML_BUILD_EXAMPLES=OFF',
    `-DGGML_METAL=${mac ? 'ON' : 'OFF'}`, `-DSD_METAL=${mac ? 'ON' : 'OFF'}`,
    `-DSD_VULKAN=${backend === 'vulkan' ? 'ON' : 'OFF'}`,
  ];
  if (mac) cmake.push('-DCMAKE_OSX_DEPLOYMENT_TARGET=13.3', '-DGGML_METAL_EMBED_LIBRARY=ON', '-DGGML_METAL_MACOSX_VERSION_MIN=13.3');
  if (windows) cmake.push('-G', 'Visual Studio 17 2022', '-A', 'x64', '-DCMAKE_POLICY_DEFAULT_CMP0091=NEW',
    '-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded', '-DSD_MSVC_MP_COUNT=1');
  run('cmake', cmake);
  // The larger C++ model translation units need substantial compiler RAM.
  const cpuJobs = Math.max(1, Math.min(4, os.availableParallelism(), Math.floor(os.totalmem() / (3 * 1024 ** 3))));
  run('cmake', ['--build', config, '--config', 'Release', '--target', 'sd-cli', '--parallel', String(cpuJobs)]);
  const candidates = ['Release', ''].map(subfolder => path.join(config, 'bin', subfolder, executable));
  const binary = await exists(candidates[0]) ? candidates[0] : candidates[1];
  if (!await exists(binary)) throw Error('The image engine build did not produce sd-cli.');
  const target = path.join(stage, backend, executable);
  await mkdir(path.dirname(target), {recursive: true});
  await copyFile(binary, target);
  await chmod(target, 0o755);
  if (mac) run('codesign', ['--force', '--sign', '-', target]);
  run(target, ['--help'], {stdio:'ignore'});
  if (backend !== 'vulkan') {
    const list = run(target, ['--list-devices'], {encoding:'utf8', stdio:['ignore','pipe','inherit']});
    if (!/^cpu\t/im.test(list)) throw Error('The image engine CPU backend did not enumerate successfully.');
  }
}

let verified = false;
try { await verify(directory); verified = true; } catch (error) { if (verifyOnly) throw error; }
if (!verified) {
  await mkdir(buildRoot, {recursive:true});
  const prepareLock = path.join(buildRoot, 'prepare.lock');
  try {
    await writeFile(prepareLock, String(process.pid), {flag:'wx'});
  } catch (error) {
    if (error.code !== 'EEXIST') throw error;
    throw Error('Image runtime preparation is already running. Remove .runtime-build/images/prepare.lock only if that process has exited.');
  }
  let stage;
  let keepBackup = false;
  try {
    await acquireSource();
    await mkdir(resources, {recursive:true});
    stage = await mkdtemp(path.join(resources, '.image-runtime-'));
    const previous = path.join(stage, 'previous');
    const payload = path.join(stage, 'payload');
    await mkdir(payload);
    await writeFile(path.join(payload, '.gitkeep'), '');
    await copyFile(path.join(source, 'LICENSE'), path.join(payload, 'LICENSE'));
    const notices = await Promise.all(['ggml/LICENSE', 'thirdparty/LICENSE.darts_clone.txt',
      'thirdparty/oniguruma/COPYING', 'thirdparty/utf8proc/LICENSE.md', 'thirdparty/README.md']
      .map(async name => `===== ${name} =====\n${await readFile(path.join(source, name), 'utf8')}`));
    await writeFile(path.join(payload, 'THIRD-PARTY-NOTICES.txt'), notices.join('\n\n'));
    for (const backend of backends) await build(backend, payload);
    const files = {};
    for (const name of expectedFiles) files[name] = await fileHash(path.join(payload, name));
    const manifest = {schema: 1, platform, arch, commit: lock.commit, recipeVersion: lock.recipeVersion, files};
    await writeFile(path.join(payload, 'runtime-manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
    await verify(payload);
    try { await rename(directory, previous); } catch (error) { if (error.code !== 'ENOENT') throw error; }
    try { await rename(payload, directory); } catch (error) {
      try { await rename(previous, directory); } catch (restoreError) {
        if (restoreError.code !== 'ENOENT') {
          keepBackup = true;
          throw Error(`Could not restore the previous image engine from ${previous}.`, {cause: restoreError});
        }
      }
      throw error;
    }
  } finally {
    try { if (stage && !keepBackup) await rm(stage, {recursive: true, force: true}); }
    finally { await rm(prepareLock, {force:true}); }
  }
}
console.log(`Bundled image runtime verified: stable-diffusion.cpp ${lock.commit.slice(0, 8)} (${backends.join(', ')})`);
