#!/usr/bin/env node
/** Build the pinned optional macOS networking service into ignored app resources. */
import {spawn} from 'node:child_process';
import {createHash, randomUUID} from 'node:crypto';
import {createWriteStream} from 'node:fs';
import {access, chmod, copyFile, mkdir, readFile, readdir, rename, rm, writeFile} from 'node:fs/promises';
import {Readable, Transform} from 'node:stream';
import {pipeline} from 'node:stream/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {fileHash, verifyTailscaleRuntime} from './tailscale-runtime.mjs';
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const cache = path.join(root, '.runtime-build/tailscale');
const target = path.join(root, 'src-tauri/resources/tailscale');
const lock = JSON.parse(await readFile(path.join(root, 'tailscale.runtime.lock.json'), 'utf8'));
let lockPath;
let child;
const cleanup = async () => { if (lockPath) { await rm(lockPath, {force:true}); lockPath = undefined; } };
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => { child?.kill(signal); void cleanup().finally(() => process.exit(130)); });
const run = (file, args, env = process.env, capture = false, cwd = root) => new Promise((resolve, reject) => {
  child = spawn(file, args, {cwd, env, stdio:capture ? ['ignore', 'pipe', 'inherit'] : 'inherit'});
  let text = '';
  if (capture) child.stdout.on('data', chunk => { text += chunk; });
  child.once('error', reject);
  child.once('close', code => { child = undefined; code === 0 ? resolve(text.trim()) : reject(Error(`${path.basename(file)} exited with status ${code}`)); });
});
const exists = async file => { try { await access(file); return true; } catch { return false; } };
async function download(url, destination, expected) {
  if (await exists(destination) && await fileHash(destination) === expected) return;
  const temporary = `${destination}.${randomUUID()}.part`;
  try {
    const response = await fetch(url, {signal:AbortSignal.timeout(180000)});
    if (!response.ok || !response.body) throw Error(`Download failed (${response.status}): ${url}`);
    let size = 0;
    const hash = createHash('sha256');
    const check = new Transform({transform(chunk, _encoding, callback) {
      size += chunk.length;
      if (size > 160 * 1024 * 1024) { callback(Error('Go toolchain download exceeds its limit.')); return; }
      hash.update(chunk); callback(null, chunk);
    }});
    await pipeline(Readable.fromWeb(response.body), check, createWriteStream(temporary, {flags:'wx', mode:0o600}));
    if (hash.digest('hex') !== expected) throw Error('Go toolchain checksum verification failed.');
    await rename(temporary, destination);
  } finally { await rm(temporary, {force:true}); }
}
try {
  if (process.platform !== 'darwin') { console.log('The Tailscale system component is built only for macOS.'); process.exit(0); }
  if (process.arch !== 'arm64') throw Error('The macOS source build supports Apple silicon.');
  if (lock.repository !== 'https://github.com/tailscale/tailscale.git' || !/^v\d+\.\d+\.\d+$/.test(lock.tag) || !/^[a-f0-9]{40}$/.test(lock.commit) || !/^go\d+\.\d+\.\d+$/.test(lock.go.version)) throw Error('Invalid Tailscale source lock.');
  try {
    const manifest = await verifyTailscaleRuntime(target, lock);
    if (!process.argv.includes('--force')) { console.log(`Bundled Tailscale ${manifest.version} already verified.`); process.exit(0); }
  } catch { /* Build missing or changed resources without changing installed services. */ }
  await mkdir(cache, {recursive:true});
  const buildLock = path.join(cache, 'prepare.lock');
  try { await writeFile(buildLock, String(process.pid), {flag:'wx'}); lockPath = buildLock; }
  catch { throw Error('A Tailscale runtime preparation is already running. Remove .runtime-build/tailscale/prepare.lock only if that process has exited.'); }
  const archive = lock.go.darwinArm64;
  if (archive.filename !== `${lock.go.version}.darwin-arm64.tar.gz` || !/^[a-f0-9]{64}$/.test(archive.sha256)) throw Error('Invalid Go toolchain lock.');
  const tarball = path.join(cache, archive.filename);
  console.log(`Preparing Tailscale ${lock.version} with a verified local Go toolchain…`);
  await download(`https://go.dev/dl/${archive.filename}`, tarball, archive.sha256);
  const toolchain = path.join(cache, lock.go.version);
  if (!await exists(path.join(toolchain, 'go/bin/go'))) {
    const entries = await run('/usr/bin/tar', ['-tzf', tarball], process.env, true);
    if (entries.split('\n').some(name => !name.startsWith('go/') || name.split('/').includes('..'))) throw Error('Invalid Go toolchain archive paths.');
    const unpack = path.join(cache, `unpack-${randomUUID()}`);
    await mkdir(unpack);
    try { await run('/usr/bin/tar', ['-xzf', tarball, '-C', unpack]); await rename(unpack, toolchain); }
    finally { await rm(unpack, {recursive:true, force:true}); }
  }
  const go = path.join(toolchain, 'go/bin/go');
  const env = {...process.env, PATH:path.dirname(go) + path.delimiter + (process.env.PATH || ''), GOTOOLCHAIN:'local', GOENV:'off', GOFLAGS:'', GOWORK:'off', GOPRIVATE:'', GONOPROXY:'', GONOSUMDB:'', GOEXPERIMENT:'', GOARM64:'v8.0', CGO_ENABLED:'0', GOOS:'darwin', GOARCH:'arm64', GOCACHE:path.join(cache, 'go-build'), GOMODCACHE:path.join(cache, 'go-mods'), GOPROXY:'https://proxy.golang.org,direct', GOSUMDB:'sum.golang.org'};
  if (!(await run(go, ['version'], env, true)).includes(lock.go.version)) throw Error('The local Go toolchain has the wrong version.');
  const source = path.join(cache, `source-${lock.commit}`);
  if (!await exists(path.join(source, '.git'))) await run('git', ['clone', '--depth', '1', '--branch', lock.tag, lock.repository, source]);
  if (await run('git', ['-C', source, 'rev-parse', 'HEAD'], env, true) !== lock.commit || await run('git', ['-C', source, 'status', '--porcelain', '--untracked-files=all'], env, true)) throw Error('Tailscale source does not match its clean pinned revision.');
  const built = path.join(cache, `built-${randomUUID()}`);
  await mkdir(built);
  try {
    await run(go, ['build', '-mod=readonly', '-p=4', '-trimpath', '-ldflags=-s -w', '-o', built + path.sep, './cmd/tailscale', './cmd/tailscaled'], env, false, source);
    await copyFile(path.join(source, 'LICENSE'), path.join(built, 'LICENSE'));
    const directories = (await run(go, ['list', '-mod=readonly', '-m', '-f', '{{.Dir}}', 'all'], env, true, source)).split('\n').filter(Boolean);
    const notices = [`Go standard library\n${await readFile(path.join(toolchain, 'go/LICENSE'), 'utf8')}`];
    for (const directory of new Set(directories)) {
      for (const entry of await readdir(directory, {withFileTypes:true})) {
        if (entry.isFile() && /^(LICENSE|LICENCE|COPYING|NOTICE)(\.|$)/i.test(entry.name)) {
          const value = await readFile(path.join(directory, entry.name), 'utf8');
          if (value.length < 512000) notices.push(`${path.basename(directory)}/${entry.name}\n${value}`);
        }
      }
    }
    await writeFile(path.join(built, 'THIRD-PARTY-NOTICES.txt'), notices.join('\n\n'));
    const files = {};
    for (const name of await readdir(built)) {
      if (['tailscale', 'tailscaled'].includes(name)) {
        await chmod(path.join(built, name), 0o755);
        await run(path.join(built, name), ['--version'], env, true);
      }
      files[name] = await fileHash(path.join(built, name));
    }
    await writeFile(path.join(built, 'runtime-manifest.json'), JSON.stringify({schema:1, recipeVersion:lock.recipeVersion, platform:'darwin', arch:'arm64', version:lock.version, commit:lock.commit, files}, null, 2) + '\n');
    await verifyTailscaleRuntime(built, lock);
    await mkdir(target, {recursive:true});
    for (const name of Object.keys(files)) { await copyFile(path.join(built, name), path.join(target, name)); if (['tailscale', 'tailscaled'].includes(name)) await chmod(path.join(target, name), 0o755); }
    await copyFile(path.join(built, 'runtime-manifest.json'), path.join(target, 'runtime-manifest.json'));
    console.log(`Bundled Tailscale ${lock.version} verified. No system service was installed.`);
  } finally { await rm(built, {recursive:true, force:true}); }
} catch (error) { console.error(error.message); process.exitCode = 1; }
finally { await cleanup(); }
