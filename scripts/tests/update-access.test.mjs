import assert from 'node:assert/strict';
import test from 'node:test';
import {checkUpdateAccess} from '../check-update-access.mjs';

const env = {GITHUB_REPOSITORY:'owner/app', GH_TOKEN:'workflow-only', H_STUDIO_UPDATE_TOKEN:'embedded-only'};
const json = (value, status=200, headers={}) => new Response(JSON.stringify(value), {status, headers});
const metadata = privateRepo => ({full_name:'owner/app', private:privateRepo});

test('private updates check only the configured repository with separate credentials', async () => {
  const calls = [];
  const result = await checkUpdateAccess(env, {fetcher:async (url, options) => {
    calls.push({url, options});
    return json(calls.length===1 ? metadata(true) : []);
  }});
  assert.match(result, /verified/);
  assert.deepEqual(calls.map(call=>call.url), ['https://api.github.com/repos/owner/app', 'https://api.github.com/repos/owner/app/releases?per_page=1']);
  assert.deepEqual(calls.map(call=>call.options.headers.Authorization), ['Bearer workflow-only', 'Bearer embedded-only']);
  assert.ok(calls.every(call=>call.options.redirect==='error' && call.options.signal));
  assert.ok(!result.includes(env.H_STUDIO_UPDATE_TOKEN));
});

test('public repositories and public feeds do not require an embedded GitHub token', async () => {
  let calls=0;
  assert.match(await checkUpdateAccess({...env,H_STUDIO_UPDATE_TOKEN:''},{fetcher:async()=>{calls++;return json(metadata(false));}}), /Public update repository verified/);
  assert.equal(calls,1);
  assert.match(await checkUpdateAccess({H_STUDIO_UPDATE_MANIFEST_URL:'https://updates.example.com/latest.json'},{fetcher:()=>{throw Error('The public feed must not trigger GitHub requests');}}), /Public update feed/);
});

test('a separate configured private update repository uses only its scoped credential as fallback', async () => {
  const calls=[];
  await checkUpdateAccess({...env,H_STUDIO_UPDATE_REPOSITORY:'distribution/app'}, {fetcher:async(url,options)=>{
    calls.push({url,authorization:options.headers.Authorization});
    return calls.length===1?json({},404):json(calls.length===2?{full_name:'distribution/app',private:true}:[]);
  }});
  assert.deepEqual(calls.map(call=>call.authorization), ['Bearer workflow-only','Bearer embedded-only','Bearer embedded-only']);
  assert.ok(calls.every(call=>call.url.startsWith('https://api.github.com/repos/distribution/app')));
});

test('missing, expired and unauthorized private update tokens fail before packaging', async () => {
  await assert.rejects(checkUpdateAccess({...env,H_STUDIO_UPDATE_TOKEN:''},{fetcher:async()=>json(metadata(true))}), /require H_STUDIO_UPDATE_TOKEN/);
  for (const status of [401,403,404]) {
    let calls=0;
    await assert.rejects(checkUpdateAccess(env,{fetcher:async()=>++calls===1?json(metadata(true)):json({},status)}), new RegExp(`HTTP ${status}`));
    assert.equal(calls,2);
  }
});

test('invalid repository, mismatched identity and unverifiable visibility fail closed', async () => {
  for (const repository of ['owner/../other','https://elsewhere.test/repo','owner/repo?token=value','../repo']) {
    await assert.rejects(checkUpdateAccess({...env,H_STUDIO_UPDATE_REPOSITORY:repository},{fetcher:()=>{throw Error('Invalid repository must not make requests');}}), /valid owner\/repository/);
  }
  for (const value of [{full_name:'different/repo',private:true},{full_name:'owner/app'}]) {
    await assert.rejects(checkUpdateAccess(env,{fetcher:async()=>json(value)}), /Cannot verify the visibility/);
  }
});

test('errors never echo request tokens or remote text and responses are bounded', async () => {
  await assert.rejects(checkUpdateAccess(env,{fetcher:async()=>{throw Error(`request contained ${env.GH_TOKEN}`);}}), error=>!error.message.includes(env.GH_TOKEN)&&/Cannot reach GitHub/.test(error.message));
  await assert.rejects(checkUpdateAccess(env,{fetcher:async()=>json({},200,{'content-length':String(256*1024+1)})}), /exceeds its size limit/);
  await assert.rejects(checkUpdateAccess(env,{fetcher:async()=>new Response('x'.repeat(256*1024+1))}), /bounded GitHub/);
  let calls=0;
  await assert.rejects(checkUpdateAccess(env,{fetcher:async()=>++calls===1?json(metadata(true)):json({message:env.H_STUDIO_UPDATE_TOKEN},401)}), error=>!error.message.includes(env.H_STUDIO_UPDATE_TOKEN));
});
