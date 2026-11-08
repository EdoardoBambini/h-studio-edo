#!/usr/bin/env node
/** Build only the patched Vulkan module against the exact pinned engine ABI.
 * Developers without an SDK can use a separately published verified module;
 * distribution builders require this module before packaging Windows/Linux.
 */
import {spawnSync} from 'node:child_process';
import {appendFile,cp,copyFile,mkdir,readFile,rename,rm,writeFile,lstat} from 'node:fs/promises';
import {availableParallelism,tmpdir} from 'node:os';
import {randomUUID} from 'node:crypto';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {patchedRuntimeSource,runtimeCommand,runtimePolicyReleaseTag,vulkanSdkAvailable,VULKAN_POLICY_FEATURE} from './runtime-policy.mjs';
import {fileHash,exists,verifyRuntimeDirectory,downloadAsset} from './runtime-packages.mjs';
import {extractTarGz} from './runtime-archive.mjs';

const moduleName=platform=>platform==='win32'?'ggml-vulkan.dll':'libggml-vulkan.so';
export function validatePolicyModule(manifest,engine,{platform=process.platform,arch=process.arch}={}) {
  if(!manifest||manifest.schema!==1||engine.tag&&manifest.engineTag!==engine.tag||manifest.engineCommit!==engine.commit||manifest.recipeVersion!==engine.recipeVersion||manifest.platform!==platform||manifest.arch!==arch||manifest.feature!==VULKAN_POLICY_FEATURE||manifest.file!==moduleName(platform)||!/^[a-f0-9]{64}$/.test(manifest.sha256)||!Number.isSafeInteger(manifest.size)||manifest.size<=0||manifest.size>256*1024**2)throw Error('Vulkan policy module does not match this engine and OS.');
  return manifest;
}
export async function buildPolicyModule(root,{platform=process.platform,arch=process.arch}={}) {
  if(platform!==process.platform||arch!==process.arch||!['linux','win32'].includes(platform)||arch!=='x64')throw Error('Build the Vulkan policy module on its native Windows/Linux x64 host.');
  if(!vulkanSdkAvailable())throw Error('Building the Vulkan policy module requires the Vulkan SDK, glslc and CMake. End users of the packaged app do not need build tools.');
  const engine=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
  const destination=path.join(root,'.runtime-build','vulkan-policy',engine.commit,VULKAN_POLICY_FEATURE,`${platform}-${arch}`);
  const source=await patchedRuntimeSource(root,engine);
  const build=platform==='win32'?path.join(process.env.LOCALAPPDATA||tmpdir(),'h-studio-build',`vulkan-${engine.commit.slice(0,12)}`):path.join(root,'.runtime-build',`policy-build-${platform}-${arch}-${engine.commit.slice(0,12)}`);
  const generator=platform==='win32'?[]:['-G',spawnSync('ninja',['--version'],{stdio:'ignore'}).status===0?'Ninja':'Unix Makefiles'];
  const args=['-S',source,'-B',build,...generator,'-DCMAKE_BUILD_TYPE=Release','-DBUILD_SHARED_LIBS=ON','-DGGML_BACKEND_DL=ON','-DGGML_NATIVE=OFF','-DGGML_OPENMP=OFF','-DGGML_VULKAN=ON','-DGGML_CUDA=OFF','-DGGML_HIP=OFF','-DGGML_SYCL=OFF','-DGGML_METAL=OFF','-DLLAMA_BUILD_TESTS=OFF','-DLLAMA_BUILD_EXAMPLES=OFF','-DLLAMA_BUILD_SERVER=OFF','-DLLAMA_BUILD_TOOLS=OFF','-DLLAMA_CURL=OFF'];
  if(platform==='win32')args.push('-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL');
  await runtimeCommand('cmake',args);
  await runtimeCommand('cmake',['--build',build,'--config','Release','--target','ggml-vulkan','--parallel',String(Math.min(availableParallelism(),8))]);
  const file=moduleName(platform);
  const candidates=[path.join(build,'bin',file),path.join(build,'bin/Release',file),path.join(build,'ggml/src/ggml-vulkan',file),path.join(build,'ggml/src/ggml-vulkan/Release',file)];
  const built=(await Promise.all(candidates.map(async file=>await exists(file)?file:null))).find(Boolean);
  if(!built)throw Error('The native build did not produce its Vulkan module.');
  await mkdir(destination,{recursive:true});await copyFile(built,path.join(destination,file));
  const stat=await lstat(path.join(destination,file));
  const manifest={schema:1,engineTag:engine.tag,engineCommit:engine.commit,recipeVersion:engine.recipeVersion,platform,arch,feature:VULKAN_POLICY_FEATURE,file,size:stat.size,sha256:await fileHash(path.join(destination,file)),upstreamRebarCommit:'80088fa60b439dd285206b9b665465a8337c59b6'};
  await writeFile(path.join(destination,'vulkan-policy.json'),JSON.stringify(manifest,null,2)+'\n');
  await copyFile(path.join(source,'LICENSE'),path.join(destination,'LICENSE'));
  return destination;
}
export async function readPolicyModule(directory,engine,options={}) {
  const receipt=path.join(directory,'vulkan-policy.json'),receiptStat=await lstat(receipt);
  if(!receiptStat.isFile()||receiptStat.isSymbolicLink()||receiptStat.size>64*1024)throw Error('Invalid Vulkan policy receipt.');
  const policy=validatePolicyModule(JSON.parse(await readFile(receipt,'utf8')),engine,options);
  const module=path.join(directory,policy.file),stat=await lstat(module);
  if(!stat.isFile()||stat.isSymbolicLink()||stat.size!==policy.size||await fileHash(module)!==policy.sha256)throw Error('Vulkan policy module integrity verification failed.');
  return policy;
}
export async function installPolicyModule(root,directory,{target=path.join(root,'src-tauri/resources/runtimes'),platform=process.platform,arch=process.arch}={}) {
  const engine=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
  const policy=await readPolicyModule(directory,engine,{platform,arch});
  const module=path.join(directory,policy.file);
  const previous=await verifyRuntimeDirectory(target,engine,{platform,arch});
  if(!(previous.backends||[previous.backend]).includes('vulkan'))throw Error('The current provider does not contain a Vulkan backend.');
  const stage=`${target}.policy-${randomUUID()}`,backup=`${target}.previous-${randomUUID()}`;
  try {
    await cp(target,stage,{recursive:true,dereference:false,errorOnExist:true,force:false});
    await copyFile(module,path.join(stage,policy.file));
    const manifest={...previous,features:{...previous.features,vulkanMemoryPolicy:VULKAN_POLICY_FEATURE},vulkanPolicy:policy,files:{...previous.files,[policy.file]:policy.sha256}};
    await writeFile(path.join(stage,'runtime-manifest.json'),JSON.stringify(manifest,null,2)+'\n');
    await verifyRuntimeDirectory(stage,engine,{platform,arch});
    await rename(target,backup);
    try{await rename(stage,target);}catch(error){await rename(backup,target);throw error;}
    await rm(backup,{recursive:true,force:true});
    return manifest;
  } finally {await rm(stage,{recursive:true,force:true});}
}
/** Immutable runtime-module releases are separate from app updates. Ordinary
 * source launches are anonymous; only the explicit CI reuse path supplies its
 * read-only token to the API. Credentials never follow release redirects.
 */
export async function fetchPublishedPolicyModule(root,engine,{fetcher=fetch,log=console.log,platform=process.platform,arch=process.arch,repository=process.env.H_STUDIO_RUNTIME_REPOSITORY||'hammon5tl/h-studio',token,allowDraft=false,archiveOutput}={}) {
  if(!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repository))throw Error('Invalid runtime-module repository.');
  const tag=runtimePolicyReleaseTag(engine);
  const response=await fetcher(`https://api.github.com/repos/${repository}/releases/tags/${tag}`,{redirect:'error',signal:AbortSignal.timeout(15000),headers:{Accept:'application/vnd.github+json',...(token?{Authorization:`Bearer ${token}`}:{})}});
  if(response.status===404)return null;
  if(!response.ok)throw Error(`Runtime-module catalog returned HTTP ${response.status}.`);
  const bytes=[];let size=0;
  for await(const chunk of response.body){size+=chunk.length;if(size>1024*1024)throw Error('Runtime-module catalog exceeds its size limit.');bytes.push(chunk);}
  const release=JSON.parse(Buffer.concat(bytes).toString('utf8'));
  if(release.tag_name!==tag||release.prerelease)throw Error('Runtime-module release does not match the engine.');
  if(release.draft&&allowDraft)return null;
  if(release.draft)throw Error('Runtime-module release is still a draft.');
  const names=['hstudio-vulkan-policy-linux-x64.tar.gz','hstudio-vulkan-policy-win32-x64.tar.gz'];
  if(!Array.isArray(release.assets)||release.assets.length!==names.length||!names.every(name=>release.assets.filter(asset=>asset.name===name).length===1))throw Error('Published runtime-module release is incomplete or has an unexpected asset set.');
  if(release.assets.some(asset=>!/^sha256:[a-f0-9]{64}$/.test(asset.digest)||!Number.isSafeInteger(asset.size)||asset.size<=0||asset.size>256*1024**2))throw Error('Runtime-module catalog has no valid integrity pin.');
  const name=`hstudio-vulkan-policy-${platform}-${arch}.tar.gz`;
  const asset=release.assets?.find(asset=>asset.name===name);
  if(!asset)throw Error('No published Vulkan module supports this platform.');
  if(token&&(!Number.isSafeInteger(asset.id)||asset.id<=0))throw Error('Runtime-module catalog has no valid asset identity.');
  const cache=path.join(root,'.runtime-build','vulkan-policy-downloads');
  const assetUrl=`https://github.com/${repository}/releases/download/${tag}/${name}`;
  // Explicit CI authentication applies to the first-party API only. Redirects
  // are followed by the ordinary bounded downloader without credentials.
  const downloadFetcher=token?(url,options)=>url===assetUrl
    ?fetcher(`https://api.github.com/repos/${repository}/releases/assets/${asset.id}`,{...options,headers:{Accept:'application/octet-stream',Authorization:`Bearer ${token}`}})
    :fetcher(url,options):fetcher;
  const archive=await downloadAsset(name,{sha256:asset.digest.slice(7),size:asset.size},cache,{fetcher:downloadFetcher,log,tag:engine.tag,url:assetUrl});
  const directory=path.join(cache,`verified-${randomUUID()}`);await mkdir(directory,{recursive:true});
  try {
    const allowed=new Set(['vulkan-policy.json',moduleName(platform),'LICENSE']);
    const entries=await extractTarGz(archive,directory,{include:name=>allowed.has(name)});
    if(entries.length!==3||!entries.every(name=>allowed.has(name)))throw Error('Runtime-module archive contains an unexpected file set.');
    await readPolicyModule(directory,engine,{platform,arch});
    if(archiveOutput){await mkdir(archiveOutput,{recursive:true});await copyFile(archive,path.join(archiveOutput,name));}
    return directory;
  }catch(error){await rm(directory,{recursive:true,force:true});throw error;}
}

/** Reuse the original verified archive bytes; rebuilding/repacking is not reproducible. */
export async function reusePublishedPolicyArchive(root,output,options={}) {
  const engine=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
  const directory=await fetchPublishedPolicyModule(root,engine,{...options,allowDraft:true,archiveOutput:output});
  if(!directory)return false;
  await rm(directory,{recursive:true,force:true});
  return true;
}

export async function ensureVulkanPolicy(root,{required=false,build=false,target=path.join(root,'src-tauri/resources/runtimes'),log=console.log}={}) {
  if(process.platform==='darwin')return false;
  const engine=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
  const manifest=await verifyRuntimeDirectory(target,engine);
  if(!(manifest.backends||[manifest.backend]).includes('vulkan'))return false;
  if(manifest.features?.vulkanMemoryPolicy===VULKAN_POLICY_FEATURE)return true;
  let downloadedDirectory;
  let directory=path.join(root,'.runtime-build','vulkan-policy',engine.commit,VULKAN_POLICY_FEATURE,`${process.platform}-${process.arch}`);
  if(!await exists(path.join(directory,'vulkan-policy.json'))) {
    if(build||vulkanSdkAvailable())directory=await buildPolicyModule(root);
    else {
      let downloaded;
      try {downloaded=await fetchPublishedPolicyModule(root,engine,{log});}
      catch(error){if(required)throw error;log(`The hStudio Vulkan module is unavailable: ${error.message}`);}
      if(downloaded){directory=downloaded;downloadedDirectory=downloaded;}
      else if(required)throw Error('The packaged app requires the patched Vulkan module. Build it with node scripts/build-vulkan-policy.mjs --build --install, or provide a published verified module.');
      else {log('Using the verified upstream Vulkan runtime default. The hStudio ReBAR policy and forced Off require the patched Vulkan module.');return false;}
    }
  }
  try {
    await installPolicyModule(root,directory,{target});
    log('Vulkan Auto/On/Off allocation policy verified and installed.');return true;
  } finally {if(downloadedDirectory)await rm(downloadedDirectory,{recursive:true,force:true});}
}
export async function installPolicyArchive(root,archive,options={}) {
  const directory=path.join(root,'.runtime-build',`vulkan-policy-unpack-${randomUUID()}`);
  await mkdir(directory,{recursive:true});
  try {
    const allowed=new Set(['vulkan-policy.json',moduleName(options.platform||process.platform),'LICENSE']);
    const entries=await extractTarGz(archive,directory,{include:name=>allowed.has(name)});
    if(entries.length!==3||!entries.every(name=>allowed.has(name)))throw Error('Runtime-module archive contains an unexpected file set.');
    return await installPolicyModule(root,directory,options);
  } finally {await rm(directory,{recursive:true,force:true});}
}
export async function packagePolicyModule(directory,output) {
  await mkdir(output,{recursive:true});
  const saved=JSON.parse(await readFile(path.join(directory,'vulkan-policy.json'),'utf8'));
  const manifest=await readPolicyModule(directory,{tag:saved.engineTag,commit:saved.engineCommit,recipeVersion:saved.recipeVersion},{platform:saved.platform,arch:saved.arch});
  const name=`hstudio-vulkan-policy-${manifest.platform}-${manifest.arch}.tar.gz`,archive=path.join(output,name);
  await runtimeCommand('tar',['-czf',archive,'-C',directory,'vulkan-policy.json',manifest.file,'LICENSE']);
  return {name,sha256:await fileHash(archive),size:(await lstat(archive)).size,engineTag:manifest.engineTag,engineCommit:manifest.engineCommit,feature:manifest.feature};
}
if(process.argv[1]&&path.resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
  try {
    const args=process.argv.slice(2);let directory;
    const reuse=args.find(a=>a.startsWith('--reuse-published='))?.slice('--reuse-published='.length);
    if(reuse){
      const reused=await reusePublishedPolicyArchive(root,path.resolve(reuse),{token:process.env.GH_TOKEN});
      if(process.env.GITHUB_OUTPUT)await appendFile(process.env.GITHUB_OUTPUT,`reused=${reused}\n`);
      console.log(reused?'Reusing the published exact-engine/recipe Vulkan archive.':'No published component release exists yet; a native build is required.');
    }
    const archive=args.find(a=>a.startsWith('--archive='))?.slice('--archive='.length);
    if(archive)await installPolicyArchive(root,path.resolve(archive));
    if(args.includes('--build'))directory=await buildPolicyModule(root);
    if(args.includes('--install'))await ensureVulkanPolicy(root,{required:true,build:args.includes('--build')});
    const output=args.find(a=>a.startsWith('--package='))?.slice('--package='.length);
    if(output){if(!directory)directory=await buildPolicyModule(root);const receipt=await packagePolicyModule(directory,path.resolve(output));console.log(JSON.stringify(receipt));}
    if(!args.length)throw Error('Use --build, --install, or --package=<output directory>.');
  }catch(error){console.error(error.message);process.exitCode=1;}
}
