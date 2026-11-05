import assert from 'node:assert/strict';
import {execFileSync, spawnSync} from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

// Execute the actual workflow guard in a real repository, including an
// annotated tag, rather than duplicating its source-selection rules.
const workflow = fs.readFileSync(new URL('../../.github/workflows/release.yml', import.meta.url), 'utf8');
const step = workflow.split('name: Verify tag, commit and all package versions')[1]?.split('- name: Verify reusable installers')[0];
const program = step?.match(/node --input-type=module <<'JS'\n([\s\S]*?)\n\s*JS\n/)?.[1].replace(/^          /gm, '');
assert(program, 'The release source guard must remain executable before version validation.');

function repository(run) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'hstudio-release-source-'));
  const git = (...args) => execFileSync('git', args, {cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe']}).trim();
  const identified = (...args) => git('-c', 'user.name=Release test', '-c', 'user.email=release-test@example.invalid', ...args);
  try {
    git('init', '--quiet');
    identified('commit', '--quiet', '--allow-empty', '-m', 'Published source');
    const tagged = git('rev-parse', 'HEAD');
    identified('tag', '-a', 'v0.2.4', '-m', 'Published version');
    const tagObject = git('rev-parse', 'refs/tags/v0.2.4');
    assert.notEqual(tagObject, tagged);
    identified('commit', '--quiet', '--allow-empty', '-m', 'Fixed candidate');
    const candidate = git('rev-parse', 'HEAD');
    const guard = ({buildOnly = 'false', candidateRef = '', tag = 'v0.2.4'} = {}) => {
      const output = path.join(root, 'workflow-output');
      fs.writeFileSync(output, '');
      const result = spawnSync(process.execPath, ['--input-type=module'], {
        cwd: root, input: program, encoding: 'utf8',
        env: {...process.env, RELEASE_TAG: tag, BUILD_ONLY: buildOnly, CANDIDATE_REF: candidateRef, GITHUB_OUTPUT: output},
      });
      return {...result, output: fs.readFileSync(output, 'utf8')};
    };
    run({git, tagged, tagObject, candidate, guard});
    assert.equal(git('rev-parse', 'refs/tags/v0.2.4'), tagObject, 'The guard must never move the version tag.');
  } finally { fs.rmSync(root, {recursive: true, force: true}); }
}

test('normal mode requires the annotated version tag commit and emits its exact source', () => repository(({git, tagged, guard}) => {
  assert.notEqual(guard().status, 0);
  git('checkout', '--quiet', '--detach', tagged);
  const accepted = guard();
  assert.equal(accepted.status, 0, accepted.stderr);
  assert.equal(accepted.output, `commit=${tagged}\n`);
}));

test('build-only candidate accepts only its full exact commit while retaining the published tag', () => repository(({candidate, guard}) => {
  const accepted = guard({buildOnly: 'true', candidateRef: candidate});
  assert.equal(accepted.status, 0, accepted.stderr);
  assert.equal(accepted.output, `commit=${candidate}\n`);
  assert.equal(guard({buildOnly: 'true', candidateRef: candidate.toUpperCase()}).status, 0);
  assert.notEqual(guard({buildOnly: 'true'}).status, 0, 'Omitting a candidate must still enforce the tag.');
}));

test('candidate mode fails closed for publication, mismatched source, malformed refs or missing tags', () => repository(({tagged, candidate, guard}) => {
  assert.match(guard({candidateRef: candidate}).stderr, /requires build_only/);
  assert.match(guard({buildOnly: 'true', candidateRef: tagged}).stderr, /differs from candidate_ref/);
  for (const candidateRef of ['main', candidate.slice(0, 7), `${candidate}\n`, 'g'.repeat(40)])
    assert.match(guard({buildOnly: 'true', candidateRef}).stderr, /40-character commit SHA/);
  assert.notEqual(guard({buildOnly: 'true', candidateRef: candidate, tag: 'v0.2.5'}).status, 0);
  assert.match(guard({buildOnly: 'yes', candidateRef: candidate}).stderr, /Invalid build_only/);
}));

test('build-only skips release mutation while normal mode keeps the published-release guard', () => {
  assert.match(workflow, /if: always\(\) && !inputs\.build_only && needs\.preflight\.result == 'success'/);
  assert.match(workflow, /Refusing to overwrite a published release/);
  assert.match(step, /node scripts\/verify-release-version\.mjs/);
});
