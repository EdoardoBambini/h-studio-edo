import assert from 'node:assert/strict';
import test from 'node:test';
import {verifyVersions} from '../verify-release-version.mjs';

const fixture = () => ({
  packageJson: {version:'0.2.0'},
  packageLock: {version:'0.2.0', packages:{'':{version:'0.2.0'}}},
  tauri: {version:'0.2.0'},
  cargoToml: '[package]\nname = "llama-deck"\nversion = "0.2.0"\n[dependencies]\n',
  cargoLock: 'version = 4\n[[package]]\nname = "llama-deck"\nversion = "0.2.0"\n',
});
test('all application manifests must agree, including both root lockfile entries', () => {
  assert.equal(verifyVersions(fixture(), 'v0.2.0'), '0.2.0');
  for (const edit of [
    value => { value.packageLock.version = '0.1.2'; },
    value => { value.packageLock.packages[''].version = '0.1.2'; },
    value => { value.tauri.version = '0.1.2'; },
    value => { value.cargoToml = value.cargoToml.replace('0.2.0','0.1.2'); },
    value => { value.cargoLock = value.cargoLock.replace('0.2.0','0.1.2'); },
  ]) {
    const value = fixture(); edit(value);
    assert.throws(() => verifyVersions(value, 'v0.2.0'), /differs/);
  }
  assert.throws(() => verifyVersions(fixture(), 'v0.3.0'), /tag/);
});
