// Native, opt-in launchd smoke test. Run after `cargo build --bin h-studio`:
// node scripts/tests/test-macos-launchd.mjs --app-bundle src-tauri/target/release/bundle/macos/hStudio.app
// Uses a temporary per-user job, isolated settings and no downloaded models.
// It never requests administrator authorization or installs a system daemon.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmod, copyFile, cp, mkdtemp, mkdir, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'darwin') {
  console.log('SKIP: native launchd smoke test requires macOS.');
  process.exit(0);
}
const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const temporary = await mkdtemp('/tmp/ld-launchd-');
const executable = path.join(temporary, 'h-studio');
const appArgument = process.argv.indexOf('--app-bundle');
const appBundle = appArgument >= 0 ? process.argv[appArgument + 1] : process.env.HSTUDIO_TEST_APP_BUNDLE;
if (appArgument >= 0) assert.ok(appBundle && !appBundle.startsWith('--'), '--app-bundle requires the built .app path');
const resources = path.join(temporary, 'resources');
const data = path.join(temporary, 'data');
const activation = path.join(temporary, 'a.sock');
const socket = path.join(data, 'service/control.sock');
const label = `io.hstudio.qa.${process.pid}`;
// Use the same failure-only policy with a shorter throttle in this isolated
// fixture; production uses 10 seconds to bound repeated crash recovery.
const throttleSeconds = 2;
const restartWindowMs = throttleSeconds * 1000 + 500;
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
    client.setTimeout(['start_runner', 'stop_runner', 'shutdown_owner'].includes(method) ? 120000 : 1000, () => client.destroy(Error('IPC timed out')));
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
async function stopInference() {
  const owner = await request('ping');
  await request('stop_runner');
  assert.equal((await request('get_runner_status')).active, false, 'Stop disables inference');
  await sleep(restartWindowMs);
  assert.equal((await request('ping')).pid, owner.pid, 'Stop retains the same chat/control owner');
  assert.equal(pid(), owner.pid, 'Inference Stop must not replace the registered owner');
  return owner;
}
async function stop() {
  await stopInference();
  await request('shutdown_owner');
  await until(async () => !pid(), 'launchd to reap the explicitly stopped owner');
  await sleep(restartWindowMs);
  assert.equal(pid(), null, 'Successful owner shutdown must not restart after the KeepAlive throttle or queued activation');
}
try {
  // Desktop/Documents source checkouts are protected by macOS TCC. A temporary
  // executable avoids asking a background test job for personal-folder access.
  if (appBundle) {
    const original = path.resolve(appBundle);
    const copied = path.join(temporary, 'hStudio.app');
    for (const app of [original]) {
      const checked = spawnSync('/usr/bin/codesign', ['--verify', '--deep', '--strict', app], { encoding: 'utf8', timeout: 60000 });
      assert.equal(checked.status, 0, checked.stderr || checked.error?.message);
    }
    await cp(original, copied, { recursive: true, dereference: false, verbatimSymlinks: true });
    await symlink('hStudio.app/Contents/MacOS/h-studio', executable);
    await symlink('hStudio.app/Contents/Resources', resources);
    for (const app of [copied, executable]) {
      const checked = spawnSync('/usr/bin/codesign', ['--verify', '--deep', '--strict', app], { encoding: 'utf8', timeout: 60000 });
      assert.equal(checked.status, 0, checked.stderr || checked.error?.message);
    }
  } else {
    await copyFile(path.join(repository, `src-tauri/target/${process.argv.includes('--release') ? 'release' : 'debug'}/h-studio`), executable);
    await chmod(executable, 0o700);
    await mkdir(resources);
  }
  await mkdir(path.join(data, 'service'), { recursive: true, mode: 0o700 });
  await writeFile(path.join(data, 'settings.json'), JSON.stringify({
    apiPort: 19082, modelDirectories: [], downloadDirectory: path.join(data, 'models'),
    modelProfiles: [], runnerBeforeLogin: false,
    runnerAutostart: false, appAutostart: false,
  }));
  const values = [executable, '--headless', '--launchd-managed', '--data-dir', data, '--resources', resources];
  await writeFile(plist, `<?xml version="1.0"?><plist version="1.0"><dict>
    <key>Label</key><string>${label}</string>
    <key>ProgramArguments</key><array>${values.map(value => `<string>${xml(value)}</string>`).join('')}</array>
    <key>EnvironmentVariables</key><dict><key>HOME</key><string>${xml(data)}</string></dict>
    <key>RunAtLoad</key><true/><key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
    <key>ThrottleInterval</key><integer>${throttleSeconds}</integer>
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
  await sleep(restartWindowMs);
  assert.equal(pid(), null, 'installing a job with boot preference off must not run inference after the restart throttle');
  const first = await activate();
  assert.ok(first.pid > 1);
  // Late redundant Start must be drained instead of becoming a restart event.
  await activate();
  await stop();
  const second = await activate();
  assert.notEqual(second.pid, first.pid, 'Start must launch the same registered service again');
  await stop();
  bootout();
  const bootSettings = JSON.parse(await readFile(path.join(data, 'settings.json'), 'utf8'));
  bootSettings.runnerBeforeLogin = true;
  await writeFile(path.join(data, 'settings.json'), JSON.stringify(bootSettings));
  await writeFile(path.join(data, 'service/run-at-boot'), '1\n', { mode: 0o600 });
  bootstrap();
  const boot = await until(() => request('ping'), 'enabled RunAtLoad boot check');
  assert.ok(boot.pid > 1);
  // Simulate a whole-owner crash. Poll only launchd/the live control socket:
  // never connect the activation socket, which would hide missing recovery.
  process.kill(boot.pid, 'SIGKILL');
  const recovered = await until(async () => {
    const replacement = pid();
    if (!replacement || replacement === boot.pid) return null;
    const running = await request('ping');
    return running.pid === replacement ? running : null;
  }, 'failed owner to restart without desktop or socket activation');
  assert.notEqual(recovered.pid, boot.pid, 'A failed owner must be replaced automatically');
  const stoppedBootOwner = await stopInference();
  assert.equal(stoppedBootOwner.pid, recovered.pid, 'Before-login Stop retains the recovered chat/control owner');
  await request('shutdown_owner');
  await until(async () => !pid(), 'explicit shutdown to release the boot owner');
  await sleep(restartWindowMs);
  assert.equal(pid(), null, 'Successful explicit shutdown must stay stopped even with the boot marker enabled');
  console.log('PASS: boot disabled, explicit activation, inference Stop retains its owner, explicit owner shutdown stays stopped, whole-owner crash recovery without desktop activation, and boot inference Stop through real launchd.');
} catch (error) {
  const errors = await readFile(path.join(temporary, 'err.log'), 'utf8').catch(() => '');
  console.error(errors);
  console.error(launchctl('print', job).stdout);
  throw error;
} finally {
  if (loaded) launchctl('bootout', job);
  await rm(temporary, { recursive: true, force: true });
}
