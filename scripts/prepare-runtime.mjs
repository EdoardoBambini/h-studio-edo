#!/usr/bin/env node
/** Build the pinned inference engine into ignored release resources. No runtime download on app startup. */
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { access, chmod, copyFile, mkdir, readFile, readdir, writeFile } from 'node:fs/promises';
import { availableParallelism, tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
try {
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const lock=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
const backend=process.argv.find(a=>a.startsWith('--backend='))?.split('=')[1]??(process.platform==='darwin'?'metal':'vulkan');
if(!['metal','vulkan','cpu'].includes(backend))throw new Error('Backend must be metal, vulkan, or cpu');
if(backend==='metal'&&process.platform!=='darwin')throw new Error('Metal requires macOS');
const target=path.join(root,'src-tauri/resources/runtimes');
const cache=path.join(root,'.runtime-build');
const source=path.join(cache,'llama.cpp');
const generator=process.platform==='win32'?null:(spawnSync('ninja',['--version'],{stdio:'ignore'}).status===0?'Ninja':'Unix Makefiles');
// MSBuild's file tracker still hits MAX_PATH in Vulkan's nested ExternalProject
// compiler checks. Keep Windows build trees short and separate per checkout.
function buildDirectory(selectedBackend) {
 return process.platform==='win32'
  ? path.join(process.env.LOCALAPPDATA || tmpdir(),'h-studio-build',createHash('sha256').update(root).digest('hex').slice(0,8),`${process.arch}-${selectedBackend}`)
  : path.join(cache,`build-${process.platform}-${process.arch}-${selectedBackend}-${generator==='Ninja'?'ninja':'make'}`);
}
const needsCpuFallback=backend==='vulkan';
const fallbackRelative=`cpu/${process.platform==='win32'?'llama-server.exe':'llama-server'}`;
const exe=process.platform==='win32'?'llama-server.exe':'llama-server';
const output=path.join(target,exe);
async function exists(p){try{await access(p);return true;}catch{return false;}}
async function sha(p){const h=createHash('sha256');for await(const chunk of createReadStream(p))h.update(chunk);return h.digest('hex');}
async function run(bin,args,opts={}){return new Promise((resolve,reject)=>{let text='';const p=spawn(bin,args,{cwd:root,stdio:opts.capture?['ignore','pipe','inherit']:'inherit',...opts});if(opts.capture)p.stdout.on('data',b=>{text+=b});p.on('error',reject);p.on('close',code=>code===0?resolve(text.trim()):reject(new Error(`${bin} exited with status ${code}`)));});}
await mkdir(target,{recursive:true});
const manifestPath=path.join(target,'runtime-manifest.json');
if(!process.argv.includes('--force')&&await exists(manifestPath)&&await exists(output)){
 const previous=JSON.parse(await readFile(manifestPath,'utf8'));
 if(previous.recipeVersion===lock.recipeVersion&&previous.commit===lock.commit&&previous.platform===process.platform&&previous.arch===process.arch&&previous.backend===backend&&previous.files?.[exe]===await sha(output)&&(!needsCpuFallback||(previous.fallback?.executable===fallbackRelative&&await exists(path.join(target,fallbackRelative))&&previous.files?.[fallbackRelative]===await sha(path.join(target,fallbackRelative))))){
  console.log(`Bundled llama.cpp ${lock.tag} (${backend}) already verified.`);process.exit(0);
 }
}
// Check native prerequisites before cloning or changing build resources.
const cmakeCheck=spawnSync('cmake',['--version'],{stdio:'ignore'});
if(cmakeCheck.error?.code==='ENOENT')throw new Error(process.platform==='win32'
 ? 'CMake was not found in PATH. Install it with: winget install --exact --id Kitware.CMake\nThen close and reopen your terminal and run npm start again. If CMake is already installed, add its bin directory to PATH. Windows source builds also require Visual Studio C++ Build Tools and the Vulkan SDK; see docs/WINDOWS_SOURCE.md.'
 : 'CMake was not found in PATH. Install CMake and reopen your terminal before preparing the runtime. See docs/RELEASES.md.');
if(cmakeCheck.error)throw cmakeCheck.error;
if(cmakeCheck.status!==0)throw new Error('CMake could not run. Check cmake --version in this terminal before preparing the runtime.');
await mkdir(cache,{recursive:true});
if(!await exists(path.join(source,'.git'))){
 await run('git',['clone','--depth','1','--branch',lock.tag,'--recurse-submodules',lock.repository,source]);
}
const commit=await run('git',['-C',source,'rev-parse','HEAD'],{capture:true});
if(commit!==lock.commit)throw new Error(`Runtime source is ${commit}, expected ${lock.commit}. Refusing to replace existing source.`);
await run('git',['-C',source,'submodule','update','--init','--recursive']);
async function buildRuntime(selectedBackend,destination) {
 const build=buildDirectory(selectedBackend);
 console.log(`Runtime build directory (${selectedBackend}): ${build}`);
 const args=['-S',source,'-B',build,'-DCMAKE_BUILD_TYPE=Release','-DBUILD_SHARED_LIBS=OFF','-DGGML_BACKEND_DL=OFF','-DGGML_NATIVE=OFF','-DGGML_OPENMP=OFF','-DLLAMA_BUILD_TESTS=OFF','-DLLAMA_BUILD_EXAMPLES=OFF','-DLLAMA_BUILD_SERVER=ON','-DLLAMA_BUILD_TOOLS=ON','-DLLAMA_BUILD_UI=OFF','-DLLAMA_USE_PREBUILT_UI=OFF','-DLLAMA_OPENSSL=OFF','-DLLAMA_CURL=OFF','-DGGML_METAL='+(selectedBackend==='metal'?'ON':'OFF'),'-DGGML_VULKAN='+(selectedBackend==='vulkan'?'ON':'OFF')];
 if(selectedBackend==='metal')args.push('-DGGML_METAL_EMBED_LIBRARY=ON');
 // Keep the fallback usable on x64 machines without AVX/AVX2. GPU builds keep
 // their existing optimized CPU kernels; no host-specific flags enter either.
 if(selectedBackend==='cpu'&&process.arch==='x64')for(const feature of ['SSE42','AVX','AVX2','AVX_VNNI','AVX512','FMA','F16C','BMI2'])args.push(`-DGGML_${feature}=OFF`);
 if(process.platform==='win32')args.push('-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded');
 else args.push('-G',generator);
 if(process.platform==='darwin')args.push('-DCMAKE_OSX_DEPLOYMENT_TARGET=13.3');
 await run('cmake',args);
 await run('cmake',['--build',build,'--config','Release','--target','llama-server','--parallel',String(Math.min(availableParallelism(),12))]);
 const candidates=[path.join(build,'bin',exe),path.join(build,'bin/Release',exe),path.join(build,'Release',exe)];
 const binary=(await Promise.all(candidates.map(async p=>await exists(p)?p:null))).find(Boolean);
 if(!binary)throw new Error(`llama-server (${selectedBackend}) was not produced by the build`);
 await mkdir(destination,{recursive:true});
 const installed=path.join(destination,exe);
 await copyFile(binary,installed);if(process.platform!=='win32')await chmod(installed,0o755);
 for(const directory of [path.dirname(binary),path.join(build,'bin')]){
  if(!await exists(directory))continue;
  for(const item of await readdir(directory,{withFileTypes:true})){
   if(item.isFile()&&/\.(dll|dylib|metallib)$|\.so(?:\.|$)/.test(item.name))await copyFile(path.join(directory,item.name),path.join(destination,item.name));
  }
 }
 return installed;
}
await buildRuntime(backend,target);
if(needsCpuFallback)await buildRuntime('cpu',path.join(target,'cpu'));
await mkdir(path.join(target,'licenses'),{recursive:true});
await copyFile(path.join(source,'LICENSE'),path.join(target,'licenses/llama.cpp-LICENSE'));
const notices=[];
async function collectLicenses(dir,relative=''){
 if(!await exists(dir))return;
 for(const item of await readdir(dir,{withFileTypes:true})){
  const rel=path.join(relative,item.name),full=path.join(dir,item.name);
  if(item.isDirectory())await collectLicenses(full,rel);
  else if(/^(LICENSE|LICENCE|COPYING|NOTICE)(\.|$)/i.test(item.name))notices.push(`\n===== ${rel} =====\n${await readFile(full,'utf8')}`);
 }
}
await collectLicenses(path.join(source,'vendor'),'vendor');
await writeFile(path.join(target,'licenses/THIRD-PARTY-NOTICES.txt'),notices.join('\n'));
// Both executables come from the same pinned revision. Validate the baseline
// build here so packaging also works on builders without Vulkan or AVX2.
const version=await run(needsCpuFallback?path.join(target,fallbackRelative):output,['--version'],{capture:true});
const files={};
async function inventory(directory,relative=''){
 for(const item of await readdir(directory,{withFileTypes:true})){
  const rel=path.join(relative,item.name),full=path.join(directory,item.name);
  if(item.isDirectory())await inventory(full,rel);
  else if(item.name!=='runtime-manifest.json'&&item.name!=='.gitkeep')files[rel.split(path.sep).join('/')]=await sha(full);
 }
}
await inventory(target);
await writeFile(manifestPath,JSON.stringify({schema:1,recipeVersion:lock.recipeVersion,repository:lock.repository,tag:lock.tag,commit:lock.commit,platform:process.platform,arch:process.arch,backend,...(needsCpuFallback?{fallback:{backend:'cpu',executable:fallbackRelative}}:{}),version,files},null,2)+'\n');
console.log(`Bundled ${exe}, ${backend}, SHA256 ${files[exe]}. Runtime files are excluded from Git.`);

} catch (error) {
 console.error(error?.code==='ENOENT' ? `Required build tool was not found: ${error.path ?? error.syscall}. Check your native build prerequisites and PATH (docs/RELEASES.md).` : error instanceof Error ? error.message : String(error));
 process.exitCode=1;
}
