#!/usr/bin/env node
/** Render the shared SVG with platform/size-specific optical margins. */
import { spawn } from 'node:child_process';
import { copyFile, mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const cli = path.join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
const icons = path.join(root, 'src-tauri', 'icons');
const mark = await readFile(path.join(root, 'assets', 'mark.svg'), 'utf8');
const markMatch = mark.match(/<svg\b[^>]*viewBox="([^"]+)"[^>]*>([\s\S]*)<\/svg>\s*$/);
const viewBox = markMatch?.[1].trim().split(/[\s,]+/).map(Number);
if (!viewBox || viewBox.length !== 4 || !viewBox.every(Number.isFinite) || viewBox[2] <= 0 || viewBox[3] <= 0) throw Error('The logo must have a valid viewBox.');
const theme = await readFile(path.join(root, 'src', 'theme.css'), 'utf8');
const accent = theme.match(/--accent:\s*(#[\da-f]{6})\s*;/i)?.[1];
if (!accent) throw Error('The interface accent must be an explicit hex colour.');
// Keep the same orange foreground in the native icon and interface artwork.
let foregrounds = 0;
const iconMark = markMatch[2].replace(/<polygon\b[^>]*\bid="h"[^>]*\/?\s*>/g, polygon => {
  foregrounds++;
  return polygon
    .replace(/\s+(?:fill|stroke(?:-[\w-]+)?)="[^"]*"/g, '')
    .replace(/\s*\/?>$/, ` fill="${accent}"/>`);
});
if (foregrounds !== 1) throw Error('The shared vector must contain one foreground h polygon.');
// Adapt only the gray back layer to light surfaces, preserving the orange h.
// Generate this variant from the shared vector so its geometry cannot drift.
let backLayers = 0;
const lightMark = mark.replace(/(<linearGradient\b[^>]*\bid="glass-back"[^>]*>)([\s\S]*?)(<\/linearGradient>)/g, (_gradient, open, stops, close) => {
  backLayers++;
  const darkStops = stops.replace(/stop-color="(#[\da-f]{6})"/gi, (_stop, hex) => {
    const channels = hex.slice(1).match(/../g)
      .map(channel => Math.round(parseInt(channel, 16) * .22).toString(16).padStart(2, '0'));
    return `stop-color="#${channels.join('')}"`;
  });
  return open + darkStops + close;
});
if (backLayers !== 1) throw Error('The shared vector must contain one gray back-layer gradient.');
await writeFile(path.join(root, 'assets', 'mark-light.svg'), lightMark);
const scale = 320 / Math.max(viewBox[2], viewBox[3]);
const x = (512 - viewBox[2] * scale) / 2 - viewBox[0] * scale;
const y = (512 - viewBox[3] * scale) / 2 - viewBox[1] * scale;
const source = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><defs><linearGradient id="icon-surface" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#38393b"/><stop offset="0.42" stop-color="#252628"/><stop offset="1" stop-color="#151617"/></linearGradient><radialGradient id="icon-light" cx="0.12" cy="0" r="1"><stop offset="0" stop-color="#fff" stop-opacity="0.1"/><stop offset="0.8" stop-color="#fff" stop-opacity="0"/></radialGradient><linearGradient id="icon-edge" x1="0" y1="0" x2="0.7" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="0.22"/><stop offset="0.5" stop-color="#fff" stop-opacity="0.04"/><stop offset="1" stop-color="#fff" stop-opacity="0.07"/></linearGradient></defs><rect width="512" height="512" rx="112" fill="url(#icon-surface)"/><rect width="512" height="512" rx="112" fill="url(#icon-light)"/><rect x="0.75" y="0.75" width="510.5" height="510.5" rx="111.25" fill="none" stroke="url(#icon-edge)" stroke-width="1.5"/><g transform="translate(${x} ${y}) scale(${scale})">${iconMark}</g></svg>\n`;
await writeFile(path.join(root, 'assets', 'icon.svg'), source);
const match = source.match(/<svg\b[^>]*viewBox="0 0 512 512"[^>]*>([\s\S]*)<\/svg>\s*$/);
if (!match) throw Error('The icon source must have a square 512-unit viewBox.');
const temp = await mkdtemp(path.join(tmpdir(), 'h-studio-icons-'));
async function render(name, scale, sizes = []) {
  const input = path.join(temp, `${name}.svg`);
  const output = path.join(temp, name);
  const inset = 256 * (1 - scale);
  await writeFile(input, `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><g transform="translate(${inset} ${inset}) scale(${scale})">${match[1]}</g></svg>`);
  await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [cli, 'icon', input, '--output', output, ...sizes.flatMap(size => ['--png', String(size)])], {cwd: root, stdio: ['ignore', 'ignore', 'pipe']});
    let error = '';
    child.stderr.on('data', value => { error += value; });
    child.once('error', reject);
    child.once('close', code => code === 0 ? resolve() : reject(Error(error || `Icon generation failed (${code})`)));
  });
  return output;
}
function chunks(bytes) {
  if (bytes.toString('ascii', 0, 4) !== 'icns' || bytes.readUInt32BE(4) !== bytes.length) throw Error('Invalid ICNS container');
  const result = new Map();
  for (let at = 8; at < bytes.length;) {
    const type = bytes.toString('ascii', at, at + 4);
    const length = bytes.readUInt32BE(at + 4);
    if (length < 8 || at + length > bytes.length) throw Error('Invalid ICNS entry');
    result.set(type, bytes.subarray(at + 8, at + length));
    at += length;
  }
  return result;
}
function encode(entries) {
  const payload = [...entries].sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0).map(([type, data]) => {
    const header = Buffer.alloc(8);
    header.write(type, 0, 4, 'ascii'); header.writeUInt32BE(data.length + 8, 4);
    return Buffer.concat([header, data]);
  });
  const header = Buffer.alloc(8);
  header.write('icns'); header.writeUInt32BE(8 + payload.reduce((sum, data) => sum + data.length, 0), 4);
  return Buffer.concat([header, ...payload]);
}
try {
  // Windows/Linux: 42/48 live area. macOS: Apple template optical sizes,
  // 14/16, 28/32, 52/64, 104/128, 206/256, 412/512 and 824/1024.
  const desktop = await render('desktop', 42 / 48);
  const mac = await render('macos', 824 / 1024);
  const medium = await render('macos-medium', 104 / 128, [64, 128]);
  await mkdir(path.join(icons, 'macos'), {recursive: true});
  for (const name of await readdir(desktop)) {
    if (name.endsWith('.png') || name === 'icon.ico') await copyFile(path.join(desktop, name), path.join(icons, name));
  }
  for (const [name, directory] of [['32x32.png', desktop], ['64x64.png', medium], ['128x128.png', medium], ['128x128@2x.png', mac], ['icon.png', mac]]) {
    await copyFile(path.join(directory, name), path.join(icons, 'macos', name));
  }
  const entries = chunks(await readFile(path.join(mac, 'icon.icns')));
  const small = chunks(await readFile(path.join(desktop, 'icon.icns')));
  for (const type of ['is32', 's8mk', 'il32', 'l8mk', 'ic11']) {
    if (entries.has(type) && small.has(type)) entries.set(type, small.get(type));
  }
  entries.set('ic12', await readFile(path.join(medium, '64x64.png')));
  entries.set('ic07', await readFile(path.join(medium, '128x128.png')));
  await writeFile(path.join(icons, 'icon.icns'), encode(entries));
  console.log('Generated Windows/Linux icons and macOS optical-size PNG/ICNS variants.');
} finally {
  await rm(temp, {recursive: true, force: true});
}
