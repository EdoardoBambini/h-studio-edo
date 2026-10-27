// Native, opt-in launchd smoke test. Run after `cargo build --bin llama-deck`:
// node scripts/tests/test-macos-launchd.mjs
// Uses a temporary per-user job, isolated settings and no downloaded models.
// It never requests administrator authorization or installs a system daemon.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmod, copyFile, mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'darwin') {
  console.log('SKIP: native launchd smoke test requires macOS.');
  process.exit(0);
}
const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const temporary = await mkdtemp('/tmp/ld-launchd-');
const executable = path.join(temporary, 'llama-deck');
const data = path.join(temporary, 'data');
const activation = path.join(temporary, 'a.sock');
const socket = path.join(data, 'service/control.sock');
const label = `io.llamadeck.qa.${process.pid}`;
const domain = [`gui/${process.getuid()}`, `user/${process.getuid()}`].find(value => spawnSync('/bin/launchctl', ['print', value], { stdio: 'ignore' }).status === 0);
assert.ok(domain, 'The current macOS account must have an active launchd user domain');
const job = `${domain}/${label}`;
const plist = path.join(temporary, 'qa.plist');
let loaded = false;
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const launchctl = (...args) => spawnSync('/bin/launchctl', args, { encoding: 'utf8' });
const xml = value => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
const pid = () => Number(launchctl('print', job).stdout?.match(/^\s*pid = (\d+)$/m)?.[1]) || null;
async function until(operation, description) {
  const deadline = Date.now() + 15000;
  let last;
  while (Date.now() < deadline) {
    try {
      const value = await operation();
      if (value) return value;
    } catch (error) { last = error; }
    await sleep(75);
  }
  throw Error(`Timed out: ${description}${last ? `: ${last.message}` : ''}`);
}
async function request(method) {
  return await new Promise((resolve, reject) => {
    const client = net.createConnection(socket);
    client.setTimeout(1000, () => client.destroy(Error('IPC timed out')));
    let received = Buffer.alloc(0);
    client.on('connect', () => {
      const body = Buffer.from(JSON.stringify({ version: 1, method, params: {} }));
      const size = Buffer.alloc(4); size.writeUInt32BE(body.length);
      client.write(Buffer.concat([size, body]));
    });
    client.on('data', value => {
      received = Buffer.concat([received, value]);
      if (received.length < 4 || received.length < 4 + received.readUInt32BE()) return;
      const reply = JSON.parse(received.subarray(4, 4 + received.readUInt32BE()).toString());
      client.end();
      if (reply.error) reject(Error(reply.error)); else resolve(reply.result);
    });
    client.on('error', reject);
  });
}
async function activate() {
  await new Promise((resolve, reject) => {
    const client = net.createConnection(activation);
    client.on('connect', () => { client.end(); resolve(); });
    client.on('error', reject);
  });
  return await until(() => request('ping'), 'runner control after socket activation');
}
function bootstrap() {
  const result = launchctl('bootstrap', domain, plist);
  assert.equal(result.status, 0, result.stderr);
  loaded = true;
}
function bootout() {
  const result = launchctl('bootout', job);
  assert.equal(result.status, 0, result.stderr);
  loaded = false;
}
async function stop() {
  await request('stop_runner');
  await until(async () => !pid(), 'launchd to reap the stopped service');
  await sleep(400);
  assert.equal(pid(), null, 'Stop must not restart a KeepAlive or queued activation');
}
try {
  // Desktop/Documents source checkouts are protected by macOS TCC. A temporary
  // executable avoids asking a background test job for personal-folder access.
  await copyFile(path.join(repository, `src-tauri/target/${process.argv.includes('--release') ? 'release' : 'debug'}/llama-deck`), executable);
  await chmod(executable, 0o700);
  await mkdir(path.join(temporary, 'resources'));
  await mkdir(path.join(data, 'service'), { recursive: true, mode: 0o700 });
  await writeFile(path.join(data, 'settings.json'), JSON.stringify({
    apiPort: 19082, modelDirectories: [], downloadDirectory: path.join(data, 'models'),
    modelProfiles: [], exposedModelPaths: [], runnerBeforeLogin: false,
    runnerAutostart: false, appAutostart: false,
  }));
  const values = [executable, '--headless', '--launchd-managed', '--data-dir', data, '--resources', path.join(temporary, 'resources')];
  await writeFile(plist, `<?xml version="1.0"?><plist version="1.0"><dict>
    <key>Label</key><string>${label}</string>
    <key>ProgramArguments</key><array>${values.map(value => `<string>${xml(value)}</string>`).join('')}</array>
    <key>EnvironmentVariables</key><dict><key>HOME</key><string>${xml(data)}</string></dict>
    <key>RunAtLoad</key><true/><key>KeepAlive</key><false/>
    <key>ThrottleInterval</key><integer>1</integer>
    <key>StandardOutPath</key><string>${xml(path.join(temporary, 'out.log'))}</string>
    <key>StandardErrorPath</key><string>${xml(path.join(temporary, 'err.log'))}</string>
    <key>Sockets</key><dict><key>Activation</key><dict>
      <key>SockPathName</key><string>${xml(activation)}</string>
      <key>SockPathOwner</key><integer>${process.getuid()}</integer>
      <key>SockPathMode</key><integer>384</integer>
    </dict></dict></dict></plist>`);
  bootstrap();
  await until(async () => (await readFile(path.join(data, 'service/launchd-boot-check'), 'utf8')).trim(), 'the initial RunAtLoad boot check to execute');
  await until(async () => !pid(), 'disabled boot check to exit');
  await sleep(500);
  assert.equal(pid(), null, 'installing a job with boot preference off must not run inference');
  const first = await activate();
  assert.ok(first.pid > 1);
  // Late redundant Start must be drained instead of becoming a restart event.
  await activate();
  await stop();
  const second = await activate();
  assert.notEqual(second.pid, first.pid, 'Start must launch the same registered service again');
  await stop();
  bootout();
  await writeFile(path.join(data, 'service/run-at-boot'), '1\n', { mode: 0o600 });
  bootstrap();
  assert.ok((await until(() => request('ping'), 'enabled RunAtLoad boot check')).pid > 1);
  await stop();
  console.log('PASS: boot disabled, explicit Start, redundant Start drain, Stop, restart and enabled boot check through real launchd.');
} catch (error) {
  const errors = await readFile(path.join(temporary, 'err.log'), 'utf8').catch(() => '');
  console.error(errors);
  console.error(launchctl('print', job).stdout);
  throw error;
} finally {
  if (loaded) launchctl('bootout', job);
  await rm(temporary, { recursive: true, force: true });
}
