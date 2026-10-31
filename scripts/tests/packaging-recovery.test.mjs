import {test} from 'node:test';
import assert from 'node:assert/strict';
import {verifyPackagingRecovery} from '../verify-packaging-recovery.mjs';
const run={repository:{full_name:'owner/app'},head_sha:'abc',path:'.github/workflows/release.yml',status:'completed'};
function jobs(){return ['Release version and signing preflight','validate / Source checks and frontend','desktop / Package macos-arm64',...['linux-x64','windows-x64','macos-arm64'].flatMap(id=>[`validate / Native tests ${id}`,`desktop / Inference tests ${id}`])].map(name=>({name,conclusion:'success'}));}
test('packaging recovery reuses only exact-source fully validated artifacts',()=>{
 assert.equal(verifyPackagingRecovery(run,[...jobs(),{name:'desktop / Package linux-x64',conclusion:'failure'}],'owner/app','abc'),'abc');
 for(const changed of [{...run,head_sha:'other'},{...run,repository:{full_name:'other/app'}},{...run,status:'in_progress'},{...run,path:'.github/workflows/ci.yml'}])assert.throws(()=>verifyPackagingRecovery(changed,jobs(),'owner/app','abc'));
});
test('packaging recovery cannot bypass failed or missing native/inference checks',()=>{
 for(const required of jobs()){
  assert.throws(()=>verifyPackagingRecovery(run,jobs().filter(job=>job.name!==required.name),'owner/app','abc'));
  assert.throws(()=>verifyPackagingRecovery(run,jobs().map(job=>job.name===required.name?{...job,conclusion:'failure'}:job),'owner/app','abc'));
 }
 assert.throws(()=>verifyPackagingRecovery(run,[...jobs(),{name:'another source check',conclusion:'failure'}],'owner/app','abc'));
});
