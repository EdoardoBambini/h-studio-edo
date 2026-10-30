import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export function prepareUpdaterConfiguration(env) {
  const pubkey = env.LLAMA_DECK_UPDATER_PUBLIC_KEY?.trim();
  if (!pubkey) throw new Error('Set LLAMA_DECK_UPDATER_PUBLIC_KEY to the Tauri signer public key. Never put the private key in configuration.');
  const decoded = Buffer.from(pubkey, 'base64').toString('utf8');
  if (!/^untrusted comment: .*public key[^\n]*\nRW[A-Za-z0-9+/]{54}\s*$/.test(decoded)) throw new Error('LLAMA_DECK_UPDATER_PUBLIC_KEY must contain the complete base64-encoded Tauri public key.');
  const repository = env.LLAMA_DECK_UPDATE_REPOSITORY || env.GITHUB_REPOSITORY || 'hammon5tl/llama-deck';
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repository) || repository.split('/').some(part => part === '.' || part === '..')) throw new Error('Invalid GitHub update repository.');
  const endpoint = env.LLAMA_DECK_UPDATE_MANIFEST_URL?.trim();
  if (endpoint) {
    const url = new URL(endpoint);
    if (url.protocol !== 'https:' || url.username || url.password) throw new Error('Update manifests must use HTTPS without embedded credentials.');
    if (!env.LLAMA_DECK_UPDATE_ASSET_BASE_URL) throw new Error('A public manifest needs LLAMA_DECK_UPDATE_ASSET_BASE_URL pointing to publicly readable signed artifacts.');
  }
  return {
    bundle: { createUpdaterArtifacts: true },
    plugins: {
      updater: { pubkey, endpoints: endpoint ? [endpoint] : [], requireSignedVersion: true, allowDowngrades: false, windows: { installMode: 'passive' } },
      ...(endpoint ? {} : { appUpdates: {repository} }),
    },
  };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const config = prepareUpdaterConfiguration(process.env);
  await fs.mkdir('.runtime-build', {recursive: true});
  await fs.writeFile('.runtime-build/updater-config.json', JSON.stringify(config, null, 2) + '\n');
  process.stdout.write('Release updater configuration prepared. Only the public verification key is embedded.\n');
}
