import assert from 'node:assert/strict';
import test from 'node:test';
import {inspectPe} from '../test-prebuilt-runtime.mjs';

function image() {
  const bytes = Buffer.alloc(512); bytes.write('MZ'); bytes.writeUInt32LE(64, 60);
  bytes.writeUInt32LE(0x4550, 64); bytes.writeUInt16LE(0x8664, 68); bytes.writeUInt16LE(1, 70); bytes.writeUInt16LE(128, 84);
  bytes.writeUInt16LE(0x20b, 88); bytes.writeUInt32LE(0x1000, 208);
  bytes.writeUInt32LE(256, 224); bytes.writeUInt32LE(0x1000, 228); bytes.writeUInt32LE(256, 232); bytes.writeUInt32LE(256, 236);
  bytes.writeUInt32LE(0x1040, 268); bytes.write('kernel32.dll\0', 320); return bytes;
}

test('PE inspection finds imports without platform tools and rejects other architectures', () => {
  assert.deepEqual(inspectPe(image()), {format:'PE32+',machine:'x64',imports:['kernel32.dll']});
  const arm = image(); arm.writeUInt16LE(0xaa64, 68); assert.throws(() => inspectPe(arm), /Windows x64/);
});

test('PE inspection rejects truncated or unbacked import metadata', () => {
  assert.throws(() => inspectPe(image().subarray(0, 200)), /Truncated/);
  const outside = image(); outside.writeUInt32LE(0x2000, 268); assert.throws(() => inspectPe(outside), /not backed/);
  const invalid = image(); invalid.write('../outside.dll\0', 320); assert.throws(() => inspectPe(invalid), /dependency name/);
});
