#!/usr/bin/env node
/** Opt-in Linux dependency-scan and full payload AppImage packaging check. */
import {spawn} from 'node:child_process';
import {chmod,copyFile,cp,mkdir,mkdtemp,readFile,rm,stat,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {downloadAsset} from './runtime-packages.mjs';
import {runtimePackagingEnvironment} from './runtime-packaging.mjs';
import {checkDebianPayload} from './runtime-debian-check.mjs';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
if(process.platform!=='linux'||process.arch!=='x64')throw Error('The AppImage payload check requires Linux x64.');
// Keep temporary files on the checkout's volume so the Debian staging tree can
// hardlink verified originals without another multi-GiB copy.
await mkdir(path.join(root,'.runtime-build'),{recursive:true});
const directory=await mkdtemp(path.join(root,'.runtime-build/linux-package-check-'));
const report={passed:false,platform:'linux-x64'};
try {
  const env=await runtimePackagingEnvironment(root),appdir=path.join(directory,'hstudio.AppDir');
  env.APPIMAGE_EXTRACT_AND_RUN='1';env.ARCH='x86_64';env.OUTPUT=path.join(directory,'runtime-check.AppImage');
  await mkdir(path.join(appdir,'usr/bin'),{recursive:true});await mkdir(path.join(appdir,'usr/lib/hstudio'),{recursive:true});
  await copyFile('/bin/true',path.join(appdir,'usr/bin/hstudio-runtime-check'));
  await cp(path.join(root,'src-tauri/resources/runtimes'),path.join(appdir,'usr/lib/hstudio/runtimes'),{recursive:true});
  const desktop=path.join(directory,'hstudio-runtime-check.desktop');
  await writeFile(desktop,'[Desktop Entry]\nType=Application\nName=hStudio runtime check\nExec=hstudio-runtime-check\nIcon=hstudio-runtime-check\nCategories=Development;\n');
  const icon=path.join(directory,'hstudio-runtime-check.png');await copyFile(path.join(root,'src-tauri/icons/128x128.png'),icon);
  const metadata={size:19810808,sha256:'36a2d7e274d12e1050d0e9ecfe11d339ed54720b2bec464c286d53f8b07f5c62'};
  const binary=await downloadAsset('linuxdeploy-07333c6-x86_64.AppImage',metadata,path.join(root,'.runtime-build/packaging'),{url:'https://github.com/tauri-apps/binary-releases/releases/download/linuxdeploy-07333c6/linuxdeploy-x86_64.AppImage'});
  await chmod(binary,0o755);let output='';
  const child=spawn(binary,['--appimage-extract-and-run','--appdir',appdir,'--executable',path.join(appdir,'usr/bin/hstudio-runtime-check'),'--desktop-file',desktop,'--icon-file',icon,'--output','appimage'],{cwd:directory,env,stdio:['ignore','pipe','pipe']});
  for(const stream of [child.stdout,child.stderr])stream.on('data',bytes=>{output=(output+bytes).slice(-32000);});
  const timer=setTimeout(()=>child.kill('SIGKILL'),600000);
  try{const code=await new Promise((resolve,reject)=>{child.once('error',reject);child.once('close',resolve);});if(code!==0)throw Error(`linuxdeploy payload packaging failed (${code}):\n${output}`);}finally{clearTimeout(timer);}
  const size=(await stat(env.OUTPUT)).size;if(size>=2*1024**3)throw Error('The AppImage exceeds GitHub’s 2 GiB asset limit.');
  report.packageBytes=size;
  console.log(`Universal runtime payload AppImage passed: ${(size/1024**2).toFixed(1)} MiB. Checking Debian gzip payload…`);
  const debian=await checkDebianPayload(path.join(root,'src-tauri/resources/runtimes'),directory,JSON.parse(await readFile(path.join(root,'runtime.lock.json'),'utf8')));
  const manifest=JSON.parse(await readFile(path.join(root,'src-tauri/resources/runtimes/runtime-manifest.json'),'utf8'));
  Object.assign(report,{passed:true,packageBytes:size,debian,backends:manifest.backends,packages:manifest.packages,excludedHostLibraries:env.LINUXDEPLOY_EXCLUDED_LIBRARIES,diagnostics:output});
  console.log(`Debian runtime payload passed: ${(debian.bytes/1024**2).toFixed(1)} MiB; extracted manifest hashes verified.`);
}catch(error){report.error=error.message;throw error;}
finally{await mkdir(path.join(root,'artifacts'),{recursive:true});await writeFile(path.join(root,'artifacts/runtime-linux-packaging.json'),JSON.stringify(report,null,2)+'\n');await rm(directory,{recursive:true,force:true});}
