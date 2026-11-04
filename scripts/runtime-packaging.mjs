/** Keep system graphics drivers outside AppImages while preserving bundled GPU runtimes. */
import {spawnSync} from 'node:child_process';
import path from 'node:path';
import {readFile} from 'node:fs/promises';
import {verifyRuntimeDirectory} from './runtime-packages.mjs';

// These belong to the installed graphics/ROCm stack, not to the portable CPU
// core. Never ignore an unresolved standard C/C++/OpenSSL/core dependency.
export const hostGraphicsLibraries=[
  'libcuda.so*','libvulkan.so*','libamdhip64.so*','libhipblas.so*',
  'libhipblaslt.so*','librocblas.so*','libamd_comgr.so*','libhsa-runtime64.so*',
  'librocprofiler-register.so*','libroctracer64.so*','librocm-core.so*',
];
const hostGraphics=/^(?:libcuda|libvulkan|libamdhip64|libhipblas|libhipblaslt|librocblas|libamd_comgr|libhsa-runtime64|librocprofiler-register|libroctracer64|librocm-core)\.so(?:\.\d+)*$/;
export function missingDependencies(output,{optional=false}={}) {
  const missing=[...output.matchAll(/^\s*(\S+)\s+=>\s+not found\s*$/gm)].map(match=>match[1]);
  const invalid=missing.filter(name=>!optional||!hostGraphics.test(name));
  if(invalid.length)throw Error(`Runtime has missing required packaging dependencies: ${invalid.join(', ')}`);
  return missing;
}
export async function runtimePackagingEnvironment(root,env=process.env,{platform=process.platform,run=spawnSync}={}) {
  if(platform!=='linux')return {...env};
  const directory=path.join(root,'src-tauri/resources/runtimes');
  const lock=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
  const manifest=await verifyRuntimeDirectory(directory,lock,{platform,arch:'x64'});
  const variables={...env,LD_LIBRARY_PATH:[directory,...(manifest.cudaVariants||[]).map(item=>path.join(directory,item.directory)),env.LD_LIBRARY_PATH].filter(Boolean).join(path.delimiter),LINUXDEPLOY_EXCLUDED_LIBRARIES:hostGraphicsLibraries.join(';')};
  delete variables.GGML_BACKEND_PATH;
  for(const relative of Object.keys(manifest.files).filter(name=>name==='llama-server'||/\.so(?:\.\d+)*$/.test(name))) {
    const result=run('ldd',[path.join(directory,relative)],{cwd:directory,env:variables,encoding:'utf8',timeout:15000,maxBuffer:1024*1024});
    if(result.error||result.status!==0)throw Error(`Cannot inspect runtime packaging dependencies: ${relative}: ${result.error?.message||result.stderr}`);
    missingDependencies(result.stdout,{optional:/^(?:cuda\/|libggml-(?:hip|vulkan)\.so)/.test(relative)});
  }
  return variables;
}
