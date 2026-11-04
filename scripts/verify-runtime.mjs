import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {verifyRuntimeDirectory} from './runtime-packages.mjs';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const directory=path.join(root,'src-tauri/resources/runtimes');
try {
  const lock=JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8'));
  const manifest=await verifyRuntimeDirectory(directory,lock);
  console.log(`Bundled runtime verified: ${lock.tag}, ${(manifest.backends||[manifest.backend]).join(', ')}, ${process.platform}/${process.arch}`);
}catch(error){console.error(error.code==='ENOENT'?'Bundled provider runtime missing. Run npm run runtime:prepare before building the app.':error.message);process.exitCode=1;}
