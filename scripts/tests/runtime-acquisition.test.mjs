import assert from 'node:assert/strict';
import test from 'node:test';
import {createHash} from 'node:crypto';
import {copyFile,mkdtemp,mkdir,readFile,readdir,rm,symlink,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {deflateRawSync,gzipSync} from 'node:zlib';
import {fileURLToPath} from 'node:url';
import {archivePath,extractTarGz,extractZip} from '../runtime-archive.mjs';
import {acquireRuntime,collectWindowsRuntime,compatibleCuda,cudaVariantsFor,downloadAsset,ensureBuildBaseline,fileHash,mergePackage,packagePlan,validateAssetLock,validateWindowsRuntimeSet,verifyRuntimeDirectory,windowsPowerShellEnvironment,windowsRuntimeDiagnostic} from '../runtime-packages.mjs';
import {runtimeArguments} from '../acquire-runtime.mjs';
import {hostGraphicsLibraries,missingDependencies,runtimePackagingEnvironment} from '../runtime-packaging.mjs';

const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'../..');
const engine=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
const digest=bytes=>createHash('sha256').update(bytes).digest('hex');
const quiet=()=>{};
async function scratch(run){const directory=await mkdtemp(path.join(tmpdir(),'hstudio-runtime-test-'));try{return await run(directory);}finally{await rm(directory,{recursive:true,force:true});}}

function tar(entries) {
  const blocks=[];
  for(const entry of entries) {
    const bytes=Buffer.from(entry.bytes||''), header=Buffer.alloc(512);
    const string=(value,offset,length)=>header.write(value,offset,length,'utf8');
    string(entry.name,0,100);string('0000755\0',100,8);string('0000000\0',108,8);string('0000000\0',116,8);
    string((entry.size??bytes.length).toString(8).padStart(11,'0')+'\0',124,12);string('00000000000\0',136,12);header.fill(32,148,156);
    string(entry.kind||'0',156,1);if(entry.link)string(entry.link,157,100);string('ustar\0',257,6);
    string([...header].reduce((total,value)=>total+value,0).toString(8).padStart(6,'0')+'\0 ',148,8);
    blocks.push(header,bytes,Buffer.alloc((512-bytes.length%512)%512));
  }
  return gzipSync(Buffer.concat([...blocks,Buffer.alloc(1024)]));
}
function zip(entries) {
  const blocks=[],central=[];let offset=0;
  for(const entry of entries) {
    const name=Buffer.from(entry.name),bytes=Buffer.from(entry.bytes||''),compressed=deflateRawSync(bytes),header=Buffer.alloc(30),index=Buffer.alloc(46);
    header.writeUInt32LE(0x04034b50);header.writeUInt16LE(8,8);header.writeUInt32LE(compressed.length,18);header.writeUInt32LE(bytes.length,22);header.writeUInt16LE(name.length,26);
    index.writeUInt32LE(0x02014b50);index.writeUInt16LE(8,10);index.writeUInt32LE(compressed.length,20);index.writeUInt32LE(bytes.length,24);index.writeUInt16LE(name.length,28);index.writeUInt32LE(entry.attributes||0,38);index.writeUInt32LE(offset,42);
    blocks.push(header,name,compressed);central.push(index,name);offset+=header.length+name.length+compressed.length;
  }
  const directory=Buffer.concat(central),end=Buffer.alloc(22);end.writeUInt32LE(0x06054b50);end.writeUInt16LE(entries.length,8);end.writeUInt16LE(entries.length,10);end.writeUInt32LE(directory.length,12);end.writeUInt32LE(offset,16);
  return Buffer.concat([...blocks,directory,end]);
}

test('pinned public assets exactly match the engine; package policy is explicit and portable',async()=>{
  const lock=JSON.parse(await readFile(path.join(root,'runtime.assets.lock.json'),'utf8'));validateAssetLock(lock,engine);
  assert.throws(()=>validateAssetLock({...lock,commit:'0'.repeat(40)},engine),/engine pin/);
  for(const platform of ['linux','win32']) {
    const plan=packagePlan({platform,arch:'x64',mode:'baseline'});assert.deepEqual(plan.backends,['cpu','vulkan']);
    assert.deepEqual(packagePlan({platform,arch:'x64',hardware:{vendors:['nvidia','amd','intel'],cudaDriverApi:13040,compute:[[8,9]],rocmRuntime:true}}).backends,['cpu','vulkan']);
    assert.ok(plan.assets.every(item=>lock.assets[item.name]));
    const all=packagePlan({platform,arch:'x64',mode:'all'});assert.deepEqual(all.cudaVariants.map(item=>item.directory),['cuda/12','cuda/13']);assert.ok(all.assets.every(item=>lock.assets[item.name]));
  }
  assert.throws(()=>packagePlan({platform:'linux',arch:'arm64'}),/Prebuilt runtimes support/);
  assert.throws(()=>packagePlan({platform:'linux',arch:'x64',backend:'sycl'}),/no compatible/);
  assert.throws(()=>packagePlan({platform:'win32',arch:'x64',backend:'garbage'}),/Unsupported/);
  assert.deepEqual(packagePlan({platform:'darwin',arch:'arm64'}).backends,['cpu','metal']);
  assert.equal(runtimeArguments([]).mode,'baseline');assert.equal(runtimeArguments([],{ci:true}).mode,'baseline');assert.equal(runtimeArguments(['--auto']).mode,'auto');assert.equal(runtimeArguments(['--all-backends']).mode,'all');assert.throws(()=>runtimeArguments(['--no-probe']),/Unknown/);
});

test('direct builds prepare only old vendor-expanded payloads, preserving manual engine choices',()=>scratch(async root=>{
  const file=path.join(root,'src-tauri/resources/runtimes/runtime-manifest.json');await mkdir(path.dirname(file),{recursive:true});
  for(const manifest of [{backend:'cpu'},{backend:'vulkan',fallback:{backend:'cpu'}},{backend:'metal'},{backend:'dynamic',backends:['cpu','vulkan']}]) {
    await writeFile(file,JSON.stringify(manifest));assert.equal(await ensureBuildBaseline(root,()=>{throw Error('Manual baseline changed');}),false);
  }
  await writeFile(file,JSON.stringify({backend:'dynamic',backends:['cpu','vulkan','sycl']}));
  let called=0;assert.equal(await ensureBuildBaseline(root,async options=>{assert.deepEqual(options,{root,mode:'baseline'});called++;}),true);assert.equal(called,1);
}));

test('CUDA Auto needs complete driver and compute evidence, including mixed GPUs',()=>{
  const hardware={vendors:['nvidia'],cudaDriverApi:13040,compute:[[8,9]]};
  const auto=extra=>packagePlan({platform:'win32',arch:'x64',mode:'auto',hardware:{...hardware,...extra}});
  assert.equal(auto({}).cudaVariants[0].directory,'cuda/13');
  assert.equal(auto({compute:[[6,1],[8,9]]}).cudaVariants[0].directory,'cuda/12');
  assert.ok(!auto({compute:[]}).backends.includes('cuda'));assert.ok(!auto({cudaDriverApi:null}).backends.includes('cuda'));
  assert.ok(!auto({compute:[[10,0]],cudaDriverApi:12040}).backends.includes('cuda'));
  assert.equal(packagePlan({platform:'linux',arch:'x64',mode:'auto',hardware:{...hardware,compute:[[10,0]],cudaDriverApi:12080}}).cudaVariants[0].directory,'cuda/12');
  assert.equal(compatibleCuda(cudaVariantsFor('win32')[1],{cudaDriverApi:13000,compute:[[8,9]]}),false);
  assert.ok(!packagePlan({platform:'linux',arch:'x64',mode:'auto',hardware:{vendors:['amd']}}).backends.includes('hip'));
  assert.ok(packagePlan({platform:'win32',arch:'x64',mode:'auto',hardware:{vendors:['amd'],rocmRuntime:true}}).backends.includes('hip'));
  assert.ok(packagePlan({platform:'win32',arch:'x64',mode:'auto',hardware:{vendors:['intel']}}).backends.includes('sycl'));
});

test('Windows runtime errors retain bounded native PowerShell diagnostics',async()=>{
  const stderr='#< CLIXML\r\n<Objs><S S="Error">Test-Path: failed_x000D__x000A_ More details &amp; context</S></Objs>';
  const text=windowsRuntimeDiagnostic({status:1,stderr});assert.ok(text.includes('Test-Path: failed'));assert.ok(!text.includes('<Objs>'));assert.ok(!text.includes('_x000D_'));
  assert.ok(windowsRuntimeDiagnostic({status:1,stderr:'x'.repeat(100000)}).length<=3000);
  await assert.rejects(collectWindowsRuntime('/unused',{run:()=>({status:1,stderr})}),/Test-Path: failed/);
  await assert.rejects(collectWindowsRuntime('/unused',{run:(_binary,args,options)=>{const code=Buffer.from(args.at(-1),'base64').toString('utf16le');assert.ok(code.includes("Join-Path $PSHOME 'Modules\\Microsoft.PowerShell.Security\\Microsoft.PowerShell.Security.psd1'"));assert.ok(!Object.keys(options.env).some(key=>key.toLowerCase()==='psmodulepath'));return{status:1,stderr:'failure'};}}),/failure/);
  const original={PATH:'native',PSModulePath:'pwsh7',psmodulepath:'wrong-case',HIP_PATH:'rocm'};assert.deepEqual(windowsPowerShellEnvironment(original),{PATH:'native',HIP_PATH:'rocm'});assert.equal(original.PSModulePath,'pwsh7');
});

test('Windows CRT collection requires one complete x64 library version from one directory',()=>{
  const version='14.51.36247.0';
  const files=['msvcp140.dll','vcruntime140.dll','vcruntime140_1.dll','vcruntime140_threads.dll']
    .map(name=>({name,path:`C:\\Windows\\System32\\${name}`,version,machine:'x64'}));
  assert.deepEqual(validateWindowsRuntimeSet({version,files}),{version,files});
  assert.throws(()=>validateWindowsRuntimeSet({version,files:files.filter(file=>file.name!=='msvcp140.dll')}),/complete Microsoft Visual C\+\+/);
  const withLast=change=>({version,files:[...files.slice(0,-1),{...files.at(-1),...change}]});
  assert.throws(()=>validateWindowsRuntimeSet(withLast({version:'14.28.29914.0'})),/mixed/);
  assert.throws(()=>validateWindowsRuntimeSet(withLast({path:'C:\\redist\\vcruntime140_threads.dll'})),/one directory/);
  assert.throws(()=>validateWindowsRuntimeSet(withLast({machine:'arm64'})),/mixed/);
});

test('a stale Windows dynamic CRT manifest is refreshed without invalidating static or non-Windows runtimes',()=>scratch(async root=>{
  const directory=path.join(root,'src-tauri/resources/runtimes');await mkdir(directory,{recursive:true});
  const manifestPath=path.join(directory,'runtime-manifest.json');
  const manifest={schema:1,commit:engine.commit,recipeVersion:engine.recipeVersion,platform:'win32',arch:'x64',backend:'dynamic',backends:['cpu'],files:{}};
  for(const file of ['llama-server.exe','msvcp140.dll','vcruntime140.dll','vcruntime140_1.dll']){
    const bytes=Buffer.from(file);await writeFile(path.join(directory,file),bytes);manifest.files[file]=digest(bytes);
  }
  await writeFile(manifestPath,JSON.stringify(manifest));
  await assert.rejects(verifyRuntimeDirectory(directory,engine,{platform:'win32',arch:'x64'}),/outdated Microsoft VC/);
  let refreshed;
  assert.equal(await ensureBuildBaseline(root,options=>{refreshed=options;}),true);
  assert.deepEqual(refreshed,{root,mode:'baseline',backend:'cpu'});
  manifest.windowsCrt={policy:1,version:'14.51.36247.0'};
  await writeFile(manifestPath,JSON.stringify(manifest));
  assert.deepEqual(await verifyRuntimeDirectory(directory,engine,{platform:'win32',arch:'x64'}),manifest);
  assert.equal(await ensureBuildBaseline(root,()=>assert.fail('Current CRT should be reused')),false);
  delete manifest.windowsCrt;manifest.backend='cpu';
  await writeFile(manifestPath,JSON.stringify(manifest));
  assert.deepEqual(await verifyRuntimeDirectory(directory,engine,{platform:'win32',arch:'x64'}),manifest);
  manifest.platform='linux';manifest.backend='dynamic';
  await writeFile(manifestPath,JSON.stringify(manifest));
  assert.equal(await ensureBuildBaseline(root,()=>assert.fail('Linux CRT policy must stay unchanged')),false);
}));

test('download pins size and SHA before caching and never sends repository credentials',()=>scratch(async directory=>{
  const bytes=Buffer.from('pinned archive'),asset={sha256:digest(bytes),size:bytes.length};let requests=0;
  const fetcher=async(url,options)=>{requests++;assert.match(url,/^https:\/\/github.com\/ggml-org\/llama.cpp\/releases\/download\/b12167\//);assert.equal(options.headers,undefined);return new Response(bytes);};
  const file=await downloadAsset('tiny.zip',asset,directory,{fetcher,log:quiet});assert.equal(await fileHash(file),asset.sha256);
  await downloadAsset('tiny.zip',asset,directory,{fetcher,log:quiet});assert.equal(requests,1);
  await assert.rejects(downloadAsset('wrong.zip',{...asset,sha256:'0'.repeat(64)},directory,{fetcher,log:quiet}),/checksum/);
  await assert.rejects(downloadAsset('oversized.zip',{...asset,size:1},directory,{fetcher,log:quiet}),/pinned size/);
  await assert.rejects(downloadAsset('redirect.zip',asset,directory,{fetcher:async()=>new Response(null,{status:302,headers:{location:'https://untrusted.invalid/archive.zip'}}),log:quiet}),/origin/);
  assert.ok((await readdir(directory)).every(name=>!name.endsWith('.part')));
}));

test('tar extracts bounded regular files and materializes internal dylib aliases',()=>scratch(async directory=>{
  const archive=path.join(directory,'runtime.tar.gz'),output=path.join(directory,'output');await mkdir(output);
  await writeFile(archive,tar([{name:'runtime/libcore.1.dylib',bytes:'library'},{name:'runtime/libcore.dylib',kind:'2',link:'libcore.1.dylib'},{name:'runtime/llama-server',bytes:'binary'},{name:'runtime/unused.txt',bytes:'ignored'}]));
  assert.equal((await extractTarGz(archive,output)).length,3);assert.equal(await readFile(path.join(output,'runtime/libcore.dylib'),'utf8'),'library');
  assert.deepEqual((await readdir(path.join(output,'runtime'))).sort(),['libcore.1.dylib','libcore.dylib','llama-server']);
}));

test('tar rejects traversal, external links, duplicates, oversized files and truncation',()=>scratch(async directory=>{
  for(const [index,entries]of [[{name:'../llama-server',bytes:'x'}],[{name:'libcore.dylib',kind:'2',link:'/outside'}],[{name:'llama-server',bytes:'a'},{name:'llama-server',bytes:'b'}],[{name:'llama-server',size:3*1024**3}]].entries()) {
    const archive=path.join(directory,`bad-${index}.tar.gz`),out=path.join(directory,`out-${index}`);await mkdir(out);await writeFile(archive,tar(entries));await assert.rejects(extractTarGz(archive,out));
  }
  const archive=path.join(directory,'truncated.tar.gz');await writeFile(archive,tar([{name:'llama-server',bytes:'x'}]).subarray(0,20));await assert.rejects(extractTarGz(archive,path.join(directory,'truncated')));
  for(const value of ['/x','C:/x','x\\y','a/../b','CON.dll','a.','a//b'])assert.throws(()=>archivePath(value));
}));

test('ZIP streams runtime files and rejects links, case collisions and traversal',()=>scratch(async directory=>{
  const good=path.join(directory,'good.zip');await writeFile(good,zip([{name:'root/llama-server.exe',bytes:'binary'},{name:'root/ggml-cpu.dll',bytes:'library'}]));await extractZip(good,path.join(directory,'good'));assert.equal(await readFile(path.join(directory,'good/root/ggml-cpu.dll'),'utf8'),'library');
  for(const [index,entries]of [[{name:'../llama-server.exe',bytes:'x'}],[{name:'ggml.dll',bytes:'target',attributes:(0o120777<<16)>>>0}],[{name:'ggml.dll',bytes:'a'},{name:'GGML.dll',bytes:'b'}]].entries()) {
    const archive=path.join(directory,`bad-${index}.zip`);await writeFile(archive,zip(entries));await assert.rejects(extractZip(archive,path.join(directory,`out-${index}`)));
  }
}));

test('package merging rejects Windows core ABI collisions and isolates CUDA dependencies',()=>scratch(async directory=>{
  const stage=path.join(directory,'stage'),unpack=path.join(directory,'unpack');await mkdir(stage);await mkdir(unpack);
  await writeFile(path.join(stage,'ggml.dll'),'core');await writeFile(path.join(unpack,'ggml.dll'),'different');
  await assert.rejects(mergePackage(stage,unpack,['ggml.dll'],{role:'backend',backend:'vulkan'},{platform:'win32',primaryNames:new Set(['ggml.dll'])}),/ABI collision/);
  await writeFile(path.join(stage,'libllama.so'),'core');await writeFile(path.join(unpack,'libllama.so'),'different');
  await mergePackage(stage,unpack,['libllama.so'],{role:'backend',backend:'hip'},{platform:'linux',primaryNames:new Set()});assert.equal(await readFile(path.join(stage,'libllama.so'),'utf8'),'core');
  await writeFile(path.join(unpack,'ggml-cuda.dll'),'cuda');const variant=cudaVariantsFor('win32')[0];
  await mergePackage(stage,unpack,['ggml-cuda.dll'],{role:'cuda',variant},{platform:'win32',primaryNames:new Set()});assert.equal(await readFile(path.join(stage,variant.library),'utf8'),'cuda');assert.ok(!(await readdir(stage)).includes('ggml-cuda.dll'));
}));

test('manifest validation verifies every file, forbids unsafe paths and mutated CUDA metadata',()=>scratch(async directory=>{
  const bytes=Buffer.from('binary');await writeFile(path.join(directory,'llama-server'),bytes);
  const manifest={schema:1,recipeVersion:engine.recipeVersion,commit:engine.commit,platform:'linux',arch:'x64',backend:'dynamic',backends:['cpu'],files:{'llama-server':digest(bytes)}};
  const verify=async value=>{await writeFile(path.join(directory,'runtime-manifest.json'),JSON.stringify(value));return verifyRuntimeDirectory(directory,engine,{platform:'linux',arch:'x64'});};
  await verify(manifest);await assert.rejects(verify({...manifest,files:{'../llama-server':digest(bytes),'llama-server':digest(bytes)}}),/manifest entry/);
  await writeFile(path.join(directory,'unexpected.so'),'extra');await assert.rejects(verify(manifest),/inventory differs/);await rm(path.join(directory,'unexpected.so'));
  await assert.rejects(verify({...manifest,cudaVariants:[{...cudaVariantsFor('linux')[0],minimumDriverApi:1}]}),/CUDA/);
  if(process.platform!=='win32'){await symlink('llama-server',path.join(directory,'linked.so'));await assert.rejects(verify({...manifest,files:{...manifest.files,'linked.so':digest(bytes)}}),/regular files/);await rm(path.join(directory,'linked.so'));}
  await writeFile(path.join(directory,'llama-server'),'tampered');await assert.rejects(verify(manifest),/verification failed/);
}));

test('packaging exclusions cover host graphics only and never hide required core libraries',async()=>{
  assert.deepEqual(missingDependencies('libcuda.so.1 => not found\nlibhipblas.so.3 => not found',{optional:true}),['libcuda.so.1','libhipblas.so.3']);
  assert.throws(()=>missingDependencies('libstdc++.so.6 => not found',{optional:true}),/required packaging/);
  assert.throws(()=>missingDependencies('libamdhip64.so.7 => not found',{optional:false}),/required packaging/);
  assert.ok(hostGraphicsLibraries.includes('libvulkan.so*'));assert.ok(!hostGraphicsLibraries.includes('libcublas.so*'));
  const env={PATH:'/test'};assert.deepEqual(await runtimePackagingEnvironment(root,env,{platform:'darwin'}),env);
});

test('failed acquisition preserves the working destination and releases its preparation lock',()=>scratch(async directory=>{
  const modelRoot=path.join(directory,'checkout'),target=path.join(modelRoot,'src-tauri/resources/runtimes');await mkdir(target,{recursive:true});await mkdir(path.join(modelRoot,'scripts/licenses'),{recursive:true});
  await copyFile(path.join(root,'scripts/licenses/llama.cpp-LICENSE'),path.join(modelRoot,'scripts/licenses/llama.cpp-LICENSE'));
  await writeFile(path.join(modelRoot,'runtime.lock.json'),JSON.stringify(engine));
  const name=`llama-${engine.tag}-bin-macos-arm64.tar.gz`;
  const first=tar([{name:'llama-server',bytes:'known-working'}]);let archive=first;
  const lock=()=>({schema:1,repository:'ggml-org/llama.cpp',tag:engine.tag,commit:engine.commit,assets:{[name]:{sha256:digest(archive),size:archive.length}}});
  await writeFile(path.join(modelRoot,'runtime.assets.lock.json'),JSON.stringify(lock()));
  const options={root:modelRoot,target,platform:'darwin',arch:'arm64',noProbe:true,log:quiet,fetcher:async()=>new Response(archive)};
  await acquireRuntime(options);
  const expanded=JSON.parse(await readFile(path.join(target,'runtime-manifest.json'),'utf8'));
  expanded.backends.push('cuda');await writeFile(path.join(target,'unused-gpu.dylib'),'unneeded');expanded.files['unused-gpu.dylib']=digest(Buffer.from('unneeded'));
  await writeFile(path.join(target,'runtime-manifest.json'),JSON.stringify(expanded));
  assert.equal(await ensureBuildBaseline(modelRoot,args=>acquireRuntime({...options,...args})),true);
  const baseline=JSON.parse(await readFile(path.join(target,'runtime-manifest.json'),'utf8'));assert.deepEqual(baseline.backends,['cpu','metal']);
  assert.equal(await ensureBuildBaseline(modelRoot,()=>{throw Error('A baseline must not download another runtime');}),false);
  assert.ok(!(await readdir(target)).includes('unused-gpu.dylib'));
  archive=tar([{name:'../llama-server',bytes:'unsafe'}]);await writeFile(path.join(modelRoot,'runtime.assets.lock.json'),JSON.stringify(lock()));
  await assert.rejects(acquireRuntime({...options,force:true}),/archive path/);
  assert.equal(await readFile(path.join(target,'llama-server'),'utf8'),'known-working');
  assert.ok(!(await readdir(path.join(modelRoot,'.runtime-build/prebuilt'))).includes('acquire.lock'));
}));
