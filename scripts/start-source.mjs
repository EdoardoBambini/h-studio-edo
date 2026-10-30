#!/usr/bin/env node
/** Native source launch, including the local prerequisites that npm can manage. */
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { access, readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { homedir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const env = { ...process.env };
const inheritedPath = process.env.PATH || process.env.Path || '';
for (const key of Object.keys(env)) if (key.toLowerCase() === 'path') delete env[key];
env.PATH = [path.dirname(process.execPath), path.join(homedir(), '.cargo', 'bin'), inheritedPath].join(path.delimiter);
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
  const stamp = path.join(root, 'node_modules', '.llama-deck-source-deps');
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
  if (await run([verify], true) !== 0) {
    console.log('Preparing the bundled provider runtime. The first build may take a few minutes…');
    await requireSuccess([path.join(root, 'scripts', 'prepare-runtime.mjs'), '--force']);
    await requireSuccess([verify]);
  }
  console.log('Starting Llama Deck from source…');
  process.exitCode = await run([cli, 'dev', '--no-watch', ...process.argv.slice(2)]);
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = interrupted ? 130 : 1;
}
