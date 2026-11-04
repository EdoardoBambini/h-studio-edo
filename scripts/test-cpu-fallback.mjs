#!/usr/bin/env node
/** Real CPU inference through a dynamic core or an independent compiled fallback. */
import { spawn, spawnSync } from 'node:child_process';
import { readFile, mkdir, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { once } from 'node:events';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const runtimeRoot=path.join(root,'src-tauri/resources/runtimes');
const manifest=JSON.parse(await readFile(path.join(runtimeRoot,'runtime-manifest.json'),'utf8'));
const explicit=process.argv.find(arg=>arg.startsWith('--binary='))?.slice('--binary='.length);
if(!manifest.fallback&&manifest.backend!=='dynamic'&&!explicit){console.log('No separate CPU fallback required for this platform runtime.');process.exit(0);}
const binary=explicit?path.resolve(explicit):path.join(runtimeRoot,manifest.fallback?.executable||(process.platform==='win32'?'llama-server.exe':'llama-server'));
const env={...process.env};delete env.GGML_BACKEND_PATH;
const list=spawnSync(binary,['--list-devices'],{cwd:path.dirname(binary),env,encoding:'utf8',windowsHide:true,timeout:15000});
if(list.error)throw list.error;
const listed=list.stdout.split('Available devices:')[1]?.trim().split('\n').map(line=>line.trim()).filter(Boolean);
// Apple's Accelerate BLAS is a CPU accelerator and may appear in this list.
if(list.status!==0||!listed?.length||manifest.backend!=='dynamic'&&!listed.every(line=>line==='(none)'||line.startsWith('BLAS:')))throw Error(`CPU fallback must start independently of GPU inference: ${list.stderr}\n${list.stdout}`);
const reservation=createServer();reservation.listen(0,'127.0.0.1');await once(reservation,'listening');
const port=reservation.address().port;await new Promise(resolve=>reservation.close(resolve));
const base=`http://127.0.0.1:${port}`;
const model=path.join(root,'artifacts/models/SmolLM2-135M-Instruct.Q4_K_M.gguf');
const child=spawn(binary,['--host','127.0.0.1','--port',String(port),'--model',model,'--ctx-size','512','--device','none','--n-gpu-layers','0','--threads','2','--parallel','1','--offline','--no-mmproj','--no-ui','--log-colors','off'],{cwd:path.dirname(binary),env,stdio:['ignore','pipe','pipe'],windowsHide:true});
let diagnostics='',spawnError;
child.on('error',error=>{spawnError=error;});
for(const stream of [child.stdout,child.stderr])stream.on('data',chunk=>{diagnostics=(diagnostics+chunk).slice(-32000);});
const closed=once(child,'close').catch(()=>{});
try{
 const deadline=Date.now()+60000;
 while(true){
  if(spawnError)throw spawnError;
  if(child.exitCode!==null||child.signalCode!==null)throw Error(`CPU runtime exited before health was ready: ${diagnostics}`);
  try{if((await fetch(`${base}/health`,{signal:AbortSignal.timeout(1000)})).ok)break;}catch{}
  if(Date.now()>deadline)throw Error(`CPU runtime health timed out: ${diagnostics}`);
  await new Promise(resolve=>setTimeout(resolve,100));
 }
 const response=await fetch(`${base}/v1/chat/completions`,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({messages:[{role:'user',content:'Say hello.'}],max_tokens:12,temperature:0}),signal:AbortSignal.timeout(60000)});
 const result=await response.json();
 if(!response.ok||!result.choices?.[0]?.message?.content||!(result.usage?.completion_tokens>0))throw Error(`CPU inference failed: ${JSON.stringify(result)}\n${diagnostics}`);
 await mkdir(path.join(root,'artifacts'),{recursive:true});
 await writeFile(path.join(root,'artifacts/cpu-fallback-smoke.json'),JSON.stringify({passed:true,backend:'cpu',forcedCpu:true,completionTokens:result.usage.completion_tokens},null,2)+'\n');
 console.log(`CPU fallback generated ${result.usage.completion_tokens} tokens.`);
}finally{
 child.kill();
 await closed;
}
