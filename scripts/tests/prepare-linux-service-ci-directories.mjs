#!/usr/bin/env node
// GitHub-hosted images make /usr/share writable for tool installation:
// https://github.com/actions/runner-images/blob/main/images/ubuntu/scripts/build/configure-system.sh
// Other fixed ancestors may also be group-writable for
// tool installation. Restore the fixed service fixture ancestors, without
// weakening the production installer's ownership and permission checks.
import assert from 'node:assert/strict';
import {chmod, lstat} from 'node:fs/promises';
import {pathToFileURL} from 'node:url';

export const serviceDirectories = Object.freeze([
  '/', '/etc', '/etc/systemd', '/etc/systemd/system',
  '/etc/polkit-1', '/etc/polkit-1/rules.d',
  '/usr', '/usr/local', '/usr/local/libexec', '/usr/local/libexec/h-studio',
  '/usr/share', '/usr/share/polkit-1', '/usr/share/polkit-1/actions',
  '/run', '/run/h-studio',
]);

export function directoryChanges(entries) {
  const changes = [];
  for (const entry of entries) {
    assert.ok(serviceDirectories.includes(entry.path), 'Unexpected service fixture directory');
    if (!entry.exists) continue; // The installer creates missing leaves securely.
    assert.ok(!entry.isSymbolicLink && entry.isDirectory, `Unsafe CI service directory: ${entry.path}`);
    assert.equal(entry.uid, 0, `CI service directory is not root-owned: ${entry.path}`);
    const mode = entry.mode & 0o7777;
    const secureMode = mode & ~0o022;
    if (mode !== secureMode) changes.push({path: entry.path, before: mode, after: secureMode});
  }
  return changes;
}

async function main() {
  assert.equal(process.platform, 'linux', 'This fixture setup requires Linux');
  assert.ok(process.argv.includes('--ci') && process.env.GITHUB_ACTIONS === 'true'
    && process.env.RUNNER_ENVIRONMENT === 'github-hosted', 'This setup is restricted to an isolated GitHub-hosted runner');
  assert.equal(process.getuid(), 0, 'Run the hosted fixture setup through sudo');
  const entries = [];
  for (const directory of serviceDirectories) {
    try {
      const info = await lstat(directory);
      entries.push({path: directory, exists: true, uid: info.uid, mode: info.mode,
        isDirectory: info.isDirectory(), isSymbolicLink: info.isSymbolicLink()});
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
      entries.push({path: directory, exists: false});
    }
  }
  // Validate the complete inventory before changing any directory. No recursive
  // chmod/chown and no changes to contained files, owners, groups or other bits.
  for (const change of directoryChanges(entries)) {
    await chmod(change.path, change.after);
    console.log(`CI service directory ${change.path}: ${change.before.toString(8)} -> ${change.after.toString(8)}`);
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) await main();
