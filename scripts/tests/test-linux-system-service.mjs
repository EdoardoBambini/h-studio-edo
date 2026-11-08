#!/usr/bin/env node
// Hosted, opt-in test of the real systemd/PolicyKit integration. Existing
// services are never adopted; all application state lives in a private fixture.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {chmod, copyFile, mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {homedir} from 'node:os';
import net from 'node:net';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

if(process.platform!=='linux'){console.log('SKIP: native systemd smoke test requires Linux.');process.exit(0);}
const args=process.argv.slice(2), dry=args.includes('--dry-run'), uid=process.getuid();
assert.ok(uid>0,'Run this fixture as the ordinary service owner, not root.');
assert.ok(dry||args.includes('--ci')&&process.env.GITHUB_ACTIONS==='true','Use --ci only on an isolated hosted runner; local checks support --dry-run only.');
const repository=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'../..');
const option=(flag,fallback)=>{const index=args.indexOf(flag);if(index<0)return fallback;assert.ok(args[index+1]&&!args[index+1].startsWith('--'),`${flag} requires a path`);return path.resolve(args[index+1]);};
const source=option('--executable',path.join(repository,'src-tauri/target/release/h-studio'));
const resources=option('--resources',path.join(repository,'src-tauri/resources'));
const installer=path.join(repository,'src-tauri/scripts/install-system-service.sh');
const unit=`h-studio-${uid}.service`, boot=`/usr/local/libexec/h-studio/boot-${uid}`;
const artifacts=[`/etc/systemd/system/${unit}`,boot,`/usr/share/polkit-1/actions/io.hstudio.service.boot-${uid}.policy`,`/etc/polkit-1/rules.d/49-h-studio-${uid}.rules`,`/run/h-studio/install-${uid}.lock`];
const command=(program,values,timeout=15000)=>spawnSync(program,values,{encoding:'utf8',timeout,maxBuffer:64*1024});
function run(program,values,timeout){const result=command(program,values,timeout);assert.equal(result.status,0,`${path.basename(program)} failed: ${(result.stderr||result.stdout||result.error?.message||'').slice(-8000)}`);return result.stdout;}
const systemctl=(...values)=>command('/usr/bin/systemctl',values);
const property=name=>(systemctl('show',`--property=${name}`,'--value',unit).stdout||'').trim();
function existsAsRoot(file){const result=command('/usr/bin/sudo',['-n','/usr/bin/test','-e',file]);const link=command('/usr/bin/sudo',['-n','/usr/bin/test','-L',file]);assert.ok([0,1].includes(result.status)&&[0,1].includes(link.status),'Cannot inspect existing service integration safely');return result.status===0||link.status===0;}
run('/usr/bin/sudo',['-n','/usr/bin/true']);
assert.equal(run('/usr/bin/systemctl',['show','--property=Version','--value']).trim().length>0,true,'A real systemd system manager is required');
const occupied=artifacts.some(existsAsRoot)||!['','not-found'].includes(property('LoadState'));
if(dry){console.log(occupied?'PASS: existing integration detected; a real test would refuse it without changes.':'PASS: no existing service detected; dry run made no changes.');process.exit(0);}
assert.equal(occupied,false,'An existing hStudio integration was detected. Nothing was changed.');
for(const program of ['/usr/bin/pkaction','/usr/bin/pkexec'])run('/usr/bin/test',['-x',program]);
const temporary=await mkdtemp(path.join(homedir(),'.hstudio-systemd-qa-'));
const data=path.join(temporary,'data'), executable=path.join(temporary,'h-studio');
const socket=path.join(data,'service/control.sock');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
let attempted=false,interrupted=false,cleaned=false,failure;
for(const signal of ['SIGINT','SIGTERM'])process.once(signal,()=>{interrupted=true;});
async function until(operation,message){const end=Date.now()+30000;let last;while(Date.now()<end&&!interrupted){try{const value=await operation();if(value)return value;}catch(error){last=error;}await delay(100);}throw Error(`${message}${last?`: ${last.message}`:''}`);}
async function request(method){return await new Promise((resolve,reject)=>{
  const client=net.createConnection(socket);let received=Buffer.alloc(0);
  client.setTimeout(['start_runner','stop_runner','shutdown_owner'].includes(method)?185000:3000,()=>client.destroy(Error('IPC timed out')));
  client.once('connect',()=>{const body=Buffer.from(JSON.stringify({version:1,method,params:{}}));const size=Buffer.alloc(4);size.writeUInt32BE(body.length);client.write(Buffer.concat([size,body]));});
  client.on('data',chunk=>{received=Buffer.concat([received,chunk]);if(received.length>1024*1024){client.destroy(Error('Oversized IPC reply'));return;}if(received.length<4)return;const size=received.readUInt32BE();if(size>1024*1024){client.destroy(Error('Oversized IPC reply'));return;}if(received.length<4+size)return;try{const reply=JSON.parse(received.subarray(4,4+size));client.end();if(reply.error)reject(Error(reply.error));else resolve(reply.result);}catch(error){client.destroy(error);}});
  client.once('error',reject);client.once('close',()=>reject(Error('IPC closed before a complete reply')));
});}
let port;
async function apiReady(){const response=await fetch(`http://127.0.0.1:${port}/v1/models`,{signal:AbortSignal.timeout(1000)});assert.equal(response.status,200);const result=await response.json();assert.deepEqual(result.data,[]);return true;}
async function start(){await until(()=>{const result=command('/usr/bin/systemctl',['--no-ask-password','start',unit],5000);if(result.status!==0)throw Error((result.stderr||result.stdout||result.error?.message||'Scoped start permission unavailable').slice(-2000));return true;},'The scoped nonroot systemd start permission was not available');const owner=await until(()=>request('ping'),'The real systemd owner did not open IPC');await request('start_runner');await until(apiReady,'The empty API catalog never became ready');assert.equal(Number(property('MainPID')),owner.pid);return owner;}
async function stopInference(){
  const owner=await request('ping');await request('stop_runner');
  assert.equal((await request('get_runner_status')).active,false,'Stop disables inference');
  await delay(400);
  assert.equal((await request('ping')).pid,owner.pid,'Inference Stop must retain the chat/control owner');
  assert.equal(Number(property('MainPID')),owner.pid,'Inference Stop must not replace the systemd owner');
  return owner;
}
async function stopOwner(){await stopInference();await request('shutdown_owner');await until(()=>Number(property('MainPID'))===0,'The explicitly stopped owner did not exit');assert.notEqual(systemctl('is-active','--quiet',unit).status,0);}
try{
  await copyFile(source,executable);await chmod(executable,0o700);
  await mkdir(data,{mode:0o700});await mkdir(path.join(data,'models'),{mode:0o700});
  const listener=net.createServer();await new Promise((resolve,reject)=>{listener.once('error',reject);listener.listen(0,'127.0.0.1',resolve);});port=listener.address().port;await new Promise(resolve=>listener.close(resolve));
  const settings={apiPort:port,device:'none',gpuLayers:'0',modelDirectories:[],modelProfiles:[],downloadDirectory:path.join(data,'models'),runnerBeforeLogin:false,runnerAutostart:false,appAutostart:false};
  await writeFile(path.join(data,'settings.json'),JSON.stringify(settings),{mode:0o600});
  await writeFile(path.join(data,'models/keep-fixture.gguf'),'model sentinel');
  attempted=true;
  run('/usr/bin/sudo',['-n','/bin/bash',installer,'prepare',String(uid),executable,resources,data],60000);
  assert.notEqual(systemctl('is-active','--quiet',unit).status,0,'Installation must not start inference');
  await until(()=>command('/usr/bin/pkaction',['--action-id',`io.hstudio.service.boot-${uid}`]).stdout?.trim()===`io.hstudio.service.boot-${uid}`,'The scoped PolicyKit action was not registered');
  const first=await start();
  const status=await readFile(`/proc/${first.pid}/status`,'utf8');
  assert.ok(status.match(new RegExp(`^Uid:\\s+${uid}\\s`, 'm')),'The service must run as its configured ordinary user');
  await stopOwner();
  const second=await start();assert.notEqual(second.pid,first.pid);await stopOwner();
  // A real EXEC failure must be repairable without starting inference or
  // retaining a misleading failed/rate-limited systemd state.
  await chmod(executable,0o600);systemctl('--no-ask-password','start',unit);
  await until(()=>property('ExecMainStatus')==='203','The intentionally unexecutable fixture did not report EXEC failure');
  run('/usr/bin/systemctl',['--no-ask-password','stop',unit],30000);
  await chmod(executable,0o700);
  run('/usr/bin/sudo',['-n','/bin/bash',installer,'prepare',String(uid),executable,resources,data],60000);
  assert.notEqual(systemctl('is-failed','--quiet',unit).status,0,'Repair must clear failed state');
  assert.equal(Number(property('MainPID')),0,'Repair must not start the service');
  settings.runnerBeforeLogin=true;await writeFile(path.join(data,'settings.json'),JSON.stringify(settings),{mode:0o600});
  run('/usr/bin/pkexec',['--disable-internal-agent',boot,'enable']);
  assert.equal(systemctl('is-enabled','--quiet',unit).status,0);
  assert.equal(Number(property('MainPID')),0,'Enabling boot startup must not start inference implicitly');
  const bootOwner=await start();
  assert.equal((await stopInference()).pid,bootOwner.pid,'Before-login Stop must retain the chat owner');
  await request('start_runner');await until(apiReady,'Restarting inference on the same owner failed');
  run('/usr/bin/pkexec',['--disable-internal-agent',boot,'disable']);
  assert.notEqual(systemctl('is-enabled','--quiet',unit).status,0);
  const journal=run('/usr/bin/sudo',['-n','/usr/bin/journalctl','--unit',unit,'--no-pager','-o','cat','-n','40']);
  assert.ok(journal.includes('hStudio headless control ready'),'The service stdout must reach journald');
  console.log('PASS: real systemd install, scoped unprivileged controls, empty API readiness, inference Stop retaining one owner, repeat explicit owner shutdown, EXEC failure repair, boot enable/disable, same-owner inference restart and journald output.');
}catch(error){failure=error;console.error(systemctl('status','--no-pager',unit).stdout);console.error(command('/usr/bin/sudo',['-n','/usr/bin/journalctl','--unit',unit,'--no-pager','-n','40']).stdout);
}finally{
  try{
    if(attempted){const removal=command('/usr/bin/sudo',['-n','/bin/bash',installer,'remove',String(uid),data],60000);cleaned=removal.status===0&&!artifacts.some(existsAsRoot);if(!cleaned)throw Error(`System service cleanup could not be confirmed: ${removal.stderr||removal.stdout}`);assert.equal(await readFile(path.join(data,'models/keep-fixture.gguf'),'utf8'),'model sentinel');}
    if(!attempted||cleaned)await rm(temporary,{recursive:true,force:true});
  }catch(error){failure=failure?new AggregateError([failure,error],'The Linux service test failed and cleanup also failed'):error;}
}
if(failure)throw failure;
