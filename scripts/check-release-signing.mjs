import fs from 'node:fs/promises';
import {spawnSync} from 'node:child_process';
import {prepareUpdaterConfiguration} from './prepare-updater.mjs';

// Validate the actual protected key/password before allocating native build jobs.
// The private key stays in the inherited environment and is never printed.
if (!process.env.TAURI_SIGNING_PRIVATE_KEY) throw new Error('Missing protected update signing key.');
const config = prepareUpdaterConfiguration(process.env);
const {version} = JSON.parse(await fs.readFile('package.json', 'utf8'));
await fs.mkdir('.runtime-build', {recursive:true});
const file = '.runtime-build/signing-preflight.txt';
await fs.writeFile(file, `Llama Deck ${version} signing preflight\n`);
const result = spawnSync(process.execPath, ['node_modules/@tauri-apps/cli/tauri.js', 'signer', 'sign', '--app-version', version, file], {stdio:'inherit'});
if (result.error) throw result.error;
if (result.status !== 0) throw new Error('Update signing preflight failed. Check the protected private key and password.');
const publicLines = Buffer.from(config.plugins.updater.pubkey, 'base64').toString('utf8').trim().split('\n');
const signatureLines = Buffer.from((await fs.readFile(`${file}.sig`, 'utf8')).trim(), 'base64').toString('utf8').trim().split('\n');
const publicBytes = Buffer.from(publicLines[1] || '', 'base64');
const signatureBytes = Buffer.from(signatureLines[1] || '', 'base64');
if (publicBytes.length !== 42 || signatureBytes.length !== 74 || !publicBytes.subarray(2,10).equals(signatureBytes.subarray(2,10))) {
  throw new Error('Update signature key ID differs from the configured public verification key.');
}
console.log('Protected update key signs successfully and matches the configured public key ID.');
