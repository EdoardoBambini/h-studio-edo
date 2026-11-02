import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
// Inference fixtures validate behavior, not throughput. Keep model workers
// bounded and avoid parallel model instances competing on hosted two-core CPUs.
const smokeEnv={...process.env,LLAMA_ARG_THREADS:'2'};
let result=spawnSync(process.execPath,[path.join(root,'scripts/fetch-smoke-model.mjs')],{cwd:root,stdio:'inherit'});
if(result.status!==0)process.exit(result.status??1);
result=spawnSync('cargo',['test','--locked','--manifest-path',path.join(root,'src-tauri/Cargo.toml'),'--test','real_runtime','--test','headless_runtime','--test','gateway_runtime','--','--ignored','--nocapture','--test-threads=1'],{cwd:root,stdio:'inherit',env:{...smokeEnv,H_STUDIO_TEST_MODEL:path.join(root,'artifacts/models/SmolLM2-135M-Instruct.Q4_K_M.gguf')}});
if(result.error)throw result.error;
if(result.status!==0)process.exit(result.status??1);
result=spawnSync('cargo',['test','--locked','--manifest-path',path.join(root,'src-tauri/Cargo.toml'),'--lib','agent::tests::real_cpu_runtime_agent_turn','--','--ignored','--nocapture'],{cwd:root,stdio:'inherit',env:{...smokeEnv,H_STUDIO_AGENT_SMOKE_MODEL:path.join(root,'artifacts/models/SmolLM2-135M-Instruct.Q4_K_M.gguf'),H_STUDIO_AGENT_SMOKE_RUNTIME:path.join(root,'src-tauri/resources/runtimes',process.platform==='win32'?'llama-server.exe':'llama-server')}});
if(result.error)throw result.error;
if(result.status!==0)process.exit(result.status??1);
result=spawnSync('cargo',['test','--locked','--manifest-path',path.join(root,'src-tauri/Cargo.toml'),'--lib','empty_provider_tests','--','--ignored','--nocapture','--test-threads=1'],{cwd:root,stdio:'inherit',env:{...smokeEnv,H_STUDIO_TEST_MODEL:path.join(root,'artifacts/models/SmolLM2-135M-Instruct.Q4_K_M.gguf')}});
if(result.error)throw result.error;
if(result.status!==0)process.exit(result.status??1);
result=spawnSync('cargo',['test','--locked','--manifest-path',path.join(root,'src-tauri/Cargo.toml'),'--lib','runner::catalog_updates::tests::real_router','--','--ignored','--nocapture','--test-threads=1'],{cwd:root,stdio:'inherit',env:{...smokeEnv,H_STUDIO_TEST_MODEL:path.join(root,'artifacts/models/SmolLM2-135M-Instruct.Q4_K_M.gguf')}});
if(result.error)throw result.error;
if(result.status!==0)process.exit(result.status??1);
result=spawnSync(process.execPath,[path.join(root,'scripts/test-cpu-fallback.mjs')],{cwd:root,stdio:'inherit'});
if(result.error)throw result.error;process.exit(result.status??1);
