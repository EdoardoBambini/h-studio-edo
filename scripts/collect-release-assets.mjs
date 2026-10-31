import fs from 'node:fs/promises';
import { createReadStream } from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { spawnSync } from 'node:child_process';

const platform = process.env.PLATFORM_ID;
if (!['linux-x64', 'windows-x64', 'macos-arm64'].includes(platform)) throw new Error('Unknown release platform.');
if (!process.env.TAURI_SIGNING_PRIVATE_KEY) throw new Error('Release updates require the protected TAURI_SIGNING_PRIVATE_KEY secret.');
const {version} = JSON.parse(await fs.readFile('package.json', 'utf8'));
const directory = 'release-assets';
await fs.mkdir(directory, {recursive: true});
const sums = [];
const required = {
  'linux-x64': ['.deb', '.AppImage'],
  'windows-x64': ['.exe'],
  'macos-arm64': ['.dmg', '.app.tar.gz'],
}[platform];
const found = new Set();
async function visit(root) {
  for (const entry of await fs.readdir(root, {withFileTypes: true})) {
    const file = path.join(root, entry.name);
    if (entry.isDirectory() && !entry.name.endsWith('.app')) await visit(file);
    if (!entry.isFile() || !(/\.(deb|AppImage|dmg|exe|msi)$/.test(entry.name) || entry.name.endsWith('.app.tar.gz'))) continue;
    for (const extension of required) {
      if (entry.name.endsWith(extension)) found.add(extension);
    }
    const name = `${platform}-${entry.name}`;
    await fs.copyFile(file, path.join(directory, name));
    if (!entry.name.endsWith('.dmg')) {
      // Explicit signing covers .deb as well and binds the version in the trusted comment.
      const signed = spawnSync(process.execPath, ['node_modules/@tauri-apps/cli/tauri.js', 'signer', 'sign', '--app-version', version, file], {stdio: 'inherit'});
      if (signed.status !== 0) throw new Error(`Signing failed for ${entry.name}.`);
      await fs.copyFile(`${file}.sig`, path.join(directory, `${name}.sig`));
    }
    const hash = crypto.createHash('sha256');
    for await (const chunk of createReadStream(file)) hash.update(chunk);
    sums.push(`${hash.digest('hex')}  ${name}`);
  }
}
await visit('src-tauri/target/release/bundle');
const missing = required.filter(extension => !found.has(extension));
if (missing.length) throw new Error(`Missing release package(s) for ${platform}: ${missing.join(', ')}`);
await fs.writeFile(path.join(directory, `SHA256SUMS-${platform}.txt`), sums.join('\n') + '\n');
