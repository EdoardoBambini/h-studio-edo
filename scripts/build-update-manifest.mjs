import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const updateTargets = {
  'linux-x86_64-deb': /^linux-x64-.*\.deb$/,
  'linux-x86_64-appimage': /^linux-x64-.*\.AppImage$/,
  'windows-x86_64-nsis': /^windows-x64-.*-setup\.exe$/,
  'darwin-aarch64-app': /^macos-arm64-.*\.app\.tar\.gz$/,
};

export function buildUpdateManifest(release, signatures, version, publicBase) {
  if (release.tag_name !== `v${version}`) throw new Error('Release tag and update version differ.');
  const platforms = {};
  for (const [target, pattern] of Object.entries(updateTargets)) {
    const matches = release.assets.filter(asset => pattern.test(asset.name));
    if (matches.length !== 1) throw new Error(`Expected one signed artifact for ${target}, found ${matches.length}.`);
    const asset = matches[0];
    const signature = signatures[`${asset.name}.sig`]?.trim();
    if (!signature) throw new Error(`Missing signature for ${target}.`);
    const trusted = Buffer.from(signature, 'base64').toString('utf8').split('\n').find(line => line.startsWith('trusted comment: '));
    if (!trusted?.split('\t').includes(`version:${version}`)) throw new Error(`Signature for ${target} does not bind version ${version}.`);
    const url = new URL(publicBase ? `${publicBase.replace(/\/$/, '')}/${encodeURIComponent(asset.name)}` : asset.url);
    if (url.protocol !== 'https:' || url.username || url.password) throw new Error('Update artifacts must use HTTPS without embedded credentials.');
    platforms[target] = {url: url.toString(), signature};
  }
  return {version, notes: release.body || '', ...(release.published_at ? {pub_date: release.published_at} : {}), platforms};
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const {version} = JSON.parse(await fs.readFile('package.json', 'utf8'));
  const release = JSON.parse(await fs.readFile(process.argv[2] || 'release-state.json', 'utf8'));
  const files = await fs.readdir('release-assets');
  const signatures = Object.fromEntries(await Promise.all(files.filter(name => name.endsWith('.sig')).map(async name => [name, await fs.readFile(path.join('release-assets', name), 'utf8')])));
  const manifest = buildUpdateManifest(release, signatures, version, process.env.LLAMA_DECK_UPDATE_ASSET_BASE_URL);
  await fs.writeFile('release-assets/latest.json', JSON.stringify(manifest, null, 2) + '\n');
}
