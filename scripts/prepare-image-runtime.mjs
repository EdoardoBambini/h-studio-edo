#!/usr/bin/env node
import { spawn, spawnSync } from 'node:child_process';
import { chmod, copyFile, lstat, mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { vulkanSdkAvailable } from './runtime-policy.mjs';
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
const automatic = args.includes('--auto');
const platform = process.platform;
const arch = process.arch;
const windows = platform === 'win32';
const mac = platform === 'darwin';
const supported = mac && arch === 'arm64' || ['linux', 'win32'].includes(platform) && arch === 'x64';
if (!supported) throw Error('The image runtime is available for Linux/Windows x64 and Apple silicon.');
const executable = windows ? 'sd-cli.exe' : 'sd-cli';
const platformBackends = mac ? ['metal'] : ['cpu', 'vulkan'];
function imageVulkanDevelopmentAvailable() {
  if (platform !== 'linux') return vulkanSdkAvailable();
  // The Linux image builder supplies its own glslc. Only the SDK headers and
  // loader are required to decide whether to attempt a Vulkan build.
  return !!process.env.VULKAN_SDK || spawnSync('pkg-config', ['--exists', 'vulkan'], {stdio:'ignore'}).status === 0;
}
const backends = !mac && (cpuOnly || (automatic && !imageVulkanDevelopmentAvailable())) ? ['cpu'] : platformBackends;
const linuxVulkan = platform === 'linux' && backends.includes('vulkan');
const ci = process.env.GITHUB_ACTIONS === 'true';
const backendFile = backend => `${backend}/${executable}`;
const notices = ['LICENSE', 'THIRD-PARTY-NOTICES.txt'];
let activeChild;
let cancelled = false;
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => {
  cancelled = true;
  if (!activeChild?.pid) return;
  if (windows) {
    const result = spawnSync('taskkill.exe', ['/pid', String(activeChild.pid), '/t', '/f'], {stdio:'ignore', windowsHide:true});
    if (result.status !== 0) activeChild.kill(signal);
  } else {
    try { process.kill(-activeChild.pid, signal); }
    catch (error) { if (error.code !== 'ESRCH') activeChild.kill(signal); }
  }
});

async function exists(file) {
  try { return (await lstat(file)).isFile(); } catch { return false; }
}
async function verify(target, requiredBackends, {checkShaderCompiler = false} = {}) {
  if (!(await lstat(target)).isDirectory()) throw Error('Invalid image runtime directory.');
  const metadata = await lstat(path.join(target, 'runtime-manifest.json'));
  if (!metadata.isFile() || metadata.size > 8192) throw Error('Invalid image runtime manifest.');
  const manifest = JSON.parse(await readFile(path.join(target, 'runtime-manifest.json'), 'utf8'));
  if (manifest.schema !== 1 || manifest.commit !== lock.commit || manifest.recipeVersion !== lock.recipeVersion ||
      manifest.platform !== platform || manifest.arch !== arch) throw Error('Bundled image engine does not match this hStudio build.');
  const allowedFiles = [...notices, ...platformBackends.map(backendFile)];
  if (!manifest.files || Object.keys(manifest.files).some(name => !allowedFiles.includes(name))) {
    throw Error('The image runtime manifest lists unexpected files.');
  }
  const presentBackends = platformBackends.filter(backend => Object.hasOwn(manifest.files, backendFile(backend)));
  if (!requiredBackends.every(backend => presentBackends.includes(backend))) {
    throw Error('The prepared image runtime is missing a requested backend.');
  }
  if (checkShaderCompiler && manifest.linuxShaderCompiler !== lock.linuxShaderCompiler.sdkVersion &&
      !(automatic && !ci && manifest.linuxShaderCompiler === 'system')) {
    throw Error('The image Vulkan runtime needs a shader compiler with packed INT8 support.');
  }
  for (const backend of presentBackends) {
    if (!(await lstat(path.join(target, backend))).isDirectory()) throw Error(`Invalid image engine directory: ${backend}`);
  }
  for (const name of [...notices, ...presentBackends.map(backendFile)]) {
    const hash = manifest.files?.[name];
    const file = path.join(target, name);
    const metadata = await lstat(file);
    if (typeof hash !== 'string' || !/^[a-f0-9]{64}$/.test(hash) || !metadata.isFile() || metadata.size === 0 ||
        metadata.size > 128 * 1024 ** 2 || await fileHash(file) !== hash) throw Error(`Image engine integrity verification failed: ${name}`);
  }
  return presentBackends;
}

async function run(command, params, {encoding = 'utf8', ...options} = {}) {
  if (cancelled) throw Error('Image runtime preparation cancelled.');
  return new Promise((resolve, reject) => {
    const child = spawn(command, params, {stdio:['ignore','inherit','inherit'], windowsHide:true, detached:!windows, ...options});
    activeChild = child;
    let stdout = '';
    let failure;
    child.stdout?.setEncoding(encoding).on('data', chunk => { stdout += chunk; });
    child.once('error', error => { failure = error; });
    child.once('close', (code, signal) => {
      activeChild = undefined;
      if (cancelled) reject(Error('Image runtime preparation cancelled.'));
      else if (failure) reject(failure);
      else if (code !== 0) reject(Error(`${command} exited with ${code ?? signal}.`));
      else resolve(stdout);
    });
  });
}

async function linuxShaderCompiler() {
  const {sdkVersion, archiveSha256, binarySha256} = lock.linuxShaderCompiler;
  if (!/^\d+\.\d+\.\d+\.\d+$/.test(sdkVersion) ||
      ![archiveSha256, binarySha256].every(hash => /^[a-f0-9]{64}$/.test(hash))) {
    throw Error('Invalid Linux image shader compiler pin.');
  }
  const compiler = path.join(buildRoot, `glslc-${sdkVersion}`);
  if (await exists(compiler) && await fileHash(compiler) === binarySha256) return compiler;

  const staging = await mkdtemp(path.join(buildRoot, '.shader-compiler-'));
  try {
    const archive = `vulkansdk-linux-x86_64-${sdkVersion}.tar.xz`;
    const relativeCompiler = `${sdkVersion}/x86_64/bin/glslc`;
    console.log(`Preparing the pinned Linux image shader compiler (${sdkVersion})…`);
    await run('curl', ['--fail', '--silent', '--show-error', '--location', '--proto', '=https', '--proto-redir', '=https',
      '--connect-timeout', '8', '--max-time', '180', '--max-filesize', String(300 * 1024 ** 2),
      '--output', archive, `https://sdk.lunarg.com/sdk/download/${sdkVersion}/linux/${archive}`], {cwd:staging});
    if (await fileHash(path.join(staging, archive)) !== archiveSha256) throw Error('The LunarG SDK archive did not match its integrity pin.');
    await run('tar', ['-xf', archive, relativeCompiler], {cwd:staging});
    const extracted = path.join(staging, relativeCompiler);
    if (!await exists(extracted) || await fileHash(extracted) !== binarySha256) throw Error('The shader compiler did not match its integrity pin.');
    await chmod(extracted, 0o755);
    await rename(extracted, compiler);
    return compiler;
  } finally {
    await rm(staging, {recursive:true, force:true});
  }
}

async function acquireSource() {
  if (!/^[a-f0-9]{40}$/.test(lock.commit) || lock.repository !== 'https://github.com/leejet/stable-diffusion.cpp.git') {
    throw Error('Invalid stable-diffusion.cpp source pin.');
  }
  await mkdir(source, {recursive: true});
  if (!await exists(path.join(source, '.git', 'HEAD'))) await run('git', ['init', '--quiet', source]);
  const config = { cwd: source };
  const current = spawnSync('git', ['rev-parse', 'HEAD'], {...config, encoding:'utf8'}).stdout?.trim();
  if (current !== lock.commit) {
    await run('git', ['fetch', '--depth=1', lock.repository, lock.commit], config);
    await run('git', ['checkout', '--detach', 'FETCH_HEAD'], config);
  }
  const revision = (await run('git', ['rev-parse', 'HEAD'], {...config, encoding:'utf8', stdio:['ignore','pipe','inherit']})).trim();
  if (revision !== lock.commit) throw Error('The stable-diffusion.cpp checkout does not match its pin.');
  await run('git', ['submodule', 'sync', '--', 'ggml'], config);
  // A repository initialized without an origin needs the upstream HTTPS base
  // for relative submodule URLs. This source currently uses an absolute URL.
  await run('git', ['submodule', 'update', '--init', '--depth=1', '--', 'ggml'], config);
  const status = await run('git', ['status', '--porcelain', '--untracked-files=all'], {...config, encoding:'utf8', stdio:['ignore','pipe','inherit']});
  if (status.trim()) throw Error('The stable-diffusion.cpp source or its backend submodule has local changes.');
}

async function build(backend, stage, shaderCompiler) {
  const shaderVariant = backend === 'vulkan' && shaderCompiler ? `-glslc-${lock.linuxShaderCompiler.sdkVersion}` : '';
  const config = path.join(buildRoot, `build-v${lock.recipeVersion}-${lock.commit.slice(0,12)}-${platform}-${arch}-${backend}${shaderVariant}`);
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
  if (backend === 'vulkan' && shaderCompiler) {
    const probe = path.join(source, 'ggml', 'src', 'ggml-vulkan', 'vulkan-shaders', 'feature-tests', 'integer_dot.comp');
    await run(shaderCompiler, ['-o', path.join(stage, '..', 'integer-dot.spv'), '-fshader-stage=compute', '--target-env=vulkan1.3', probe]);
    cmake.push(`-DVulkan_GLSLC_EXECUTABLE=${shaderCompiler}`);
  }
  await run('cmake', cmake);
  // The larger C++ model translation units need substantial compiler RAM.
  const cpuJobs = Math.max(1, Math.min(4, os.availableParallelism(), Math.floor(os.totalmem() / (3 * 1024 ** 3))));
  await run('cmake', ['--build', config, '--config', 'Release', '--target', 'sd-cli', '--parallel', String(cpuJobs)]);
  const candidates = ['Release', ''].map(subfolder => path.join(config, 'bin', subfolder, executable));
  const binary = await exists(candidates[0]) ? candidates[0] : candidates[1];
  if (!await exists(binary)) throw Error('The image engine build did not produce sd-cli.');
  const target = path.join(stage, backend, executable);
  await mkdir(path.dirname(target), {recursive: true});
  await copyFile(binary, target);
  await chmod(target, 0o755);
  if (mac) await run('codesign', ['--force', '--sign', '-', target]);
  await run(target, ['--help'], {stdio:'ignore'});
  if (backend !== 'vulkan') {
    const list = await run(target, ['--list-devices'], {encoding:'utf8', stdio:['ignore','pipe','inherit']});
    if (!/^cpu\t/im.test(list)) throw Error('The image engine CPU backend did not enumerate successfully.');
  }
}

let preparedBackends;
try {
  preparedBackends = await verify(directory, backends, {checkShaderCompiler: linuxVulkan && (!verifyOnly || ci)});
} catch (error) {
  if (verifyOnly) throw error;
}
if (!preparedBackends) {
  const cmake = spawnSync('cmake', ['--version'], {stdio:'ignore', windowsHide:true});
  if (cmake.status !== 0) {
    console.error('CMake is required to prepare image generation from source. Install it and make sure cmake --version works.');
    process.exit(1);
  }
  console.log(`Preparing the pinned image generation runtime (${backends.join(', ')})…`);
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
    const licenseTexts = await Promise.all(['ggml/LICENSE', 'thirdparty/LICENSE.darts_clone.txt',
      'thirdparty/oniguruma/COPYING', 'thirdparty/utf8proc/LICENSE.md', 'thirdparty/README.md']
      .map(async name => `===== ${name} =====\n${await readFile(path.join(source, name), 'utf8')}`));
    await writeFile(path.join(payload, 'THIRD-PARTY-NOTICES.txt'), licenseTexts.join('\n\n'));
    let shaderCompiler;
    if (linuxVulkan) {
      try {
        shaderCompiler = await linuxShaderCompiler();
      } catch (error) {
        if (cancelled || !automatic || ci) throw error;
        console.warn(`Could not prepare the pinned image shader compiler. Using the system compiler. ${error.message}`);
      }
    }
    const builtBackends = [];
    for (const backend of backends) {
      try {
        await build(backend, payload, shaderCompiler);
        builtBackends.push(backend);
      } catch (error) {
        if (cancelled || !automatic || backend !== 'vulkan') throw error;
        await rm(path.join(payload, backend), {recursive:true, force:true});
        console.warn(`The image Vulkan build failed. Continuing with the verified CPU engine. ${error.message}`);
      }
    }
    const files = {};
    for (const name of [...notices, ...builtBackends.map(backendFile)]) files[name] = await fileHash(path.join(payload, name));
    const manifest = {schema: 1, platform, arch, commit: lock.commit, recipeVersion: lock.recipeVersion, files};
    if (linuxVulkan && builtBackends.includes('vulkan')) {
      manifest.linuxShaderCompiler = shaderCompiler ? lock.linuxShaderCompiler.sdkVersion : 'system';
    }
    await writeFile(path.join(payload, 'runtime-manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
    preparedBackends = await verify(payload, builtBackends);
    if (cancelled) throw Error('Image runtime preparation cancelled.');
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
console.log(`Bundled image runtime verified: stable-diffusion.cpp ${lock.commit.slice(0, 8)} (${preparedBackends.join(', ')})`);
