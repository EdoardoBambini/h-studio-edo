import {spawn} from 'node:child_process';
import {copyFile,link,mkdir,readdir,rm,stat,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {verifyRuntimeDirectory} from './runtime-packages.mjs';

/** dpkg-deb reads this tree only. The AppImage tree must remain an independent
 * copy because linuxdeploy changes ELF RUNPATH in place. */
export async function linkRuntimeTree(source,target) {
  await mkdir(target,{recursive:true,mode:0o755});
  for(const entry of await readdir(source,{withFileTypes:true})) {
    const from=path.join(source,entry.name),to=path.join(target,entry.name);
    if(entry.isDirectory())await linkRuntimeTree(from,to);
    else if(entry.isFile())await link(from,to);
    else throw Error('Debian payload resources must contain regular files only.');
  }
}
export async function packagingCommand(binary,args,{cwd,env=process.env,timeout=600000}={}) {
  let output='';const child=spawn(binary,args,{cwd,env,stdio:['ignore','pipe','pipe']});
  for(const stream of [child.stdout,child.stderr])stream.on('data',bytes=>{output=(output+bytes).slice(-32000);});
  const timer=setTimeout(()=>child.kill('SIGKILL'),timeout);
  try{const code=await new Promise((resolve,reject)=>{child.once('error',reject);child.once('close',resolve);});if(code!==0)throw Error(`${binary} failed (${code}):\n${output}`);return output;}finally{clearTimeout(timer);}
}
export async function checkDebianPayload(source,directory,engine,{run=packagingCommand,hostExecutable='/bin/true'}={}) {
  const manifest=await verifyRuntimeDirectory(source,engine,{platform:'linux',arch:'x64'});
  const staging=path.join(directory,'debian-payload'),runtime=path.join(staging,'usr/lib/hstudio/runtimes');
  await linkRuntimeTree(source,runtime);
  await mkdir(path.join(staging,'usr/bin'),{recursive:true});await copyFile(hostExecutable,path.join(staging,'usr/bin/hstudio-runtime-check'));
  await mkdir(path.join(staging,'DEBIAN'),{recursive:true});
  await writeFile(path.join(staging,'DEBIAN/control'),'Package: hstudio-runtime-payload-check\nVersion: 0.0.0\nArchitecture: amd64\nMaintainer: hStudio contributors\nDescription: Disposable universal inference runtime packaging check\n');
  const file=path.join(directory,'runtime-payload-check.deb'),started=Date.now();
  const diagnostics=await run('dpkg-deb',['--build','--root-owner-group','--uniform-compression','-Zgzip','-z6',staging,file],{cwd:directory});
  const bytes=(await stat(file)).size;
  if(bytes>=2*1024**3)throw Error('The Debian runtime payload exceeds GitHub’s 2 GiB asset limit.');
  // Extract the actual .deb rather than trusting a tar-size estimate. This uses
  // additional space only during verification and never installs a package.
  const extracted=path.join(directory,'debian-extracted');
  try{await run('dpkg-deb',['--extract',file,extracted],{cwd:directory});await verifyRuntimeDirectory(path.join(extracted,'usr/lib/hstudio/runtimes'),engine,{platform:'linux',arch:'x64'});}
  finally{await rm(extracted,{recursive:true,force:true});}
  return {passed:true,bytes,headroomBytes:2*1024**3-bytes,compression:'gzip-6',seconds:Math.round((Date.now()-started)/1000),runtimeFiles:Object.keys(manifest.files).length,diagnostics};
}
