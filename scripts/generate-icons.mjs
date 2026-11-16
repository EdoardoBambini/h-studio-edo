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
const viewport = markMatch?.[1].trim().split(/[\s,]+/).map(Number);
const viewBox = mark.match(/<svg\b[^>]*\bdata-monogram-view-box="([^"]+)"/)?.[1].trim().split(/[\s,]+/).map(Number);
for (const box of [viewport, viewBox]) {
  if (!box || box.length !== 4 || !box.every(Number.isFinite) || box[2] <= 0 || box[3] <= 0) throw Error('The logo must have valid viewport and monogram bounds.');
}
const iconMark = markMatch[2];
if (!/\bid="solid"/.test(iconMark) || !/\bid="h-finish"/.test(iconMark)) throw Error('The shared vector must contain both letter reliefs.');
// Adapt only the neutral silver finish to light surfaces, preserving the
// orange h, sharp bevels, procedural grain and original vector geometry.
// Generate this variant from the shared vector so its geometry cannot drift.
let backLayers = 0;
const darken = hex => '#' + hex.slice(1).match(/../g)
  .map(channel => Math.round(parseInt(channel, 16) * .22).toString(16).padStart(2, '0')).join('');
const lightMark = mark.replace(/(<linearGradient\b[^>]*\bid="silver-(?:face|bevel)"[^>]*>)([\s\S]*?)(<\/linearGradient>)/g, (_gradient, open, stops, close) => {
  backLayers++;
  const darkStops = stops.replace(/stop-color="(#[\da-f]{6})"/gi, (_stop, hex) => `stop-color="${darken(hex)}"`);
  return open + darkStops + close;
}).replace(/(<use\b[^>]*\bxlink:href="#s-solid"[^>]*\bfill=")(#[\da-f]{6})(")/g,
  (_use, before, hex, after) => before + darken(hex) + after);
if (backLayers !== 2) throw Error('The shared vector must contain the silver face and bevel gradients.');
await writeFile(path.join(root, 'assets', 'mark-light.svg'), lightMark);
// Keep the native face materials and grain, but draw them over the full
// silhouette without inset bevel geometry, drop shadows or extra opacity.
const silhouette = mark.match(/<path\b[^>]*id="solid"[^>]*d="([^"]+)"/)?.[1];
const foreground = mark.match(/<clipPath\b[^>]*id="h-finish"[^>]*>\s*<path\b[^>]*d="([^"]+)"/)?.[1];
if (!silhouette || !foreground) throw Error('Missing shared monogram geometry.');
for (const [name, vector] of [['mark-flat.svg', mark], ['mark-flat-light.svg', lightMark]]) {
  const materials = ['silver-face', 'orange-face'].map(id => vector.match(new RegExp(`<linearGradient\\b[^>]*id="${id}"[^>]*>[\\s\\S]*?<\\/linearGradient>`))?.[0]).join('');
  const grain = vector.match(/<filter\b[^>]*id="metal-grain"[^>]*>[\s\S]*?<\/filter>/)?.[0];
  if (!materials || !grain) throw Error('Missing shared face materials.');
  await writeFile(path.join(root, 'assets', name), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="116 116 280 280"><defs>${materials}${grain}<clipPath id="flat-outline"><path d="${silhouette}" fill-rule="evenodd" clip-rule="evenodd" shape-rendering="crispEdges"/></clipPath><clipPath id="flat-h"><path d="${foreground}" shape-rendering="crispEdges"/></clipPath></defs><g clip-path="url(#flat-outline)"><g filter="url(#metal-grain)"><path d="${silhouette}" fill-rule="evenodd" fill="url(#silver-face)" shape-rendering="crispEdges"/></g><g clip-path="url(#flat-h)"><g filter="url(#metal-grain)"><path d="${foreground}" fill="url(#orange-face)" shape-rendering="crispEdges"/></g></g></g></svg>\n`);
}

// Preserve the approved monogram/tile proportion (280/412), but normalize the
// tile to the full canvas before adding each platform's optical margins.
const scale = (512 * 280 / 412) / Math.max(viewBox[2], viewBox[3]);
const x = (512 - viewBox[2] * scale) / 2 - viewBox[0] * scale;
const y = (512 - viewBox[3] * scale) / 2 - viewBox[1] * scale;
const source = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 512 512">
<defs>
  <linearGradient id="icon-surface" gradientUnits="userSpaceOnUse" x1="256" y1="50" x2="256" y2="462">
    <stop offset="0" stop-color="#353535"/><stop offset=".4" stop-color="#303030"/><stop offset="1" stop-color="#1d1d1d"/>
  </linearGradient>
  <filter id="icon-grain" filterUnits="userSpaceOnUse" x="0" y="0" width="512" height="512" color-interpolation-filters="sRGB">
    <feTurbulence type="fractalNoise" baseFrequency="1.7" numOctaves="3" seed="17" stitchTiles="stitch" result="noise"/>
    <feColorMatrix in="noise" type="saturate" values="0" result="mono"/>
    <feComponentTransfer in="mono" result="faint"><feFuncA type="linear" slope="0" intercept=".19"/></feComponentTransfer>
    <feComposite in="faint" in2="SourceAlpha" operator="in" result="grain"/>
    <feBlend in="grain" in2="SourceGraphic" mode="soft-light" result="textured"/>
    <feComposite in="textured" in2="SourceAlpha" operator="in"/>
  </filter>
</defs>
<g transform="scale(${512 / 412}) translate(-50 -50)">
  <g><rect x="50" y="50" width="412" height="412" rx="108" fill="url(#icon-surface)" filter="url(#icon-grain)"/></g>
</g>
<g transform="translate(${x} ${y}) scale(${scale})">${iconMark}</g>
</svg>\n`;
await writeFile(path.join(root, 'assets', 'icon.svg'), source);
const match = source.match(/<svg\b[^>]*viewBox="0 0 512 512"[^>]*>([\s\S]*)<\/svg>\s*$/);
if (!match) throw Error('The icon source must have a square 512-unit viewBox.');
const temp = await mkdtemp(path.join(tmpdir(), 'h-studio-icons-'));
async function render(name, scale, sizes = []) {
  const input = path.join(temp, `${name}.svg`);
  const output = path.join(temp, name);
  const inset = 256 * (1 - scale);
  const artwork = match[1];
  await writeFile(input, `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 512 512"><g transform="translate(${inset} ${inset}) scale(${scale})">${artwork}</g></svg>`);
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
  // WebKit can render scaled SVG turbulence/filter bounds inconsistently.
  // Use the same vector renderer as native resources for the About image.
  const interfaceIcon = await render('interface', 1, [512]);
  await copyFile(path.join(interfaceIcon, '512x512.png'), path.join(root, 'assets', 'icon.png'));
  // Windows/Linux: 42/48 live area. macOS: Apple template optical sizes,
  // 14/16, 28/32, 52/64, 104/128, 206/256, 412/512 and 824/1024.
  const desktop = await render('desktop', 42 / 48);
  const mac = await render('macos', 824 / 1024);
  const medium = await render('macos-medium', 104 / 128, [64, 128]);
  const macSmall = await render('macos-small', 42 / 48);
  await mkdir(path.join(icons, 'macos'), {recursive: true});
  for (const name of await readdir(desktop)) {
    if (name.endsWith('.png') || name === 'icon.ico') await copyFile(path.join(desktop, name), path.join(icons, name));
  }
  for (const [name, directory] of [['32x32.png', macSmall], ['64x64.png', medium], ['128x128.png', medium], ['128x128@2x.png', mac], ['icon.png', mac]]) {
    await copyFile(path.join(directory, name), path.join(icons, 'macos', name));
  }
  const entries = chunks(await readFile(path.join(mac, 'icon.icns')));
  const small = chunks(await readFile(path.join(macSmall, 'icon.icns')));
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
