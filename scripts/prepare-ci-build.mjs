import fs from 'node:fs/promises';
import {prepareUpdaterConfiguration} from './prepare-updater.mjs';

// Frontend compilation and tests already passed in the source gate. Each native
// job downloads those exact assets instead of rebuilding them per platform.
for (const directory of ['dist', 'dist-chat']) {
  await fs.access(`${directory}/index.html`);
}
const config = process.env.RELEASE_BUILD === 'true' ? prepareUpdaterConfiguration(process.env) : {};
config.build = {beforeBuildCommand: 'npm run runtime:verify && npm run image-runtime:verify'};
await fs.mkdir('.runtime-build', {recursive:true});
await fs.writeFile('.runtime-build/ci-build-config.json', JSON.stringify(config, null, 2) + '\n');
