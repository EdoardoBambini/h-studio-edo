import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdir,mkdtemp,readFile,rm,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {execFileSync} from 'node:child_process';
import {patchedRuntimeSource,patchVulkanPolicySource,runtimePolicyReleaseTag,VULKAN_POLICY_FEATURE,vulkanSdkAvailable} from '../runtime-policy.mjs';
import {validatePolicyModule} from '../build-vulkan-policy.mjs';

const base='vk_device ggml_vk_get_device(size_t idx) {\n        device->uma = device->properties.deviceType == vk::PhysicalDeviceType::eIntegratedGpu;\n}';
test('Vulkan policy backports per-device ReBAR and a real Off independent of vendor',()=>{
 const patched=patchVulkanPolicySource(base);
 assert.ok(patched.includes('ggml_vk_has_rebar(device->physical_device)'));
 assert.ok(patched.includes('MemoryPropertyFlagBits::eDeviceLocal'));
 assert.ok(patched.includes('t.heapIndex == vram_heap'));
 assert.ok(patched.includes('HSTUDIO_VULKAN_MEMORY_WORKAROUND'));
 assert.match(patched,/hstudio_mode == "off"[\s\S]*?disable_host_visible_vidmem = false;[\s\S]*?rebar = true;/);
 assert.match(patched,/hstudio_mode == "on"[\s\S]*?disable_host_visible_vidmem = true;/);
 assert.ok(!patched.includes('VK_VENDOR_ID_AMD'));
 assert.equal(patchVulkanPolicySource(patched),patched);
 assert.throws(()=>patchVulkanPolicySource('unknown engine'),/changed/);
});

test('Vulkan patch accepts clean Windows checkouts while rejecting unknown edits',async t=>{
 const root=await mkdtemp(path.join(tmpdir(),'hstudio-policy-crlf-'));
 t.after(()=>rm(root,{recursive:true,force:true}));
 const git=(...args)=>execFileSync('git',args,{cwd:root,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
 const seed=path.join(root,'upstream');
 const files='ggml/src/ggml-vulkan';
 git('init','--quiet',seed);
 git('-C',seed,'config','core.autocrlf','false');
 await mkdir(path.join(seed,files),{recursive:true});
 await writeFile(path.join(seed,files,'ggml-vulkan-types.h'),'struct fixture {\n    bool uma;\n};\n');
 await writeFile(path.join(seed,files,'ggml-vulkan-buffers.cpp'),'    } else if (device->disable_host_visible_vidmem) {\n    }\n');
 await writeFile(path.join(seed,files,'ggml-vulkan.cpp'),base+'\n');
 git('-C',seed,'add','.');
 git('-C',seed,'-c','user.name=Fixture','-c','user.email=fixture@example.invalid','-c','commit.gpgsign=false','commit','--quiet','-m','Pinned fixture');
 const commit=git('-C',seed,'rev-parse','HEAD');
 const engine={tag:'b1',commit,repository:'https://github.com/ggml-org/llama.cpp.git'};
 const checkout=path.join(root,'.runtime-build',`policy-source-${commit.slice(0,12)}`);
 await mkdir(path.dirname(checkout));
 git('clone','--quiet','--config','core.autocrlf=true',seed,checkout);
 assert.equal(git('-C',checkout,'status','--porcelain'),'');
 const header=path.join(checkout,files,'ggml-vulkan-types.h');
 assert.match(await readFile(header,'utf8'),/bool uma;\r\n/);
 assert.equal(await patchedRuntimeSource(root,engine),checkout);
 const patched=await readFile(header,'utf8');
 assert.equal(patched,'struct fixture {\r\n    bool uma;\r\n    bool rebar;\r\n};\r\n');
 assert.equal(await patchedRuntimeSource(root,engine),checkout);
 assert.equal(await readFile(header,'utf8'),patched);
 await writeFile(header,patched.replace('bool rebar;','bool injected;'));
 await assert.rejects(patchedRuntimeSource(root,engine),/unrecognized patch/);
});

test('Vulkan policy archives match exact engine, OS, revision, file and digest metadata',()=>{
 const engine={commit:'a'.repeat(40),recipeVersion:4};
 const good={schema:1,engineCommit:engine.commit,recipeVersion:4,platform:'linux',arch:'x64',feature:VULKAN_POLICY_FEATURE,file:'libggml-vulkan.so',size:123,sha256:'b'.repeat(64)};
 const options={platform:'linux',arch:'x64'};
 assert.equal(validatePolicyModule(good,engine,options),good);
 for(const change of [{engineCommit:'c'.repeat(40)},{recipeVersion:3},{platform:'win32'},{arch:'arm64'},{feature:'unsupported'},{file:'../libggml-vulkan.so'},{size:0},{size:300*1024**2},{sha256:'unknown'}])assert.throws(()=>validatePolicyModule({...good,...change},engine,options));
});
test('SDK auto-detection does not require installing a global SDK',()=>{
 const run=(_binary)=>({status:0});
 assert.equal(vulkanSdkAvailable({platform:'darwin',run,env:{}}),false);
 assert.equal(vulkanSdkAvailable({platform:'linux',run,env:{}}),true);
 assert.equal(vulkanSdkAvailable({platform:'win32',run,env:{}}),false);
 assert.equal(vulkanSdkAvailable({platform:'win32',run,env:{VULKAN_SDK:'C:/VulkanSDK'}}),true);
 assert.equal(vulkanSdkAvailable({platform:'linux',run:()=>({status:1}),env:{}}),false);
});
test('runtime assets remain exact-version pinned with unchanged CUDA 13.4 compatibility',async()=>{
 const engine=JSON.parse(await readFile(new URL('../../runtime.lock.json',import.meta.url),'utf8'));
 const assets=JSON.parse(await readFile(new URL('../../runtime.assets.lock.json',import.meta.url),'utf8'));
 assert.equal(engine.tag,'b12167');assert.equal(assets.tag,engine.tag);assert.equal(assets.commit,engine.commit);
 assert.ok(Object.keys(assets.assets).some(name=>name.includes('cuda-13.4')));
 assert.ok(!Object.keys(assets.assets).some(name=>name.includes('13.5')));
 assert.equal(runtimePolicyReleaseTag(engine),'runtime-b12167-r4-policy-v1');
 assert.notEqual(runtimePolicyReleaseTag({...engine,recipeVersion:5}),runtimePolicyReleaseTag(engine));
});

test('checked Vulkan modules replace only their backend and keep the core inventory intact',async()=>{
 const {mkdtemp,mkdir,writeFile,rm}=await import('node:fs/promises');
 const {tmpdir}=await import('node:os');const path=(await import('node:path')).default;
 const {createHash}=await import('node:crypto');
 const {installPolicyModule}=await import('../build-vulkan-policy.mjs');
 const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
 const root=await mkdtemp(path.join(tmpdir(),'hstudio-policy-module-'));
 try {
  const engine={commit:'a'.repeat(40),recipeVersion:4};
  await writeFile(path.join(root,'runtime.lock.json'),JSON.stringify(engine));
  const target=path.join(root,'runtime'),module=path.join(root,'module');await mkdir(target);await mkdir(module);
  const core=Buffer.from('exact core'),old=Buffer.from('original backend'),patched=Buffer.from('HSTUDIO_VULKAN_MEMORY_WORKAROUND patched backend');
  await writeFile(path.join(target,'llama-server'),core);await writeFile(path.join(target,'libggml-vulkan.so'),old);
  const baseline={schema:1,commit:engine.commit,recipeVersion:4,platform:'linux',arch:'x64',backend:'dynamic',backends:['cpu','vulkan'],files:{'llama-server':hash(core),'libggml-vulkan.so':hash(old)}};
  await writeFile(path.join(target,'runtime-manifest.json'),JSON.stringify(baseline));
  const policy={schema:1,engineCommit:engine.commit,recipeVersion:4,platform:'linux',arch:'x64',feature:VULKAN_POLICY_FEATURE,file:'libggml-vulkan.so',size:patched.length,sha256:hash(patched)};
  await writeFile(path.join(module,'vulkan-policy.json'),JSON.stringify(policy));await writeFile(path.join(module,policy.file),'corrupted');
  await assert.rejects(installPolicyModule(root,module,{target,platform:'linux',arch:'x64'}),/integrity/);
  assert.equal(await readFile(path.join(target,'libggml-vulkan.so'),'utf8'),old.toString());
  await writeFile(path.join(module,policy.file),patched);
  const result=await installPolicyModule(root,module,{target,platform:'linux',arch:'x64'});
  assert.equal(result.features.vulkanMemoryPolicy,VULKAN_POLICY_FEATURE);
  assert.equal(result.files['llama-server'],hash(core));
  assert.equal(result.files['libggml-vulkan.so'],hash(patched));
  assert.equal(await readFile(path.join(target,'llama-server'),'utf8'),core.toString());
 }finally{await rm(root,{recursive:true,force:true});}
});

test('public policy downloads verify release/receipt hashes and never send app credentials',async()=>{
 const {mkdtemp,rm,readdir,writeFile}=await import('node:fs/promises');const {tmpdir}=await import('node:os');const path=(await import('node:path')).default;
 const {createHash}=await import('node:crypto');const {gzipSync}=await import('node:zlib');
 const {fetchPublishedPolicyModule,reusePublishedPolicyArchive}=await import('../build-vulkan-policy.mjs');
 const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
 const tar=entries=>{
  const blocks=[];
  for(const [name,content] of entries){const bytes=Buffer.from(content),header=Buffer.alloc(512);header.write(name,0,100);header.write('0000644\0',100,8);header.write('0000000\0',108,8);header.write('0000000\0',116,8);header.write(bytes.length.toString(8).padStart(11,'0')+'\0',124,12);header.write('00000000000\0',136,12);header.fill(32,148,156);header.write('0',156);header.write('ustar\0',257,6);header.write([...header].reduce((a,b)=>a+b,0).toString(8).padStart(6,'0')+'\0 ',148,8);blocks.push(header,bytes,Buffer.alloc((512-bytes.length%512)%512));}
  return gzipSync(Buffer.concat([...blocks,Buffer.alloc(1024)]));
 };
 const root=await mkdtemp(path.join(tmpdir(),'hstudio-published-policy-'));
 const engine={tag:'b12167',commit:'a'.repeat(40),recipeVersion:4};
 const module=Buffer.from('HSTUDIO_VULKAN_MEMORY_WORKAROUND fixture');
 const receipt={schema:1,engineTag:engine.tag,engineCommit:engine.commit,recipeVersion:4,platform:'linux',arch:'x64',feature:VULKAN_POLICY_FEATURE,file:'libggml-vulkan.so',size:module.length,sha256:hash(module)};
 const archive=tar([['vulkan-policy.json',JSON.stringify(receipt)],['libggml-vulkan.so',module],['LICENSE','MIT licence fixture']]);
 const name='hstudio-vulkan-policy-linux-x64.tar.gz';
 const release={tag_name:'runtime-b12167-r4-policy-v1',draft:false,prerelease:false,assets:[{id:1,name,digest:`sha256:${hash(archive)}`,size:archive.length},{id:2,name:'hstudio-vulkan-policy-win32-x64.tar.gz',digest:'sha256:'+'b'.repeat(64),size:100}]};
 let count=0;
 const fetcher=async(url,options)=>{count++;assert.equal(options.headers?.Authorization,undefined);assert.match(url,/^https:\/\/(?:api\.)?github.com\//);return url.startsWith('https://api.github.com/')?Response.json(release):new Response(archive);};
 try {
  const directory=await fetchPublishedPolicyModule(root,engine,{platform:'linux',arch:'x64',fetcher,log:()=>{}});
  assert.equal(count,2);assert.equal(await readFile(path.join(directory,'libggml-vulkan.so'),'utf8'),module.toString());
  await rm(directory,{recursive:true,force:true});
  await writeFile(path.join(root,'runtime.lock.json'),JSON.stringify(engine));
  const output=path.join(root,'artifacts/runtime-policy');
  assert.equal(await reusePublishedPolicyArchive(root,output,{platform:'linux',arch:'x64',fetcher,log:()=>{}}),true);
  assert.deepEqual(await readFile(path.join(output,name)),archive,'Second app release must reuse the original archive bytes, not repack or rebuild');
  const workflow=await readFile(new URL('../../.github/workflows/runtime-modules.yml',import.meta.url),'utf8');
  assert.ok(workflow.indexOf('--reuse-published=')<workflow.indexOf('uses: ./.github/actions/setup-vulkan-policy'));
  assert.match(workflow,/uses: \.\/.github\/actions\/setup-vulkan-policy\s+if: steps\.published\.outputs\.reused != 'true'/);
  assert.match(workflow,/name: Build and package pinned Vulkan module\s+if: steps\.published\.outputs\.reused != 'true'/);
  const noRelease=await fetchPublishedPolicyModule(root,engine,{platform:'linux',arch:'x64',fetcher:async()=>new Response(null,{status:404}),log:()=>{}});
  assert.equal(noRelease,null);
  assert.equal(await reusePublishedPolicyArchive(root,output,{platform:'linux',arch:'x64',fetcher:async()=>Response.json({...release,draft:true}),log:()=>{}}),false,'A pending draft should resume the build/publication path');
  await assert.rejects(reusePublishedPolicyArchive(root,output,{platform:'linux',arch:'x64',fetcher:async()=>Response.json({...release,assets:release.assets.slice(0,1)}),log:()=>{}}),/incomplete/);
  await assert.rejects(fetchPublishedPolicyModule(root,engine,{platform:'linux',arch:'x64',fetcher:async()=>Response.json({...release,tag_name:'other-tag'}),log:()=>{}}),/does not match/);
  await assert.rejects(fetchPublishedPolicyModule(root,engine,{platform:'linux',arch:'x64',fetcher:async()=>Response.json({...release,assets:[{name,digest:'bad',size:1},release.assets[1]]}),log:()=>{}}),/integrity pin/);
  const badReceipt={...receipt,sha256:'0'.repeat(64)};
  const corrupt=tar([['vulkan-policy.json',JSON.stringify(badReceipt)],['libggml-vulkan.so',module],['LICENSE','MIT licence fixture']]);
  const corruptRelease={...release,assets:[{name,digest:`sha256:${hash(corrupt)}`,size:corrupt.length},release.assets[1]]};
  await assert.rejects(fetchPublishedPolicyModule(root,engine,{platform:'linux',arch:'x64',fetcher:async url=>url.startsWith('https://api.github.com/')?Response.json(corruptRelease):new Response(corrupt),log:()=>{}}),/integrity verification/);
  const files=await readdir(path.join(root,'.runtime-build/vulkan-policy-downloads'));
  assert.ok(files.every(name=>!name.startsWith('verified-')&&!name.endsWith('.part')));
  await rm(path.join(root,'.runtime-build/vulkan-policy-downloads'),{recursive:true,force:true});
  const privateRequests=[];
  assert.equal(await reusePublishedPolicyArchive(root,output,{platform:'linux',arch:'x64',token:'ci-read-token',log:()=>{},fetcher:async(url,options)=>{
   privateRequests.push(url);
   if(url.includes('/releases/tags/')){assert.equal(options.headers.Authorization,'Bearer ci-read-token');return Response.json(release);}
   if(url.endsWith('/releases/assets/1')){assert.equal(options.headers.Authorization,'Bearer ci-read-token');assert.equal(options.headers.Accept,'application/octet-stream');return new Response(null,{status:302,headers:{location:'https://release-assets.githubusercontent.com/fixture-module'}});}
   assert.equal(url,'https://release-assets.githubusercontent.com/fixture-module');assert.equal(options.headers?.Authorization,undefined);return new Response(archive);
  }}),true);
  assert.equal(privateRequests.length,3);assert.deepEqual(await readFile(path.join(output,name)),archive);
 }finally{await rm(root,{recursive:true,force:true});}
});
