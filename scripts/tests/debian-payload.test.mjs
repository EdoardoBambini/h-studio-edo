import assert from 'node:assert/strict';
import test from 'node:test';
import {cp,mkdtemp,mkdir,readFile,rm,stat,symlink,writeFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {checkDebianPayload,linkRuntimeTree} from '../runtime-debian-check.mjs';

test('Debian staging hardlinks regular payload files and preserves source bytes',async()=>{
  const directory=await mkdtemp(path.join(tmpdir(),'hstudio-debian-payload-'));
  try{
    const source=path.join(directory,'source'),target=path.join(directory,'target');await mkdir(path.join(source,'cuda/12'),{recursive:true});await writeFile(path.join(source,'cuda/12/libggml-cuda.so'),'verified module');
    await linkRuntimeTree(source,target);
    const original=await stat(path.join(source,'cuda/12/libggml-cuda.so')),linked=await stat(path.join(target,'cuda/12/libggml-cuda.so'));
    assert.equal(linked.ino,original.ino);assert.equal(linked.dev,original.dev);assert.equal(await readFile(path.join(source,'cuda/12/libggml-cuda.so'),'utf8'),'verified module');
  }finally{await rm(directory,{recursive:true,force:true});}
});

test('Debian check requests gzip6 and verifies the extracted runtime inventory',async()=>{
  const directory=await mkdtemp(path.join(tmpdir(),'hstudio-debian-check-'));
  try{
    const source=path.join(directory,'source'),engine={commit:'a'.repeat(40),recipeVersion:3},bytes=Buffer.from('fixture executable');await mkdir(source);
    await writeFile(path.join(source,'llama-server'),bytes);
    await writeFile(path.join(source,'runtime-manifest.json'),JSON.stringify({schema:1,platform:'linux',arch:'x64',backend:'dynamic',backends:['cpu'],...engine,files:{'llama-server':createHash('sha256').update(bytes).digest('hex')}}));
    let commands=0;
    const report=await checkDebianPayload(source,directory,engine,{hostExecutable:path.join(source,'llama-server'),run:async(binary,args)=>{
      assert.equal(binary,'dpkg-deb');commands++;
      if(args[0]==='--build'){assert.deepEqual(args.slice(0,5),['--build','--root-owner-group','--uniform-compression','-Zgzip','-z6']);await writeFile(args.at(-1),'simulated package');}
      else{assert.equal(args[0],'--extract');await cp(source,path.join(args[2],'usr/lib/hstudio/runtimes'),{recursive:true});}
      return 'fixture command';
    }});
    assert.equal(commands,2);assert.equal(report.passed,true);assert.equal(report.compression,'gzip-6');assert.equal(report.runtimeFiles,1);assert.equal(await readFile(path.join(source,'llama-server'),'utf8'),'fixture executable');
  }finally{await rm(directory,{recursive:true,force:true});}
});

test('Debian staging refuses symlink entries rather than following external files',{skip:process.platform==='win32'},async()=>{
  const directory=await mkdtemp(path.join(tmpdir(),'hstudio-debian-links-'));
  try{const source=path.join(directory,'source');await mkdir(source);await symlink('/etc/passwd',path.join(source,'library.so'));await assert.rejects(linkRuntimeTree(source,path.join(directory,'target')),/regular files/);}finally{await rm(directory,{recursive:true,force:true});}
});
