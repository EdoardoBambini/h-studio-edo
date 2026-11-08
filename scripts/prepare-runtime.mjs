#!/usr/bin/env node
/** Preparation uses pinned prebuilt runtimes by default. Compilation is opt-in. */
import {spawn} from 'node:child_process';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {acquireRuntime} from './runtime-packages.mjs';
import {runtimeArguments} from './acquire-runtime.mjs';
import {ensureVulkanPolicy} from './build-vulkan-policy.mjs';

const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const args=process.argv.slice(2);
try {
  if(args.includes('--build')) {
    const child=spawn(process.execPath,[path.join(root,'scripts/build-runtime.mjs'),...args.filter(argument=>argument!=='--build')],{cwd:root,stdio:'inherit'});
    for(const signal of ['SIGINT','SIGTERM'])process.once(signal,()=>child.kill(signal));
    process.exitCode=await new Promise((resolve,reject)=>{child.once('error',reject);child.once('close',(code,signal)=>resolve(code??(signal==='SIGINT'?130:1)));});
  } else {
    await acquireRuntime({root,...runtimeArguments(args)});
    await ensureVulkanPolicy(root,{required:process.env.H_STUDIO_REQUIRE_VULKAN_POLICY==='1'});
  }
}catch(error){console.error(error instanceof Error?error.message:String(error));process.exitCode=1;}
