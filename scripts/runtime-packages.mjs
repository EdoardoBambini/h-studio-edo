import {spawnSync} from 'node:child_process';
import {createHash, randomUUID} from 'node:crypto';
import {createReadStream, createWriteStream} from 'node:fs';
import {access, chmod, copyFile, lstat, mkdir, readFile, readdir, rename, rm, writeFile} from 'node:fs/promises';
import {Readable, Transform} from 'node:stream';
import {pipeline} from 'node:stream/promises';
import path from 'node:path';
import {extractTarGz, extractZip} from './runtime-archive.mjs';

export const exists = async file => { try { await access(file); return true; } catch { return false; } };
export async function fileHash(file) { const hash = createHash('sha256'); for await (const bytes of createReadStream(file)) hash.update(bytes); return hash.digest('hex'); }
const releaseBase = 'https://github.com/ggml-org/llama.cpp/releases/download/';
const supportedHosts = new Set(['darwin-arm64', 'linux-x64', 'win32-x64']);
const ordered = ['cpu', 'metal', 'vulkan', 'cuda', 'hip', 'sycl'];

export function validateAssetLock(assets, engine) {
  if (assets.schema !== 1 || assets.repository !== 'ggml-org/llama.cpp' || assets.tag !== engine.tag || assets.commit !== engine.commit || !/^b\d+$/.test(assets.tag) || !/^[a-f0-9]{40}$/.test(assets.commit)) throw Error('Prebuilt runtime lock does not match the engine pin.');
  for (const [name, value] of Object.entries(assets.assets || {})) if (!/^[A-Za-z0-9_.-]+$/.test(name) || !/^[a-f0-9]{64}$/.test(value.sha256) || !Number.isSafeInteger(value.size) || value.size <= 0 || value.size > 1536 * 1024 ** 2) throw Error('Invalid prebuilt runtime asset lock.');
}

export function cudaVariantsFor(platform) {
  const windows = platform === 'win32';
  return [
    {version: windows ? '12.4' : '12.8', directory: 'cuda/12', library: `cuda/12/${windows ? 'ggml-cuda.dll' : 'libggml-cuda.so'}`, minimumDriverApi: windows ? 12040 : 12080, minCompute: [5, 0], maxComputeMajor: windows ? 9 : 12},
    {version: '13.4', directory: 'cuda/13', library: `cuda/13/${windows ? 'ggml-cuda.dll' : 'libggml-cuda.so'}`, minimumDriverApi: 13040, minCompute: [7, 5]},
  ];
}
const compute = value => Number(value[0]) * 10 + Number(value[1]);
export function compatibleCuda(variant, hardware) {
  return Number.isInteger(hardware.cudaDriverApi) && hardware.cudaDriverApi >= variant.minimumDriverApi
    && hardware.compute?.length > 0 && hardware.compute.every(cap => Array.isArray(cap) && cap.length===2 && cap.every(value=>Number.isInteger(value)&&value>=0) && compute(cap) >= compute(variant.minCompute) && (!variant.maxComputeMajor || cap[0] <= variant.maxComputeMajor));
}

export function packagePlan({platform, arch, mode = 'baseline', hardware = {}, backend, cudaMajor, tag = 'b12167'}) {
  if (!supportedHosts.has(`${platform}-${arch}`)) throw Error('Prebuilt runtimes support Apple Silicon macOS, Windows x64 and Linux x64.');
  if (!['auto','baseline','all'].includes(mode) || backend && !ordered.includes(backend) || cudaMajor && !['12','13'].includes(String(cudaMajor))) throw Error('Unsupported runtime backend selection.');
  if (backend === 'metal' && platform !== 'darwin' || platform === 'darwin' && backend && !['metal','cpu'].includes(backend)) throw Error('This backend is not supported on this OS.');
  const vendors = new Set(hardware.vendors || []), windows = platform === 'win32';
  let backends;
  if (platform === 'darwin') { if (backend === 'cpu') throw Error('The pinned macOS package includes Metal and its CPU fallback. Use Auto or build a CPU-only runtime with --build.'); backends = ['metal', 'cpu']; }
  else if (backend === 'cpu') backends = ['cpu'];
  else if (backend) backends = ['cpu', 'vulkan', backend];
  else if (mode === 'all') backends = ['cpu', 'vulkan', 'cuda', 'hip', ...(windows ? ['sycl'] : [])];
  else backends = ['cpu', 'vulkan', ...(mode === 'auto' && vendors.has('nvidia') && cudaVariantsFor(platform).some(variant => compatibleCuda(variant, hardware)) ? ['cuda'] : []), ...(mode === 'auto' && vendors.has('amd') && hardware.rocmRuntime ? ['hip'] : []), ...(mode === 'auto' && vendors.has('intel') && windows ? ['sycl'] : [])];
  backends = ordered.filter(item => backends.includes(item));
  if (backends.includes('metal') && platform !== 'darwin' || backends.includes('sycl') && !windows) throw Error('This backend has no compatible pinned dynamic package for this OS.');
  const variants = !backends.includes('cuda') ? [] : cudaMajor
    ? cudaVariantsFor(platform).filter(variant=>variant.directory===`cuda/${cudaMajor}`)
    : mode === 'all' ? cudaVariantsFor(platform) : cudaVariantsFor(platform).filter(variant=>compatibleCuda(variant,hardware)).slice(-1);
  if (backends.includes('cuda') && !variants.length) throw Error('No compatible CUDA package was detected. Select --cuda-major=12 or --cuda-major=13 explicitly, or use the CPU/Vulkan baseline.');
  const platformName = windows ? 'win' : 'ubuntu';
  const assets = [{name: platform === 'darwin' ? `llama-${tag}-bin-macos-arm64.tar.gz` : windows ? `llama-${tag}-bin-win-cpu-x64.zip` : `llama-${tag}-bin-ubuntu-x64.tar.gz`, role: 'primary', backend: platform === 'darwin' ? 'metal' : 'cpu'}];
  for (const item of backends.filter(item => !['cpu', 'metal', 'cuda'].includes(item))) {
    assets.push({name: `llama-${tag}-bin-${platformName}-${item === 'hip' ? 'rocm-10.0' : item}-x64.${windows ? 'zip' : 'tar.gz'}`, role: 'backend', backend: item});
  }
  for (const variant of variants) {
    assets.push({name: `llama-${tag}-bin-${platformName}-cuda-${variant.version}-x64.${windows ? 'zip' : 'tar.gz'}`, role: 'cuda', backend: 'cuda', variant});
    assets.push({name: windows ? `cudart-llama-bin-win-cuda-${variant.version}-x64.zip` : `cudart-llama-${tag}-bin-ubuntu-cuda-${variant.version}-x64.tar.gz`, role: 'cuda-runtime', backend: 'cuda', variant});
  }
  return {backends, cudaVariants: variants, assets};
}

export function windowsPowerShellEnvironment(source=process.env) {
  const env={...source};
  // PowerShell 7 exports its own PSModulePath. Windows PowerShell 5 cannot load
  // those .NET modules; let the child rebuild its own builtin module path.
  for(const key of Object.keys(env))if(key.toLowerCase()==='psmodulepath')delete env[key];
  return env;
}
function capture(binary, args) {
  const result = spawnSync(binary, args, {env:/powershell\.exe$/i.test(binary)?windowsPowerShellEnvironment():process.env,encoding: 'utf8', windowsHide: true, timeout: 15000, maxBuffer: 1024 * 1024});
  return result.status === 0 ? result.stdout : '';
}
export async function detectHardware({platform = process.platform, env = process.env} = {}) {
  const vendors = new Set();
  if (platform === 'linux') {
    for (const entry of await readdir('/sys/class/drm').catch(() => [])) {
      if (!/^card\d+$/.test(entry)) continue;
      const vendor = (await readFile(`/sys/class/drm/${entry}/device/vendor`, 'utf8').catch(() => '')).trim().toLowerCase();
      if (vendor === '0x10de') vendors.add('nvidia'); if (vendor === '0x1002') vendors.add('amd'); if (vendor === '0x8086') vendors.add('intel');
    }
  } else if (platform === 'win32') {
    const text = capture('powershell.exe', ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', "Get-CimInstance Win32_VideoController | Select-Object Name,PNPDeviceID | ConvertTo-Json -Compress"]);
    try { for (const row of [JSON.parse(text)].flat()) { const value = `${row.PNPDeviceID} ${row.Name}`; if (/VEN_10DE|NVIDIA/i.test(value)) vendors.add('nvidia'); if (/VEN_1002|AMD|Radeon/i.test(value)) vendors.add('amd'); if (/VEN_8086|Intel/i.test(value)) vendors.add('intel'); } } catch { /* Unknown means baseline, not a guessed vendor backend. */ }
  }
  const result = {vendors: [...vendors], compute: [], cudaDriverApi: null, rocmRuntime: false};
  if (vendors.has('nvidia')) {
    const smi = platform === 'win32' && await exists(path.join(env.SystemRoot || 'C:\\Windows', 'System32/nvidia-smi.exe')) ? path.join(env.SystemRoot || 'C:\\Windows', 'System32/nvidia-smi.exe') : 'nvidia-smi';
    const version = capture(smi, []).match(/CUDA Version:\s*(\d+)\.(\d+)/);
    if (version) result.cudaDriverApi = Number(version[1]) * 1000 + Number(version[2]) * 10;
    const capabilities=capture(smi, ['--query-gpu=compute_cap', '--format=csv,noheader,nounits']).trim().split(/\r?\n/).map(value=>value.trim());
    result.compute=capabilities.length&&capabilities.every(value=>/^\d+\.\d+$/.test(value))?capabilities.map(value=>value.split('.').map(Number)):[];
  }
  if (vendors.has('amd')) {
    const candidates = [env.HIP_PATH, env.ROCM_PATH, ...(platform === 'linux' ? ['/opt/rocm', ...(await readdir('/opt').catch(() => [])).filter(name => /^rocm-[\d.]+$/.test(name)).slice(0,16).map(name => `/opt/${name}`)] : [])].filter(Boolean);
    for (const directory of candidates) if (await exists(path.join(directory, platform === 'win32' ? 'bin/rocblas.dll' : 'lib/libamdhip64.so'))) result.rocmRuntime = true;
  }
  return result;
}

async function fetchRelease(url, fetcher) {
  for (let redirects = 0; redirects <= 5; redirects++) {
    const parsed = new URL(url);
    if (parsed.protocol !== 'https:' || !['github.com', 'release-assets.githubusercontent.com', 'objects.githubusercontent.com', 'raw.githubusercontent.com'].includes(parsed.hostname)) throw Error('Invalid runtime download origin.');
    const response = await fetcher(url, {redirect: 'manual', signal: AbortSignal.timeout(600000)});
    if ([301,302,303,307,308].includes(response.status)) { const location = response.headers.get('location'); await response.body?.cancel(); if (!location) throw Error('Invalid runtime download redirect.'); url = new URL(location,url).href; continue; }
    return response;
  }
  throw Error('Too many runtime download redirects.');
}
export async function downloadAsset(name, asset, directory, {fetcher = fetch, log = console.log, tag = 'b12167', url = `${releaseBase}${tag}/${name}`} = {}) {
  await mkdir(directory, {recursive: true, mode: 0o700});
  const file = path.join(directory, `${asset.sha256}-${name}`);
  if (await exists(file) && (await lstat(file)).isFile() && !(await lstat(file)).isSymbolicLink() && await fileHash(file) === asset.sha256) return file;
  const temporary = `${file}.${randomUUID()}.part`;
  log(`Downloading inference runtime: ${name}`);
  try {
    const response = await fetchRelease(url, fetcher);
    if (!response.ok || !response.body) throw Error(`Runtime download failed (${response.status}): ${name}`);
    const declared = response.headers.get('content-length');
    if (declared && Number(declared) !== asset.size) throw Error(`Runtime asset size changed: ${name}`);
    const digest = createHash('sha256'); let bytes = 0, notified = Date.now();
    const check = new Transform({transform(chunk,_encoding,callback) { bytes += chunk.length; if (bytes > asset.size) return callback(Error(`Runtime asset exceeds its pinned size: ${name}`)); digest.update(chunk); if (Date.now()-notified > 5000) { log(`${name}: ${Math.floor(bytes/asset.size*100)}%`); notified=Date.now(); } callback(null,chunk); }});
    await pipeline(Readable.fromWeb(response.body),check,createWriteStream(temporary,{flags:'wx',mode:0o600}));
    if (bytes !== asset.size || digest.digest('hex') !== asset.sha256) throw Error(`Runtime checksum verification failed: ${name}`);
    await rm(file,{force:true}); await rename(temporary,file); return file;
  } finally { await rm(temporary,{force:true}); }
}

async function inventory(directory, prefix = '') {
  const files = Object.create(null);
  for (const item of await readdir(directory,{withFileTypes:true})) {
    const relative = prefix + item.name, full = path.join(directory,item.name);
    if (item.isDirectory()) Object.assign(files, await inventory(full, relative+'/'));
    else if (item.isFile()) {if(relative !== 'runtime-manifest.json' && item.name !== '.gitkeep')files[relative] = await fileHash(full);}
    else throw Error('Runtime resources must contain regular files only.');
  }
  return files;
}
const executable = platform => platform === 'win32' ? 'llama-server.exe' : 'llama-server';
const commonLibrary = name => /^(?:lib)?(?:ggml(?:-base|-cpu[^.]*)?|llama[^.]*|mtmd)(?:\.|$)/.test(name) && !/^(?:lib)?ggml-(?:vulkan|cuda|hip|sycl)/.test(name);

export async function mergePackage(stage, extracted, entries, item, {platform, primaryNames}) {
  const copied = [];
  for (const relative of entries) {
    const name = path.posix.basename(relative), full = path.join(extracted,...relative.split('/'));
    if (/^(?:LICENSE|LICENCE|COPYING|NOTICE)/i.test(name)) { const target = path.join(stage,'licenses',item.name,name); await mkdir(path.dirname(target),{recursive:true}); await copyFile(full,target); continue; }
    // The macOS package links RPC into its core dylib dependency closure even
    // when no RPC endpoint is configured. Dynamic Windows/Linux do not need it.
    if (platform !== 'darwin' && /ggml-rpc/.test(name) || /(?:llama-(?!server-impl)|mtmd).*-impl\.(?:dll|so|dylib)/.test(name)) continue;
    let target;
    if (item.role === 'primary') target = path.join(stage,name);
    else if (item.role === 'cuda') {
      if (!/^(?:lib)?ggml-cuda\.(?:dll|so)$/.test(name)) {
        if (platform === 'win32' && primaryNames.has(name) && await fileHash(path.join(stage,name)) !== await fileHash(full)) throw Error(`Runtime core ABI collision: ${name}`);
        continue;
      }
      target = path.join(stage,item.variant.directory,name);
    } else if (item.role === 'cuda-runtime') target = path.join(stage,item.variant.directory,name);
    else {
      if (primaryNames.has(name)) {
        if (platform === 'win32' && await fileHash(path.join(stage,name)) !== await fileHash(full)) throw Error(`Runtime core ABI collision: ${name}`);
        continue;
      }
      if (name === executable(platform) || commonLibrary(name)) continue;
      if (item.backend === 'vulkan' && !/^(?:lib)?ggml-vulkan\.so(?:\.\d+)*$|^ggml-vulkan\.dll$/.test(name)) continue;
      target = path.join(stage,name);
    }
    await mkdir(path.dirname(target),{recursive:true});
    if (await exists(target)) { if (await fileHash(target) !== await fileHash(full)) throw Error(`Conflicting runtime dependency: ${name}`); }
    else await copyFile(full,target);
    if (name === executable(platform)) await chmod(target,0o755);
    copied.push(name);
  }
  return copied;
}

/** MSVC's redistributable DLLs are app-local; never copy a graphics driver DLL.
 * Sources are Windows' own System32 or Microsoft's signed VS redistributables. */
export function windowsRuntimeDiagnostic(result) {
  const raw=String(result.error?.message||result.stderr||result.stdout||`PowerShell exited with status ${result.status}`).slice(0,12000);
  // Windows PowerShell serializes -EncodedCommand errors as CLIXML. Keep the
  // useful text, discard XML/control formatting, and bound what reaches logs.
  return raw.replace(/_x([a-f0-9]{4})_/gi,(_whole,hex)=>String.fromCharCode(parseInt(hex,16))).replace(/<[^>]*>/g,' ').replace(/&lt;/g,'<').replace(/&gt;/g,'>').replace(/&amp;/g,'&').replace(/[\x00-\x08\x0b\x0c\x0e-\x1f]/g,'').replace(/\s+/g,' ').trim().slice(0,3000);
}
const windowsCrtNames = ['msvcp140.dll','msvcp140_1.dll','msvcp140_2.dll','msvcp140_atomic_wait.dll','msvcp140_codecvt_ids.dll','vcruntime140.dll','vcruntime140_1.dll','vcruntime140_threads.dll','concrt140.dll'];
const windowsCrtRequired = ['msvcp140.dll','vcruntime140.dll','vcruntime140_1.dll'];
const windowsCrtPolicy = 1;
const windowsCrtVersion = value => typeof value === 'string' && /^14\.\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(value);

export function validateWindowsRuntimeSet(report) {
  if (!windowsCrtVersion(report?.version) || !Array.isArray(report.files) || report.files.length > windowsCrtNames.length) throw Error('Invalid Microsoft VC runtime report.');
  const names = new Set();
  let directory;
  for (const file of report.files) {
    if (!windowsCrtNames.includes(file?.name) || typeof file.path !== 'string' || !path.win32.isAbsolute(file.path)
      || path.win32.basename(file.path).toLowerCase() !== file.name || file.version !== report.version || file.machine !== 'x64' || names.has(file.name)) {
      throw Error('Invalid or mixed Microsoft VC runtime files.');
    }
    const current = path.win32.normalize(path.win32.dirname(file.path)).toLowerCase();
    if (directory && current !== directory) throw Error('Microsoft VC runtime libraries must come from one directory.');
    directory = current;
    names.add(file.name);
  }
  if (!windowsCrtRequired.every(name=>names.has(name))) throw Error('A complete Microsoft Visual C++ x64 runtime is required. Install the current Visual C++ x64 Redistributable or Visual Studio C++ Build Tools, then retry.');
  return report;
}

function hasWindowsRuntimeSet(manifest) {
  return manifest.windowsCrt?.policy === windowsCrtPolicy && windowsCrtVersion(manifest.windowsCrt.version)
    && windowsCrtRequired.every(name=>Object.hasOwn(manifest.files||{},name));
}

export async function collectWindowsRuntime(directory,{run=spawnSync}={}) {
  const script = String.raw`
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Import-Module -Name (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1') -ErrorAction Stop
$names = @('msvcp140.dll','msvcp140_1.dll','msvcp140_2.dll','msvcp140_atomic_wait.dll','msvcp140_codecvt_ids.dll','vcruntime140.dll','vcruntime140_1.dll','vcruntime140_threads.dll','concrt140.dll')
$required = @('msvcp140.dll','vcruntime140.dll','vcruntime140_1.dll')
$system = [Environment]::GetFolderPath('System')
$directories = @($system)
$installer = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio\Installer\vswhere.exe'
if (Test-Path -LiteralPath $installer) {
  foreach ($installation in @(& $installer -products '*' -property installationPath)) {
    $redist = Join-Path $installation 'VC\Redist\MSVC'
    if (Test-Path -LiteralPath $redist) {
      foreach ($version in @(Get-ChildItem -LiteralPath $redist -Directory | Where-Object {$_.Name -match '^\d+\.\d+\.\d+(?:\.\d+)?$'} | Sort-Object {[version]$_.Name} -Descending | Select-Object -First 16)) {
        $directories += @(Get-ChildItem -LiteralPath (Join-Path $version.FullName 'x64') -Directory -Filter 'Microsoft.VC*.CRT' -ErrorAction SilentlyContinue | ForEach-Object FullName)
      }
    }
  }
}
function Test-X64Pe([string]$file) {
  $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($file))
  try {
    if ($reader.BaseStream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5a4d) { return $false }
    $reader.BaseStream.Position = 60
    $offset = $reader.ReadUInt32()
    if ($offset -lt 64 -or $offset -gt $reader.BaseStream.Length - 6) { return $false }
    $reader.BaseStream.Position = $offset
    return ($reader.ReadUInt32() -eq 0x4550 -and $reader.ReadUInt16() -eq 0x8664)
  } finally { $reader.Dispose() }
}
$sets = @()
foreach ($directory in ($directories | Select-Object -Unique)) {
  $entries = @()
  foreach ($name in $names) {
    $file = Join-Path $directory $name
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { continue }
    $item = Get-Item -LiteralPath $file
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
    $info = $item.VersionInfo
    if ($info.FileMajorPart -ne 14) { continue }
    $version = [version]::new($info.FileMajorPart,$info.FileMinorPart,$info.FileBuildPart,$info.FilePrivatePart).ToString()
    $entries += [pscustomobject]@{name=$name;path=$item.FullName;version=$version;machine='x64'}
  }
  foreach ($group in ($entries | Group-Object version)) {
    if (@($required | Where-Object {$_ -notin $group.Group.name}).Count) { continue }
    $sets += [pscustomobject]@{version=[version]$group.Name;files=@($group.Group);system=($directory -eq $system)}
  }
}
# Selecting the first signed copy of each DLL can mix old Visual Studio
# libraries with a newer installed runtime. Ship one coherent set instead.
foreach ($set in ($sets | Sort-Object -Property @{Expression='version';Descending=$true},@{Expression='system';Descending=$true})) {
  $valid = $true
  foreach ($file in $set.files) {
    if (-not (Test-X64Pe $file.path)) { $valid = $false; break }
    $signature = Get-AuthenticodeSignature -LiteralPath $file.path
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation(?:,|$)') {
      $valid = $false; break
    }
  }
  if ($valid) {
    @{version=$set.version.ToString();files=$set.files} | ConvertTo-Json -Depth 4 -Compress
    exit 0
  }
}
throw 'No complete, signed Microsoft Visual C++ x64 runtime set was found.'
`;
  const result = run('powershell.exe',['-NoLogo','-NoProfile','-NonInteractive','-EncodedCommand',Buffer.from(script,'utf16le').toString('base64')],{env:windowsPowerShellEnvironment(),encoding:'utf8',windowsHide:true,timeout:60000,maxBuffer:128*1024});
  if (result.status !== 0 || result.error) throw Error(`Cannot verify the Microsoft VC runtime: ${windowsRuntimeDiagnostic(result)}. Install Visual Studio C++ Build Tools, then retry preparing the provider.`);
  let report; try {report=JSON.parse(result.stdout.trim());}catch {throw Error('Invalid Microsoft VC runtime report.');}
  const {version,files}=validateWindowsRuntimeSet(report);
  for (const file of files) {
    const target=path.join(directory,file.name);
    if (await exists(target)) {if(await fileHash(target)!==await fileHash(file.path))throw Error(`VC runtime collision: ${file.name}`);}
    else await copyFile(file.path,target);
  }
  return {policy:windowsCrtPolicy,version};
}

export async function verifyRuntimeDirectory(directory, engine, {platform = process.platform, arch = process.arch} = {}) {
  if (!(await lstat(directory)).isDirectory() || (await lstat(directory)).isSymbolicLink() || !(await lstat(path.join(directory,'runtime-manifest.json'))).isFile() || (await lstat(path.join(directory,'runtime-manifest.json'))).isSymbolicLink()) throw Error('Runtime resources must be ordinary files and directories.');
  const manifest = JSON.parse(await readFile(path.join(directory,'runtime-manifest.json'),'utf8'));
  if (manifest.schema !== 1 || manifest.commit !== engine.commit || manifest.recipeVersion !== engine.recipeVersion || manifest.platform !== platform || manifest.arch !== arch || !['cpu','metal','vulkan','dynamic'].includes(manifest.backend)) throw Error('Runtime does not match this native build. Run npm run runtime:prepare.');
  if (!manifest.files?.[executable(platform)]) throw Error('Runtime manifest does not include llama-server.');
  if (manifest.backend === 'vulkan') { const fallback = `cpu/${executable(platform)}`; if (manifest.fallback?.backend !== 'cpu' || manifest.fallback?.executable !== fallback || !manifest.files[fallback]) throw Error('Vulkan runtime is missing its independent CPU fallback.'); }
  if (manifest.backend === 'dynamic' && (!Array.isArray(manifest.backends) || !manifest.backends.includes('cpu') || manifest.backends.some(item=>!ordered.includes(item)))) throw Error('Dynamic runtime has no valid baseline CPU backend.');
  if (platform === 'win32' && manifest.backend === 'dynamic' && !hasWindowsRuntimeSet(manifest)) throw Error('The Windows runtime uses an outdated Microsoft VC library selection. Run npm run runtime:prepare.');
  for(const [relative,expected]of Object.entries(manifest.files))if(!/^[a-f0-9]{64}$/.test(expected)||!relative||/[\\\0-\x1f:]/.test(relative)||relative.split('/').some(part=>!part||part==='.'||part==='..')||path.isAbsolute(relative))throw Error('Invalid runtime manifest entry.');
  // Dynamic backend discovery loads every matching module, so extra unlisted
  // libraries and linked ancestor directories must fail verification too.
  const actual=await inventory(directory);
  if(JSON.stringify(Object.keys(actual).sort())!==JSON.stringify(Object.keys(manifest.files).sort()))throw Error('Runtime inventory differs from its verified manifest.');
  for (const [relative, expected] of Object.entries(manifest.files)) {
    if (actual[relative] !== expected) throw Error(`Runtime verification failed: ${relative}`);
  }
  for (const variant of manifest.cudaVariants || []) {
    const pinned = cudaVariantsFor(platform).find(item=>item.directory===variant.directory);
    if (!pinned || Object.keys(pinned).some(key=>JSON.stringify(variant[key])!==JSON.stringify(pinned[key])) || !manifest.files[variant.library]) throw Error('Invalid isolated CUDA runtime variant.');
  }
  return manifest;
}

export function probeRuntime(directory, engine, {platform = process.platform} = {}) {
  const env = {...process.env}; delete env.GGML_BACKEND_PATH;
  const variable = platform === 'win32' ? 'PATH' : platform === 'linux' ? 'LD_LIBRARY_PATH' : 'DYLD_LIBRARY_PATH';
  if (platform === 'win32') {
    // A prepared Windows runtime must not depend on developer SDK directories.
    for (const key of Object.keys(env)) if (key.toLowerCase() === 'path') delete env[key];
    const windows = process.env.SystemRoot || process.env.WINDIR || 'C:\\Windows';
    env.PATH = [directory,path.win32.join(windows,'System32'),windows].join(path.delimiter);
  } else env[variable] = directory + path.delimiter + (env[variable] || '');
  const run = argument => {
    const result = spawnSync(path.join(directory,executable(platform)),[argument],{cwd:directory,env,encoding:'utf8',timeout:20000,windowsHide:true,maxBuffer:512*1024});
    if (result.error || result.status !== 0) throw Error(`The downloaded runtime could not start (${argument}): ${result.error?.message || (result.stderr || result.stdout || `exit ${result.status}`).slice(0,1000)}. Check the OS runtime libraries and graphics driver.`);
    return result.stdout + result.stderr;
  };
  const version = run('--version'), commit = version.match(/commit\s+([a-f0-9]{7,40})/i)?.[1];
  if (!commit || !engine.commit.startsWith(commit)) throw Error('The downloaded runtime reports a different engine revision.');
  if (!run('--list-devices').includes('Available devices:')) throw Error('The downloaded runtime returned an invalid device report.');
  const help = run('--help');
  if (!['--models-preset','--models-max','draft-dflash','--jinja'].every(option=>help.includes(option))) throw Error('The downloaded runtime lacks required router or speculative-decoding features.');
  return version.trim();
}

async function preparationLock(cache) {
  await mkdir(cache,{recursive:true,mode:0o700}); const file = path.join(cache,'acquire.lock');
  for (let attempt=0;attempt<2;attempt++) {
    try { await writeFile(file,String(process.pid),{flag:'wx',mode:0o600}); return async()=>rm(file,{force:true}); }
    catch(error) {
      if (error.code !== 'EEXIST') throw error;
      const pid = Number(await readFile(file,'utf8').catch(()=>'')); let running = true;
      try { if (!Number.isInteger(pid) || pid<=0) throw Error('invalid pid'); process.kill(pid,0); } catch(error) { if (error.code==='ESRCH') running=false; }
      if (running || attempt) throw Error('Another runtime preparation is running. Wait for it to finish.');
      await rm(file,{force:true});
    }
  }
}

/** A direct desktop build must not reuse an old all-vendor resource tree. Keep
 * intentional CPU/static Vulkan/Metal builds; remove only known vendor additions. */
export async function ensureBuildBaseline(root, acquire = acquireRuntime) {
  let manifest;
  try { manifest=JSON.parse(await readFile(path.join(root,'src-tauri/resources/runtimes/runtime-manifest.json'),'utf8')); }
  catch { return false; } // The normal verifier reports missing/damaged resources.
  const optional=['cuda','hip','sycl'];
  const vendorExpanded=(Array.isArray(manifest.backends)&&manifest.backends.some(backend=>optional.includes(backend)))
    || (Array.isArray(manifest.cudaVariants)&&manifest.cudaVariants.length);
  const outdatedWindows=manifest.platform==='win32'&&manifest.backend==='dynamic'&&!hasWindowsRuntimeSet(manifest);
  if (!vendorExpanded && !outdatedWindows) return false;
  await acquire({root,mode:'baseline',...(!vendorExpanded&&manifest.backends?.length===1&&manifest.backends[0]==='cpu'?{backend:'cpu'}:{})});
  return true;
}

export async function acquireRuntime({root, platform = process.platform, arch = process.arch, mode = 'baseline', backend, cudaMajor, target = path.join(root,'src-tauri/resources/runtimes'), noProbe = false, force = false, hardware, fetcher = fetch, log = console.log} = {}) {
  const engine = JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8')), assets = JSON.parse(await readFile(path.join(root,'runtime.assets.lock.json'),'utf8')); validateAssetLock(assets,engine);
  const plan = packagePlan({platform,arch,mode,backend,cudaMajor,tag:assets.tag,hardware: hardware || (mode==='auto'||backend==='cuda'&&!cudaMajor?await detectHardware({platform}):{})});
  for (const item of plan.assets) if (!assets.assets[item.name]) throw Error(`Missing pinned runtime asset: ${item.name}`);
  if (!force) {
    try {
      const current=await verifyRuntimeDirectory(target,engine,{platform,arch});
      const backends=[...new Set([...(current.backends || [current.backend]),...(current.backend==='metal'?['cpu']:[])])];
      const variants=current.cudaVariants || [];
      // A vendor-expanded cache must never silently turn a normal build back
      // into a multi-gigabyte installer. Match the requested payload exactly.
      if (backends.length===plan.backends.length && plan.backends.every(backend=>backends.includes(backend))
        && variants.length===plan.cudaVariants.length && plan.cudaVariants.every(variant=>variants.some(saved=>saved.version===variant.version))) {
        log(`Inference runtime ready: ${engine.tag} (${backends.join(', ')}).`);return current;
      }
    } catch { /* Acquire atomically instead of rebuilding an unchecked source copy. */ }
  }
  if (await exists(target)) { const stat=await lstat(target); if (!stat.isDirectory()||stat.isSymbolicLink()) throw Error('Runtime destination must be an ordinary directory.');const entries=await readdir(target);if(entries.some(entry=>entry!=='.gitkeep')&&!entries.includes('runtime-manifest.json'))throw Error('Refusing to replace an unrelated runtime destination.'); }
  const cache=path.join(root,'.runtime-build/prebuilt'), unlock=await preparationLock(cache), stage=path.join(path.dirname(target),`.runtimes-${randomUUID()}`); const packages=[];
  try {
    await mkdir(stage,{recursive:true,mode:0o700});
    if (await exists(path.join(target,'.gitkeep'))) await copyFile(path.join(target,'.gitkeep'),path.join(stage,'.gitkeep'));
    const primaryNames = new Set();
    for(const item of plan.assets) {
      const asset=assets.assets[item.name], archive=await downloadAsset(item.name,asset,cache,{fetcher,log,tag:assets.tag}); const unpack=path.join(cache,`unpack-${randomUUID()}`);await mkdir(unpack,{mode:0o700});
      try { const entries=await(item.name.endsWith('.zip')?extractZip:extractTarGz)(archive,unpack);const copied=await mergePackage(stage,unpack,entries,item,{platform,primaryNames}); if(item.role==='primary')for(const name of copied)primaryNames.add(name);if(item.role==='cuda'&&!copied.includes(path.posix.basename(item.variant.library)))throw Error('CUDA package is missing its backend library.'); }
      finally {await rm(unpack,{recursive:true,force:true});}
      packages.push({name:item.name,sha256:asset.sha256,size:asset.size});
    }
    const windowsCrt=platform === 'win32' && process.platform === 'win32' ? await collectWindowsRuntime(stage) : null;
    if(platform==='win32'){await mkdir(path.join(stage,'licenses'),{recursive:true});await copyFile(path.join(root,'scripts/licenses/Microsoft-VC-runtime-NOTICE.txt'),path.join(stage,'licenses/Microsoft-VC-runtime-NOTICE.txt'));}
    for(const variant of plan.cudaVariants){const name=`NVIDIA-CUDA-${variant.version}-EULA.txt`,local=path.join(root,'scripts/licenses',name);if(!assets.licenses?.[name]||await fileHash(local)!==assets.licenses[name].sha256)throw Error(`Pinned CUDA licence verification failed: ${name}`);await mkdir(path.join(stage,'licenses'),{recursive:true});await copyFile(local,path.join(stage,'licenses',name));}
    // Upstream Windows packages retain LLVM notices but do not include the engine's MIT file.
    const license='94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d';
    let licenseText;const local=path.join(root,'scripts/licenses/llama.cpp-LICENSE');if(await exists(local)&&await fileHash(local)===license)licenseText=await readFile(local);
    else {const response=await fetchRelease(`https://raw.githubusercontent.com/ggml-org/llama.cpp/${engine.commit}/LICENSE`,fetcher);if(!response.ok)throw Error('Cannot fetch the pinned engine licence.');licenseText=Buffer.from(await response.arrayBuffer());if(licenseText.length>65536||createHash('sha256').update(licenseText).digest('hex')!==license)throw Error('Pinned engine licence verification failed.');}
    await mkdir(path.join(stage,'licenses'),{recursive:true});await writeFile(path.join(stage,'licenses/llama.cpp-LICENSE'),licenseText);
    const version=noProbe?'':probeRuntime(stage,engine,{platform});const files=await inventory(stage);
    const manifest={schema:1,recipeVersion:engine.recipeVersion,repository:engine.repository,tag:engine.tag,commit:engine.commit,platform,arch,backend:platform==='darwin'?'metal':'dynamic',backends:plan.backends,packages,...(plan.cudaVariants.length?{cudaVariants:plan.cudaVariants}:{}),...(windowsCrt?{windowsCrt}:{}),version,files};
    await writeFile(path.join(stage,'runtime-manifest.json'),JSON.stringify(manifest,null,2)+'\n');await verifyRuntimeDirectory(stage,engine,{platform,arch});
    const backup=`${target}.previous-${randomUUID()}`;let moved=false;
    try {if(await exists(target)){await rename(target,backup);moved=true;}await rename(stage,target);}catch(error){if(moved)await rename(backup,target);throw Error(`Could not replace runtime resources. Close the source provider and retry: ${error.message}`);}
    if(moved)await rm(backup,{recursive:true,force:true});log(`Prepared ${engine.tag}: ${plan.backends.join(', ')}. No GPU SDK was required.`);return manifest;
  } finally {await rm(stage,{recursive:true,force:true});await unlock();}
}
