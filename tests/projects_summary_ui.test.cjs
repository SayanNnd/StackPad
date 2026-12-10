// Run after `npm run build` in app: node --test tests/projects_summary_ui.test.cjs
// Exercise the shipped bundle offline with the same minimal DOM as clone_ui.test.cjs.
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const vm = require("node:vm");
const test = require("node:test");

const html = readFileSync("app/ui/dist/index.html", "utf8");
const bundlePath = html.match(/src="([^"]+\.js)"/)?.[1];
assert.ok(bundlePath, "built index.html must reference a JavaScript bundle");
const bundle = readFileSync(join("app/ui/dist", bundlePath.replace(/^\//, "")), "utf8");

function setup(snapshot) {
  const elements = new Map();
  function el(id) {
    if (!elements.has(id)) {
      const tag = /^[\w-]+$/.test(id) ? html.match(new RegExp(`<[^>]*\\bid="${id}"[^>]*>`))?.[0] ?? "" : "";
      elements.set(id, {
        id, hidden: /\bhidden(?:\s|>)/.test(tag), disabled: /\bdisabled(?:\s|>)/.test(tag),
        value: "", textContent: "", dataset: {}, className: "", children: [],
        classList: { add() {}, remove() {}, contains() { return false; }, toggle() {} },
        addEventListener() {}, setAttribute() {}, getAttribute() { return "false"; },
        focus() {}, closest() { return { hidden: false }; },
        getBoundingClientRect() { return { x: 0, y: 0, width: 0, height: 0, left: 0, top: 0, right: 0, bottom: 0 }; },
        append(...children) { this.children.push(...children); },
        replaceChildren(...children) { this.children = children; this.textContent = ""; },
        querySelector() { return null; }, querySelectorAll() { return []; },
      });
    }
    return elements.get(id);
  }
  const document = {
    querySelector(selector) { return el(selector.replace(/^[.#]/, "")); },
    querySelectorAll() { return []; },
    createElement() { return el(`created-${elements.size}`); },
    body: el("body"), addEventListener() {},
  };
  const invoke = async command => {
    if (command === "projects_list") return snapshot;
    if (command === "app_settings_get") return { defaultAddProjectFolder: null };
    return null;
  };
  const context = {
    document, window: { addEventListener() {}, devicePixelRatio: 1, setInterval() {}, matchMedia() { return { matches: false, addEventListener() {} }; } },
    MutationObserver: class { observe() {} }, ResizeObserver: class { observe() {} },
    Element: class {}, HTMLButtonElement: class {}, CSS: { escape: value => value },
    fetch: async () => ({}), crypto: { randomUUID: () => "op-1" }, console, setTimeout, clearTimeout,
    URL, URLSearchParams, Blob, TextEncoder, Uint8Array,
    localStorage: { getItem() { return null; }, setItem() {} },
    __TAURI_INTERNALS__: { invoke, transformCallback: () => 0, convertFileSrc: path => path },
  };
  context.window.__TAURI_INTERNALS__ = context.__TAURI_INTERNALS__;
  vm.runInNewContext(bundle, context);
  return elements;
}

const project = (id, name, status, runningCount) => ({
  id, name, path: `C:/work/${id}`, stackBadges: ["Node"], instanceNames: [`${name} server`],
  instanceCount: 1, runningCount, status, lastRunUnixSeconds: null,
});
const populated = {
  projects: [project("alpha", "Alpha", "running", 1), project("beta", "Beta", "stopped", 0)],
  totalCount: 2, runningCount: 1, cpuPercent: 12.3, memoryBytes: 73 * 1048576,
};
const empty = { projects: [], totalCount: 0, runningCount: 0, cpuPercent: 0, memoryBytes: 0 };
const text = node => [node.textContent, ...node.children.map(text)].join(" ");
const settle = () => new Promise(resolve => setImmediate(resolve));

function card(elements, label) {
  return [...elements.values()].find(node => {
    const content = text(node);
    return content.includes(label) && node.children.length > 0;
  });
}

test("Projects summary cards show snapshot totals, not reference-image data", async () => {
  const elements = setup(populated);
  await settle();
  for (const [label, value] of [["Saved projects", "2"], ["Running instances", "1"], ["CPU usage", "12.3%"], ["Memory", "73"]]) {
    const node = card(elements, label);
    assert.ok(node, `missing ${label} card`);
    assert.match(text(node), new RegExp(`\\b${value.replace(".", "\\.")}`), `${label} must reflect the snapshot`);
  }
});

test("empty Projects summary shows zeros instead of demo values", async () => {
  const elements = setup(empty);
  await settle();
  for (const label of ["Saved projects", "Running instances", "CPU usage", "Memory"]) {
    const node = card(elements, label);
    assert.ok(node, `missing ${label} card`);
    assert.match(text(node), /\b0(?:\.0)?(?:%|\s|$)/, `${label} must show zero`);
  }
});

test("Projects summary hides on Add Project and returns on Projects", async () => {
  const elements = setup(populated);
  await settle();
  const summary = elements.get("projects-summary");
  const add = elements.get("add-project");
  const addPage = elements.get("add-project-page");
  assert.equal(summary.hidden, false, "summary must be visible on Projects");
  add.onclick({ currentTarget: add });
  assert.equal(addPage.hidden, false, "Add Project must open");
  assert.equal(summary.hidden, true, "summary must be hidden on Add Project");
  elements.get("add-cancel").onclick();
  assert.equal(summary.hidden, false, "summary must return on Projects");
});

test("active local runs sidebar lists active projects, not stopped projects", async () => {
  const elements = setup(populated);
  await settle();
  const sidebar = [...elements.values()].find(node =>
    /sidebar|local.runs|deployment/i.test(`${node.id} ${node.className}`) &&
    /Alpha/.test(text(node)));
  assert.ok(sidebar, "sidebar must show the active Alpha project");
  assert.doesNotMatch(text(sidebar), /Beta/, "stopped Beta must not appear as active");
});

test("active local runs sidebar has an empty state without demo runs", async () => {
  const elements = setup(empty);
  await settle();
  const sidebar = [...elements.values()].find(node =>
    /sidebar|local.runs|deployment/i.test(`${node.id} ${node.className}`) &&
    /no (active|local|running)/i.test(text(node)));
  assert.ok(sidebar, "sidebar must explain when no local runs are active");
  assert.doesNotMatch(text(sidebar), /Frontend|Mobile app|Docs site/);
});
