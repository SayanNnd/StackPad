// Offline About dialog check. Run after `npm run build` in app:
//   node --test tests/about_ui.test.cjs
// This is the same minimal-DOM bundle harness as clone_ui.test.cjs: it executes the
// shipped UI bundle with mocked Tauri IPC. No browser, package, or network needed.
const assert = require("node:assert/strict");
const { readFileSync, readdirSync } = require("node:fs");
const { join } = require("node:path");
const vm = require("node:vm");
const test = require("node:test");

const sourceHtml = readFileSync("app/ui/index.html", "utf8");
const builtHtml = readFileSync("app/ui/dist/index.html", "utf8");
const bundlePath = builtHtml.match(/src="([^"]+\.js)"/)?.[1];
assert.ok(bundlePath, "built index.html must reference a JavaScript bundle (run npm run build in app)");
const bundle = readFileSync(join("app/ui/dist", bundlePath.replace(/^\//, "")), "utf8");

const config = JSON.parse(readFileSync("app/tauri.conf.json", "utf8"));
const packageJson = JSON.parse(readFileSync("app/package.json", "utf8"));
const version = config.version;

const dialogMarkup = sourceHtml.match(/<dialog\b[^>]*\bid="about-dialog"[^>]*>([\s\S]*?)<\/dialog>/)?.[0] ?? "";

function setup() {
  const elements = new Map();
  const listeners = new Map();
  function el(id) {
    if (!elements.has(id)) {
      elements.set(id, {
        id, hidden: false, disabled: false, open: false, value: "", textContent: "", dataset: {},
        classList: { add() {}, remove() {}, contains() { return false; }, toggle() {} },
        _listeners: {},
        addEventListener(type, handler) { (this._listeners[type] ??= []).push(handler); },
        removeEventListener() {},
        setAttribute() {},
        getAttribute() { return "false"; },
        showModal() { this.open = true; },
        close() { this.open = false; for (const handler of this._listeners.close ?? []) handler(); },
        focus() { document.activeElement = this; },
        closest() { return { hidden: false }; },
        getBoundingClientRect() { return { x: 0, y: 0, width: 0, height: 0, left: 0, top: 0, right: 0, bottom: 0 }; },
        children: [],
        append(...children) { this.children.push(...children); },
        replaceChildren(...children) { this.children = children; this.textContent = children.map(child => child.textContent ?? "").join(""); },
        querySelectorAll() { return []; },
        querySelector() { return null; },
      });
    }
    return elements.get(id);
  }
  // A string that also answers `.version`/`.name`, so the dialog works whether the
  // implementation returns the version directly or inside an object.
  const versionResult = new String(version);
  versionResult.version = version;
  versionResult.name = "StackPad";
  const calls = [];
  const document = {
    activeElement: null,
    querySelector(selector) { return el(selector.replace(/^#/, "").replace(/^[.#]/, "")); },
    querySelectorAll() { return []; },
    createElement() { return el(`created-${elements.size}`); },
    body: el("body"),
    addEventListener() {},
  };
  const invoke = async (command, args) => {
    calls.push(command);
    if (/version|about|app_info/i.test(command)) return versionResult;
    if (command === "app_settings_get") return { defaultAddProjectFolder: null };
    if (command === "app_snapshot") return { projects: [], totalCount: 0, runningCount: 0, cpuPercent: 0, memoryBytes: 0 };
    if (command === "environment_example") return { exists: false, hasEnv: false, gitTracking: "unknown", entries: [] };
    if (command === "environment_file_preview") return { exists: false, path: "", revision: "" };
    return null;
  };
  const context = {
    document,
    window: { addEventListener() {}, devicePixelRatio: 1, setInterval() {}, matchMedia() { return { matches: false, addEventListener() {} }; } },
    MutationObserver: class { observe() {} },
    ResizeObserver: class { observe() {} },
    Element: class {},
    HTMLButtonElement: class {},
    HTMLDialogElement: class {},
    CSS: { escape: value => value },
    fetch: async () => ({}),
    crypto: { randomUUID: () => "op-1" },
    console, setTimeout, clearTimeout, setImmediate,
    URL, URLSearchParams, Blob, TextEncoder, Uint8Array,
    localStorage: { getItem() { return null; }, setItem() {} },
    __TAURI_INTERNALS__: {
      invoke: (command, args) => invoke(command, args),
      transformCallback: () => 0,
      convertFileSrc: path => path,
    },
  };
  context.window.__TAURI_INTERNALS__ = context.__TAURI_INTERNALS__;
  vm.runInNewContext(bundle, context);
  return { el, calls, document };
}

async function click(element) {
  const handler = element.onclick || element._listeners?.click?.[0];
  assert.equal(typeof handler, "function", `${element.id} must be wired to a click handler`);
  await handler({ preventDefault() {}, currentTarget: element, target: element });
  await new Promise(resolve => setImmediate(resolve));
}

test("App Settings exposes an About action and a labelled About dialog with Close and version", () => {
  assert.match(sourceHtml, /<button\b[^>]*\bid="app-settings-about"[^>]*>/i, "App Settings needs an About action button");
  assert.ok(dialogMarkup, "an About dialog is required");
  assert.match(dialogMarkup, /\baria-labelledby="about-title"/i, "About dialog must be labelled by its heading");
  assert.match(dialogMarkup, /<h[1-6]\b[^>]*\bid="about-title"[^>]*>\s*About StackPad\s*<\/h[1-6]>/i, "About dialog needs an About StackPad heading");
  const closeTag = dialogMarkup.match(/<button\b[^>]*\bid="about-close"[^>]*>/i)?.[0] ?? "";
  assert.ok(closeTag, "About dialog needs a Close button");
  assert.match(closeTag, /\baria-label="Close"/i, "About Close button needs an accessible name");
  assert.match(dialogMarkup, /\bid="about-version"/, "About dialog needs a version output");
});

test("About reads the configured version from one place instead of a duplicated frontend constant", () => {
  assert.equal(packageJson.version, version, "app/package.json and app/tauri.conf.json must agree on the version");
  const uiSources = [
    "app/ui/index.html",
    ...readdirSync("app/ui/src")
      .filter(name => name.endsWith(".ts"))
      .map(name => join("app/ui/src", name)),
  ];
  for (const file of uiSources) {
    assert.ok(
      !readFileSync(file, "utf8").includes(version),
      `${file} must not hardcode ${version}; read the configured package/app version instead`,
    );
  }
});

test("clicking About opens the modal with the configured version and Close returns focus", async () => {
  const { el, calls, document } = setup();
  const trigger = el("app-settings-about");
  const dialog = el("about-dialog");
  assert.equal(dialog.open, false, "About dialog starts closed");

  await click(trigger);
  assert.equal(dialog.open, true, "About action must open the dialog modally");
  assert.match(
    el("about-version").textContent,
    new RegExp(version.replace(/\./g, "\\.")),
    "About dialog must display the configured package version",
  );
  assert.ok(
    calls.some(command => /version|about|app_info/i.test(command)),
    "About must obtain the version from Tauri or the configured package data",
  );

  await click(el("about-close"));
  assert.equal(dialog.open, false, "Close must dismiss the About dialog");
  assert.equal(document.activeElement, trigger, "closing About must return focus to the About action");
});
