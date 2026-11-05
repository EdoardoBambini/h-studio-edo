import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';

const workflow = readFileSync(new URL('../../.github/workflows/desktop.yml', import.meta.url), 'utf8');
const runtime = workflow.split('\n  runtime:\n')[1]?.split('\n  package:\n')[0];
const packaging = workflow.split('\n  package:\n')[1];
const header = job => job.split('\n    steps:\n')[0];
const steps = job => job.split('\n    steps:\n')[1].split(/\n(?=      - )/).filter(step => /^      - /.test(step));

test('fresh inference uses all platforms and runtime reuse succeeds through one lightweight leg', () => {
  assert.ok(runtime && packaging);
  assert.doesNotMatch(header(runtime), /^    if:/m, 'The runtime job must not become a skipped dependency');
  assert.doesNotMatch(workflow, /^  runtime-ready:/m);
  const branches = header(runtime).match(/include: \$\{\{ fromJSON\(inputs\.runtime_run_id == '' && '([^']+)' \|\| '([^']+)'\) \}\}/);
  assert.ok(branches, 'Both runtime matrix branches must be explicit JSON');
  assert.deepEqual(JSON.parse(branches[1]), [
    {id: 'linux-x64', os: 'ubuntu-24.04', bundles: 'deb,appimage'},
    {id: 'windows-x64', os: 'windows-2022', bundles: 'nsis'},
    {id: 'macos-arm64', os: 'macos-15', bundles: 'app,dmg'},
  ]);
  assert.deepEqual(JSON.parse(branches[2]), [{id: 'reused-inputs', os: 'ubuntu-24.04'}]);
});

test('the reuse leg performs no checkout, downloads, caches, native setup or inference', () => {
  const runtimeSteps = steps(runtime);
  const acknowledgement = runtimeSteps.filter(step => /if: inputs\.runtime_run_id != ''/.test(step));
  assert.equal(acknowledgement.length, 1);
  assert.match(acknowledgement[0], /run: echo /);
  for (const step of runtimeSteps.filter(step => step !== acknowledgement[0])) {
    assert.match(step, /^        if: inputs\.runtime_run_id == ''(?:\s*&&[^\n]*)?$/m,
      `Fresh-only inference step needs a reuse guard: ${step.split('\n')[0]}`);
  }
  assert.match(runtime, /if: inputs\.runtime_run_id == '' && steps\.runtime-cache\.outputs\.cache-hit == 'true'/);
  assert.match(runtime, /if: inputs\.runtime_run_id == '' && steps\.runtime-cache\.outputs\.cache-hit != 'true'/);
  assert.match(runtime, /if: inputs\.runtime_run_id == '' && steps\.model-cache\.outputs\.cache-hit != 'true'/);
  assert.match(runtime, /if: inputs\.runtime_run_id == '' && always\(\) && !cancelled\(\)/);
  assert.match(runtime, /run: npm run test:runtime/);
  assert.match(runtime, /name: validated-runtime-\$\{\{ matrix\.id \}\}/);
});

test('packaging keeps default success and fail-fast semantics for both runtime paths', () => {
  assert.match(header(packaging), /^    needs: runtime$/m);
  assert.doesNotMatch(header(packaging), /^    if:/m, 'Do not override package cancellation with a status condition');
  assert.match(header(packaging), /fail-fast: true/);
  const artifactSteps = steps(packaging).filter(step => /uses: actions\/download-artifact@/.test(step));
  assert.equal(artifactSteps.length, 2);
  for (const step of artifactSteps) assert.match(step, /run-id: \$\{\{ inputs\.runtime_run_id \|\| github\.run_id \}\}/);
});

test('Linux host permissions are prepared before building, while the real service test remains unprivileged', () => {
  const packageSteps = steps(packaging);
  const nativeSetup = packageSteps.findIndex(step => /profile: release/.test(step));
  const preparation = packageSteps.findIndex(step => /name: Prepare native Linux service fixture/.test(step));
  const build = packageSteps.findIndex(step => /name: Build native installers/.test(step));
  assert.equal(preparation, nativeSetup + 1);
  assert.ok(preparation < build);
  assert.match(packageSteps[preparation], /if: runner\.os == 'Linux'/);
  assert.match(packageSteps[preparation], /run: sudo -n env GITHUB_ACTIONS=/);
  const fixture = packageSteps.find(step => /name: Verify native Linux system service/.test(step));
  assert.match(fixture, /run: node scripts\/tests\/test-linux-system-service\.mjs --ci /);
  assert.doesNotMatch(fixture, /sudo/);
});
