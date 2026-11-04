/** Bounded extraction of pinned upstream runtime archives; no archive links are
 * created on disk. Internal library aliases are materialized as regular files. */
import {createReadStream, createWriteStream} from 'node:fs';
import {chmod, copyFile, mkdir, open} from 'node:fs/promises';
import {createGunzip, createInflateRaw} from 'node:zlib';
import {Transform} from 'node:stream';
import {pipeline} from 'node:stream/promises';
import path from 'node:path';

const MAX_FILE = 2 * 1024 ** 3;
const MAX_TOTAL = 4 * 1024 ** 3;
const MAX_ENTRIES = 8192;

export function archivePath(value) {
  if (typeof value !== 'string' || value.length > 1024 || /[\\\0-\x1f:<>"|?*\ufffd]/.test(value) || value.startsWith('/')) throw Error('Invalid runtime archive path.');
  const clean = value.replace(/^(\.\/)+/, '').replace(/\/$/, '');
  if (!clean || clean.split('/').some(part => !part || part === '.' || part === '..' || /[. ]$/.test(part) || /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(part))) throw Error('Invalid runtime archive path.');
  return clean;
}
const destination = (directory, name) => path.join(directory, ...archivePath(name).split('/'));
export function runtimeArchiveFile(name) {
  const base = path.posix.basename(name);
  return /^llama-server(?:\.exe)?$/.test(base) || /\.(?:dll|dylib|metallib)$|\.so(?:\.\d+)*$/.test(base)
    || /^(?:LICENSE|LICENCE|COPYING|NOTICE)(?:[-.].*)?$/i.test(base);
}
const allowedLibrary = name => /\.(?:dll|dylib)$|\.so(?:\.\d+)*$/.test(name);

async function materializeAliases(directory, entries, include) {
  const byName = new Map(entries.map(entry => [entry.name, entry]));
  const resolved = (name, depth = 0) => {
    if (depth > 16) throw Error('Runtime archive link chain exceeds its limit.');
    const entry = byName.get(name);
    if (!entry || !include(name)) throw Error('Runtime archive link points outside its files.');
    return entry.target ? resolved(entry.target, depth + 1) : entry;
  };
  for (const entry of entries.filter(entry => entry.target && include(entry.name))) {
    if (!allowedLibrary(entry.name)) throw Error('Only internal runtime library aliases are supported.');
    const source = resolved(entry.name);
    await mkdir(path.dirname(destination(directory, entry.name)), {recursive: true});
    await copyFile(destination(directory, source.name), destination(directory, entry.name));
    await chmod(destination(directory, entry.name), source.mode & 0o111 ? 0o755 : 0o644);
  }
}

function pax(data) {
  const fields = {};
  let offset = 0;
  while (offset < data.length) {
    const space = data.indexOf(0x20, offset), length = Number(data.subarray(offset, space).toString());
    if (space < 0 || !Number.isSafeInteger(length) || length <= space - offset + 1 || offset + length > data.length) throw Error('Invalid runtime tar metadata.');
    const text = data.subarray(space + 1, offset + length - 1).toString('utf8');
    const equals = text.indexOf('=');
    if (equals < 0 || data[offset + length - 1] !== 10) throw Error('Invalid runtime tar metadata.');
    fields[text.slice(0, equals)] = text.slice(equals + 1); offset += length;
  }
  return fields;
}

export async function extractTarGz(file, directory, {include = runtimeArchiveFile} = {}) {
  const source = createReadStream(file), stream = source.pipe(createGunzip());
  source.on('error', error=>stream.destroy(error));
  const iterator = stream[Symbol.asyncIterator]();
  let buffer = Buffer.alloc(0), consumed = 0, count = 0;
  const take = async (size, eof = false) => {
    while (buffer.length < size) {
      const next = await iterator.next();
      if (next.done) { if (eof && !buffer.length) return null; throw Error('Runtime tar archive is truncated.'); }
      buffer = buffer.length ? Buffer.concat([buffer, next.value]) : next.value;
      if (consumed + buffer.length > MAX_TOTAL) throw Error('Runtime archive exceeds its expanded size limit.');
    }
    const value = buffer.subarray(0, size); buffer = buffer.subarray(size); consumed += size; return value;
  };
  const text = (header, start, length) => header.subarray(start, start + length).toString('utf8').replace(/\0.*$/s, '');
  const octal = value => { if (!/^[0-7]*$/.test(value.trim())) throw Error('Invalid runtime tar number.'); return Number.parseInt(value.trim() || '0', 8); };
  const entries = [], names = new Set(); let extended = {}, longName, terminated = false;
  try {
    for (;;) {
      const header = await take(512, true);
      if (!header) break;
      if (header.every(byte => byte === 0)) { terminated = true; break; }
      if (++count > MAX_ENTRIES) throw Error('Runtime archive has too many entries.');
      let checksum = 0; for (let i = 0; i < 512; i++) checksum += i >= 148 && i < 156 ? 32 : header[i];
      if (checksum !== octal(text(header, 148, 8))) throw Error('Invalid runtime tar checksum.');
      const size = octal(text(header, 124, 12)), mode = octal(text(header, 100, 8));
      if (!Number.isSafeInteger(size) || size < 0 || size > MAX_FILE) throw Error('Runtime archive file exceeds its size limit.');
      const kind = text(header, 156, 1) || '0';
      if (['x', 'g', 'L'].includes(kind)) {
        if (size > 64 * 1024) throw Error('Runtime archive metadata exceeds its limit.');
        const value = await take(size);
        if (kind === 'L') longName = value.toString('utf8').replace(/\0.*$/s, '');
        else { const fields = pax(value); if (kind === 'g' && (fields.path || fields.linkpath || fields.size)) throw Error('Global runtime paths are not supported.'); if (kind === 'x') extended = fields; }
      } else {
        const prefix = text(header, 345, 155);
        const rawName = extended.path || longName || [prefix, text(header, 0, 100)].filter(Boolean).join('/');
        const name = archivePath(rawName);
        if (extended.size && Number(extended.size) !== size) throw Error('Runtime tar size overrides are not supported.');
        if (names.has(name)) throw Error('Duplicate runtime archive path.'); names.add(name);
        const entry = {name, mode}; entries.push(entry);
        if (kind === '2' || kind === '1') {
          const target = extended.linkpath || text(header, 157, 100);
          if (!target || /[\\\0-\x1f:]/.test(target) || target.startsWith('/')) throw Error('Invalid runtime archive link.');
          entry.target = archivePath(path.posix.normalize(kind === '2' ? path.posix.join(path.posix.dirname(name), target) : target));
        } else if (kind !== '0' && kind !== '5') throw Error('Unsupported runtime archive entry.');
        let handle;
        if (kind === '0' && include(name)) {
          const full = destination(directory, name); await mkdir(path.dirname(full), {recursive: true});
          handle = await open(full, 'wx', mode & 0o111 ? 0o755 : 0o644);
        }
        try { let remaining = size; while (remaining) { const bytes = await take(Math.min(remaining, 64 * 1024)); if (handle) { let offset = 0; while(offset < bytes.length) { const result = await handle.write(bytes.subarray(offset)); if (!result.bytesWritten) throw Error('Could not write runtime archive file.'); offset += result.bytesWritten; } } remaining -= bytes.length; } }
        finally { await handle?.close(); }
        extended = {}; longName = undefined;
      }
      if (size % 512) await take(512 - size % 512);
    }
    if (!terminated) throw Error('Runtime tar archive is missing its end marker.');
    // Drain the gzip stream so compressed checksums/truncation are verified too.
    let trailing = buffer.length; for await (const bytes of { [Symbol.asyncIterator]: () => iterator }) { trailing += bytes.length; if (trailing > 1024 * 1024) throw Error('Invalid runtime tar trailer.'); }
    await materializeAliases(directory, entries, include);
    return entries.filter(entry => include(entry.name)).map(entry => entry.name);
  } finally { source.destroy(); stream.destroy(); }
}

export async function extractZip(file, directory, {include = runtimeArchiveFile} = {}) {
  const handle = await open(file, 'r');
  const read = async (size, offset) => { const data = Buffer.alloc(size); const {bytesRead} = await handle.read(data, 0, size, offset); if (bytesRead !== size) throw Error('Runtime zip archive is truncated.'); return data; };
  try {
    const stat = await handle.stat(), tail = await read(Math.min(stat.size, 65557), Math.max(0, stat.size - 65557));
    let end = -1; for (let i = tail.length - 22; i >= 0; i--) if (tail.readUInt32LE(i) === 0x06054b50 && i + 22 + tail.readUInt16LE(i + 20) === tail.length) { end = i; break; }
    if (end < 0 || tail.readUInt16LE(end + 4) || tail.readUInt16LE(end + 6)) throw Error('Invalid runtime zip directory.');
    const count = tail.readUInt16LE(end + 10), size = tail.readUInt32LE(end + 12), offset = tail.readUInt32LE(end + 16);
    if (count !== tail.readUInt16LE(end + 8) || count > MAX_ENTRIES || count === 65535 || size > 4 * 1024 * 1024 || offset + size > stat.size - 22) throw Error('Runtime zip directory exceeds its limits.');
    const central = await read(size, offset), entries = [], names = new Set(); let cursor = 0, expanded = 0;
    for (let index = 0; index < count; index++) {
      if (cursor + 46 > central.length || central.readUInt32LE(cursor) !== 0x02014b50) throw Error('Invalid runtime zip entry.');
      const flags = central.readUInt16LE(cursor + 8), method = central.readUInt16LE(cursor + 10), compressed = central.readUInt32LE(cursor + 20), plain = central.readUInt32LE(cursor + 24), nameSize = central.readUInt16LE(cursor + 28), extra = central.readUInt16LE(cursor + 30), comment = central.readUInt16LE(cursor + 32), attributes = central.readUInt32LE(cursor + 38), local = central.readUInt32LE(cursor + 42);
      const raw = central.subarray(cursor + 46, cursor + 46 + nameSize).toString('utf8'), name = archivePath(raw);
      cursor += 46 + nameSize + extra + comment; expanded += plain;
      if (cursor > central.length || (flags & 1) || ![0, 8].includes(method) || compressed === 0xffffffff || local === 0xffffffff || plain > MAX_FILE || expanded > MAX_TOTAL) throw Error('Unsupported or oversized runtime zip entry.');
      const type = attributes >>> 16 & 0o170000;
      if (type && ![0o100000,0o040000].includes(type)) throw Error('Runtime zip links and special files are not supported.');
      const folded = name.toLowerCase(); if (names.has(folded)) throw Error('Duplicate runtime zip path.'); names.add(folded);
      if (raw.endsWith('/') || !include(name)) continue;
      const header = await read(30, local);
      if (header.readUInt32LE(0) !== 0x04034b50 || header.readUInt16LE(8) !== method || header.readUInt16LE(6) !== flags) throw Error('Invalid runtime zip local header.');
      const localName = (await read(header.readUInt16LE(26), local + 30)).toString('utf8');
      if (localName !== raw) throw Error('Runtime zip paths disagree.');
      const start = local + 30 + header.readUInt16LE(26) + header.readUInt16LE(28);
      if (start + compressed > offset || (method === 0 && compressed !== plain)) throw Error('Invalid runtime zip data range.');
      const full = destination(directory, name); await mkdir(path.dirname(full), {recursive: true}); let written = 0;
      const limit = new Transform({transform(chunk, _encoding, callback) { written += chunk.length; callback(written > plain ? Error('Runtime zip file exceeds its declared size.') : null, chunk); }});
      if (compressed) {
        const input = createReadStream(file, {start, end: start + compressed - 1});
        await pipeline(...(method === 8 ? [input, createInflateRaw(), limit] : [input, limit]), createWriteStream(full, {flags: 'wx', mode: 0o755}));
      } else { const empty = await open(full, 'wx', 0o755); await empty.close(); }
      if (written !== plain) throw Error('Runtime zip file size does not match.');
      entries.push(name);
    }
    if (cursor !== central.length) throw Error('Invalid runtime zip directory length.');
    return entries;
  } finally { await handle.close(); }
}
