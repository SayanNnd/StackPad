// Offline, clearly labelled static wiring check for the Windows app icon.
// Run from the repository root: node --test tests/app_icon.test.cjs
// No source is executed, changed, or built; the ICO bytes and Tauri config are read directly.
const assert = require("node:assert/strict");
const { readFileSync, existsSync } = require("node:fs");
const test = require("node:test");

const ICON_PATH = "app/icons/icon.ico";
const TAURI_CONFIG = "app/tauri.conf.json";

function iconEntries(bytes) {
  assert.ok(bytes.length >= 6 + 16, "app icon must be a real ICO, not a 1-pixel placeholder");
  assert.equal(bytes.readUInt16LE(0), 0, "ICO reserved field must be zero");
  assert.equal(bytes.readUInt16LE(2), 1, "ICO type must be 1 (icon)");
  const count = bytes.readUInt16LE(4);
  assert.ok(count > 0, "ICO must contain at least one image");
  assert.ok(bytes.length >= 6 + count * 16, "ICO directory is truncated");

  const entries = [];
  for (let index = 0; index < count; index += 1) {
    const start = 6 + index * 16;
    // A zero width or height byte encodes 256 pixels.
    const width = bytes[start] || 256;
    const height = bytes[start + 1] || 256;
    const bitCount = bytes.readUInt16LE(start + 6);
    const byteCount = bytes.readUInt32LE(start + 8);
    const offset = bytes.readUInt32LE(start + 12);
    assert.equal(width, height, `ICO entry ${index} must be square (${width}x${height})`);
    assert.ok(byteCount > 0, `ICO entry ${index} must contain image data`);
    assert.ok(
      offset + byteCount <= bytes.length,
      `ICO entry ${index} points past the end of the file`,
    );
    entries.push({ width, height, bitCount, byteCount });
  }
  return entries;
}

function tauriIconReferences(config) {
  const bundleIcons = Array.isArray(config.bundle?.icon) ? config.bundle.icon : [];
  const windowIcons = (config.app?.windows ?? [])
    .map(window => window.icon)
    .filter(Boolean);
  return [...bundleIcons, ...windowIcons];
}

test("Windows app icon is a multi-size ICO, not a placeholder", () => {
  assert.ok(existsSync(ICON_PATH), `${ICON_PATH} must exist`);
  const bytes = readFileSync(ICON_PATH);
  const entries = iconEntries(bytes);
  const realEntries = entries.filter(entry => entry.width >= 16 && entry.bitCount >= 24);
  const sizes = new Set(realEntries.map(entry => entry.width));

  assert.ok(
    realEntries.length >= 2 && sizes.size >= 2,
    `icon must ship multiple real sizes (16px and larger at 24bpp or more); found ${[...sizes].join(", ") || "none"}`,
  );
});

test("Tauri is configured to use the multi-size ICO", () => {
  assert.ok(existsSync(TAURI_CONFIG), `${TAURI_CONFIG} must exist`);
  const config = JSON.parse(readFileSync(TAURI_CONFIG, "utf8"));
  const references = tauriIconReferences(config);
  assert.ok(
    references.includes("icons/icon.ico"),
    `Tauri must reference "icons/icon.ico" (bundle.icon or a window icon); found ${JSON.stringify(references)}`,
  );
});
