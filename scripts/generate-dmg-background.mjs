#!/usr/bin/env node
/** Render the macOS Finder disk-image background with the bundled Tauri SVG renderer. */
import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'darwin') throw Error('DMG background generation requires macOS sips.');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const directory = path.join(root, 'src-tauri', 'bundle');
const cli = path.join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
const source = await readFile(path.join(directory, 'dmg-background.svg'), 'utf8');
const temporary = await mkdtemp(path.join(tmpdir(), 'hstudio-dmg-background-'));
async function run(command, args) {
  await new Promise((resolve, reject) => {
    const child = spawn(command, args, { cwd: root, stdio: ['ignore', 'ignore', 'pipe'] });
    let error = '';
    child.stderr.on('data', value => { error += value; });
    child.once('error', reject);
    child.once('close', code => code === 0 ? resolve() : reject(Error(error || `${command} failed (${code})`)));
  });
}
try {
  // Tauri's icon command accepts square SVGs. Place the source in a square
  // canvas, render at 2x, then crop to the original 720×460 logical bounds.
  const square = source.replace('height="460" viewBox="0 0 720 460"', 'height="720" viewBox="0 0 720 720"').replace(/(<svg[^>]*>)/, '$1<g transform="translate(0 130)">').replace('</svg>', '</g></svg>');
  const input = path.join(temporary, 'background.svg');
  await writeFile(input, square);
  await mkdir(directory, { recursive: true });
  await run(process.execPath, [cli, 'icon', input, '--output', temporary, '--png', '1440']);
  const background = path.join(directory, 'dmg-background.png');
  await run('sips', ['--cropToHeightWidth', '920', '1440', path.join(temporary, '1440x1440.png'), '--out', background]);
  // Finder honors the PNG's physical size: 1440×920 at 144 DPI is 720×460pt.
  // This keeps typography sharp on Retina displays without unsupported TIFFs.
  await run('sips', ['--setProperty', 'dpiWidth', '144', '--setProperty', 'dpiHeight', '144', background]);
  console.log('Generated DMG background: 1440×920 at 144 DPI (720×460 logical).');
} finally {
  await rm(temporary, { recursive: true, force: true });
}
