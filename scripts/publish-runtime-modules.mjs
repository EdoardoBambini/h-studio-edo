#!/usr/bin/env node
/** Stage component assets privately; a partial upload must never look usable. */
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {readFile, readdir, stat} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {runtimePolicyReleaseTag} from './runtime-policy.mjs';

export function verifyModuleAssets(release, expected, {tag, draft} = {}) {
  if (!release || release.tag_name !== tag || release.draft !== draft || release.prerelease !== false)
    throw Error('The runtime component release does not match its expected tag and publication state.');
  if (!Array.isArray(release.assets) || release.assets.length !== expected.length)
    throw Error('The runtime component release must contain both exact native archives.');
  for (const file of expected) {
    const matches = release.assets.filter(asset => asset.name === file.name);
    if (matches.length !== 1 || matches[0].size !== file.size || matches[0].digest !== `sha256:${file.sha256}`)
      throw Error(`The published runtime component differs from the checked archive: ${file.name}`);
  }
}

export async function publishRuntimeModules({tag, commit, expected, lookup, command, log = console.log}) {
  const previous = await lookup();
  if (previous && !previous.draft) {
    verifyModuleAssets(previous, expected, {tag, draft: false});
    log('The immutable runtime component release already matches both checked native archives.');
    return;
  }
  if (previous && (previous.tag_name !== tag || previous.prerelease))
    throw Error('Refusing to replace an unrelated component release.');
  if (!previous) await command(['release', 'create', tag, '--draft', '--target', commit,
    '--title', `Vulkan modules: ${tag}`, '--notes',
    'Audited ReBAR detection and Auto/On/Off allocation module. Exact engine and per-file integrity are verified before installation. These are runtime components, not an hStudio app update.', '--latest=false']);
  await command(['release', 'upload', tag, ...expected.map(file => file.path), '--clobber']);
  verifyModuleAssets(await lookup(), expected, {tag, draft: true});
  await command(['release', 'edit', tag, '--draft=false', '--prerelease=false', '--latest=false']);
  verifyModuleAssets(await lookup(), expected, {tag, draft: false});
  log('Both runtime components verified and published without changing the latest app release.');
}

export function lookupRuntimeRelease(command, tag) {
  let apiUrl;
  try {
    // GitHub's REST lookup by tag only finds published releases.
    apiUrl = command(['release', 'view', tag, '--json', 'apiUrl', '--jq', '.apiUrl']).trim();
  } catch (error) {
    if (/^release not found$/i.test(String(error.stderr).trim())) return null;
    throw error;
  }
  return JSON.parse(command(['api', apiUrl]));
}

async function main() {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const engine = JSON.parse(await readFile(path.join(root, 'runtime.lock.json'), 'utf8'));
  const repository = process.env.GH_REPO || process.env.GITHUB_REPOSITORY;
  const commit = process.env.RUNTIME_SOURCE_COMMIT;
  if (!/^[\w.-]+\/[\w.-]+$/.test(repository || '') || !/^[a-f0-9]{40}$/i.test(commit || '') || !/^b\d+$/.test(engine.tag))
    throw Error('The runtime publication requires an exact source commit, engine tag and repository.');
  const directory = path.join(root, 'artifacts/runtime-policy');
  const names = ['hstudio-vulkan-policy-linux-x64.tar.gz', 'hstudio-vulkan-policy-win32-x64.tar.gz'];
  const archives = (await readdir(directory)).filter(name => name.endsWith('.tar.gz'));
  if (archives.length !== names.length || !archives.every(name => names.includes(name)))
    throw Error('Expected exactly the checked Linux and Windows runtime archives.');
  const expected = await Promise.all(names.map(async name => {
    const file = path.join(directory, name), metadata = await stat(file);
    if (!metadata.isFile() || metadata.size <= 0 || metadata.size > 256 * 1024 ** 2) throw Error('Invalid runtime archive.');
    return {name, path: file, size: metadata.size, sha256: createHash('sha256').update(await readFile(file)).digest('hex')};
  }));
  const tag = runtimePolicyReleaseTag(engine);
  const command = args => execFileSync('gh', args, {cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1024 * 1024});
  const lookup = () => lookupRuntimeRelease(command, tag);
  await publishRuntimeModules({tag, commit, expected, lookup, command});
}
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => { console.error(error.message); process.exitCode = 1; });
}
