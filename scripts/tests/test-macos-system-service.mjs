#!/usr/bin/env node
// Opt-in hosted macOS test of the actual privileged installer and signed app.
// No installed service is adopted; an occupied UID-specific integration aborts.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createHash, randomUUID} from 'node:crypto';
import {createReadStream} from 'node:fs';
import {access, cp, lstat, mkdir, mkdtemp, readFile, rm, symlink, writeFile} from 'node:fs/promises';
import net from 'node:net';
import {homedir} from 'node:os';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

if (process.platform !== 'darwin') { console.log('SKIP: the system launchd test requires macOS.'); process.exit(0); }
const args=process.argv.slice(2), dry=args.includes('--dry-run');
assert.ok(dry || args.includes('--ci') && process.env.GITHUB_ACTIONS==='true', 'Use --ci only on an isolated GitHub macOS runner; local checks support --dry-run only.');
const uid=process.getuid(); assert.ok(uid>0, 'Run the test as the desktop user, not root.');
const label=`io.hstudio.runner.${uid}`, job=`system/${label}`;
const plist=`/Library/LaunchDaemons/${label}.plist`;
const activationDirectory=`/private/var/db/h-studio-${uid}`;
const logDirectory=`/private/var/log/h-studio-${uid}`;
const repository=path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const helper=path.join(repository,'src-tauri/scripts/install-macos-service.sh');
const launchctl=(...values)=>spawnSync('/bin/launchctl',values,{encoding:'utf8',timeout:5000,maxBuffer:64*1024});
const exists=async file=>{try{await lstat(file);return true;}catch(error){if(error.code==='ENOENT')return false;throw error;}};
const occupied=await exists(plist)||await exists(activationDirectory)||await exists(logDirectory)||launchctl('print',job).status===0;
if (dry) {
  console.log(occupied?'PASS: existing system integration detected; a real test would refuse it without changing it.':'PASS: system integration is unoccupied; dry run made no changes.');
  process.exit(0);
}
assert.equal(occupied,false,'An existing hStudio system integration must be removed by its owner before using this isolated CI test. Nothing was changed.');
const appOption=args.indexOf('--app-bundle');
assert.ok(appOption>=0 && args[appOption+1], 'Pass --app-bundle with the signed .app produced by this packaging job.');
const source=path.resolve(args[appOption+1]);
assert.equal(path.extname(source),'.app');
await access(path.join(source,'Contents/Info.plist'));
await access(path.join(source,'Contents/MacOS/h-studio'));
function run(binary,values) {
  const result=spawnSync(binary,values,{encoding:'utf8',timeout:60000,maxBuffer:64*1024});
  assert.equal(result.status,0,`${path.basename(binary)} failed: ${(result.stderr||result.stdout||result.error?.message||'').slice(-8000)}`);
  return result.stdout;
}
run('/usr/bin/sudo',['-n','/usr/bin/true']);
run('/usr/bin/codesign',['--verify','--deep','--strict',source]);
const temporary=await mkdtemp(path.join(homedir(),'.hstudio-system-qa-'));
const data=path.join(temporary,'data'), generationId=randomUUID();
const generation=path.join(data,'service/runtime-generations',generationId);
const current=path.join(data,'service/managed-runtime'), socket=path.join(data,'service/control.sock');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
let attempted=false, interrupted=false;
for(const signal of ['SIGINT','SIGTERM'])process.once(signal,()=>{interrupted=true;});
const description=()=>launchctl('print',job).stdout||'';
const pid=()=>Number(description().match(/^\s*pid = (\d+)$/m)?.[1])||null;
async function until(operation,message) {
  const end=Date.now()+25000;let last;
  while(Date.now()<end&&!interrupted){try{const value=await operation();if(value)return value;}catch(error){last=error;}await delay(100);}
  throw Error(`${message}${interrupted?' (interrupted)':last?`: ${last.message}`:''}`);
}
async function request(method) {
  return await new Promise((resolve,reject)=>{
    const client=net.createConnection(socket);let received=Buffer.alloc(0);
    client.setTimeout(['start_runner','stop_runner','shutdown_owner'].includes(method)?120000:10000,()=>client.destroy(Error('IPC timed out')));
    client.once('connect',()=>{const body=Buffer.from(JSON.stringify({version:1,method,params:{}}));const header=Buffer.alloc(4);header.writeUInt32BE(body.length);client.write(Buffer.concat([header,body]));});
    client.on('data',chunk=>{
      received=Buffer.concat([received,chunk]);
      if(received.length>1024*1024){client.destroy(Error('Oversized IPC reply'));return;}
      if(received.length<4)return;const length=received.readUInt32BE();
      if(length>1024*1024){client.destroy(Error('Oversized IPC reply'));return;}
      if(received.length<4+length)return;
      try{const reply=JSON.parse(received.subarray(4,4+length));client.end();if(reply.error)reject(Error(reply.error));else resolve(reply.result);}catch(error){client.destroy(error);}
    });
    client.once('error',reject);
    client.once('close',()=>reject(Error('IPC closed before a complete reply')));
  });
}
async function activate() {
  await new Promise((resolve,reject)=>{const client=net.createConnection(path.join(activationDirectory,'activation.sock'));client.setTimeout(2000,()=>client.destroy(Error('Activation timed out')));client.once('connect',()=>{client.end();resolve();});client.once('error',reject);});
  return until(()=>request('ping'),'The signed service did not open its authenticated control channel');
}
async function hash(file){const digest=createHash('sha256');for await(const chunk of createReadStream(file))digest.update(chunk);return digest.digest('hex');}
try {
  await mkdir(generation,{recursive:true,mode:0o700});
  const bundle=path.join(generation,'hStudio.app');
  await cp(source,bundle,{recursive:true,dereference:false,preserveTimestamps:true,verbatimSymlinks:true});
  run('/usr/bin/codesign',['--verify','--deep','--strict',bundle]);
  await symlink('hStudio.app/Contents/MacOS/h-studio',path.join(generation,'h-studio'));
  await symlink('hStudio.app/Contents/Resources',path.join(generation,'resources'));
  await symlink(generation,current);
  const executableSha256=await hash(path.join(generation,'h-studio'));
  await writeFile(path.join(generation,'source-stamp.json'),JSON.stringify({executableSha256}),{mode:0o600});
  const reserve=net.createServer();await new Promise(resolve=>reserve.listen(0,'127.0.0.1',resolve));
  const port=reserve.address().port;await new Promise(resolve=>reserve.close(resolve));
  await writeFile(path.join(data,'settings.json'),JSON.stringify({apiPort:port,device:'none',gpuLayers:'0',modelDirectories:[],modelProfiles:[],downloadDirectory:path.join(data,'models'),runnerBeforeLogin:false,runnerAutostart:false,appAutostart:false}),{mode:0o600});
  // Recheck immediately before the first privileged operation. Cleanup below
  // uses the helper's exact data/UID identity checks, never recursive sudo rm.
  assert.equal(await exists(plist)||await exists(activationDirectory)||await exists(logDirectory)||launchctl('print',job).status===0,false,'The UID-specific system service became occupied before setup.');
  attempted=true;
  run('/usr/bin/sudo',['-n','/bin/bash',helper,'prepare',String(uid),path.join(current,'h-studio'),path.join(current,'resources'),data]);
  for(const name of ['launchd.log','launchd-error.log']) {
    const metadata=await lstat(path.join(logDirectory,name));
    assert.ok(metadata.isFile()&&!metadata.isSymbolicLink()&&metadata.nlink===1);
    assert.equal(metadata.uid,uid,'launchd logs must be writable by UserName');
    assert.equal(metadata.mode&0o777,0o600,'launchd logs must remain private');
  }
  await until(async()=>{
    const record=JSON.parse(await readFile(path.join(data,'service/launchd-boot-check'),'utf8'));
    return record.pid>1&&record.runtime?.generation===generationId&&record.runtime?.executableSha256===executableSha256;
  },'The first system-domain RunAtLoad execution did not confirm the staged signed generation');
  await until(()=>!pid()&&/^\s*last exit code = 0$/m.test(description()),'The initial boot check did not exit successfully');
  for(let cycle=0;cycle<2;cycle++) {
    const owner=await activate();assert.ok(owner.pid>1);
    await request('start_runner');
    await until(async()=>{
      const response=await fetch(`http://127.0.0.1:${port}/v1/models`,{signal:AbortSignal.timeout(1500)});
      if(!response.ok)return false;assert.deepEqual((await response.json()).data,[]);return true;
    },'The system provider did not start with an empty catalog');
    await request('stop_runner');
    assert.equal((await request('get_runner_status')).active,false,'Stop must disable inference');
    assert.equal((await request('ping')).pid,owner.pid,'Stop must retain the same system chat/control owner');
    assert.equal(pid(),owner.pid,'Inference Stop must not replace the system launchd owner');
    await request('shutdown_owner');
    await until(()=>!pid(),'The system provider owner did not exit after explicit shutdown');
  }
  console.log('PASS: actual system installer, private UID-owned logs, signed bundled boot check, empty-catalog start, inference Stop retaining the same owner, and repeated explicit shutdown/start through system launchd.');
} catch(error) {
  console.error(description().split('\n').filter(line=>/state =|pid =|last exit|program =/.test(line)).join('\n'));
  throw error;
} finally {
  if(attempted) {
    run('/usr/bin/sudo',['-n','/bin/bash',helper,'remove',String(uid),data]);
    assert.notEqual(launchctl('print',job).status,0,'The test system job was not unloaded');
    assert.equal(await exists(plist)||await exists(activationDirectory)||await exists(logDirectory),false,'The helper retained test system integration files');
  }
  await rm(temporary,{recursive:true,force:true});
}
