#!/usr/bin/env node
/** Small, opt-in prebuilt-package smoke test. No SDK, native build or GPU is required. */
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {once} from 'node:events';
import {access, mkdir, mkdtemp, readFile, readdir, rm, writeFile} from 'node:fs/promises';
import {createServer} from 'node:net';
import os from 'node:os';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const delay = milliseconds => new Promise(resolve => setTimeout(resolve, milliseconds));

/** Read direct PE imports without relying on a Visual Studio/SDK installation. */
export function inspectPe(bytes) {
  const need = (offset, size) => { if (!Number.isSafeInteger(offset) || offset < 0 || offset + size > bytes.length) throw Error('Truncated PE image.'); };
  need(0, 64);
  assert.equal(bytes.toString('ascii', 0, 2), 'MZ', 'Expected a Windows PE image.');
  const pe = bytes.readUInt32LE(60); need(pe, 24);
  assert.equal(bytes.readUInt32LE(pe), 0x4550, 'Invalid PE signature.');
  assert.equal(bytes.readUInt16LE(pe + 4), 0x8664, 'Runtime must target Windows x64.');
  const sections = bytes.readUInt16LE(pe + 6), optionalSize = bytes.readUInt16LE(pe + 20), optional = pe + 24;
  need(optional, optionalSize);
  assert.ok(optionalSize >= 128 && bytes.readUInt16LE(optional) === 0x20b, 'Expected a 64-bit PE optional header.');
  const sectionTable = optional + optionalSize; need(sectionTable, sections * 40);
  const locate = address => {
    for (let i = 0; i < sections; i++) {
      const section = sectionTable + i * 40, virtualSize = bytes.readUInt32LE(section + 8), virtualAddress = bytes.readUInt32LE(section + 12);
      const rawSize = bytes.readUInt32LE(section + 16), raw = bytes.readUInt32LE(section + 20);
      if (address >= virtualAddress && address - virtualAddress < Math.max(virtualSize, rawSize)) {
        assert.ok(address - virtualAddress < rawSize, 'PE import points outside file data.');
        const offset = raw + address - virtualAddress; need(offset, 1); return offset;
      }
    }
    throw Error('PE import address is not backed by a section.');
  };
  const imports = [], tableAddress = bytes.readUInt32LE(optional + 120);
  if (!tableAddress) return {format:'PE32+', machine:'x64', imports};
  let entry = locate(tableAddress);
  for (let count = 0; count < 1024; count++, entry += 20) {
    need(entry, 20);
    if (bytes.subarray(entry, entry + 20).every(byte => byte === 0)) return {format:'PE32+', machine:'x64', imports};
    const name = locate(bytes.readUInt32LE(entry + 12)), end = bytes.indexOf(0, name);
    assert.ok(end >= name && end - name < 260, 'Invalid PE import name.');
    const dll = bytes.toString('ascii', name, end);
    assert.match(dll, /^[A-Za-z0-9_.+-]+\.dll$/i, 'Invalid PE dependency name.');
    imports.push(dll);
  }
  throw Error('PE import table exceeds its limit.');
}

function run(binary, args, options = {}) {
  const result = spawnSync(binary, args, {encoding:'utf8', timeout:15000, windowsHide:true, maxBuffer:2 * 1024 ** 2, ...options});
  if (result.error) throw result.error;
  if (result.status !== 0) throw Error(`${path.basename(binary)} ${args.join(' ')} failed (${result.status}):\n${result.stdout}\n${result.stderr}`);
  return `${result.stdout ?? ''}${result.stderr ?? ''}`;
}

async function dependencies(directory) {
  const names = await readdir(directory), lowerNames = new Set(names.map(name => name.toLowerCase())), result = [];
  for (const name of names.filter(name => /^(llama-server(?:\.exe)?|.*\.dll|.*\.so(?:\.\d+)*)$/.test(name))) {
    const full = path.join(directory, name), bytes = await readFile(full);
    if (process.platform === 'win32') {
      const image = inspectPe(bytes), missing = [];
      for (const dependency of image.imports) {
        if (lowerNames.has(dependency.toLowerCase()) || /^(api|ext)-ms-/i.test(dependency)) continue;
        try { await access(path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', dependency)); }
        catch { missing.push(dependency); }
      }
      // A graphics driver loader may be absent on a CPU-only host. Core app
      // libraries and VC runtime imports must still resolve without an SDK PATH.
      const optional = /^ggml-vulkan\.dll$/i.test(name) ? missing.filter(item => /^vulkan-1\.dll$/i.test(item)) : [];
      assert.deepEqual(missing.filter(item => !optional.includes(item)), [], `${name} has missing required DLL imports.`);
      result.push({file:name, ...image, optionalMissing:optional});
    } else {
      assert.ok(bytes.length >= 20 && bytes.subarray(0, 4).equals(Buffer.from([127, 69, 76, 70])), `${name} must be ELF.`);
      assert.equal(bytes[4], 2, `${name} must be ELF64.`);
      assert.equal(bytes[5], 1, `${name} must be little-endian.`);
      assert.equal(bytes.readUInt16LE(18), 62, `${name} must target Linux x64.`);
      const output = run('ldd', [full], {env:{...process.env, LD_LIBRARY_PATH:directory}});
      const missing = [...output.matchAll(/^\s*(\S+)\s+=>\s+not found\s*$/gm)].map(match => match[1]);
      const optional = /^libggml-vulkan\.so(?:\.\d+)*$/.test(name) ? missing.filter(item => /^libvulkan\.so(?:\.\d+)*$/.test(item)) : [];
      assert.deepEqual(missing.filter(item => !optional.includes(item)), [], `${name} has missing required ELF dependencies.`);
      result.push({file:name, format:'ELF64', machine:'x64', dependencies:output.trim(), optionalMissing:optional});
    }
  }
  assert.ok(result.some(item => /^llama-server(?:\.exe)?$/.test(item.file)), 'Runtime executable was not inspected.');
  assert.ok(result.some(item => /ggml-vulkan/i.test(item.file)), 'The baseline must include the optional Vulkan module.');
  return result;
}

async function availablePort() {
  const reservation = createServer(); reservation.listen(0, '127.0.0.1'); await once(reservation, 'listening');
  const {port} = reservation.address(); await new Promise(resolve => reservation.close(resolve)); return port;
}

export async function exercise(binary, model, directory) {
  const port = await availablePort(), base = `http://127.0.0.1:${port}`, alias = 'compatibility-smoke';
  const preset = path.join(directory, 'models.ini');
  await writeFile(preset, `version = 1\n[${alias}]\nmodel = ${model.replaceAll('\\', '/')}\nctx-size = 512\nn-gpu-layers = 0\ndevice = none\nthreads = 2\nparallel = 1\nload-on-startup = false\n`);
  const child = spawn(binary, ['--host','127.0.0.1','--port',String(port),'--models-preset',preset,'--models-max','1','--device','none','--n-gpu-layers','0','--threads','2','--ctx-size','512','--offline','--no-ui','--no-mmproj','--log-colors','off'], {
    cwd:path.dirname(binary), stdio:['ignore','pipe','pipe'], windowsHide:true, detached:process.platform !== 'win32',
    env:{...process.env, LLAMA_CACHE:path.join(directory, 'cache'), LLAMA_ARG_THREADS:'2'},
  });
  let diagnostics = '', failure;
  child.on('error', error => { failure = error; });
  for (const stream of [child.stdout, child.stderr]) stream.on('data', chunk => { diagnostics = (diagnostics + chunk).slice(-32000); });
  const closed = new Promise(resolve => child.once('close', resolve));
  const request = async (route, options) => {
    const response = await fetch(`${base}${route}`, {signal:AbortSignal.timeout(60000), ...options});
    const json = await response.json();
    assert.ok(response.ok, `${route} returned HTTP ${response.status}: ${JSON.stringify(json)}`); return json;
  };
  try {
    const deadline = Date.now() + 60000;
    while (true) {
      if (failure) throw failure;
      assert.ok(child.exitCode === null && child.signalCode === null, `Router exited before ready:\n${diagnostics}`);
      try { if ((await fetch(`${base}/health`, {signal:AbortSignal.timeout(1000)})).ok) break; } catch {}
      assert.ok(Date.now() < deadline, `Router health timed out:\n${diagnostics}`); await delay(100);
    }
    const before = await request('/models');
    const unloaded = before.data?.find(item => item.id === alias);
    assert.ok(unloaded, 'Router catalog omitted the configured model.');
    assert.notEqual(unloaded.status?.value, 'loaded', 'Listing a model must not load it.');
    const completion = await request('/v1/chat/completions', {
      method:'POST', headers:{'Content-Type':'application/json'},
      body:JSON.stringify({model:alias, messages:[{role:'user',content:'Say hello.'}], max_tokens:8, temperature:0, stream:false}),
    });
    assert.ok(completion.choices?.[0]?.message?.content, 'CPU inference returned no text.');
    assert.ok(completion.usage?.completion_tokens > 0, 'CPU inference omitted output-token usage.');
    const catalog = await request('/v1/models');
    assert.ok(catalog.data?.some(item => item.id === alias), 'OpenAI-compatible model catalog omitted the alias.');
    const props = await request(`/props?model=${alias}&autoload=false`);
    assert.equal(props.default_generation_settings?.n_ctx, 512, 'Worker context metadata must match its preset.');
    return {routerReady:true, unloadedCatalog:true, completionTokens:completion.usage.completion_tokens, context:props.default_generation_settings.n_ctx, diagnostics};
  } catch (error) {
    throw Error(`${error.message}\n${diagnostics}`, {cause:error});
  } finally {
    if (child.pid) {
      if (process.platform === 'win32') spawnSync('taskkill', ['/PID',String(child.pid),'/T','/F'], {stdio:'ignore',windowsHide:true,timeout:10000});
      else { try { process.kill(-child.pid, 'SIGTERM'); } catch {} }
    }
    await Promise.race([closed, delay(5000)]);
    if (child.exitCode === null && child.signalCode === null && child.pid && process.platform !== 'win32') { try { process.kill(-child.pid, 'SIGKILL'); } catch {} }
  }
}

export async function main() {
  assert.ok(['win32','linux'].includes(process.platform) && process.arch === 'x64', 'This smoke test targets hosted Windows/Linux x64.');
  const directory = path.join(root, 'src-tauri/resources/runtimes');
  const manifest = JSON.parse(await readFile(path.join(directory, 'runtime-manifest.json'), 'utf8'));
  assert.equal(manifest.backend, 'dynamic', 'This workflow must exercise the SDK-free dynamic package.');
  assert.deepEqual([...manifest.backends].sort(), ['cpu','vulkan'], 'Hosted CPU smoke must not download unused CUDA/HIP/SYCL assets.');
  const binary = path.join(directory, process.platform === 'win32' ? 'llama-server.exe' : 'llama-server');
  const report = {passed:false, platform:process.platform, arch:process.arch, tag:manifest.tag, commit:manifest.commit, packages:manifest.packages};
  const scratch = await mkdtemp(path.join(os.tmpdir(), 'hstudio-runtime-compatibility-'));
  const reportPath = path.join(root, 'artifacts/runtime-compatibility.json');
  try {
    run(process.execPath, [path.join(root, 'scripts/verify-runtime.mjs')]);
    report.imports = await dependencies(directory);
    report.version = run(binary, ['--version']);
    assert.ok(report.version.includes(manifest.commit.slice(0, 7)), 'Executable version does not report the pinned engine revision.');
    report.devices = run(binary, ['--list-devices']);
    assert.match(report.devices, /Available devices:/, 'Device enumeration did not complete.');
    report.inference = await exercise(binary, path.join(root, 'artifacts/models/SmolLM2-135M-Instruct.Q4_K_M.gguf'), scratch);
    report.passed = true; console.log(`${process.platform}: pinned dynamic runtime, CPU inference and router metadata passed.`);
  } catch (error) { report.error = error.message; throw error; }
  finally { await mkdir(path.dirname(reportPath), {recursive:true}); await writeFile(reportPath, JSON.stringify(report, null, 2) + '\n'); await rm(scratch, {recursive:true,force:true}); }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main();
