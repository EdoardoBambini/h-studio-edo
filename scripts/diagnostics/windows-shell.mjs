import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import path from 'node:path';

if (process.platform !== 'win32') throw new Error('This diagnostic requires Windows.');
const original = new Set(['PATH','PATHEXT','COMSPEC','SYSTEMDRIVE','HOME','USERPROFILE','APPDATA','LOCALAPPDATA','SYSTEMROOT','WINDIR','TEMP','TMP','LANG','LC_ALL']);
const roots = ['PROGRAMFILES','PROGRAMFILES(X86)','PROGRAMW6432','COMMONPROGRAMFILES','COMMONPROGRAMFILES(X86)','COMMONPROGRAMW6432'];
const envFor = fixed => Object.fromEntries(Object.entries(process.env).filter(([key]) => original.has(key.toUpperCase()) || (fixed && roots.includes(key.toUpperCase()))));
const executable = path.join(process.env.SystemRoot || process.env.SYSTEMROOT || 'C:\\Windows','System32','WindowsPowerShell','v1.0','powershell.exe');
const encoding = '[Console]::InputEncoding = [Console]::OutputEncoding = $OutputEncoding = [System.Text.UTF8Encoding]::new($false); ';
const modules = "$env:PSModulePath=[System.IO.Path]::Combine($PSHOME,'Modules')+[System.IO.Path]::PathSeparator+$env:PSModulePath;$ProgressPreference='SilentlyContinue';";
const cases = [
  {name:'baseline-direct-console', command:"[Console]::Out.Write('console-ready')"},
  {name:'baseline-cmdlet', command:"Write-Output 'cmdlet-ready'"},
  {name:'baseline-native-program', command:'& cmd.exe /d /c ver'},
  {name:'baseline-encoded-cmdlet', encoded:true, command:"Write-Output 'encoded-ready'"},
  {name:'standard-roots-only', roots:true, command:"Write-Output 'roots-ready'"},
  {name:'trusted-modules-only', modules:true, command:"Write-Output 'modules-ready'"},
  {name:'fixed-cmdlets', roots:true, modules:true, command:"$ErrorActionPreference='Stop';Write-Output 'fixed-ready';Get-Item -LiteralPath . | Select-Object -ExpandProperty FullName"},
];
async function run(test) {
  const start = performance.now();
  const script = (test.modules ? modules : '') + encoding + test.command;
  return await new Promise(resolve => {
    const child = spawn(executable,['-NoLogo','-NoProfile','-NonInteractive',...(test.encoded ? ['-EncodedCommand',Buffer.from(script,'utf16le').toString('base64')] : ['-Command',script])],{env:envFor(test.roots),windowsHide:true,stdio:['ignore','pipe','pipe']});
    let stdout='', stderr='', timedOut=false;
    const timer=setTimeout(()=>{timedOut=true;spawnSync('taskkill.exe',['/PID',String(child.pid),'/T','/F'],{windowsHide:true,stdio:'ignore'});},35000);
    child.stdout.on('data',bytes=>{stdout+=bytes.toString('utf8');});
    child.stderr.on('data',bytes=>{stderr+=bytes.toString('utf8');});
    child.on('error',error=>{stderr+=String(error);});
    child.on('close',code=>{clearTimeout(timer);resolve({name:test.name,code,timedOut,elapsedMs:Math.round(performance.now()-start),stdout:stdout.slice(0,2000),stderr:stderr.slice(0,2000)});});
  });
}
// A parallel pass reproduces the release test load; a serial pass distinguishes
// process startup/module behavior from contention. No service or setting changes.
const parallel = await Promise.all(cases.map(run));
console.log(JSON.stringify({mode:'parallel',results:parallel},null,2));
const serial = [];
for (const test of cases) {
  const result = await run(test);
  serial.push(result);
  console.log(JSON.stringify({mode:'serial',result},null,2));
}
// Baseline failures are diagnostic evidence. The corrected module ordering must
// execute real Utility and Management cmdlets in both startup/load conditions.
for (const results of [parallel, serial]) {
  for (const name of ['trusted-modules-only','fixed-cmdlets']) {
    const result = results.find(result => result.name === name);
    assert.equal(result.timedOut, false, `${name} timed out`);
    assert.equal(result.code, 0, `${name} failed: ${result.stderr}`);
    assert.match(result.stdout, name === 'fixed-cmdlets' ? /fixed-ready/ : /modules-ready/);
  }
}
