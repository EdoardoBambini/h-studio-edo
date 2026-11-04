#!/usr/bin/env node
/** Opt-in packaging probe: compress and extract the universal Windows runtime,
 * without compiling Rust, registering an app or publishing an installer. */
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {createWriteStream} from 'node:fs';
import {lstat, mkdir, mkdtemp, readFile, rm, stat, statfs, writeFile} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {Readable, Transform} from 'node:stream';
import {pipeline} from 'node:stream/promises';
import {fileURLToPath} from 'node:url';
import {extractZip} from './runtime-archive.mjs';
import {fileHash, verifyRuntimeDirectory} from './runtime-packages.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
// Exact NSIS archive used by Tauri's standard toolchain. The SHA-256 below was
// checked against its published SHA-1 DB14F8AF2EA346B786C6AE19343F61AAF5E09B8E.
const tool = {version:'3.13', bytes:2363925, sha256:'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8', url:'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip'};
const MAX_INSTALLER = 0x7fff0000; // Below NSIS's signed 2 GiB data/offset boundary.

export function nsisLiteral(value) {
  assert.ok(!/[\0-\x1f\x7f]/.test(value), 'NSIS paths cannot contain control characters.');
  return value.replaceAll('$', () => '$$').replaceAll('"', () => '$\\"');
}

export function payloadScript(directory, hooks = path.join(root, 'src-tauri/nsis/installer-hooks.nsh')) {
  // Match Tauri's initial default and its configured include, so this check also
  // proves the production hook overrides solid mode before any data is added.
  return `Unicode true\nSetCompressor /SOLID lzma\n!include "${nsisLiteral(hooks)}"\nName "hStudio runtime packaging check"\nOutFile "runtime-payload-check.exe"\nRequestExecutionLevel user\nSilentInstall silent\nAutoCloseWindow true\nSection\n  SetOutPath "$EXEDIR\\extracted\\runtimes"\n  File /r "${nsisLiteral(directory)}\\*"\nSectionEnd\n`;
}

export function run(binary, args, {timeout = 60000, ...options} = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(binary, args, {windowsHide:true, detached:process.platform !== 'win32', ...options, stdio:['ignore','pipe','pipe']});
    let output = '', timedOut = false;
    for (const stream of [child.stdout, child.stderr]) stream.on('data', chunk => { output = (output + chunk).slice(-32000); });
    const timer = setTimeout(() => {
      timedOut = true;
      if (!child.pid) return;
      // makensis.exe launches Bin/makensis.exe. Kill its tree while the parent
      // still exists, before it can leave a compiler holding temporary files.
      if (process.platform === 'win32') {
        spawnSync(path.join(process.env.SystemRoot || 'C:\\Windows', 'System32/taskkill.exe'), ['/PID',String(child.pid),'/T','/F'], {windowsHide:true,stdio:'ignore',timeout:15000});
      } else { try { process.kill(-child.pid, 'SIGKILL'); } catch {} }
    }, timeout);
    child.once('error', error => { clearTimeout(timer); reject(error); });
    child.once('close', code => {
      clearTimeout(timer);
      if (timedOut) { const error = Error(`${path.basename(binary)} timed out after ${timeout / 1000}s; its process tree was stopped.\n${output}`); error.code = 'ETIMEDOUT'; error.pid = child.pid; reject(error); }
      else if (code !== 0) reject(Error(`${path.basename(binary)} failed (${code}):\n${output}`));
      else resolve(output);
    });
  });
}

async function nsis(directory) {
  const archive = path.join(directory, `nsis-${tool.version}.zip`), extracted = path.join(directory, 'tool');
  await mkdir(directory, {recursive:true});
  if (!await stat(archive).then(value => value.isFile() && value.size === tool.bytes, () => false) || await fileHash(archive) !== tool.sha256) {
    let url = tool.url, response;
    for (let attempt = 0; attempt <= 5; attempt++) {
      const origin = new URL(url);
      assert.ok(origin.protocol === 'https:' && ['github.com','release-assets.githubusercontent.com','objects.githubusercontent.com'].includes(origin.hostname), 'Unexpected NSIS tool download origin.');
      response = await fetch(url, {redirect:'manual', signal:AbortSignal.timeout(60000)});
      if (![301,302,303,307,308].includes(response.status)) break;
      const next = response.headers.get('location'); await response.body?.cancel(); assert.ok(next, 'Missing NSIS redirect.'); url = new URL(next, url).href; response = undefined;
    }
    assert.ok(response?.ok && response.body, 'Cannot download the pinned NSIS tool.');
    const temporary = `${archive}.part`, hash = createHash('sha256'); let bytes = 0;
    try {
      const limit = new Transform({transform(chunk, _encoding, callback) { bytes += chunk.length; hash.update(chunk); callback(bytes > tool.bytes ? Error('NSIS archive exceeds its pinned size.') : null, chunk); }});
      await pipeline(Readable.fromWeb(response.body), limit, createWriteStream(temporary, {flags:'w'}));
      assert.ok(bytes === tool.bytes && hash.digest('hex') === tool.sha256, 'NSIS archive integrity verification failed.');
      await rm(archive, {force:true});
      const {rename} = await import('node:fs/promises'); await rename(temporary, archive);
    } finally { await rm(temporary, {force:true}); }
  }
  // Re-extract the verified archive instead of trusting mutable cached tools.
  await rm(extracted, {recursive:true,force:true}); await mkdir(extracted);
  await extractZip(archive, extracted, {include:() => true});
  return path.join(extracted, `nsis-${tool.version}`, 'makensis.exe');
}

export async function main() {
  assert.ok(process.platform === 'win32' && process.arch === 'x64', 'This optional packaging probe requires Windows x64.');
  const runtime = path.join(root, 'src-tauri/resources/runtimes'), lock = JSON.parse(await readFile(path.join(root, 'runtime.lock.json'), 'utf8'));
  const manifest = await verifyRuntimeDirectory(runtime, lock);
  assert.deepEqual([...manifest.backends].sort(), ['cpu','cuda','hip','sycl','vulkan'], 'Prepare --all-backends before checking the universal package.');
  assert.equal(manifest.cudaVariants?.length, 2, 'The universal package must include both isolated CUDA variants.');
  const report = {passed:false, runtimePayloadOnly:true, platform:process.platform, tag:manifest.tag, commit:manifest.commit, toolVersion:tool.version, compressor:'per-file-zlib-6', packages:manifest.packages};
  const scratch = await mkdtemp(path.join(os.tmpdir(), 'hstudio-nsis-packaging-')), reportPath = path.join(root, 'artifacts/runtime-nsis-packaging.json');
  let failure;
  try {
    let sourceBytes = 0;
    for (const relative of Object.keys(manifest.files)) {
      const file = await lstat(path.join(runtime, ...relative.split('/')));
      assert.ok(file.isFile() && file.size < MAX_INSTALLER, `NSIS source file is too large: ${relative}`); sourceBytes += file.size;
    }
    report.sourceBytes = sourceBytes; report.fileCount = Object.keys(manifest.files).length;
    const space = await statfs(scratch); report.freeBytes = Number(space.bavail) * Number(space.bsize);
    assert.ok(report.freeBytes > sourceBytes + MAX_INSTALLER + 128 * 1024 ** 2, 'Insufficient free space for compression plus extraction verification.');
    const compiler = await nsis(path.join(root, '.runtime-build/nsis-package-check'));
    const script = path.join(scratch, 'runtime-payload-check.nsi'); await writeFile(script, payloadScript(runtime), 'utf8');
    console.log(`Compressing ${report.fileCount} runtime files (${(sourceBytes / 1024 ** 3).toFixed(2)} GiB) with the production non-solid zlib level 6 hook…`);
    const started = Date.now();
    report.compiler = await run(compiler, ['-INPUTCHARSET','UTF8','-V3',script], {cwd:scratch,timeout:8 * 60000});
    report.compressionSeconds = Math.round((Date.now() - started) / 1000);
    const installer = path.join(scratch, 'runtime-payload-check.exe'); report.installerBytes = (await stat(installer)).size;
    report.compressedHeadroomBytes = MAX_INSTALLER - report.installerBytes;
    assert.ok(report.installerBytes > 0 && report.installerBytes < MAX_INSTALLER, 'Compressed NSIS payload approaches or exceeds the 2 GiB format boundary.');
    await run(installer, ['/S'], {cwd:scratch,timeout:3 * 60000});
    await verifyRuntimeDirectory(path.join(scratch, 'extracted/runtimes'), lock);
    report.passed = true; console.log(`Universal NSIS runtime payload: ${(report.installerBytes / 1024 ** 3).toFixed(2)} GiB; extracted manifest hashes verified.`);
  } catch (error) { report.error = error.message; failure = error; }
  finally {
    // Antivirus/file-handle release can lag process exit. A cleanup failure must
    // never replace the actual compiler/installation failure in the report.
    try { await rm(scratch, {recursive:true,force:true,maxRetries:6,retryDelay:200}); }
    catch (error) { report.cleanupError = error.message; report.passed = false; failure ??= error; }
    await mkdir(path.dirname(reportPath), {recursive:true}); await writeFile(reportPath, JSON.stringify(report, null, 2) + '\n');
  }
  if (failure) throw failure;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main();
