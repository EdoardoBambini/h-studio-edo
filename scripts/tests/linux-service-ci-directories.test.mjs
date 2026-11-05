import assert from 'node:assert/strict';
import test from 'node:test';
import {directoryChanges} from './prepare-linux-service-ci-directories.mjs';

const directory = (path, mode, uid = 0) => ({path, exists: true, mode, uid,
  isDirectory: true, isSymbolicLink: false});

test('only group/other write bits are removed from fixed hosted fixture ancestors', () => {
  assert.deepEqual(directoryChanges([
    directory('/usr/share', 0o775), directory('/usr/local', 0o2777),
    directory('/etc/polkit-1/rules.d', 0o750), directory('/', 0o755),
    {path: '/usr/local/libexec/h-studio', exists: false},
  ]), [
    {path: '/usr/share', before: 0o775, after: 0o755},
    {path: '/usr/local', before: 0o2777, after: 0o2755},
  ]);
});

test('foreign ownership and links are rejected instead of repaired', () => {
  assert.throws(() => directoryChanges([directory('/usr/share', 0o775, 1000)]), /not root-owned/);
  assert.throws(() => directoryChanges([{...directory('/usr/share', 0o775), isSymbolicLink: true}]), /Unsafe/);
  assert.throws(() => directoryChanges([{...directory('/usr/share', 0o775), isDirectory: false}]), /Unsafe/);
});

test('unexpected paths cannot enter the CI permission repair', () => {
  assert.throws(() => directoryChanges([directory('/home/runner', 0o777)]), /Unexpected/);
});

test('all entries are validated before a repair plan can be returned', () => {
  assert.throws(() => directoryChanges([
    directory('/usr/share', 0o775), directory('/etc/systemd', 0o755, 1000),
  ]), /not root-owned/);
});
