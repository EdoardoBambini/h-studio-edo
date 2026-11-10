#!/usr/bin/env node
/** Native source launch, including the local prerequisites that npm can manage. */
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { access, readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { homedir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { nativeDesktopEnvironment } from './linux-desktop-env.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const {env, adjusted} = nativeDesktopEnvironment(process.env);
if (adjusted.length) console.log('Using native Linux desktop libraries instead of inherited Snap paths.');
const inheritedPath = process.env.PATH || process.env.Path || '';
for (const key of Object.keys(env)) if (key.toLowerCase() === 'path') delete env[key];
env.PATH = [path.dirname(process.execPath), path.join(env.CARGO_HOME || path.join(homedir(), '.cargo'), 'bin'), inheritedPath].join(path.delimiter);
let child;
let interrupted = false;
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => {
  interrupted = true;
  child?.kill(signal);
});
async function run(args, quiet = false) {
  if (interrupted) throw Error('Source launch cancelled.');
  return new Promise((resolve, reject) => {
    child = spawn(process.execPath, args, { cwd: root, env, stdio: quiet ? 'ignore' : 'inherit' });
    child.once('error', reject);
    child.once('close', (code, signal) => { child = undefined; resolve(code ?? (signal === 'SIGINT' ? 130 : 1)); });
  });
}
async function requireSuccess(args) {
  const code = await run(args);
  if (code !== 0) throw Error(`Source launch stopped (exit ${code}).`);
}
async function available(file) {
  try { await access(file); return true; } catch { return false; }
}

try {
  const [major, minor] = process.versions.node.split('.').map(Number);
  if (major < 22 || (major === 22 && minor < 15)) throw Error('Node.js 22.15 or newer is required.');
  const cargo = spawnSync('cargo', ['--version'], { env, encoding: 'utf8', windowsHide: true });
  if (cargo.error?.code === 'ENOENT') throw Error(process.platform === 'win32'
    ? 'Cargo was not found. Install Rust 1.90+ with the MSVC toolchain: winget install --exact --id Rustlang.Rustup\nThen close and reopen your terminal, check cargo --version, and run npm start again. See docs/WINDOWS_SOURCE.md.'
    : 'Cargo was not found. Install Rust 1.90+ with rustup and reopen your terminal before running npm start.');
  if (cargo.error) throw cargo.error;
  if (cargo.status !== 0) throw Error(`Cargo could not run. Check your Rust toolchain with cargo --version.\n${cargo.stderr || ''}`);
  // Never stop an existing app/server or spend time compiling behind its port.
  await new Promise((resolve, reject) => {
    const probe = createServer();
    probe.once('error', () => reject(Error('Port 1420 is already in use. Close the existing development session, then run npm run start again.')));
    probe.listen(1420, '127.0.0.1', () => probe.close(resolve));
  });
  const lock = await readFile(path.join(root, 'package-lock.json'));
  const manifest = JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8'));
  const fingerprint = createHash('sha256').update(lock).update(JSON.stringify({
    dependencies: manifest.dependencies, devDependencies: manifest.devDependencies,
    node: major, platform: process.platform, arch: process.arch,
  })).digest('hex');
  const stamp = path.join(root, 'node_modules', '.h-studio-source-deps');
  const cli = path.join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
  let previous = '';
  try { previous = await readFile(stamp, 'utf8'); } catch { /* First source launch. */ }
  if (previous !== fingerprint || !await available(cli)) {
    const npm = process.env.npm_execpath;
    if (!npm) throw Error('Run this launcher with npm run start.');
    console.log('Installing source dependencies…');
    await requireSuccess([npm, 'ci']);
    await writeFile(stamp, fingerprint);
  }
  const verify = path.join(root, 'scripts', 'verify-runtime.mjs');
  const sourceArguments=process.argv.slice(2), buildRuntime=sourceArguments.includes('--build-runtime');
  const runtimeBackend=sourceArguments.find(argument=>argument.startsWith('--runtime-backend='));
  const buildImageRuntime = sourceArguments.includes('--build-image-runtime');
  const imageCpuOnly = sourceArguments.includes('--image-runtime-cpu-only');
  const skipImageRuntime = sourceArguments.includes('--skip-image-runtime');
  if (skipImageRuntime && (buildImageRuntime || imageCpuOnly)) {
    throw Error('Choose either --skip-image-runtime or an explicit image runtime build.');
  }
  // Prepare the same small baseline as an installed app. Optional GPU
  // components are offered inside hStudio, never downloaded by source launch.
  console.log(buildRuntime?'Building the pinned provider runtime…':'Checking the bundled provider runtime…');
  await requireSuccess([path.join(root,'scripts','prepare-runtime.mjs'),buildRuntime?'--build':'--baseline',...(runtimeBackend?[`--backend=${runtimeBackend.slice(18)}`]:[])]);
  await requireSuccess([verify]);
  if (!skipImageRuntime) {
    const explicitImageBuild = buildImageRuntime || imageCpuOnly;
    const imagePrepare = [path.join(root, 'scripts', 'prepare-image-runtime.mjs'),
      ...(explicitImageBuild ? [] : ['--auto']),
      ...(imageCpuOnly ? ['--cpu-only'] : [])];
    const code = await run(imagePrepare);
    if (interrupted) throw Error('Source launch cancelled.');
    if (code !== 0) {
      if (explicitImageBuild) throw Error(`Image runtime preparation failed (exit ${code}).`);
      console.warn('Image runtime preparation failed. hStudio will continue startup. Resolve the error above and rerun npm start to retry.');
    }
  }
  if (process.platform === 'darwin') {
    const verifyNetwork = path.join(root, 'scripts', 'verify-tailscale-runtime.mjs');
    if (await run([verifyNetwork], true) !== 0) {
      console.log('Preparing the bundled macOS networking service…');
      await requireSuccess([path.join(root, 'scripts', 'prepare-tailscale-runtime.mjs')]);
      await requireSuccess([verifyNetwork]);
    }
  }
  console.log('Starting hStudio from source…');
  const launchFlags = new Set(['--build-runtime', '--build-image-runtime', '--image-runtime-cpu-only', '--skip-image-runtime']);
  process.exitCode = await run([cli, 'dev', '--no-watch', ...sourceArguments.filter(argument=>!launchFlags.has(argument)&&!argument.startsWith('--runtime-backend='))]);
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = interrupted ? 130 : 1;
}
