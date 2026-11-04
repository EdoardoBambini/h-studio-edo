#!/usr/bin/env node
/** Check private release access before allocating native packaging jobs. */
import path from 'node:path';
import {fileURLToPath} from 'node:url';

const validRepository = value => /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(value)
  && value.split('/').every(part => part !== '.' && part !== '..');

async function githubJson(repository, suffix, token, fetcher) {
  let response;
  try {
    response = await fetcher(`https://api.github.com/repos/${repository}${suffix}`, {
      redirect: 'error', signal: AbortSignal.timeout(20000),
      headers: {
        Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28',
        'User-Agent': 'hStudio-release-preflight', Authorization: `Bearer ${token}`,
      },
    });
  } catch {
    throw Error('Cannot reach GitHub to verify app update access. Retry the release preflight.');
  }
  if (!response.ok) {
    await response.body?.cancel();
    return {status: response.status};
  }
  let size = 0;
  const chunks = [];
  if (Number(response.headers.get('content-length')) > 256 * 1024) {
    await response.body?.cancel();
    throw Error('GitHub update access response exceeds its size limit.');
  }
  try {
    for await (const chunk of response.body || []) {
      size += chunk.length;
      if (size > 256 * 1024) throw Error('Oversized response');
      chunks.push(chunk);
    }
    return {status: response.status, value: JSON.parse(Buffer.concat(chunks).toString('utf8'))};
  } catch {
    throw Error('Cannot read the bounded GitHub update access response.');
  }
}

export async function checkUpdateAccess(env, {fetcher = fetch} = {}) {
  // This path uses its own public distribution server, so repository visibility
  // and the optional GitHub credential have no bearing on installed app updates.
  if (env.H_STUDIO_UPDATE_MANIFEST_URL?.trim()) return 'Public update feed configured; no repository token is required.';
  const repository = (env.H_STUDIO_UPDATE_REPOSITORY || env.GITHUB_REPOSITORY || '').trim();
  if (!validRepository(repository)) throw Error('Set a valid owner/repository for app updates.');
  const workflowToken = env.GH_TOKEN?.trim();
  if (!workflowToken) throw Error('The workflow token is missing; app update repository visibility could not be checked.');
  const token = env.H_STUDIO_UPDATE_TOKEN?.trim();
  let metadata = await githubJson(repository, '', workflowToken, fetcher);
  // The selected update repository may differ from the build repository, so
  // its workflow token may not be authorized there. Retry only that same,
  // explicitly configured GitHub repository with the app's scoped credential.
  if ([401,403,404].includes(metadata.status) && token) metadata = await githubJson(repository, '', token, fetcher);
  if (metadata.status !== 200 || typeof metadata.value?.private !== 'boolean'
    || metadata.value.full_name?.toLowerCase() !== repository.toLowerCase()) {
    throw Error(`Cannot verify the visibility of the app update repository ${repository}. Check its configuration and workflow access.`);
  }
  if (!metadata.value.private) return 'Public update repository verified; no embedded token is required.';
  if (!token) throw Error(`Private app updates require H_STUDIO_UPDATE_TOKEN. Configure a valid token for ${repository} with Contents: read before building release installers.`);
  const releases = await githubJson(repository, '/releases?per_page=1', token, fetcher);
  if (releases.status !== 200 || !Array.isArray(releases.value)) {
    throw Error(`H_STUDIO_UPDATE_TOKEN cannot read releases from ${repository} (HTTP ${releases.status}). Check its expiry, selected repository and Contents: read permission.`);
  }
  return 'Private app update release access verified.';
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { console.log(await checkUpdateAccess(process.env)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
