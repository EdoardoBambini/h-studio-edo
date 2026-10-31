import fs from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

export function verifyVersions({packageJson, packageLock, tauri, cargoToml, cargoLock}, tag) {
  const version = packageJson.version;
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) throw new Error('Invalid application version.');
  const manifestVersion = cargoToml.match(/^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"/m)?.[1];
  const lockedVersion = cargoLock.match(/\[\[package\]\]\s+name\s*=\s*"llama-deck"\s+version\s*=\s*"([^"]+)"/)?.[1];
  for (const [name, actual] of Object.entries({
    'package-lock.json': packageLock.version,
    'package-lock.json root package': packageLock.packages?.['']?.version,
    'tauri.conf.json': tauri.version,
    'Cargo.toml': manifestVersion,
    'Cargo.lock': lockedVersion,
  })) {
    if (actual !== version) throw new Error(`${name} version ${actual ?? '(missing)'} differs from package.json ${version}.`);
  }
  if (tag && tag !== `v${version}`) throw new Error(`Release tag ${tag} differs from v${version}.`);
  return version;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const readJson = file => JSON.parse(fs.readFileSync(file, 'utf8'));
  const version = verifyVersions({
    packageJson: readJson('package.json'),
    packageLock: readJson('package-lock.json'),
    tauri: readJson('src-tauri/tauri.conf.json'),
    cargoToml: fs.readFileSync('src-tauri/Cargo.toml', 'utf8'),
    cargoLock: fs.readFileSync('src-tauri/Cargo.lock', 'utf8'),
  }, process.env.RELEASE_TAG);
  console.log(`Application versions agree: ${version}`);
}
