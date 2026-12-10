// Offline README acceptance test. Run: node --test tests/readme.test.cjs

const test = require("node:test");
const assert = require("node:assert/strict");
const { existsSync, readFileSync } = require("node:fs");
const { dirname, resolve } = require("node:path");

const readmePath = "README.md";
const readme = readFileSync(readmePath, "utf8");

test("quick start mentions add/clone, review, run/stop/logs, and advertised stacks", () => {
  assert.match(readme, /\b(add|clone)\b/i, "quick start must mention adding or cloning a project");
  assert.match(readme, /\breview\b/i, "quick start must mention reviewing detected instances");
  assert.match(readme, /\brun\b/i, "quick start must mention running instances");
  assert.match(readme, /\bstop\b/i, "quick start must mention stopping instances");
  assert.match(readme, /\blogs?\b/i, "quick start must mention instance logs");
  for (const stack of ["Node", "Vite", "Expo"]) {
    assert.ok(readme.includes(stack), `README must advertise the ${stack} stack`);
  }
});

test("README links at least 2 valid local PNG files with descriptive alt text", () => {
  const images = [...readme.matchAll(/!\[([^\]]*)\]\(([^)\s]+)\)/g)].map((m) => ({
    alt: m[1],
    href: m[2],
  }));
  const localPngs = images.filter(
    (img) =>
      img.href.toLowerCase().endsWith(".png") &&
      !/^[a-z][a-z0-9+.-]*:/i.test(img.href) &&
      !img.href.startsWith("/"),
  );

  assert.ok(
    localPngs.length >= 2,
    `README must link at least 2 local PNG files; found ${localPngs.length}`,
  );

  const pngSignature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  for (const img of localPngs) {
    assert.ok(
      img.alt.trim().length >= 8,
      `PNG alt text must be descriptive; found "${img.alt}"`,
    );
    const target = resolve(dirname(readmePath), img.href.split("#")[0].split("?")[0]);
    assert.ok(existsSync(target), `linked PNG must exist on disk: ${img.href}`);
    assert.ok(
      readFileSync(target).subarray(0, 8).equals(pngSignature),
      `linked file must be a real PNG: ${img.href}`,
    );
  }
});
