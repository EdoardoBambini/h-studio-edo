import {createHash} from 'node:crypto';
import {createReadStream} from 'node:fs';
import {access,readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const directory=path.join(root,'src-tauri/resources/runtimes');
const lock=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
let manifest;try{manifest=JSON.parse(await readFile(path.join(directory,'runtime-manifest.json'),'utf8'));}catch{throw Error('Bundled inference runtime missing. Run npm run runtime:prepare before building the app.');}
if(manifest.commit!==lock.commit||manifest.recipeVersion!==lock.recipeVersion||manifest.platform!==process.platform||manifest.arch!==process.arch)throw Error('Runtime does not match this native build. Run npm run runtime:prepare.');
const executable=process.platform==='win32'?'llama-server.exe':'llama-server';
if(manifest.backend==='vulkan'){
 const fallback=`cpu/${executable}`;
 if(manifest.fallback?.backend!=='cpu'||manifest.fallback?.executable!==fallback||!manifest.files?.[fallback])throw Error('Vulkan runtime is missing its independent CPU fallback. Run npm run runtime:prepare.');
}
if(!manifest.files?.[executable])throw Error('Runtime manifest does not include llama-server');
for(const [relative,expected]of Object.entries(manifest.files)){
 const full=path.resolve(directory,relative);if(!full.startsWith(directory+path.sep))throw Error('Invalid runtime manifest path');
 const h=createHash('sha256');for await(const chunk of createReadStream(full))h.update(chunk);
 if(h.digest('hex')!==expected)throw Error('Runtime verification failed: '+relative);
}
await access(path.join(directory,executable));
console.log(`Bundled runtime verified: ${lock.tag}, ${manifest.backend}, ${process.platform}/${process.arch}`);
