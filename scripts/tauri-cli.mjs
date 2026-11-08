#!/usr/bin/env node
/** Apply verified native packaging paths without changing the user's shell. */
import {spawn} from 'node:child_process';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {runtimePackagingEnvironment} from './runtime-packaging.mjs';
import {ensureBuildBaseline} from './runtime-packages.mjs';
import {ensureVulkanPolicy} from './build-vulkan-policy.mjs';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
try {
  const args=process.argv.slice(2);
  const building=args[0]==='build'&&!args.some(argument=>['--help','-h','--version','-V'].includes(argument));
  if(building){await ensureBuildBaseline(root);await ensureVulkanPolicy(root,{required:true});}
  const env=building?await runtimePackagingEnvironment(root):process.env;
  const child=spawn(process.execPath,[path.join(root,'node_modules/@tauri-apps/cli/tauri.js'),...args],{cwd:root,env,stdio:'inherit'});
  for(const signal of ['SIGINT','SIGTERM'])process.once(signal,()=>child.kill(signal));
  process.exitCode=await new Promise((resolve,reject)=>{child.once('error',reject);child.once('close',(code,signal)=>resolve(code??(signal==='SIGINT'?130:1)));});
}catch(error){console.error(error instanceof Error?error.message:String(error));process.exitCode=1;}
