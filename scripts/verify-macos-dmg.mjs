#!/usr/bin/env node
/** Verify the actual Finder installation window, not just its build options. */
import assert from 'node:assert/strict';
import {execFile, execFileSync, spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';

const run = promisify(execFile);
function diskImage(args) {
  return new Promise((resolve, reject) => {
    const child = spawn('hdiutil', args, {stdio: ['ignore', 'ignore', 'pipe']});
    let stderr = '';
    child.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-16_384); });
    const timer = setTimeout(() => child.kill('SIGTERM'), 60_000);
    child.once('error', error => { clearTimeout(timer); reject(error); });
    // DiskImages helpers can inherit the pipe and keep it open after hdiutil
    // exits. The command exit, rather than that inherited pipe, marks completion.
    child.once('exit', (code, signal) => {
      clearTimeout(timer);
      child.stderr.destroy();
      if (code === 0) resolve();
      else reject(new Error(`hdiutil ${args[0]} failed (${signal || code}): ${stderr.trim()}`));
    });
  });
}
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const main = JSON.parse(await fs.readFile(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
const mac = JSON.parse(await fs.readFile(path.join(root, 'src-tauri/tauri.macos.conf.json'), 'utf8'));
const layout = mac.bundle.macOS.dmg;
if (process.platform !== 'darwin') throw new Error('DMG validation requires macOS and Finder.');

let image = process.argv[2];
if (!image) {
  const directory = path.join(root, 'src-tauri/target/release/bundle/dmg');
  const images = (await fs.readdir(directory)).filter(name => name.endsWith('.dmg'));
  assert.equal(images.length, 1, 'Expected exactly one packaged DMG.');
  image = path.join(directory, images[0]);
}
const mount = await fs.mkdtemp(path.join(os.tmpdir(), 'hstudio-dmg-check-'));
let attached = false;
try {
  await diskImage(['attach', '-readonly', '-nobrowse', '-mountpoint', mount, path.resolve(image)]);
  attached = true;
  const appName = `${main.productName}.app`;
  const visible = (await fs.readdir(mount)).filter(name => !name.startsWith('.')).sort();
  assert.deepEqual(visible, ['Applications', appName].sort(), 'The installer should contain only the app and Applications shortcut.');
  assert.equal(await fs.readlink(path.join(mount, 'Applications')), '/Applications');
  const metadata = await fs.readFile(path.join(mount, '.DS_Store'));
  assert.ok(metadata.length > 0, 'Finder layout metadata is missing.');
  const expectedBackground = await fs.readFile(path.resolve(root, 'src-tauri', layout.background));
  const actualBackground = await fs.readFile(path.join(mount, '.background', path.basename(layout.background)));
  const hash = data => createHash('sha256').update(data).digest('hex');
  assert.equal(hash(actualBackground), hash(expectedBackground), 'The packaged background differs from the current source asset.');

  // The current Finder can report a missing background picture through its
  // AppleScript getter even while rendering it. Read only the bounded icon-view
  // plist, using macOS's own plist decoder, instead of inventing a .DS_Store parser.
  const record = metadata.indexOf(Buffer.from('icvpblob'));
  assert.ok(record >= 0, 'Finder icon-view options are missing.');
  const length = metadata.readUInt32BE(record + 8);
  const start = record + 12;
  assert.ok(length > 0 && length <= 1024 * 1024 && start + length <= metadata.length, 'Invalid icon-view options.');
  const options = execFileSync('plutil', ['-convert', 'xml1', '-o', '-', '--', '-'], {
    input: metadata.subarray(start, start + length), encoding: 'utf8', maxBuffer: 2 * 1024 * 1024, timeout: 5_000,
  });
  assert.match(options, /<key>backgroundType<\/key>\s*<integer>2<\/integer>/, 'Finder must use the custom background image.');
  const backgroundAlias = options.match(/<key>backgroundImageAlias<\/key>\s*<data>([\s\S]*?)<\/data>/)?.[1];
  assert.ok(backgroundAlias && Buffer.from(backgroundAlias, 'base64').includes(Buffer.from(path.basename(layout.background))), 'Finder background alias points to a different image.');

  // Finder interprets its own .DS_Store, including aliases to the background.
  // Merely checking that the metadata file exists misses CI's unstyled fallback.
  const script = `on run argv
    set installationFolder to POSIX file (item 1 of argv) as alias
    tell application "Finder"
      open installationFolder
      set installationWindow to container window of installationFolder
      if current view of installationWindow is not icon view then error "The installer must open in icon view."
      set options to icon view options of installationWindow
      set windowBounds to bounds of installationWindow
      set appLocation to position of item (item 2 of argv) of installationFolder
      set folderLocation to position of item "Applications" of installationFolder
      return (icon size of options as text) & linefeed & ((item 3 of windowBounds) - (item 1 of windowBounds)) & linefeed & ((item 4 of windowBounds) - (item 2 of windowBounds)) & linefeed & (item 1 of appLocation) & linefeed & (item 2 of appLocation) & linefeed & (item 1 of folderLocation) & linefeed & (item 2 of folderLocation)
    end tell
  end run`;
  const {stdout} = await run('osascript', ['-e', script, mount, appName], {timeout: 60_000});
  const [iconSize, width, height, appX, appY, folderX, folderY] = stdout.trim().split(/\r?\n/);
  assert.equal(Number(iconSize), 128, 'The app and Applications icons must use the native large size.');
  assert.deepEqual([Number(width), Number(height)], [layout.windowSize.width, layout.windowSize.height]);
  assert.deepEqual([Number(appX), Number(appY)], [layout.appPosition.x, layout.appPosition.y]);
  assert.deepEqual([Number(folderX), Number(folderY)], [layout.applicationFolderPosition.x, layout.applicationFolderPosition.y]);
  console.log(`DMG verified: ${width}×${height}, ${iconSize}px icons, custom background and Applications shortcut.`);
} finally {
  if (attached) await diskImage(['detach', mount]);
  await fs.rm(mount, {recursive: true, force: true});
}
