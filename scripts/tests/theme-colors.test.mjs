import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../../src/theme.css', import.meta.url), 'utf8');
const dark = source.match(/:root \{([\s\S]*?)\n\}/)[1];
const light = source.match(/:root\[data-theme="light"\] \{([\s\S]*?)\n\}/)[1];
function color(block, token) {
  const match = block.match(new RegExp(`--${token}:\\s*(#[0-9a-f]+);`, 'i'));
  assert.ok(match, `Missing concrete colour for ${token}`);
  const hex = match[1].slice(1);
  const full = hex.length === 3 ? [...hex].map(char => char + char).join('') : hex;
  return [0, 2, 4].map(index => parseInt(full.slice(index, index + 2), 16) / 255);
}
function luminance(rgb) {
  const channels = rgb.map(value => value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4);
  return channels[0] * .2126 + channels[1] * .7152 + channels[2] * .0722;
}
const ratio = (a, b) => (Math.max(luminance(a), luminance(b)) + .05) / (Math.min(luminance(a), luminance(b)) + .05);
for (const [name, palette] of [['dark', dark], ['light', light]]) {
  test(`${name} normal and status text meet AA on every opaque reading surface`, () => {
    for (const surface of ['bg', 'sidebar', 'panel', 'panel-2', 'surface-raised', 'surface-inset', 'surface-hover']) {
      for (const role of ['text', 'text-secondary', 'muted', 'text-subtle', 'info', 'success', 'warning', 'full-access', 'danger']) {
        assert.ok(ratio(color(palette, role), color(palette, surface)) >= 4.5, `${role} on ${surface}`);
      }
    }
    assert.ok(ratio(color(palette, 'accent'), color(palette, 'on-accent')) >= 4.5);
  });
  test(`${name} control boundaries and focus remain distinguishable`, () => {
    assert.ok(ratio(color(palette, 'control-border'), color(palette, 'surface-inset')) >= 3, 'field boundary');
    assert.ok(ratio(color(palette, 'accent'), color(palette, 'surface-inset')) >= 3, 'field focus');
  });
}
