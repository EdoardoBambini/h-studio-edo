import {createHash} from 'node:crypto';
import {createReadStream,createWriteStream} from 'node:fs';
import {mkdir,rename,stat,writeFile} from 'node:fs/promises';
import {Readable} from 'node:stream';
import {pipeline} from 'node:stream/promises';
const model={repo:'QuantFactory/SmolLM2-135M-Instruct-GGUF',revision:'476854d00ede130660aba430d15f9347ad2e7d0e',file:'SmolLM2-135M-Instruct.Q4_K_M.gguf',bytes:105454144,sha256:'8030f04528538d47bda434f6f0bdf3952c40a58123e4d5e755332f23731a8684'};
const dir=new URL('../artifacts/models/',import.meta.url);await mkdir(dir,{recursive:true});const dest=new URL(model.file,dir);
async function hash(p){const h=createHash('sha256');for await(const b of createReadStream(p))h.update(b);return h.digest('hex');}
try{if((await stat(dest)).size===model.bytes&&await hash(dest)===model.sha256){console.log(dest.pathname);process.exit(0)}}catch{}
const response=await fetch(`https://huggingface.co/${model.repo}/resolve/${model.revision}/${model.file}`);if(!response.ok||!response.body)throw Error(`Download: HTTP ${response.status}`);
const part=new URL(model.file+'.part',dir);await pipeline(Readable.fromWeb(response.body),createWriteStream(part,{flags:'w'}));
if((await stat(part)).size!==model.bytes||await hash(part)!==model.sha256)throw Error('Fixture size or SHA-256 mismatch');await rename(part,dest);await writeFile(new URL('smoke-model.json',dir),JSON.stringify(model,null,2)+'\n');console.log(dest.pathname);
