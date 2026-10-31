import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {verifyTailscaleRuntime} from './tailscale-runtime.mjs';
if (process.platform === 'darwin') {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  try {
    const lock = JSON.parse(await readFile(path.join(root, 'tailscale.runtime.lock.json'), 'utf8'));
    await verifyTailscaleRuntime(path.join(root, 'src-tauri/resources/tailscale'), lock);
    console.log(`Bundled Tailscale verified: ${lock.version}, darwin/${process.arch}`);
  } catch (error) {
    console.error(`${error.message}\nRun npm run tailscale:prepare before starting or building the app.`);
    process.exitCode = 1;
  }
}
