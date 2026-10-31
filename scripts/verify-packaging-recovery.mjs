import fs from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

export function verifyPackagingRecovery(run, jobs, repository, sha) {
  if (run.repository?.full_name !== repository || run.head_sha !== sha || run.path !== '.github/workflows/release.yml' || run.status !== 'completed')
    throw Error('Recovery requires a completed release run for this exact source and repository.');
  const required = ['Release version and signing preflight', 'validate / Source checks and frontend', 'desktop / Package macos-arm64'];
  for (const platform of ['linux-x64', 'windows-x64', 'macos-arm64'])
    required.push(`validate / Native tests ${platform}`, `desktop / Inference tests ${platform}`);
  for (const name of required) {
    const matches = jobs.filter(job => job.name === name);
    if (matches.length !== 1 || matches[0].conclusion !== 'success') throw Error(`Cannot reuse unverified artifacts: ${name}`);
  }
  for (const job of jobs)
    if (job.conclusion === 'failure' && !['desktop / Package linux-x64', 'desktop / Package windows-x64'].includes(job.name))
      throw Error(`Recovery cannot bypass a failed check: ${job.name}`);
  return sha;
}
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const read = file => JSON.parse(fs.readFileSync(file, 'utf8'));
  verifyPackagingRecovery(read('previous-run.json'), read('previous-jobs.json').jobs, process.env.GH_REPO, process.env.EXPECTED_SHA);
  console.log('Source, all native/inference checks and the existing macOS installer match the release tag.');
}
