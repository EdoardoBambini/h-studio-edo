import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
let result=spawnSync(process.execPath,[path.join(root,'scripts/fetch-smoke-model.mjs')],{cwd:root,stdio:'inherit'});
if(result.status!==0)process.exit(result.status??1);
result=spawnSync('cargo',['test','--locked','--manifest-path',path.join(root,'src-tauri/Cargo.toml'),'--test','real_runtime','--test','headless_runtime','--test','gateway_runtime','--','--ignored','--nocapture'],{cwd:root,stdio:'inherit',env:{...process.env,LLAMA_DECK_TEST_MODEL:path.join(root,'artifacts/models/SmolLM2-135M-Instruct.Q4_K_M.gguf')}});
if(result.error)throw result.error;process.exit(result.status??1);
