import assert from 'node:assert/strict';
import test from 'node:test';
import {prepareUpdaterConfiguration} from '../prepare-updater.mjs';
import {buildUpdateManifest} from '../build-update-manifest.mjs';

const key = Buffer.from(`untrusted comment: minisign public key: test\nRW${'A'.repeat(54)}\n`).toString('base64');
test('release configuration includes only a public key and repository, never credentials', () => {
  const config = prepareUpdaterConfiguration({H_STUDIO_UPDATER_PUBLIC_KEY: key, GITHUB_REPOSITORY: 'owner/private', GITHUB_TOKEN: 'never-bundle-this', H_STUDIO_UPDATE_TOKEN: 'native-only-token'});
  assert.equal(config.plugins.appUpdates.repository, 'owner/private');
  assert.equal(config.plugins.updater.requireSignedVersion, true);
  assert.equal(JSON.stringify(config).includes('never-bundle-this'), false);
  assert.equal(JSON.stringify(config).includes('native-only-token'), false);
  assert.deepEqual(config.plugins.updater.endpoints, []);
});
test('missing keys, insecure feeds and private credential URLs are rejected', () => {
  assert.throws(() => prepareUpdaterConfiguration({}));
  for (const url of ['http://example.com/latest.json', 'https://user:secret@example.com/latest.json']) {
    assert.throws(() => prepareUpdaterConfiguration({H_STUDIO_UPDATER_PUBLIC_KEY:key, H_STUDIO_UPDATE_MANIFEST_URL:url}));
  }
});
const names = ['linux-x64-Llama_0.2.0_amd64.deb', 'linux-x64-Llama_0.2.0_amd64.AppImage', 'windows-x64-Llama_0.2.0_x64-setup.exe', 'macos-arm64-Llama.app.tar.gz'];
const assets = names.map((name, id) => ({name, url:`https://api.github.com/repos/owner/repo/releases/assets/${id+1}`}));
const signature = Buffer.from('untrusted comment: test\nsignature\ntrusted comment: timestamp:1\tfile:app\tversion:0.2.0\nsignature').toString('base64');
const signatures = Object.fromEntries(names.map(name => [`${name}.sig`, signature]));
test('manifests cover correct native package variants, including Debian', () => {
  const manifest = buildUpdateManifest({tag_name:'v0.2.0', assets}, signatures, '0.2.0');
  assert.equal(Object.keys(manifest.platforms).length, 4);
  assert.equal(manifest.platforms['linux-x86_64-deb'].url, assets[0].url);
  assert.equal(manifest.platforms['darwin-aarch64-app'].signature, signature);
});
test('a release cannot silently omit a platform or mix signed versions', () => {
  assert.throws(() => buildUpdateManifest({tag_name:'v0.2.0', assets:assets.slice(1)}, signatures, '0.2.0'));
  assert.throws(() => buildUpdateManifest({tag_name:'v0.2.1', assets}, signatures, '0.2.1'));
});
test('a public feed points to public artifact copies, without a repository token', () => {
  const manifest = buildUpdateManifest({tag_name:'v0.2.0', assets}, signatures, '0.2.0', 'https://cdn.example.com/v0.2.0/');
  assert.equal(manifest.platforms['linux-x86_64-deb'].url, `https://cdn.example.com/v0.2.0/${names[0]}`);
});
