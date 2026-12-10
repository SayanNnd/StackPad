// Offline Add Project clone-flow smoke test. Run: node --test tests/clone_ui.test.cjs
// Executes the shipped UI bundle in a tiny DOM with mocked Tauri IPC; no browser or packages needed.
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const vm = require("node:vm");
const test = require("node:test");

const html = readFileSync("app/ui/dist/index.html", "utf8");
const bundlePath = html.match(/src="([^"]+\.js)"/)?.[1];
assert.ok(bundlePath, "built index.html must reference a JavaScript bundle");
const bundle = readFileSync(join("app/ui/dist", bundlePath.replace(/^\//, "")), "utf8");
const attributeAtStart = (id, attribute) => {
  if (id.startsWith("[")) return false;
  const tag = html.match(new RegExp(`<[^>]*\\bid="${id}"[^>]*>`))?.[0] ?? "";
  return new RegExp(`\\b${attribute}(?:\\s|>)`).test(tag);
};

function setup(startResult, pickedDraft = null) {
  const elements = new Map();
  const el = (id) => {
    if (!elements.has(id)) elements.set(id, {
      id, hidden: attributeAtStart(id, "hidden"), disabled: attributeAtStart(id, "disabled"), value: "", textContent: "", dataset: {},
      classList: { add() {}, remove() {}, contains() { return false; }, toggle() {} },
      addEventListener() {}, setAttribute() {}, getAttribute() { return "false"; },
      focus() {}, closest() { return { hidden: false }; },
      getBoundingClientRect() { return { x: 0, y: 0, width: 0, height: 0, left: 0, top: 0, right: 0, bottom: 0 }; },
      children: [],
      append(...children) { this.children.push(...children); },
      replaceChildren(...children) { this.children = children; this.textContent = children.map(child => child.textContent ?? "").join(""); },
      querySelectorAll() { return []; },
    });
    return elements.get(id);
  };
  const calls = [];
  const document = {
    querySelector(selector) { return el(selector.replace(/^#/, "").replace(/^[.#]/, "")); },
    querySelectorAll() { return []; },
    createElement() { return el(`created-${elements.size}`); },
    body: el("body"),
    addEventListener() {},
  };
  const invoke = async (command, args) => {
    calls.push(command);
    if (command === "github_clone_preview") return { destinationName: args.destinationName, branch: args.repository.includes("/tree/") ? decodeURIComponent(args.repository.split("/tree/")[1]) : null };
    if (command === "github_clone_start") {
      if (startResult instanceof Error) return Promise.reject({ code: startResult.message, message: startResult.message });
      return startResult;
    }
    if (command === "app_settings_get") return { defaultAddProjectFolder: "C:/work" };
    if (command === "app_snapshot") return { projects: [], totalCount: 0, runningCount: 0, cpuPercent: 0, memoryBytes: 0 };
    if (command === "draft_environment_file_preview") return { exists: false, path: "", revision: "" };
    if (command === "draft_environment_example") return { exists: false, hasEnv: false, gitTracking: "unknown", entries: [] };
    if (command === "github_clone_cancel") return null;
    if (command === "add_project_pick_folder") return pickedDraft;
    return null;
  };
  const context = {
    document, window: { addEventListener() {}, devicePixelRatio: 1, setInterval() {}, matchMedia() { return { matches: false, addEventListener() {} }; } },
    MutationObserver: class { observe() {} },
    ResizeObserver: class { observe() {} },
    Element: class {},
    HTMLButtonElement: class {},
    CSS: { escape: (value) => value },
    fetch: async () => ({}),
    crypto: { randomUUID: () => "op-1" }, console, setTimeout, clearTimeout,
    URL, URLSearchParams, Blob, TextEncoder, Uint8Array,
    localStorage: { getItem() { return null; }, setItem() {} },
    __TAURI_INTERNALS__: {
      invoke: (command, args) => invoke(command, args),
      transformCallback: () => 0,
      convertFileSrc: (path) => path,
    },
    __calls: calls, __elements: elements,
  };
  context.window.__TAURI_INTERNALS__ = context.__TAURI_INTERNALS__;
  vm.runInNewContext(bundle, context);
  return { calls, el };
}

const draft = { folder: "C:/work/sample", instances: [{ name: "web", workingDir: "C:/work/sample", executable: "npm", args: ["run", "dev"], stack: "vite", selected: true, commandText: "npm run dev" }] };

test("git_missing is rendered as the specific missing-Git recovery", async () => {
  const { calls, el } = setup(new Error("git_missing"));
  await el("clone-mode").onclick();
  await el("clone-start").onclick();
  assert.match(el("clone-error").textContent, /Install Git for Windows/);
  assert.ok(calls.includes("github_clone_start"));
});

test("successful clone opens an editable draft without running setup", async () => {
  const { calls, el } = setup(draft);
  await el("clone-mode").onclick();
  await el("clone-start").onclick();
  assert.equal(el("clone-panel").hidden, true);
  assert.equal(el("folder-summary").children[0].textContent, "sample");
  assert.equal(el("save-project").disabled, true);
  assert.equal(el("add-custom-instance").disabled, false);
  assert.ok(!calls.some((name) => /install_dependencies|project_run|instance_start/.test(name)));
});

test("stale clone completion does not replace a draft after leaving and reopening Add Project", async () => {
  let finishClone;
  const pending = new Promise(resolve => { finishClone = resolve; });
  const newerDraft = { ...draft, folder: "C:/work/newer" };
  const { el } = setup(pending, newerDraft);
  el("add-project").onclick({ currentTarget: el("add-project") });
  await el("clone-mode").onclick();
  const starting = el("clone-start").onclick();
  el("add-back").onclick();
  el("add-project").onclick({ currentTarget: el("add-project") });
  el("browse-folder").onclick();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(el("folder-summary").children[0].textContent, "newer");
  finishClone(draft);
  await starting;
  assert.equal(el("folder-summary").children[0].textContent, "newer");
});

test("clone failure and cancellation leave no draft and keep Save disabled", async () => {
  const failed = setup(new Error("clone_failed"));
  await failed.el("clone-mode").onclick();
  await failed.el("clone-start").onclick();
  assert.equal(failed.el("clone-panel").hidden, false);
  assert.equal(failed.el("save-project").disabled, true);
  assert.match(failed.el("clone-error").textContent, /Clone failed/);

  let rejectStart;
  const pending = new Promise((_, reject) => { rejectStart = reject; });
  const canceled = setup(pending);
  await canceled.el("clone-mode").onclick();
  const starting = canceled.el("clone-start").onclick();
  await canceled.el("clone-cancel").onclick();
  assert.ok(canceled.calls.includes("github_clone_cancel"));
  rejectStart({ code: "clone_cancelled", message: "Clone cancelled" });
  await starting;
  assert.equal(canceled.el("clone-panel").hidden, false);
  assert.equal(canceled.el("save-project").disabled, true);
  assert.match(canceled.el("clone-error").textContent, /cancel/i);
});

test("add-project controls distinguish local folder and clone modes", async () => {
  const { el } = setup(new Error("clone_failed"));
  assert.match(html, /id="browse-folder"[^>]*>\s*Browse folder\s*</);
  assert.match(html, /id="clone-mode"[^>]*>\s*Clone from URL\s*</);
  assert.equal(el("clone-panel").hidden, true);
  await el("clone-mode").onclick();
  assert.equal(el("clone-panel").hidden, false);
});

test("GitHub tree URL defaults clone folder to repository name and preview includes branch and destination", async () => {
  const { el } = setup(new Error("clone_failed"));
  await el("clone-mode").onclick();
  el("clone-repository").value = "https://github.com/acme/widget/tree/feature%2Fnew-ui";
  await el("clone-repository").oninput();
  assert.equal(el("clone-name").value, "widget");
  assert.match(el("clone-preview").textContent, /feature\/new-ui/);
  assert.match(el("clone-preview").textContent, /C:\/work\\widget/);
});

test("manual clone folder name survives subsequent validation", async () => {
  const { el } = setup(new Error("clone_failed"));
  await el("clone-mode").onclick();
  el("clone-repository").value = "https://github.com/acme/widget";
  await el("clone-repository").oninput();
  el("clone-name").value = "my-widget";
  await el("clone-name").oninput();
  el("clone-repository").value = "https://github.com/acme/widget/tree/feature";
  await el("clone-repository").oninput();
  assert.equal(el("clone-name").value, "my-widget");
});
