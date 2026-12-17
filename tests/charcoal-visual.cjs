// After `npm run build` in app, run `node --test tests/charcoal-visual.cjs` from the repo root.
// Requires Playwright with BrowserContext.routeWebSocket: set PLAYWRIGHT_MODULE to the local module path
// if `require("playwright")` cannot resolve it.
// Requires a local Chromium browser separately: set PLAYWRIGHT_EXECUTABLE to its executable
// path (Chromium or Edge) if Playwright-managed Chromium is unavailable.
// Optionally set CHARCOAL_SCREENSHOTS to an output directory.
const assert = require("node:assert/strict");
const { once } = require("node:events");
const { mkdir, readFile } = require("node:fs/promises");
const { createServer } = require("node:http");
const { extname, join, resolve, sep } = require("node:path");
const { after, before, test } = require("node:test");
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");

const dist = resolve(__dirname, "../app/ui/dist");
const mimeTypes = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
};
const server = createServer(async (request, response) => {
  const path = resolve(dist, `.${request.url === "/" ? "/index.html" : request.url}`);
  if (path.startsWith(dist + sep)) {
    try {
      const contents = await readFile(path);
      response.writeHead(200, { "Content-Type": mimeTypes[extname(path)] || "application/octet-stream" });
      response.end(contents);
      return;
    } catch (error) {
      if (error.code !== "ENOENT" && error.code !== "EISDIR") {
        response.writeHead(500).end();
        return;
      }
    }
  }
  response.writeHead(404).end();
});

let browser;
before(async () => {
  await readFile(join(dist, "index.html"));
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_EXECUTABLE });
});
after(async () => {
  try {
    await browser?.close();
  } finally {
    if (server.listening) await new Promise(resolve => server.close(resolve));
  }
});

function project(id, name, stackBadges, instanceNames, runningCount, status) {
  return {
    id, name, path: `C:\\dev\\${id}`, stackBadges, instanceNames,
    instanceCount: instanceNames.length, runningCount, status, lastRunUnixSeconds: null,
  };
}

const empty = { projects: [], totalCount: 0, runningCount: 0, cpuPercent: 0, memoryBytes: 0 };
const populated = {
  projects: [
    {
      ...project("orbit", "Orbit workspace", ["Vite", "Node"], ["Frontend", "Mobile app", "API"], 2, "running"),
      lastRunUnixSeconds: new Date().setHours(9, 37, 0, 0) / 1000,
    },
    project("pocket", "Pocket mobile", ["Expo"], ["Expo server"], 0, "stopped"),
    project("docs", "Docs site", ["Vite"], ["Docs preview"], 0, "starting"),
    project("api-playground", "API playground", ["Node"], ["API sandbox"], 0, "stopped"),
  ],
  totalCount: 4, runningCount: 2, cpuPercent: 6.4, memoryBytes: 386 * 1048576,
};

async function openProjects(t, snapshot, state = "ready", responses = {}) {
  const origin = `http://127.0.0.1:${server.address().port}`;
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: "block" });
  t.after(() => context.close());
  const blockedRequests = [];
  await context.route(/^https?:\/\//, route => {
    const url = route.request().url();
    // This static server never redirects.
    if (new URL(url).origin === origin) return route.continue();
    blockedRequests.push(url);
    return route.abort();
  });
  await context.routeWebSocket(/.*/, route => {
    blockedRequests.push(route.url());
    route.close({ code: 1008, reason: "WebSockets are blocked in browser tests" });
  });
  t.after(() => assert.deepEqual(blockedRequests, [], "unexpected browser HTTP or WebSocket requests"));
  const page = await context.newPage();
  page.setDefaultTimeout(3000);
  const pageErrors = [];
  page.on("pageerror", error => pageErrors.push(error.message));
  t.after(() => assert.deepEqual(pageErrors, [], "uncaught frontend errors"));
  await page.addInitScript(({ snapshot, state, responses }) => {
    let nextEventId = 0;
    let resolveLoading;
    const loading = new Promise(resolve => { resolveLoading = resolve; });
    const callbacks = new Map();
    const listeners = new Map();
    const pending = new Map();
    const defer = key => {
      let resolve;
      let reject;
      const promise = new Promise((done, fail) => { resolve = done; reject = fail; });
      pending.set(key, { resolve, reject, promise });
      return promise;
    };
    const fixture = window.projectsFixture = {
      calls: 0,
      requests: [],
      finish(next = snapshot) { snapshot = next; state = "ready"; resolveLoading(snapshot); },
      setResponse(command, value) { responses[command] = { value }; },
      emit(event, payload) {
        const callback = listeners.get(event);
        if (!callback) throw new Error(`No listener for ${event}`);
        callbacks.get(callback)({ event, id: callback, payload });
      },
      resolve(command, value, index) {
        const key = index === undefined ? [...pending.keys()].find(candidate => candidate.startsWith(`${command}:`)) : `${command}:${index}`;
        const request = pending.get(key);
        if (!request) throw new Error(`No deferred request for ${command}${index === undefined ? "" : `:${index}`}`);
        request.resolve(value); pending.delete(key);
        return request.promise;
      },
      reject(command, error, index) {
        const key = `${command}:${index}`;
        const request = pending.get(key);
        if (!request) throw new Error(`No deferred request for ${key}`);
        request.reject(error); pending.delete(key);
      },
    };
    window.__TAURI_INTERNALS__ = {
      transformCallback(callback) {
        callbacks.set(++nextEventId, callback);
        return nextEventId;
      },
      async invoke(command, args) {
        fixture.requests.push({ command, args });
        if (Object.hasOwn(responses, command)) {
          let response = responses[command];
          if (response.byRepository) {
            if (!Object.hasOwn(response.byRepository, args.repository)) {
              throw new Error(`Unmocked repository for ${command}: ${args.repository}`);
            }
            response = response.byRepository[args.repository];
          }
          const { value, error, deferred, sequence } = response;
          const requestIndex = fixture.requests.filter(request => request.command === command).length - 1;
          if (sequence) {
            const next = sequence.shift();
            if (!next) throw new Error(`Unexpected extra ${command}`);
            if ("error" in next) throw next.error;
            if (!next.deferred) return next.value;
            return defer(`${command}:${requestIndex}`);
          } else {
            if (error) throw error;
            if (!deferred) return value;
          }
          return defer(`${command}:${requestIndex}`);
        }
        switch (command) {
          case "plugin:event|listen": listeners.set(args.event, args.handler); return args.handler;
          case "close_handshake_ready": return null;
          case "app_settings_get": return { defaultAddProjectFolder: null };
          case "projects_list":
            fixture.calls++;
            if (state === "error") throw { code: "load_failed" };
            return state === "loading" ? loading : snapshot;
          case "github_clone_cancel":
            {
              const key = [...pending.keys()].find(candidate => candidate.startsWith("github_clone_start:"));
              const request = pending.get(key);
              if (request) request.reject({ code: "clone_cancelled" });
              if (key) pending.delete(key);
            }
            return true;
          default: throw new Error(`Unmocked Tauri command: ${command}`);
        }
      },
    };
  }, { snapshot, state, responses });
  await page.goto(`${origin}/`);
  await page.waitForFunction(() => window.projectsFixture.calls > 0);
  return page;
}

function checkLayout() {
  const failures = [];
  function check(condition, message) {
    if (!condition) failures.push(message);
  }
  async function bounds(label, locator, expected, tolerance = 3) {
    const count = await locator.count();
    check(count <= 1, `${label} should be unique; found ${count}`);
    if (count > 1) return;
    if (!await locator.isVisible()) {
      check(false, `${label} should be visible`);
      return;
    }
    const box = await locator.boundingBox();
    check(box, `${label} should be visible`);
    if (!box) return;
    for (const [property, target] of Object.entries(expected)) {
      const actual = box[property];
      check(Math.abs(actual - target) <= tolerance, `${label} ${property}: ${actual}, expected ${target} ±${tolerance}`);
    }
  }
  return {
    bounds,
    check,
    done() { assert.ok(failures.length === 0, `\n${failures.join("\n")}`); },
  };
}

async function screenshot(page, name) {
  const directory = process.env.CHARCOAL_SCREENSHOTS;
  if (!directory) return;
  await mkdir(directory, { recursive: true });
  await page.screenshot({ path: join(directory, `${name}.png`), timeout: 15000 });
}

// Geometry is measured against the Projects page in docs/StackPad UI.fig at 1440×900.
const statePanel = { x: 272, y: 174, width: 1140, height: 302 };
const projectsPanel = page => page.locator("#projects-region");
const projectSearch = page => page.getByRole("searchbox", { name: /search projects or instances/i });

test("empty Projects and shared shell match the Ember reference", async t => {
  const page = await openProjects(t, empty);
  const panel = projectsPanel(page);
  const sidebar = page.getByRole("complementary", { name: "Primary navigation" });
  const add = sidebar.getByRole("button", { name: /add project/i });
  await panel.getByRole("heading", { name: /no projects yet/i }).waitFor();
  const { bounds, check, done } = checkLayout();
  await bounds("empty panel", panel, statePanel);
  await bounds("empty action", panel.getByRole("button", { name: /add.*project/i }), { x: 750, y: 378, width: 184, height: 36 });
  check(!await page.getByText("CPU usage", { exact: true }).isVisible(), "empty Projects should hide summary cards");
  check(!await page.getByText(/projects stay on your machine/i).isVisible(), "empty Projects should hide the privacy line");
  await bounds("sidebar", sidebar, { x: 0, y: 0, width: 244, height: 900 }, 1);
  const logo = sidebar.getByRole("link", { name: "StackPad home" }).locator("img");
  await bounds("sidebar logo", logo, { width: 28, height: 28 }, 1);
  if (await logo.count() === 1) {
    check(await logo.evaluate(image => image.complete && image.naturalWidth > 0), "sidebar logo should load");
  }
  await bounds("Projects navigation", sidebar.getByRole("button", { name: "Projects", exact: true }), { y: 66, height: 36 }, 1);
  await bounds("sidebar add action", add, { x: 16, y: 848, width: 212, height: 36 });
  await bounds("search frame", page.locator(".search-box"), { x: 569, y: 13, width: 350, height: 32 }, 1);
  check(await projectSearch(page).isVisible(), "searchbox should be visible");
  await bounds("workspace status footer", page.getByRole("contentinfo", { name: "Workspace status" }), { x: 244, y: 866, width: 1196, height: 34 }, 1);
  await screenshot(page, "projects-empty");
  if (await add.isVisible()) {
    await add.click();
    check(await page.getByRole("heading", { name: "Add project", exact: true }).isVisible(), "sidebar add action should open Add Project");
    await page.getByRole("button", { name: /back to projects/i }).click();
    check(await panel.getByRole("heading", { name: /no projects yet/i }).isVisible(), "Back to Projects should restore the empty state");
  }
  done();
});

test("populated Projects shows live rows, bounded summary and stable row actions", async t => {
  const page = await openProjects(t, populated);
  const panel = projectsPanel(page);
  const running = panel.getByRole("row", { name: /Orbit workspace/ });
  const stopped = panel.getByRole("row", { name: /Pocket mobile/ });
  await running.waitFor();
  const { bounds, check, done } = checkLayout();
  const sidebar = page.getByRole("complementary", { name: "Primary navigation" });
  await bounds("first live run", sidebar.getByRole("button", { name: /orbit workspace|frontend/i }).first(), { x: 16, y: 218, width: 212, height: 60 });
  check(await sidebar.getByRole("button", { name: /pocket mobile|expo server/i }).count() === 0, "sidebar should omit stopped runs");
  check(await page.getByRole("contentinfo").getByText(/2 instances running/i).isVisible(), "footer should show the snapshot running count");
  const stats = page.getByRole("region", { name: "Project summary" }).getByRole("article");
  check(await stats.count() === 4, "populated Projects should show four summary cards");
  for (const [index, [label, value]] of [["Saved projects", "4"], ["Running instances", "2"], ["CPU usage", "6.4%"], ["Memory", "386"]].entries()) {
    const card = stats.filter({ hasText: label });
    await bounds(`${label} summary card`, card, { x: 272 + index * 289, y: 174, width: 273, height: 95 });
    if (await card.count() === 1) check((await card.innerText()).includes(value), `${label} summary should show ${value} from the snapshot`);
  }
  await bounds("Saved projects panel", panel, { x: 272, y: 291, width: 1140 });
  check(await panel.getByRole("heading", { name: "Saved projects" }).isVisible(), "Saved projects panel should have a heading");
  await bounds("first project row", running, { height: 82 });
  const runningActions = running.getByRole("cell").last();
  const stoppedActions = stopped.getByRole("cell").last();
  const stop = runningActions.getByRole("button", { name: /^stop\b/i });
  const run = stoppedActions.getByRole("button", { name: /^run\b/i });
  await bounds("Stop action slot", stop, { width: 79, height: 36 });
  await bounds("Run action slot", run, { width: 79, height: 36 });
  const stopBox = await stop.isVisible() ? await stop.boundingBox() : null;
  const runBox = await run.isVisible() ? await run.boundingBox() : null;
  if (stopBox && runBox) {
    for (const property of ["x", "width", "height"]) {
      check(Math.abs(stopBox[property] - runBox[property]) <= 1, `Run and Stop should have the same ${property}`);
    }
  }
  for (const [actions, state] of [[runningActions, "running"], [stoppedActions, "stopped"]]) {
    check(await actions.getByRole("button").count() === 3, `${state} row should have one Run/Stop slot, Open and Delete`);
    for (const name of [/^open\b/i, /^(delete|remove)\b/i]) {
      const button = actions.getByRole("button", { name });
      await bounds(`${state} row ${name} icon button`, button, { width: 36, height: 36 });
      if (await button.count() === 1) {
        check(await button.locator("svg, img").count() > 0, `${state} row ${name} should have an icon`);
        check((await button.innerText()).trim() === "", `${state} row ${name} should use an icon with an accessible name`);
      }
    }
  }
  await screenshot(page, "projects-full");
  done();
});

test("Projects keeps the sidebar Add project button near the bottom with many active runs", async t => {
  const projects = Array.from({ length: 12 }, (_, index) =>
    project(`app-${index}`, `Workbench ${index + 1}`, ["Vite"], ["Frontend"], 1, "running"));
  const page = await openProjects(t, { ...populated, projects, totalCount: 12, runningCount: 12 });
  const sidebar = page.getByRole("complementary", { name: "Primary navigation" });
  const add = sidebar.getByRole("button", { name: "Add project", exact: true });
  await sidebar.getByRole("button", { name: /Workbench 12/ }).waitFor();
  const headerAdd = page.getByRole("main").getByRole("button", { name: "Add project", exact: true });
  assert.ok(await headerAdd.isVisible());
  const colors = element => {
    const style = getComputedStyle(element);
    return [style.backgroundColor, style.color];
  };
  assert.deepEqual(await add.evaluate(colors), await headerAdd.evaluate(colors), "both Add project buttons should use the same colors");

  for (const { width, height } of [{ width: 1440, height: 900 }, { width: 960, height: 480 }, { width: 720, height: 480 }]) {
    await page.setViewportSize({ width, height });
    const layout = checkLayout();
    await layout.bounds("sidebar add action", add, { y: height - 52, height: 36 }, 1);
    layout.done();
  }
  await add.click();
  await page.getByRole("heading", { name: "Add project", exact: true }).waitFor();
  await page.getByRole("button", { name: /back to projects/i }).click();
  assert.ok(await add.evaluate(element => element === document.activeElement));
});

test("search matches instance names and enters and leaves the no-results state", async t => {
  const page = await openProjects(t, populated);
  const panel = projectsPanel(page);
  const search = projectSearch(page);
  const orbit = panel.getByRole("row", { name: /Orbit workspace/ });
  const pocket = panel.getByRole("row", { name: /Pocket mobile/ });
  await orbit.waitFor();
  await page.keyboard.press("Control+k");
  assert.equal(await search.evaluate(input => input === document.activeElement), true, "Ctrl+K should focus search");
  await search.fill("expo server");
  assert.equal(await pocket.isVisible(), true, "instance name should match its project");
  assert.equal(await orbit.isVisible(), false, "unmatched project should be filtered out");
  await search.fill("rust workspace");
  const { bounds, check, done } = checkLayout();
  check(await panel.getByRole("heading", { name: /no matching projects/i }).isVisible(), "unmatched query should show a no-results state");
  check(!await panel.getByRole("table").isVisible(), "no-results state should hide the project table");
  check(!await page.getByText("CPU usage", { exact: true }).isVisible(), "no-results state should hide summary cards");
  await bounds("no-results panel", panel, statePanel);
  await screenshot(page, "projects-no-results");
  await search.clear();
  check(await orbit.isVisible() && await pocket.isVisible(), "clearing search should restore all projects");
  done();
});

test("loading Projects has a dedicated panel and resolves to empty", async t => {
  const page = await openProjects(t, empty, "loading");
  const panel = projectsPanel(page);
  const { bounds, check, done } = checkLayout();
  check(await panel.getByRole("heading", { name: /loading projects/i }).isVisible(), "pending IPC should show a loading heading");
  check(!await panel.getByRole("button").isVisible(), "loading panel should not offer an action");
  await bounds("loading panel", panel, statePanel);
  await screenshot(page, "projects-loading");
  await page.evaluate(() => window.projectsFixture.finish());
  await panel.getByRole("heading", { name: /no projects yet/i }).waitFor();
  done();
});

test("Projects load error shows an in-panel Retry that recovers", async t => {
  const page = await openProjects(t, empty, "error");
  const panel = projectsPanel(page);
  const retry = page.getByRole("button", { name: "Retry", exact: true });
  await retry.waitFor();
  const { bounds, check, done } = checkLayout();
  check(await panel.getByRole("heading", { name: /could not (be )?load(ed)?(?: projects)?/i }).isVisible(), "failed IPC should show a project load error heading");
  await bounds("load error panel", panel, statePanel);
  await bounds("in-panel Retry", panel.getByRole("button", { name: "Retry", exact: true }), { x: 750, y: 378, width: 184, height: 36 });
  await screenshot(page, "projects-error");
  // Change the IPC response in the same turn as the real Retry handler, before periodic polling can recover.
  const invoked = await retry.evaluate(button => {
    const before = window.projectsFixture.calls;
    window.projectsFixture.finish();
    button.click();
    return window.projectsFixture.calls > before;
  });
  check(invoked, "Retry should issue a new projects_list request");
  await panel.getByRole("heading", { name: /no projects yet/i }).waitFor();
  done();
});

test("Projects fits normal and minimum windows without document horizontal overflow", async t => {
  const page = await openProjects(t, populated);
  await projectsPanel(page).getByRole("row", { name: /Orbit workspace/ }).waitFor();
  const { check, done } = checkLayout();
  for (const [width, height] of [[1100, 720], [720, 480]]) {
    await page.setViewportSize({ width, height });
    const scrollWidth = await page.evaluate(() => document.documentElement.scrollWidth);
    check(scrollWidth === width, `${width}×${height}: document scroll width is ${scrollWidth}`);
    await screenshot(page, `projects-${width}x${height}`);
  }
  done();
});

test("Add project hides Detected setup until a local folder is detected", async t => {
  const page = await openDesktop(t);
  await openAdd(page);
  const setup = page.locator("#detected-setup");
  assert.equal(await setup.isVisible(), false, "empty Local folder screen should hide the entire Detected setup box");
  assert.equal(await button(addScreen(page), "Open local HTML").isVisible(), true, "local HTML control remains available");
  assert.equal(await button(addScreen(page), "Browse folder").isVisible(), true, "folder picker remains available");
  await button(addScreen(page), "Browse folder").click();
  await setup.getByRole("heading", { name: "Detected setup", exact: true }).waitFor();
  assert.equal(await setup.isVisible(), true, "successful folder detection should show Detected setup");
  assert.equal(await setup.locator(".setup-card").count(), 2, "detected instances should remain reviewable");
  assert.equal(await saveProject(page).isVisible(), true, "save control remains available for the detected draft");
});

test("Add project keeps folder detection failure visible and retries successfully", async t => {
  const page = await openDesktop(t, {
    add_project_pick_folder: { sequence: [
      { error: { code: "detection_failed" } },
      { value: draft },
    ] },
  });
  await openAdd(page);
  const add = addScreen(page);
  const setup = page.locator("#detected-setup");
  const error = page.locator("#draft-error");

  await button(add, "Browse folder").click();
  await error.waitFor({ state: "visible" });
  assert.equal(await error.textContent(), "Could not read project metadata. Check folder permissions and try again.");
  assert.equal(await setup.isVisible(), false, "failed detection must not show Detected setup");
  assert.equal(await button(add, "Browse folder").isEnabled(), true, "Browse folder remains available for retry");
  assert.equal(await button(add, "Open local HTML").isEnabled(), true, "Open local HTML remains available after failure");

  await button(add, "Browse folder").click();
  await setup.getByRole("heading", { name: "Detected setup", exact: true }).waitFor();
  assert.equal(await setup.isVisible(), true, "successful retry should show Detected setup");
  assert.equal(await error.isVisible(), false, "successful retry should clear the detection error");
  assert.equal((await calls(page, "add_project_pick_folder")).length, 2, "retry should invoke folder picking again");
});

const root = "C:\\dev\\orbit";
const repository = "https://github.com/acme/orbit/tree/preview";
const expoUrl = "exp://192.0.2.8:8081";
const draft = {
  folder: root,
  instances: [
    { name: "Frontend", workingDir: "apps\\web", executable: "npm", args: ["run", "dev"], stack: "vite", selected: true },
    { name: "Backend API", workingDir: "apps\\api", executable: "npm", args: ["run", "dev"], stack: "node", selected: true },
  ],
};
const detail = {
  id: "orbit", name: "Orbit workspace", path: root, status: "running", uptimeSeconds: 1122,
  instances: [
    { id: "web", name: "Frontend", stack: "Vite", command: "npm run dev", state: "running", loopbackPort: 5173,
      metrics: { cpuPercent: 2.3, workingSetBytes: 148 * 1048576 }, exitCode: null, canOpenBrowser: true, environmentAvailable: true, expoUrl: null, expoQr: null },
    { id: "api", name: "Backend API", stack: "Node", command: "npm run dev", state: "failed", loopbackPort: null,
      metrics: null, exitCode: 1, canOpenBrowser: false, environmentAvailable: true, expoUrl: null, expoQr: null },
    { id: "mobile", name: "Mobile app", stack: "Expo", command: "npx expo start", state: "running", loopbackPort: 8081,
      metrics: { cpuPercent: 4.1, workingSetBytes: 238 * 1048576 }, exitCode: null, canOpenBrowser: true, environmentAvailable: false,
      expoUrl, expoQr: { size: 21, modules: Array.from({ length: 441 }, (_, i) => i % 3 === 0) } },
  ],
};
const noEnvironment = { exists: false, hasEnv: false, gitTracking: "unknown", entries: [] };
const desktopResponses = {
  app_settings_get: { value: { defaultAddProjectFolder: "C:\\dev" } },
  app_settings_open_logs_folder: { value: null },
  project_detail: { value: detail },
  instance_settings_get: { value: { command: { executable: "npm", args: ["run", "dev"] }, workingDirectory: `${root}\\apps\\web`, flags: ["--host"], manualUrl: "http://localhost:5173" } },
  instance_environment_example: { value: { ...noEnvironment, hasEnv: true, gitTracking: "tracked" } },
  environment_file_preview: { value: { path: `${root}\\apps\\web\\.env`, exists: true, revision: "revision-1" } },
  environment_profile_names: { value: ["Default", "Staging"] },
  instance_environment_profile: { value: null },
  environment_migration_sources: { value: { encryptedDefault: false, legacyOverrides: false } },
  vault_get_state: { value: { configured: true, unlocked: false } },
  default_environment_keys: { value: ["VITE_API_URL"] },
  environment_file_save: { value: null },
  instance_logs: { value: [{ stream: "stderr", timestamp: "1760000000000", errorLooking: true, text: "listen EADDRINUSE: address already in use :::3001" }] },
  instance_log_available: { value: true },
  add_project_pick_folder: { value: draft },
  project_instance_detect: { value: draft },
  draft_environment_example: { value: noEnvironment },
  draft_environment_file_preview: { value: { path: `${root}\\.env`, exists: false, revision: "missing" } },
  dependency_setup_preview: { value: [] },
  project_add: { value: "orbit" },
  project_instance_add: { value: "api" },
};

const button = (scope, name) => scope.getByRole("button", { name, exact: typeof name === "string" });
const addScreen = page => page.locator("#add-project-page");
const inspector = page => page.getByRole("region", { name: "Selected instance" });
const saveProject = page => button(addScreen(page), "Save project");

function openDesktop(t, responses = {}) {
  return openProjects(t, populated, "ready", { ...desktopResponses, ...responses });
}

async function openDetail(page) {
  await button(projectsPanel(page), "Open Orbit workspace").click();
  await page.getByRole("heading", { name: "Orbit workspace", exact: true }).waitFor();
}

async function openAdd(page) {
  await button(page.getByRole("complementary", { name: "Primary navigation" }), "Add project").click();
  await addScreen(page).getByRole("heading", { name: "Add project", exact: true }).waitFor();
}

async function openEnvironment(page) {
  await openDetail(page);
  await inspector(page).getByRole("tab", { name: "Environment" }).click();
  await page.getByLabel("Variable value 1", { exact: true }).waitFor();
  return inspector(page).getByRole("tabpanel", { name: "Environment" });
}

function calls(page, command) {
  return page.evaluate(command => window.projectsFixture.requests
    .filter(request => request.command === command).map(request => request.args), command);
}

const captionResponses = {
  window_control: { value: null },
  window_control_state: { value: false },
  window_control_bounds: { value: null },
};

test("caption buttons are flat and flush at normal and minimum window sizes", async t => {
  const page = await openProjects(t, empty, "ready", captionResponses);
  const layout = checkLayout();
  const names = ["Minimize", "Maximize", "Close"];
  for (const [width, height] of [[1100, 720], [720, 480]]) {
    await page.setViewportSize({ width, height });
    await layout.bounds(`${width}px titlebar`, page.locator(".topbar"), { y: 0, height: 57 }, 0);
    for (const [index, name] of names.entries()) {
      const control = button(page, name);
      const label = `${width}px ${name}`;
      await layout.bounds(label, control, { x: width - 46 * (names.length - index), y: 0, width: 46, height: 57 }, 0);
      const style = await control.evaluate(element => {
        const css = getComputedStyle(element);
        return { background: css.backgroundColor, border: css.borderWidth, radius: css.borderRadius, shadow: css.boxShadow };
      });
      layout.check(style.background === "rgba(0, 0, 0, 0)" && style.border === "0px"
        && style.radius === "0px" && style.shadow === "none", `${label} should blend into the titlebar at rest`);
    }
  }
  for (const name of names) {
    const glyph = button(page, name).locator("svg");
    const box = await glyph.boundingBox();
    layout.check(box && box.width >= 10 && box.width <= 12 && box.height >= 10 && box.height <= 12,
      `${name} SVG should fit a 10–12px box`);
    const ink = await glyph.evaluate(svg => {
      const box = svg.getBBox();
      const scale = svg.getScreenCTM();
      return Math.max(box.width * scale.a, box.height * scale.d);
    });
    layout.check(ink >= 8.5 && ink <= 11, `${name} glyph should be about 10px, measured ${ink}px`);
  }
  layout.done();
});

const shareOrigin = "http://127.0.0.1:5173";
const shareUrl = "https://orbit-example.trycloudflare.com";
const shareGeneration = 73;
const shareGuard = "12@127.0.0.1:5173";

async function openShare(page) {
  await openDetail(page);
  await button(page.locator("#detail-instances"), "Frontend").click();
  const tab = inspector(page).getByRole("tab", { name: /share/i });
  await tab.waitFor();
  await tab.click();
  const pane = inspector(page).getByRole("tabpanel", { name: /share/i });
  await pane.waitFor();
  return pane;
}

test("leaving Share hides its panel synchronously when Logs, Settings, or Environment is clicked", async t => {
  for (const [id, label] of [["logs-tab", "Logs"], ["settings-tab", "Settings"], ["environment-tab", "Environment"]]) {
    const page = await openDesktop(t, {
      share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
    });
    await openShare(page);
    const result = await page.evaluate(id => {
      const tab = document.getElementById(id);
      tab.click();
      return {
        selected: tab.getAttribute("aria-selected"),
        shareHidden: document.querySelector("#share-panel").hidden,
      };
    }, id);
    assert.equal(result.selected, "true", `${label} click handler should select its tab`);
    assert.equal(result.shareHidden, true, `${label} click handler should hide Share immediately, before polling`);
  }
});

for (const [width, height] of [[1440, 900], [1100, 720], [720, 480]]) {
  test(`Share tab stays alongside visible tabs at ${width}×${height}`, async t => {
    const page = await openDesktop(t, {
      share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
    });
    await page.setViewportSize({ width, height });
    await openDetail(page);
    await button(page.locator("#detail-instances"), "Frontend").click();
    const share = inspector(page).getByRole("tab", { name: "Share", exact: true });
    await share.waitFor();
    await page.locator("#logs-tab").scrollIntoViewIfNeeded();
    const geometry = await page.locator("#inspector-tabs").evaluate(strip => {
      const rect = element => {
        const { left, right, top, bottom } = element.getBoundingClientRect();
        return { left, right, top, bottom };
      };
      const tabs = [...strip.querySelectorAll('[role="tab"]')];
      const share = tabs.find(tab => tab.id === "share-tab");
      const preceding = tabs.slice(0, tabs.indexOf(share)).filter(tab =>
        tab.getClientRects().length && getComputedStyle(tab).visibility === "visible");
      return {
        strip: rect(strip), share: rect(share), previous: rect(preceding.at(-1)),
        logs: rect(strip.querySelector("#logs-tab")), settings: rect(strip.querySelector("#settings-tab")),
        viewport: { right: innerWidth, bottom: innerHeight },
      };
    });
    const layout = checkLayout();
    layout.check(await share.isVisible(), "Share should be visible");
    const gap = geometry.share.left - geometry.previous.right;
    const referenceGap = geometry.settings.left - geometry.logs.right;
    layout.check(Math.abs(gap - referenceGap) <= 1,
      `Share gap ${gap}px should match Logs→Settings gap ${referenceGap}px`);
    layout.check(geometry.share.left >= geometry.strip.left && geometry.share.right <= Math.min(geometry.strip.right, geometry.viewport.right)
      && geometry.share.top >= geometry.strip.top && geometry.share.bottom <= Math.min(geometry.strip.bottom, geometry.viewport.bottom),
    "Share should fit within the visible tab strip and viewport");
    await share.click();
    layout.check(await inspector(page).getByRole("tabpanel", { name: "Share" }).isVisible(), "selecting Share should open its panel");
    layout.done();
  });
}

test("Share build Off explains public access and origin; named Start is one-click consent", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
    share_start: { value: { status: "starting", origin: shareOrigin, generation: shareGeneration } },
  });
  const pane = await openShare(page);
  assert.match(await pane.innerText(), /anyone with the link/i, "Off should explain public link access before Start");
  assert.ok(await pane.getByText("Anyone with the link can access this build while sharing is on. The link may include your public IP address.", { exact: true }).isVisible(), "Off should disclose public link access and public IP exposure before Start");
  assert.ok(await pane.getByText(shareOrigin, { exact: true }).isVisible(), "Off should show the local origin");
  assert.deepEqual(await calls(page, "share_start"), [], "opening Share must not start a public tunnel");

  const start = button(pane, "Share build");
  assert.equal(await pane.getByRole("checkbox").count(), 0, "public-link notice replaces a separate consent checkbox");
  assert.equal(await inspector(page).getByRole("tab", { name: "Share", exact: true }).count(), 1, "Share tab uses the approved label");
  assert.equal(await start.isEnabled(), true, "visible access notice plus Start is sufficient consent");
  assert.deepEqual(await calls(page, "share_start"), [], "no start before the explicit control activation");
  await start.focus();
  assert.deepEqual(await calls(page, "share_start"), [], "focus alone must not start sharing");
  await page.keyboard.press("Enter");
  assert.deepEqual(await calls(page, "share_start"), [{
    projectId: "orbit", instanceId: "web", consent: true, startGuard: shareGuard,
  }], "only explicit consented Start may invoke the guarded start command");
});

test("Share Off panel ends at its action row with only normal bottom padding", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
  });
  const pane = await openShare(page);
  for (const [width, height] of [[1440, 900], [720, 480]]) {
    await page.setViewportSize({ width, height });
    const measurement = await pane.evaluate(panel => {
      const panelRect = panel.getBoundingClientRect();
      const contentRect = panel.querySelector(".share-action-row").getBoundingClientRect();
      return {
        gap: panelRect.bottom - contentRect.bottom,
        padding: Number.parseFloat(getComputedStyle(panel).paddingBottom),
      };
    });
    assert.ok(Math.abs(measurement.gap - measurement.padding) <= 1,
      `${width}×${height}: panel should end after Share content with ${measurement.padding}px bottom padding, got ${measurement.gap}px`);
    assert.equal(await button(pane, "Share build").evaluate(element => element.getBoundingClientRect().height), 36,
      `${width}×${height}: Share build button keeps its fixed height`);
  }
});

test("Share build Failed Try again starts the current guarded generation only on explicit activation", async t => {
  const page = await openDesktop(t, {
    share_status: { value: {
      status: "failed", origin: shareOrigin, generation: shareGeneration,
      startGuard: shareGuard, error: "The tunnel could not start.",
    } },
    share_start: { value: { status: "starting", origin: shareOrigin, generation: shareGeneration + 1 } },
    share_stop: { value: { status: "off", origin: shareOrigin } },
  });
  const pane = await openShare(page);
  const retry = button(pane, "Try again");
  await retry.waitFor();
  assert.match(await pane.innerText(), /Sharing couldn’t start\. Your build is still running\./,
    "Failed should retain its prior error before an explicit mutation");
  assert.deepEqual(await calls(page, "share_start"), [], "opening Failed Share must not start a tunnel");

  await retry.click();
  assert.deepEqual(await calls(page, "share_start"), [{
    projectId: "orbit", instanceId: "web", consent: true, startGuard: shareGuard,
  }], "Try again must issue exactly one consented start guarded by current selection state");
  await pane.getByRole("status").getByText(/Starting/).waitFor();
  assert.match(await pane.innerText(), /Starting/,
    "successful retry should replace Failed with the new Starting generation");
  await button(pane, /cancel/i).click();
  assert.deepEqual(await calls(page, "share_stop"), [{
    projectId: "orbit", instanceId: "web", expectedGeneration: shareGeneration + 1,
  }], "Starting must carry the generation returned by the successful retry");
  assert.deepEqual(await calls(page, "share_status"), [{ projectId: "orbit", instanceId: "web" }],
    "retry must not substitute a status refresh for the guarded start");
});

test("Share provider rate limit shows fixed retry guidance without exposing IPC details", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
    share_start: { value: {
      status: "failed", origin: shareOrigin, generation: shareGeneration,
      reason: "share_provider_rate_limited",
    } },
  });
  const pane = await openShare(page);
  await button(pane, "Share build").click();
  const guidance = "The sharing provider is limiting requests. Wait a few minutes before trying again. Your build is still running.";
  await pane.getByText(guidance, { exact: true }).waitFor();
  assert.equal(await button(pane, "Try again").count(), 1, "Failed keeps its explicit retry action");
  assert.deepEqual(await calls(page, "share_start"), [{
    projectId: "orbit", instanceId: "web", consent: true, startGuard: shareGuard,
  }], "opening and displaying Failed must not automatically retry");
  assert.doesNotMatch(await pane.innerText(), /share_provider_rate_limited/,
    "provider reason must not leak into UI");

  await page.evaluate(() => window.projectsFixture.setResponse("share_start", {
    status: "failed", origin: "http://127.0.0.1:5173", generation: 74,
    reason: "arbitrary_private_provider_detail",
  }));
  await button(pane, "Try again").click();
  await pane.getByText("Sharing couldn’t start. Your build is still running.", { exact: true }).waitFor();
  assert.doesNotMatch(await pane.innerText(), /arbitrary_private_provider_detail/,
    "unknown provider reasons keep generic copy and remain private");
  assert.equal((await calls(page, "share_start")).length, 2,
    "a second start occurs only after explicit Try again activation");
});

test("Share failures explain known reasons without exposing IPC details or retrying automatically", async t => {
  for (const [reason, guidance] of [
    ["share_start_failed", /couldn’t start.*build is still running/i],
    ["share_invalid_endpoint", /couldn’t verify.*public link/i],
    ["share_unavailable", /sharing is unavailable.*try again/i],
  ]) {
    const privateDetail = `private-${reason}`;
    const page = await openDesktop(t, {
      share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
      share_start: { value: { status: "failed", origin: shareOrigin, generation: shareGeneration, reason, detail: privateDetail } },
    });
    const pane = await openShare(page);
    await button(pane, "Share build").click();
    assert.match(await pane.innerText(), guidance, `${reason} should have distinct actionable guidance`);
    assert.equal(await button(pane, "Try again").count(), 1, `${reason} should retain explicit Try again`);
    assert.equal((await calls(page, "share_start")).length, 1, `${reason} must not auto-retry`);
    assert.doesNotMatch(await pane.innerText(), new RegExp(privateDetail), `${reason} must not expose private detail`);
  }
});

test("Share Start IPC rejection stays sanitized and requires explicit Try again", async t => {
  for (const [code, guidance] of [
    ["share_not_running", /start (?:the )?instance before sharing/i],
    ["share_origin_unavailable", /supported web build.*local (?:http )?url|local (?:http )?url.*supported web build/i],
  ]) {
    const page = await openDesktop(t, {
      share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
      share_start: { error: { code, detail: "private backend detail" } },
    });
    const pane = await openShare(page);
    await button(pane, "Share build").click();
    await pane.getByText(guidance).waitFor();
    assert.doesNotMatch(await pane.innerText(), new RegExp(`${code}|private backend detail|build is still running`));
    assert.equal((await calls(page, "share_start")).length, 1, `${code} must not auto-retry`);
    assert.equal(await button(pane, "Try again").count(), 1, `${code} keeps explicit retry as the only action`);
    assert.equal(await pane.getByRole("button").count(), 1, `${code} exposes no automatic or secondary action`);
    const beforeRefresh = (await calls(page, "share_status")).length;
    await page.evaluate(() => window.projectsFixture.emit("stackpad://app-event", {}));
    await page.waitForFunction(count => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length > count, beforeRefresh);
    assert.match(await pane.innerText(), guidance, `${code} guidance survives an Off refresh`);
    assert.equal(await button(pane, "Try again").count(), 1, `${code} keeps explicit retry after refresh`);
  }
});

test("Share build Retry exposes Cancel before the pending Start completes", async t => {
  const generation = shareGeneration + 1;
  const page = await openDesktop(t, {
    share_status: { sequence: [
      { value: { status: "failed", origin: shareOrigin, generation: shareGeneration, startGuard: shareGuard, error: "The tunnel could not start." } },
      { value: { status: "starting", origin: shareOrigin, generation } },
    ] },
    share_start: { deferred: true },
    share_stop: { deferred: true },
  });
  const pane = await openShare(page);
  await button(pane, "Try again").click();
  assert.deepEqual(await calls(page, "share_start"), [{
    projectId: "orbit", instanceId: "web", consent: true, startGuard: shareGuard,
  }]);
  let startPending = true;
  let stopPending = false;
  try {
    await page.evaluate(() => window.projectsFixture.emit("stackpad://app-event", {}));
    const cancel = button(pane, "Cancel");
    await cancel.waitFor();
    await cancel.click();
    stopPending = true;
    assert.deepEqual(await calls(page, "share_stop"), [{
      projectId: "orbit", instanceId: "web", expectedGeneration: generation,
    }]);
    await page.evaluate(origin => window.projectsFixture.resolve("share_stop", { status: "off", origin }), shareOrigin);
    stopPending = false;
    await pane.getByRole("status").getByText(/Not sharing/).waitFor();
    await page.evaluate(({ origin, generation, url }) => window.projectsFixture.resolve("share_start", {
      status: "live", origin, generation, url,
    }), { origin: shareOrigin, generation, url: shareUrl });
    startPending = false;
    await pane.getByRole("status").getByText(/Not sharing/).waitFor();
    assert.deepEqual(await calls(page, "share_stop"), [{
      projectId: "orbit", instanceId: "web", expectedGeneration: generation,
    }], "late Start must neither resurrect sharing nor issue another Stop");
  } finally {
    if (stopPending) await page.evaluate(origin => window.projectsFixture.resolve("share_stop", { status: "off", origin }), shareOrigin);
    if (startPending) await page.evaluate(({ origin, generation }) => window.projectsFixture.resolve("share_start", { status: "starting", origin, generation }), { origin: shareOrigin, generation });
  }
});

test("Share build pending Cancel disables repeated activation", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "starting", origin: shareOrigin, generation: shareGeneration } },
    share_stop: { deferred: true },
  });
  const pane = await openShare(page);
  const cancel = button(pane, "Cancel");
  await cancel.click();
  try {
    assert.deepEqual(await calls(page, "share_stop"), [{
      projectId: "orbit", instanceId: "web", expectedGeneration: shareGeneration,
    }]);
    assert.equal(await cancel.isDisabled(), true, "Cancel must disable immediately while Stop is pending");
    await cancel.evaluate(element => element.click());
    assert.equal((await calls(page, "share_stop")).length, 1, "repeated activation must not send another Stop");
  } finally {
    await page.evaluate(origin => window.projectsFixture.resolve("share_stop", { status: "off", origin }), shareOrigin);
  }
});

test("Share build failed status refresh preserves pending Retry Starting and Cancel", async t => {
  const generation = shareGeneration + 1;
  const page = await openDesktop(t, {
    share_status: { sequence: [
      { value: { status: "failed", origin: shareOrigin, generation: shareGeneration, startGuard: shareGuard, error: "The tunnel could not start." } },
      { value: { status: "starting", origin: shareOrigin, generation } },
      { deferred: true },
    ] },
    share_start: { deferred: true },
    share_stop: { value: { status: "off", origin: shareOrigin } },
  });
  const pane = await openShare(page);
  await button(pane, "Try again").click();
  try {
    await pane.getByRole("status").getByText(/Starting/).waitFor();
    await page.evaluate(() => window.projectsFixture.emit("stackpad://app-event", {}));
    await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 3);
    await page.evaluate(() => window.projectsFixture.reject("share_status", { code: "refresh_failed" }, 2));
    await pane.getByRole("status").getByText(/Starting/).waitFor();
    await button(pane, "Cancel").click();
    assert.deepEqual(await calls(page, "share_stop"), [{
      projectId: "orbit", instanceId: "web", expectedGeneration: generation,
    }], "Cancel must target the generation exposed before the failed refresh");
    await pane.getByRole("status").getByText(/Not sharing/).waitFor();
  } finally {
    await page.evaluate(({ origin, generation }) => window.projectsFixture.resolve("share_start", { status: "starting", origin, generation }), { origin: shareOrigin, generation });
  }
});

test("Share build ignores a late response after selection changes A→B→A", async t => {
  const page = await openDesktop(t, {
    share_status: { sequence: [{ deferred: true }, { deferred: true }, { deferred: true }] },
  });
  const pane = await openShare(page);
  const instances = page.locator("#detail-instances");
  await button(instances, "Backend API").click();
  await inspector(page).getByRole("tab", { name: "Share", exact: true }).click();
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 2);
  await button(instances, "Frontend").click();
  await inspector(page).getByRole("tab", { name: "Share", exact: true }).click();
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 3);
  await page.evaluate(() => window.projectsFixture.resolve("share_status", {
    status: "live", origin: "http://127.0.0.1:5173", generation: 74, url: "https://fresh-a.trycloudflare.com",
  }, 2));
  const link = pane.getByRole("textbox", { name: "Public share link" });
  await link.waitFor();
  assert.equal(await link.inputValue(), "https://fresh-a.trycloudflare.com");
  await page.evaluate(() => window.projectsFixture.resolve("share_status", {
    status: "live", origin: "http://127.0.0.1:5173", generation: 75, url: "https://b-response.trycloudflare.com",
  }, 1));
  assert.equal(await link.inputValue(), "https://fresh-a.trycloudflare.com");
  await page.evaluate(() => window.projectsFixture.resolve("share_status", {
    status: "live", origin: "http://127.0.0.1:5173", generation: 73, url: "https://original-a.trycloudflare.com",
  }, 0));
  assert.equal(await link.inputValue(), "https://fresh-a.trycloudflare.com");
  assert.deepEqual(await calls(page, "share_start"), []);
  assert.deepEqual(await calls(page, "share_stop"), []);
});

test("Share build same-run status responses delivered out of order keep newest state", async t => {
  const page = await openDesktop(t, {
    share_status: { sequence: [
      { deferred: true }, { deferred: true },
    ] },
  });
  const pane = await openShare(page);
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 2);
  await page.evaluate(() => window.projectsFixture.resolve("share_status", {
    status: "live", origin: "http://127.0.0.1:5173", generation: 74, url: "https://newest.trycloudflare.com",
  }, 1));
  const link = pane.getByRole("textbox", { name: "Public share link" });
  await link.waitFor();
  assert.equal(await link.inputValue(), "https://newest.trycloudflare.com");
  await page.evaluate(() => window.projectsFixture.resolve("share_status", {
    status: "off", origin: "http://127.0.0.1:5173", startGuard: "12@127.0.0.1:5173",
  }, 0));
  assert.equal(await link.inputValue(), "https://newest.trycloudflare.com");
  assert.equal(await button(pane, /^stop sharing$/i).count(), 1);
  assert.deepEqual(await calls(page, "share_start"), []);
  assert.deepEqual(await calls(page, "share_stop"), []);
});

test("Share build Starting badge is yellow without displaying generation and cancel carries it", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
    share_start: { value: { status: "starting", origin: shareOrigin, generation: shareGeneration } },
    share_stop: { value: { status: "off", origin: shareOrigin } },
  });
  const pane = await openShare(page);
  await button(pane, /^(?:Share build|Start sharing)$/).click();
  const status = pane.getByRole("status");
  await status.waitFor();
  assert.equal(await status.innerText(), "Starting");
  assert.equal(await status.evaluate(element => getComputedStyle(element).color), "rgb(242, 204, 131)");
  await button(pane, /cancel/i).click();
  assert.deepEqual(await calls(page, "share_stop"), [{
    projectId: "orbit", instanceId: "web", expectedGeneration: shareGeneration,
  }], "cancel during Starting must stop exactly that generation");
});

test("Share build status refresh during Start keeps the original selection and never auto-stops", async t => {
  const page = await openDesktop(t, {
    share_status: { sequence: [
      { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
      { deferred: true },
      { deferred: true },
    ] },
    share_start: { deferred: true },
  });
  const pane = await openShare(page);
  const consent = pane.getByRole("checkbox");
  if (await consent.count()) await consent.check();
  await button(pane, /^(?:Share build|Start sharing)$/).click();
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 2);
  await page.evaluate(() => window.projectsFixture.resolve("share_status", {
    status: "starting", origin: "http://127.0.0.1:5173", generation: 73,
  }, 1));
  await pane.getByRole("status").getByText(/Starting/).waitFor();
  await page.evaluate(() => window.projectsFixture.emit("stackpad://app-event", {}));
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 3);
  await page.evaluate(() => window.projectsFixture.resolve("share_status", {
    status: "starting", origin: "http://127.0.0.1:5173", generation: 73,
  }, 2));
  await pane.getByRole("status").getByText(/Starting/).waitFor();
  assert.deepEqual(await calls(page, "share_stop"), [], "status refresh must not automatically stop a share");
  await page.evaluate(() => window.projectsFixture.resolve("share_start", {
    status: "starting", origin: "http://127.0.0.1:5173", generation: 73,
  }));
  await pane.getByRole("status").getByText(/Starting/).waitFor();
  assert.deepEqual(await calls(page, "share_stop"), [], "late Start completion after refresh must not automatically stop sharing");
});

test("Share build late Start after explicit Cancel does not issue a second automatic Stop", async t => {
  const page = await openDesktop(t, {
    share_status: { sequence: [
      { value: { status: "off", origin: shareOrigin, startGuard: shareGuard } },
      { value: { status: "starting", origin: shareOrigin, generation: shareGeneration } },
    ] },
    share_start: { deferred: true },
    share_stop: { value: { status: "off", origin: shareOrigin } },
  });
  const pane = await openShare(page);
  const consent = pane.getByRole("checkbox");
  if (await consent.count()) await consent.check();
  await button(pane, /^(?:Share build|Start sharing)$/).click();
  await pane.getByRole("status").getByText(/Starting/).waitFor();
  await button(pane, "Cancel").click();
  assert.equal((await calls(page, "share_stop")).length, 1, "explicit Cancel sends one guarded Stop");
  await pane.getByRole("status").getByText(/Not sharing/).waitFor();
  await page.evaluate(() => window.projectsFixture.resolve("share_start", {
    status: "live", origin: "http://127.0.0.1:5173", generation: 73, url: "https://orbit-example.trycloudflare.com",
  }));
  await pane.getByRole("status").getByText(/Not sharing/).waitFor();
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_stop").length >= 1);
  assert.equal((await calls(page, "share_stop")).length, 1, "late Start must not trigger a duplicate automatic Stop");
});

test("Share build Live stops its generation with one explicit action", async t => {
  const generation = 74;
  const page = await openDesktop(t, {
    share_status: { value: { status: "live", origin: shareOrigin, generation, url: shareUrl } },
    share_stop: { value: { status: "off", origin: shareOrigin } },
  });
  const pane = await openShare(page);
  await button(pane, /^stop sharing$/i).click();
  assert.deepEqual(await calls(page, "share_stop"), [{
    projectId: "orbit", instanceId: "web", expectedGeneration: generation,
  }], "Live Stop must carry the displayed generation in one click");
});

test("Share Live Stop still works after a same-link status refresh", async t => {
  const generation = 74;
  const page = await openDesktop(t, {
    share_status: { sequence: [
      { value: { status: "live", origin: shareOrigin, generation, url: shareUrl } },
      { deferred: true },
    ] },
    share_stop: { value: { status: "off", origin: shareOrigin } },
  });
  const pane = await openShare(page);
  const stop = button(pane, /^stop sharing$/i);
  await stop.waitFor();
  await stop.evaluate(element => { window.originalShareStop = element; });

  await page.evaluate(() => window.projectsFixture.emit("stackpad://app-event", {}));
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 2);
  await page.evaluate(({ origin, generation, url }) => window.projectsFixture.resolve("share_status", {
    status: "live", origin, generation, url,
  }, 1), { origin: shareOrigin, generation, url: shareUrl });
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length === 2);
  await pane.getByRole("textbox", { name: "Public share link" }).waitFor();
  assert.equal(await page.evaluate(() => window.originalShareStop.isConnected), true,
    "same-link status refresh must preserve the original Stop button node");
  assert.equal(await page.evaluate(() => window.originalShareStop === document.querySelector("#share-panel button")), true,
    "the original Stop button remains the active DOM control after refresh");

  await page.evaluate(() => window.originalShareStop.click());
  assert.deepEqual(await calls(page, "share_stop"), [{
    projectId: "orbit", instanceId: "web", expectedGeneration: generation,
  }], "the preserved Live Stop button must still issue its guarded request");
  assert.equal((await calls(page, "share_status")).length, 2, "no extra status request may supersede the refresh");
});

test("Share build Live copies exact URL and announces success for two seconds", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "live", origin: shareOrigin, generation: shareGeneration, url: shareUrl } },
  });
  await page.evaluate(() => {
    window.clipboardWrites = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async value => window.clipboardWrites.push(value) },
    });
  });
  const pane = await openShare(page);
  await page.clock.install({ time: new Date("2024-02-02T08:00:00") });
  await page.clock.pauseAt(new Date("2024-02-02T10:00:00"));
  const before = await page.evaluate(() => ({ href: location.href, storage: { ...localStorage } }));
  const copy = button(pane, "Copy link");
  await copy.focus();
  await page.keyboard.press("Enter");
  assert.deepEqual(await page.evaluate(() => window.clipboardWrites), [shareUrl], "Copy writes the exact public URL");
  await pane.getByRole("button", { name: /copied/i }).waitFor();
  const copied = pane.getByRole("button", { name: /copied/i });
  assert.equal(await copied.evaluate(element => element.querySelector("svg") !== null), true, "success state shows a checkmark icon");
  const size = await copied.boundingBox();
  assert.deepEqual({ width: size.width, height: size.height }, { width: 112, height: 36 }, "success label keeps the fixed Copy slot");
  await page.clock.runFor(1999);
  assert.equal(await pane.getByRole("button", { name: /copied/i }).count(), 1, "success remains visible before two seconds");
  await page.clock.runFor(1);
  await copy.waitFor();
  assert.equal(await copy.innerText(), "Copy link", "success returns to Copy link after two seconds");
  assert.deepEqual(await page.evaluate(() => ({ href: location.href, storage: { ...localStorage } })), before,
    "Copy must not navigate or persist the public URL");
  assert.deepEqual(await calls(page, "share_start"), [], "Copy must not start a tunnel");
});

test("Share copy failure stays retryable and a later successful copy clears guidance", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "live", origin: shareOrigin, generation: shareGeneration, url: shareUrl } },
  });
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", {
    configurable: true, value: { writeText: async () => { throw new Error("private clipboard detail"); } },
  }));
  const pane = await openShare(page);
  const copy = button(pane, "Copy link");
  await copy.click();
  await pane.getByRole("alert").getByText(/could not copy.*try again/i).waitFor();
  assert.equal(await button(pane, "Copy link").count(), 1, "failure leaves Copy link available for retry");
  assert.doesNotMatch(await pane.innerText(), /private clipboard detail/);
  await page.evaluate(url => { navigator.clipboard.writeText = async () => { window.clipboardWrites = [url]; }; }, shareUrl);
  await copy.click();
  await pane.getByRole("button", { name: /copied/i }).waitFor();
  assert.equal(await pane.getByRole("alert").count(), 0, "successful retry clears prior failure guidance");
  await page.evaluate(() => { navigator.clipboard.writeText = async () => { throw new Error("private retry detail"); }; });
  await pane.getByRole("button", { name: /copied/i }).click();
  await button(pane, "Copy link").waitFor();
  await pane.getByRole("alert").getByText(/could not copy.*try again/i).waitFor();
  assert.doesNotMatch(await pane.innerText(), /private retry detail/);
});

test("Share copy completion cannot update a different selected instance", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "live", origin: shareOrigin, generation: shareGeneration, url: shareUrl } },
  });
  await page.evaluate(() => {
    let resolve;
    window.finishClipboardWrite = () => resolve();
    Object.defineProperty(navigator, "clipboard", {
      configurable: true, value: { writeText: () => new Promise(done => { resolve = done; }) },
    });
  });
  const pane = await openShare(page);
  await button(pane, "Copy link").click();
  await button(page.locator("#detail-instances"), "Backend API").click();
  await inspector(page).getByRole("tab", { name: "Share", exact: true }).click();
  const newPane = inspector(page).getByRole("tabpanel", { name: "Share" });
  await newPane.waitFor();
  await page.evaluate(() => window.finishClipboardWrite());
  assert.equal(await newPane.getByRole("button", { name: "Copied", exact: true }).count(), 0,
    "late clipboard completion must not announce success on a different selection");
});

test("Share same-link status refresh does not reset Copied feedback", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "live", origin: shareOrigin, generation: shareGeneration, url: shareUrl } },
  });
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", {
    configurable: true, value: { writeText: async () => {} },
  }));
  const pane = await openShare(page);
  await page.clock.install();
  await button(pane, "Copy link").click();
  await pane.getByRole("button", { name: /copied/i }).waitFor();
  const copied = pane.getByRole("button", { name: "Copied", exact: true });
  await copied.focus();
  assert.equal(await copied.evaluate(element => element === document.activeElement), true, "Copied control has focus before refresh");
  const beforeRefresh = (await calls(page, "share_status")).length;
  await page.evaluate(() => window.projectsFixture.emit("stackpad://app-event", {}));
  await page.waitForFunction(count => window.projectsFixture.requests.filter(({ command }) => command === "share_status").length > count, beforeRefresh);
  await pane.getByRole("button", { name: /copied/i }).waitFor();
  assert.equal(await copied.evaluate(element => element === document.activeElement), true, "unchanged refresh preserves focus on the Copied control");
  assert.equal(await button(pane, /stop sharing/i).count(), 1, "same-link refresh keeps the live share state");
});

test("Share Stop suppresses a pending clipboard completion", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "live", origin: shareOrigin, generation: shareGeneration, url: shareUrl } },
    share_stop: { deferred: true },
  });
  await page.evaluate(() => {
    let resolve;
    window.finishClipboardWrite = () => resolve();
    Object.defineProperty(navigator, "clipboard", {
      configurable: true, value: { writeText: () => new Promise(done => { resolve = done; }) },
    });
  });
  const pane = await openShare(page);
  await button(pane, "Copy link").click();
  await button(pane, /^stop sharing$/i).click();
  try {
    assert.equal((await calls(page, "share_stop")).length, 1, "Stop remains pending while clipboard write is unresolved");
    assert.equal(await pane.getByRole("button", { name: /copied/i }).count(), 0, "pending Stop suppresses Copied");
    assert.equal(await pane.getByRole("alert").count(), 0, "pending Stop exposes no copy confirmation");
    await page.evaluate(origin => window.projectsFixture.resolve("share_stop", { status: "off", origin }), shareOrigin);
    await pane.getByRole("status").getByText(/Not sharing/).waitFor();
    assert.equal(await pane.getByRole("button", { name: /copied/i }).count(), 0, "Off state has no Copied control");
    await page.evaluate(() => window.finishClipboardWrite());
    assert.equal(await pane.getByRole("button", { name: /copied/i }).count(), 0, "late clipboard completion cannot announce Copied after Off");
    assert.equal(await pane.getByRole("alert").count(), 0, "late completion exposes no confirmation");
  } finally {
    await page.evaluate(() => window.finishClipboardWrite());
  }
});

test("Share link layout keeps ordered fixed actions at reference, normal, and minimum sizes", async t => {
  const page = await openDesktop(t, {
    share_status: { value: { status: "live", origin: shareOrigin, generation: shareGeneration, url: shareUrl } },
  });
  const pane = await openShare(page);
  const row = pane.locator(".share-live-row");
  const field = pane.getByRole("textbox", { name: "Public share link" });
  const stop = button(pane, /^stop sharing$/i);
  const copy = button(pane, /copy/i);
  const variations = [];

  for (const [width, height] of [[1440, 900], [1100, 720], [720, 480]]) {
    await page.setViewportSize({ width, height });
    const geometry = await row.evaluate(element => {
      const rect = node => {
        const { x, y, width, height, right, bottom } = node.getBoundingClientRect();
        return { x, y, width, height, right, bottom };
      };
      const children = [...element.children].map(node => ({
        rect: rect(node), display: getComputedStyle(node).display,
      }));
      return {
        row: rect(element), rowStyle: getComputedStyle(element), children,
        fieldStyle: getComputedStyle(element.children[0]),
        viewport: { width: innerWidth, height: innerHeight, scrollWidth: document.documentElement.scrollWidth },
      };
    });
    assert.equal(geometry.children.length, 3, `${width}×${height}: expected field, Stop, Copy`);
    const [input, primary, optionalCopy] = geometry.children.map(child => child.rect);
    assert.equal(primary.width, 150, `${width}×${height}: primary action width`);
    assert.equal(primary.height, 36, `${width}×${height}: primary action height`);
    assert.equal(optionalCopy.width, 112, `${width}×${height}: Copy width`);
    assert.equal(optionalCopy.height, 36, `${width}×${height}: Copy height`);
    assert.ok(Math.abs(input.x - geometry.row.x) <= 1, `${width}×${height}: field should align to row's left edge`);
    if (width === 720) assert.ok(primary.y >= input.bottom,
      `${width}×${height}: actions should wrap below the public link field`);
    assert.ok(geometry.viewport.scrollWidth <= geometry.viewport.width,
      `${width}×${height}: page has horizontal overflow (${geometry.viewport.scrollWidth}px)`);

    const controls = [input, primary, optionalCopy];
    const gaps = [];
    for (let index = 1; index < controls.length; index++) {
      const previous = controls[index - 1], current = controls[index];
      if (Math.abs(previous.y - current.y) <= 1) {
        assert.ok(Math.abs(previous.y + previous.height / 2 - (current.y + current.height / 2)) <= 1,
          `${width}×${height}: same-row controls should be vertically centered`);
        const gap = current.x - previous.right;
        gaps.push(gap);
        if (width === 1440) assert.equal(gap, 14, `${width}×${height}: reference gap after slot ${index}`);
      } else {
        assert.ok(current.y >= previous.bottom, `${width}×${height}: wrapped controls must remain in field/primary/Copy order`);
        variations.push(`${width}×${height}: wrap between slots ${index - 1} and ${index}`);
      }
    }
    if (gaps.some(gap => gap !== 14)) variations.push(`${width}×${height}: same-row gaps ${gaps.join(", ")}px`);
    assert.ok(await field.isVisible() && await stop.isVisible() && await copy.isVisible(),
      `${width}×${height}: field and both actions should remain visible`);
  }
  t.diagnostic(`Share layout variations: ${variations.length ? variations.join("; ") : "none"}`);
});

test("caption buttons expose hover and focus states and invoke window controls directly", async t => {
  const page = await openProjects(t, empty, "ready", captionResponses);
  const minimize = button(page, "Minimize");
  const maximize = button(page, "Maximize");
  const close = button(page, "Close");
  const background = control => control.evaluate(element => getComputedStyle(element).backgroundColor);
  const resting = await background(minimize);
  await minimize.hover();
  const neutral = await background(minimize);
  assert.notEqual(neutral, resting, "Minimize should show a neutral hover fill");
  await maximize.hover();
  assert.equal(await background(maximize), neutral, "Maximize should share the neutral hover fill");
  await close.hover();
  assert.equal(await background(close), "rgb(196, 43, 28)", "Close should use Windows red on hover");

  await projectSearch(page).press("Tab");
  for (const control of [minimize, maximize, close]) {
    assert.ok(await control.evaluate(element => {
      const style = getComputedStyle(element);
      return element === document.activeElement && element.matches(":focus-visible")
        && style.outlineStyle !== "none" && parseFloat(style.outlineWidth) > 0;
    }), `${control} should show a visible keyboard focus indicator`);
    await page.keyboard.press("Tab");
  }
  await minimize.click();
  await maximize.click();
  await close.click();
  assert.deepEqual(await calls(page, "window_control"), [
    { action: "minimize" }, { action: "toggle-maximize" }, { action: "close" },
  ]);
});

test("caption maximize refreshes its glyph, accessible name, tooltip and native hit bounds", async t => {
  const page = await openProjects(t, empty, "ready", captionResponses);
  const maximize = button(page, "Maximize");
  const restore = button(page, "Restore");
  const glyphGeometry = control => control.locator("svg").evaluate(svg => Array.from(svg.querySelectorAll("*"))
    .filter(shape => shape instanceof SVGGeometryElement && shape.getClientRects().length
      && getComputedStyle(shape).visibility === "visible")
    .map(shape => {
      const { x, y, width, height } = shape.getBBox();
      return { box: { x, y, width, height }, length: shape.getTotalLength() };
    }));
  const maximizeGlyph = await glyphGeometry(maximize);
  assert.ok(maximizeGlyph.length > 0, "Maximize should draw a glyph");
  assert.equal(await maximize.getAttribute("title"), "Maximize");
  const initialBounds = (await calls(page, "window_control_bounds")).at(-1);
  await page.evaluate(() => window.projectsFixture.setResponse("window_control_state", true));
  await page.setViewportSize({ width: 720, height: 480 });
  await restore.waitFor();
  assert.equal(await restore.getAttribute("title"), "Restore");
  const restoreGlyph = await glyphGeometry(restore);
  assert.ok(restoreGlyph.length > 0, "Restore should draw a glyph");
  assert.notDeepEqual(restoreGlyph, maximizeGlyph, "Restore should draw a distinct glyph");
  const { x, y, width, height } = await restore.boundingBox();
  const scale = await page.evaluate(() => devicePixelRatio);
  const reportedBounds = (await calls(page, "window_control_bounds")).at(-1);
  assert.notDeepEqual(reportedBounds, initialBounds, "resize should update the native hit area");
  assert.deepEqual(reportedBounds, {
    left: x * scale, top: y * scale, right: (x + width) * scale, bottom: (y + height) * scale,
  }, "native hit area should cover the actual middle caption button");

  await page.evaluate(() => {
    window.projectsFixture.setResponse("window_control_state", false);
    window.dispatchEvent(new Event("focus"));
  });
  await maximize.waitFor();
  assert.equal(await maximize.getAttribute("title"), "Maximize");
  assert.deepEqual(await glyphGeometry(maximize), maximizeGlyph, "unmaximized window should restore the original glyph");
});

async function expectValue(locator, value) {
  assert.equal(await locator.inputValue(), value);
}

async function viewportFit(page, layout, controls) {
  for (const [width, height] of [[1100, 720], [720, 480]]) {
    await page.setViewportSize({ width, height });
    for (const [label, control] of controls) {
      if (!await control.isVisible()) {
        layout.check(false, `${width}×${height}: ${label} should be visible`);
        continue;
      }
      await control.scrollIntoViewIfNeeded();
      const fits = await control.evaluate(element => {
        const { left, top, right, bottom, width, height } = element.getBoundingClientRect();
        const hit = document.elementFromPoint(left + width / 2, top + height / 2);
        return left >= 0 && top >= 0 && right <= innerWidth && bottom <= innerHeight && element.contains(hit);
      });
      layout.check(fits, `${width}×${height}: ${label} should fit and be reachable without clipping`);
    }
  }
}

async function centeredDialog(dialog, layout, label) {
  await layout.bounds(`${label} surface`, dialog, { x: 395, width: 650 }, 3);
  if (!await dialog.isVisible()) return;
  const box = await dialog.boundingBox();
  layout.check(Math.abs(box.y + box.height / 2 - 450) <= 3, `${label} should be vertically centered at y=450`);
}

// 03 Project Detail, 04 Environment, 05 App Settings.
test("Detail instance rows leave vertical space around centered content", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  const layout = checkLayout();
  for (const [width, height] of [[1440, 900], [720, 480]]) {
    await page.setViewportSize({ width, height });
    const rows = page.locator("#detail-instances tbody tr");
    assert.equal(await rows.count(), 3);
    for (const row of await rows.all()) {
      const { name, rowHeight, gaps } = await row.evaluate(element => {
        const rowBox = element.getBoundingClientRect();
        const identity = element.querySelector(".instance-identity");
        return {
          name: identity.querySelector("button").textContent,
          rowHeight: rowBox.height,
          gaps: [identity, element.querySelector(".detail-actions")].map(content => {
            const box = content.getBoundingClientRect();
            return [box.top - rowBox.top, rowBox.bottom - box.bottom];
          }),
        };
      });
      layout.check(rowHeight >= 48, `${width}px: ${name} row should be at least 48px tall; got ${rowHeight}px`);
      for (const [top, bottom] of gaps) {
        layout.check(top >= 7.5 && bottom >= 7.5 && Math.abs(top - bottom) <= 2,
          `${width}px: ${name} content should be centered with at least 8px above and below; got ${top}px and ${bottom}px`);
      }
    }
  }
  layout.done();
});

test("Projects shows the running count close to its status pill without clipping", async t => {
  const page = await openProjects(t, populated);
  const row = projectsPanel(page).getByRole("row", { name: /Orbit workspace/ });
  const count = row.getByText("2 of 3 running", { exact: true });
  const layout = checkLayout();
  await count.waitFor();
  for (const [width, height] of [[1440, 900], [720, 480]]) {
    await page.setViewportSize({ width, height });
    await count.scrollIntoViewIfNeeded();
    const { gap, fits } = await count.evaluate(element => {
      const countBox = element.getBoundingClientRect();
      const cell = element.closest("td").getBoundingClientRect();
      const pill = element.closest("td").querySelector(".status-pill").getBoundingClientRect();
      return {
        gap: countBox.top - pill.bottom,
        fits: element.scrollWidth <= element.clientWidth && countBox.left >= Math.max(cell.left, 0)
          && countBox.right <= Math.min(cell.right, innerWidth) && pill.top >= Math.max(cell.top, 0)
          && countBox.bottom <= Math.min(cell.bottom, innerHeight)
          && element.contains(document.elementFromPoint(countBox.x + countBox.width / 2, countBox.y + countBox.height / 2)),
      };
    });
    layout.check(gap >= 5.5 && gap <= 8.5, `${width}px: expected 6–8px below the status pill; got ${gap}px`);
    layout.check(fits, `${width}px: running count should be readable without clipping`);
  }
  layout.done();
});

test("Detail shows a compact three-row table and a full-width selected-instance inspector", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  const table = page.locator("#detail-instances");
  const row = table.getByRole("row", { name: /Backend API/ });
  await button(row, "Backend API").click();
  const layout = checkLayout();
  await layout.bounds("three-row instances table", table, { x: 272, y: 287, width: 1140, height: 182 });
  await layout.bounds("selected instance row", row, { height: 50 });
  await layout.bounds("selected-instance inspector", inspector(page), { x: 272, y: 486, width: 1140 });
  layout.check(await button(row, "Backend API").getAttribute("aria-current") === "true", "selected instance should be identifiable");
  const selectedFill = await row.evaluate(element => {
    const cell = getComputedStyle(element.cells[0]).backgroundColor;
    return cell === "rgba(0, 0, 0, 0)" ? getComputedStyle(element).backgroundColor : cell;
  });
  layout.check(selectedFill === "rgb(65, 41, 56)", `selected row fill: ${selectedFill}, expected #412938`);
  await screenshot(page, "detail-logs");
  layout.done();
});

test("Logs has a bounded bordered output and forwards filter controls", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  await button(page.locator("#detail-instances"), "Backend API").click();
  const pane = inspector(page).getByRole("tabpanel", { name: "Logs" });
  const output = pane.getByRole("log", { name: "Log output" });
  await output.getByText(/EADDRINUSE/).waitFor();
  const layout = checkLayout();
  await layout.bounds("inspector tabs", inspector(page).getByRole("tablist"), { y: 526, height: 33 }, 4);
  await layout.bounds("log output", output, { x: 288, y: 622, width: 1108, height: 236 });
  layout.check(await output.evaluate(el => parseFloat(getComputedStyle(el).borderTopWidth) > 0), "log output should have a visible border");
  await pane.getByRole("searchbox", { name: "Search logs" }).fill("3001");
  await pane.getByRole("checkbox", { name: "Errors only" }).check();
  await page.waitForFunction(() => window.projectsFixture.requests.some(({ command, args }) =>
    command === "instance_logs" && args.instanceId === "api" && args.search === "3001" && args.errorsOnly));
  layout.done();
});

test("Expo displays its URL and QR inline above the Logs toolbar", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  await button(page.locator("#detail-instances"), "Mobile app").click();
  const pane = inspector(page).getByRole("tabpanel", { name: "Logs" });
  const url = pane.getByText(expoUrl, { exact: true });
  const qr = pane.getByRole("img", { name: /Expo Go QR/ });
  await qr.waitFor();
  const layout = checkLayout();
  await layout.bounds("inline Expo card", page.locator("#expo-card"), { x: 288, y: 574, width: 1108, height: 124 });
  await layout.bounds("Expo QR", qr, { x: 1281, y: 586, width: 99, height: 99 }, 6);
  const urlBox = await url.boundingBox();
  const qrBox = await qr.boundingBox();
  layout.check(urlBox && urlBox.y >= qrBox.y && urlBox.y + urlBox.height <= qrBox.y + qrBox.height,
    "Expo URL and QR should share the same row");
  await screenshot(page, "detail-expo");
  layout.done();
});

test("Instance Settings puts Command and Working folder in two columns", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  await inspector(page).getByRole("tab", { name: "Settings" }).click();
  const pane = inspector(page).getByRole("tabpanel", { name: "Settings" });
  const command = pane.getByRole("textbox", { name: "Command", exact: true });
  await command.waitFor();
  await expectValue(command, "npm");
  const layout = checkLayout();
  await layout.bounds("Command", command, { x: 289, y: 598, width: 540, height: 38 }, 5);
  await layout.bounds("Working folder", pane.getByRole("textbox", { name: "Working folder" }), { x: 845, y: 598, width: 550, height: 38 }, 5);
  const argumentsFields = pane.getByRole("textbox", { name: /^Argument \d+$/ });
  assert.deepEqual(await argumentsFields.evaluateAll(fields => fields.map(field => field.value)), ["run", "dev"]);
  for (const control of [
    command, pane.getByRole("textbox", { name: "Working folder" }), ...await argumentsFields.all(),
    pane.getByRole("textbox", { name: "Flag 1" }), pane.getByRole("textbox", { name: "URL" }), button(pane, "Save changes"),
  ]) {
    const fits = await control.isVisible() && await control.evaluate(element => {
      const { left, top, right, bottom, width, height } = element.getBoundingClientRect();
      return left >= 0 && top >= 0 && right <= innerWidth && bottom <= innerHeight
        && element.contains(document.elementFromPoint(left + width / 2, top + height / 2));
    });
    layout.check(fits, `1440×900: ${control} should fit without scrolling`);
  }
  await screenshot(page, "detail-settings");
  layout.done();
});

test("Instance Settings leaves at least 8px between Save changes and the workspace status footer", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  await inspector(page).getByRole("tab", { name: "Settings" }).click();
  const save = button(inspector(page).getByRole("tabpanel", { name: "Settings" }), "Save changes");
  const footer = page.getByRole("contentinfo", { name: "Workspace status" });
  await save.waitFor();
  const buttonBox = await save.boundingBox();
  const footerBox = await footer.boundingBox();
  assert.ok(buttonBox && footerBox, "Save changes and the workspace status footer should be visible");
  const buttonBottom = buttonBox.y + buttonBox.height;
  const gap = footerBox.y - buttonBottom;
  assert.ok(gap >= 8,
    `1440×900: expected at least 8px of clearance; button bottom=${buttonBottom}px, footer top=${footerBox.y}px, gap=${gap}px`);
});

test("Instance Settings submits the loaded baseline and keeps stale edits with reload guidance", async t => {
  const baseline = { ...desktopResponses.instance_settings_get.value, flags: ["--baseline"] };
  const message = "Instance settings changed. Reopen the project to reload them before saving again.";
  const page = await openDesktop(t, {
    instance_settings_get: { value: baseline },
    instance_settings_save: { error: { code: "instance_settings_stale", message } },
  });
  await openDetail(page);
  await inspector(page).getByRole("tab", { name: "Settings" }).click();
  const pane = inspector(page).getByRole("tabpanel", { name: "Settings" });
  await expectValue(pane.getByRole("textbox", { name: "Flag 1" }), "--baseline");
  const url = pane.getByRole("textbox", { name: "URL", exact: true });
  const manualUrl = "http://localhost:4321";
  await url.fill(manualUrl);
  await button(pane, "Save changes").click();
  await pane.getByRole("alert").filter({ hasText: message }).waitFor();
  await expectValue(url, manualUrl);
  assert.deepEqual(await calls(page, "instance_settings_save"), [{
    projectId: "orbit", instanceId: "web",
    settings: { ...baseline, manualUrl }, expectedSettings: baseline,
  }]);
});

test("Environment aligns selects, distinguishes the plaintext warning, masks values and reflows", async t => {
  const page = await openDesktop(t);
  const pane = await openEnvironment(page);
  const launch = pane.getByRole("combobox", { name: "Launch profile" });
  const config = pane.getByRole("combobox", { name: /Configuration|Edit profile/i });
  const value = pane.getByLabel("Variable value 1", { exact: true });
  const warning = pane.getByText(/plaintext.*outside vault protection/i);
  const layout = checkLayout();
  await layout.bounds("Launch profile", launch, { x: 418, y: 568, width: 208, height: 38 }, 5);
  await layout.bounds("Configuration", config, { x: 418, y: 614, width: 208, height: 38 }, 5);
  layout.check(await value.getAttribute("type") === "password" && await value.inputValue() === "", "saved values should stay masked and unfetched");
  layout.check(await warning.isVisible(), "plaintext warning should be visible");
  if (await warning.isVisible()) {
    const callout = await warning.evaluate(element => {
      for (let current = element; current && !current.matches('[role="tabpanel"]'); current = current.parentElement) {
        const style = getComputedStyle(current);
        if (parseFloat(style.borderTopWidth) > 0 && style.backgroundColor !== "rgba(0, 0, 0, 0)") return true;
      }
      return false;
    });
    layout.check(callout, "plaintext warning should have a bordered, distinct callout");
  }
  await screenshot(page, "detail-environment");
  await viewportFit(page, layout, [["Launch profile", launch], ["Configuration", config], ["masked value", value],
    ["remove variable", button(pane, "Remove variable 1")], ["save environment", button(pane, /^Save (Default|changes)$/i)]]);
  layout.done();
});

const setupOptions = {
  manual: "Enter manually",
  example: "Use .env.example",
  existing: "Import .env (read-only)",
};
const deleteProfileWorkingDir = "apps\\frontend workspace";
const editorWorkingDir = "apps\\current frontend";
const editorRevision = "profile-revision-current";
const profileEditorResponse = (keys, workingDir = editorWorkingDir, revision = editorRevision) => ({
  value: { keys, workingDir, revision },
});
const deleteProfileWorkingDirResponses = {
  project_detail: { value: { ...detail, instances: detail.instances.map(instance => ({
    ...instance, workingDir: instance.id === "web" ? deleteProfileWorkingDir : `apps\\${instance.id}`,
  })) } },
  instance_settings_get: { value: {
    ...desktopResponses.instance_settings_get.value, workingDirectory: deleteProfileWorkingDir,
  } },
};

test("Delete environment profile confirms once and returns only the editor to Default", async t => {
  const page = await openDesktop(t, {
    ...deleteProfileWorkingDirResponses,
    environment_profile_names: { value: ["Default", "Staging", "Preview"] },
    instance_environment_profile: { value: "Preview" },
    vault_get_state: { value: { configured: true, unlocked: true } },
    environment_profile_editor: profileEditorResponse(["STAGING_KEY"], deleteProfileWorkingDir),
    environment_profile_delete: { deferred: true },
  });
  const pane = await openEnvironment(page);
  const configuration = pane.getByRole("combobox", { name: "Configuration" });
  const launch = pane.getByRole("combobox", { name: "Launch profile" });
  const remove = button(pane, "Delete profile");
  const dialog = page.getByRole("dialog", { name: "Delete environment profile?", exact: true });
  const request = {
    projectId: "orbit", instanceId: "web", name: "Staging", expectedWorkingDir: deleteProfileWorkingDir,
    expectedRevision: editorRevision,
  };
  assert.equal(await remove.isVisible(), false, "Default cannot be deleted even when unlocked");

  await configuration.selectOption({ label: "Staging" });
  await pane.getByLabel("Variable name 1", { exact: true }).waitFor();
  await remove.click();
  await dialog.waitFor();
  const layout = checkLayout();
  await centeredDialog(dialog, layout, "Delete environment profile");
  layout.done();
  const confirmWidth = (await button(dialog, "Delete").boundingBox()).width;
  const copy = await dialog.innerText();
  assert.match(copy, /\bStaging\b/);
  assert.match(copy, /\bpermanent(?:ly)?\b/i);
  assert.deepEqual(await calls(page, "environment_profile_delete"), []);

  await button(dialog, "Cancel").click();
  await dialog.waitFor({ state: "hidden" });
  await remove.click();
  await dialog.waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  assert.deepEqual(await calls(page, "environment_profile_delete"), []);
  assert.equal(await configuration.locator("option:checked").innerText(), "Staging");

  await remove.click();
  await button(dialog, "Delete").click();
  await page.waitForFunction(() => window.projectsFixture.requests.some(
    ({ command }) => command === "environment_profile_delete"));
  assert.deepEqual(await calls(page, "environment_profile_delete"), [request]);
  await page.evaluate(() => {
    window.projectsFixture.setResponse("environment_profile_names", ["Default", "Preview"]);
    window.projectsFixture.resolve("environment_profile_delete", null);
  });
  await dialog.waitFor({ state: "hidden" });
  await configuration.locator("option:checked").filter({ hasText: /^Default\b/ }).waitFor({ state: "attached" });
  await configuration.locator("option").filter({ hasText: /^Staging$/ }).waitFor({ state: "detached" });
  assert.equal(await launch.locator("option:checked").innerText(), "Preview");
  assert.deepEqual(await calls(page, "instance_environment_profile_select"), []);
  assert.equal(await remove.isVisible(), false);
  assert.equal(confirmWidth, 106, "confirmation uses the shared destructive action width");
});

test("Delete confirmation uses the folder and revision paired with the displayed editor keys", async t => {
  const page = await openDesktop(t, {
    ...deleteProfileWorkingDirResponses,
    vault_get_state: { value: { configured: true, unlocked: true } },
    environment_profile_editor: { deferred: true },
    environment_profile_delete: { deferred: true },
  });
  const pane = await openEnvironment(page);
  const remove = button(pane, "Delete profile");
  await pane.getByRole("combobox", { name: "Configuration" }).selectOption({ label: "Staging" });
  await page.waitForFunction(() => window.projectsFixture.requests.some(
    ({ command }) => ["environment_profile_editor", "environment_profile_keys"].includes(command)));
  assert.deepEqual(await calls(page, "environment_profile_editor"), [{
    projectId: "orbit", instanceId: "web", name: "Staging",
  }], "named keys must come from the editor snapshot");
  assert.ok(!(await remove.isVisible() && await remove.isEnabled()), "Delete must wait for the editor response");

  await page.evaluate(editor => window.projectsFixture.resolve("environment_profile_editor", editor),
    profileEditorResponse(["CURRENT_FOLDER_KEY"]).value);
  await expectValue(pane.getByLabel("Variable name 1", { exact: true }), "CURRENT_FOLDER_KEY");
  await remove.click();
  const dialog = page.getByRole("dialog", { name: "Delete environment profile?", exact: true });
  await button(dialog, "Delete").click();
  await page.waitForFunction(() => window.projectsFixture.requests.some(
    ({ command }) => command === "environment_profile_delete"));
  assert.deepEqual(await calls(page, "environment_profile_delete"), [{
    projectId: "orbit", instanceId: "web", name: "Staging",
    expectedWorkingDir: editorWorkingDir, expectedRevision: editorRevision,
  }]);
});

test("Delete environment profile uses the post-save editor revision and fresh masked keys", async t => {
  const freshRevision = "profile-revision-after-save";
  const page = await openDesktop(t, {
    ...deleteProfileWorkingDirResponses,
    vault_get_state: { value: { configured: true, unlocked: true } },
    environment_profile_editor: { sequence: [
      profileEditorResponse(["STAGING_KEY"], deleteProfileWorkingDir),
      profileEditorResponse(["STAGING_KEY", "FRESH_KEY"], deleteProfileWorkingDir, freshRevision),
    ] },
    environment_profile_save: { value: null },
    environment_profile_delete: { deferred: true },
  });
  const pane = await openEnvironment(page);
  await pane.getByRole("combobox", { name: "Configuration" }).selectOption({ label: "Staging" });
  await expectValue(pane.getByLabel("Variable name 1", { exact: true }), "STAGING_KEY");
  const value = pane.getByLabel("Variable value 1", { exact: true });
  await value.fill("synthetic-edit");
  await button(pane, "Save changes").click();
  await expectValue(value, "");
  assert.equal(await value.getAttribute("type"), "password");
  assert.equal((await calls(page, "environment_profile_save")).length, 1);

  await button(pane, "Delete profile").click();
  const dialog = page.getByRole("dialog", { name: "Delete environment profile?", exact: true });
  await button(dialog, "Delete").click();
  await page.waitForFunction(() => window.projectsFixture.requests.some(
    ({ command }) => command === "environment_profile_delete"));
  assert.deepEqual(await calls(page, "environment_profile_delete"), [{
    projectId: "orbit", instanceId: "web", name: "Staging",
    expectedWorkingDir: deleteProfileWorkingDir, expectedRevision: freshRevision,
  }]);
  await expectValue(pane.getByLabel("Variable name 2", { exact: true }), "FRESH_KEY");
  const freshValue = pane.getByLabel("Variable value 2", { exact: true });
  assert.equal(await freshValue.getAttribute("type"), "password");
  await expectValue(freshValue, "");
});

test("Failed and late named editor responses cannot offer Delete", async t => {
  const page = await openDesktop(t, {
    ...deleteProfileWorkingDirResponses,
    environment_profile_names: { value: ["Default", "Staging", "Preview"] },
    vault_get_state: { value: { configured: true, unlocked: true } },
    environment_profile_editor: { sequence: [
      profileEditorResponse(["STAGING_KEY"]), { deferred: true }, { error: { code: "environment_profile_not_found" } },
    ] },
  });
  const pane = await openEnvironment(page);
  const configuration = pane.getByRole("combobox", { name: "Configuration" });
  const remove = button(pane, "Delete profile");
  await configuration.selectOption({ label: "Staging" });
  await page.waitForFunction(() => window.projectsFixture.requests.some(
    ({ command }) => ["environment_profile_editor", "environment_profile_keys"].includes(command)));
  assert.equal((await calls(page, "environment_profile_editor")).length, 1);
  await expectValue(pane.getByLabel("Variable name 1", { exact: true }), "STAGING_KEY");
  assert.equal(await remove.isEnabled(), true);
  await configuration.selectOption({ label: "Preview" });
  await page.waitForFunction(() => window.projectsFixture.requests.some(
    ({ command, args }) => command === "environment_profile_editor" && args.name === "Preview"));

  const environmentTab = inspector(page).getByRole("tab", { name: "Environment" });
  const cachedDetail = deleteProfileWorkingDirResponses.project_detail.value;
  const refreshDetail = value => page.evaluate(value => {
    window.projectsFixture.setResponse("project_detail", value);
    window.projectsFixture.emit("stackpad://app-event", null);
  }, value);
  await refreshDetail({ ...cachedDetail, instances: cachedDetail.instances.map(instance =>
    instance.id === "web" ? { ...instance, environmentAvailable: false } : instance) });
  await environmentTab.waitFor({ state: "hidden" });
  await refreshDetail(cachedDetail);
  await environmentTab.click();
  await pane.getByLabel("Variable value 1", { exact: true }).waitFor();
  await configuration.selectOption({ label: "Preview" });
  await pane.getByText("Could not load encrypted profile variables.", { exact: true }).waitFor();
  assert.ok(!(await remove.isVisible() && await remove.isEnabled()), "failed editor must not reuse any confirmation");

  const lateEditor = profileEditorResponse(["LATE_KEY"], "apps\\previous", "previous-revision").value;
  await page.evaluate(editor => window.projectsFixture.resolve("environment_profile_editor", editor), lateEditor);
  assert.equal(await pane.getByLabel("Variable name 1", { exact: true }).count(), 0);
  assert.ok(!(await remove.isVisible() && await remove.isEnabled()), "late editor must not replace the current failed editor");
  assert.deepEqual(await calls(page, "environment_profile_delete"), []);
});

test("Delete environment profile is unavailable for a named profile while the vault is locked", async t => {
  const page = await openDesktop(t);
  const pane = await openEnvironment(page);
  const configuration = pane.getByRole("combobox", { name: "Configuration" });
  await configuration.selectOption({ label: "Staging" });
  const unlock = page.getByRole("dialog", { name: "Unlock vault" });
  await button(unlock, "Cancel").click();
  await pane.getByText("Vault locked", { exact: true }).waitFor();
  assert.equal(await configuration.locator("option:checked").innerText(), "Staging");
  assert.equal(await button(pane, "Delete profile").isVisible(), false);
  assert.deepEqual(await calls(page, "environment_profile_delete"), []);
});

test("Delete environment profile in-use error keeps the editor and explains how to free the profile", async t => {
  const page = await openDesktop(t, {
    ...deleteProfileWorkingDirResponses,
    environment_profile_names: { value: ["Default", "Staging", "Preview"] },
    instance_environment_profile: { value: "Preview" },
    vault_get_state: { value: { configured: true, unlocked: true } },
    environment_profile_editor: profileEditorResponse(["STAGING_KEY"], deleteProfileWorkingDir),
    environment_profile_delete: { error: { code: "environment_profile_in_use" } },
  });
  const pane = await openEnvironment(page);
  const configuration = pane.getByRole("combobox", { name: "Configuration" });
  await configuration.selectOption({ label: "Staging" });
  await button(pane, "Delete profile").click();
  const dialog = page.getByRole("dialog", { name: "Delete environment profile?", exact: true });
  await button(dialog, "Delete").click();

  const guidance = pane.getByRole("alert").filter({ hasText: /\b(?:change|choose|select|switch)\b[^.]*\blaunch (?:profiles?|selections?)\b/i });
  await guidance.waitFor();
  assert.equal(await configuration.locator("option:checked").innerText(), "Staging");
  assert.equal(await pane.getByRole("combobox", { name: "Launch profile" }).locator("option:checked").innerText(), "Preview");
  assert.deepEqual(await calls(page, "environment_profile_delete"), [
    { projectId: "orbit", instanceId: "web", name: "Staging", expectedWorkingDir: deleteProfileWorkingDir,
      expectedRevision: editorRevision },
  ]);
  assert.deepEqual(await calls(page, "instance_environment_profile_select"), []);
});

const profileExample = { key: "EXAMPLE_ONLY_URL", placeholder: "http://example.test:3000" };
const unusedProfileExample = { key: "EXAMPLE_ONLY_TOKEN", placeholder: "Replace this token" };
const importKeys = ["FILE_ONLY_TOKEN", "FILE_ONLY_URL"];
const importRevision = "import-revision-1";

async function openProfileSetup(t, { example = false, existing = false, responses = {} } = {}) {
  const page = await openDesktop(t, {
    vault_get_state: { value: { configured: true, unlocked: true } },
    instance_environment_example: { value: {
      ...noEnvironment, exists: example, hasEnv: existing, entries: example ? [profileExample, unusedProfileExample] : [],
    } },
    environment_file_preview: { value: { ...desktopResponses.environment_file_preview.value, exists: existing } },
    environment_profile_import_preview: { value: {
      exists: existing, keys: existing ? importKeys : [], revision: existing ? importRevision : "missing",
      gitTracking: existing ? "tracked" : "unknown",
    } },
    ...responses,
  });
  const pane = await openEnvironment(page);
  await button(pane, "+ New profile").click();
  const setup = page.getByRole("dialog", { name: "Set up environment profile" });
  await setup.waitFor();
  return { page, pane, setup, source: setup.getByRole("combobox", { name: "Environment setup" }) };
}

async function assertEnvironmentReadsOnly(page) {
  const commands = await page.evaluate(() => window.projectsFixture.requests
    .map(request => request.command).filter(command => command.includes("environment")));
  const reads = [
    "instance_environment_example", "environment_file_preview", "environment_profile_names",
    "instance_environment_profile", "environment_migration_sources", "default_environment_keys",
    "environment_profile_keys", "environment_profile_editor", "environment_profile_import_preview",
  ];
  assert.deepEqual(commands.filter(command => !reads.includes(command)), [],
    "review must not request values, create profiles, or write environment data");
}

test("New profile offers each setup source only when its file is available", async t => {
  for (const { example, existing } of [
    { example: false, existing: false }, { example: true, existing: false },
    { example: false, existing: true }, { example: true, existing: true },
  ]) {
    const { setup, source } = await openProfileSetup(t, { example, existing });
    assert.equal(await source.locator("option:checked").innerText(), setupOptions.manual);
    for (const [label, available] of [
      [setupOptions.manual, true], [setupOptions.example, example], [setupOptions.existing, existing],
    ]) {
      const option = source.getByRole("option", { name: label, exact: true });
      assert.equal(await option.count() === 1 && await option.isEnabled(), available, label);
    }
    await button(setup, "Cancel").click();
  }
});

test("New profile manual setup creates an empty profile through the existing command", async t => {
  const name = "QA";
  const { page, pane, setup } = await openProfileSetup(t, { responses: {
    environment_profile_create: { value: null },
    environment_profile_names: { sequence: [{ value: ["Default", "Staging"] }, { value: ["Default", "Staging", name] }] },
    environment_profile_editor: profileEditorResponse([]),
  } });
  await setup.getByLabel("Profile name", { exact: true }).fill(name);
  assert.ok(await setup.getByText("Start with an empty profile").isVisible());
  await assertEnvironmentReadsOnly(page);
  await button(setup, "Create profile").click();
  await setup.waitFor({ state: "hidden" });
  const configuration = pane.getByRole("combobox", { name: /Configuration|Edit profile/i });
  assert.equal(await configuration.locator("option:checked").innerText(), name);
  assert.deepEqual(await calls(page, "environment_profile_create"), [{ projectId: "orbit", instanceId: "web", name }]);
  assert.deepEqual(await calls(page, "environment_profile_save"), []);
  assert.deepEqual(await calls(page, "environment_file_save"), []);
  await assertProfileWasNotApplied(page);
});

async function assertProfileWasNotApplied(page) {
  for (const command of ["instance_environment_profile_select", "instance_start", "instance_restart", "project_start", "project_restart"]) {
    assert.equal((await calls(page, command)).length, 0, `creating a profile must not invoke ${command}`);
  }
}

function createdProfileResponses(name, keys) {
  return {
    environment_profile_create_with_entries: { value: null },
    environment_profile_names: { sequence: [{ value: ["Default", "Staging"] }, { value: ["Default", "Staging", name] }] },
    environment_profile_editor: profileEditorResponse(keys),
  };
}

test("New profile example review suggests keys without prefilling values and Back or Cancel creates nothing", async t => {
  const { page, setup, source } = await openProfileSetup(t, { example: true });
  const name = setup.getByLabel("Profile name", { exact: true });
  await name.fill("QA");
  await source.selectOption({ label: setupOptions.example });
  await button(setup, "Review variables").click();
  const review = page.getByRole("dialog", { name: "Review profile variables" });
  await review.waitFor();
  const visibleText = await review.innerText();
  const enteredValues = await review.locator('input:not([type]), input[type="text"], input[type="password"], textarea')
    .evaluateAll(inputs => inputs.map(input => input.value));
  assert.ok(visibleText.includes(profileExample.key) || enteredValues.includes(profileExample.key), "show the suggested key");
  assert.ok(!enteredValues.includes(profileExample.placeholder), "never prefill an example value");
  await assertEnvironmentReadsOnly(page);
  await button(review, "Back").click();
  await setup.waitFor();
  await expectValue(name, "QA");
  assert.equal(await source.locator("option:checked").innerText(), setupOptions.example);
  await assertEnvironmentReadsOnly(page);
  await button(setup, "Cancel").click();
  await setup.waitFor({ state: "hidden" });
  await assertEnvironmentReadsOnly(page);
});

test("New profile existing .env review masks file values and requires consent and selected keys", async t => {
  const { page, setup, source } = await openProfileSetup(t, {
    example: true, existing: true,
  });
  await setup.getByLabel("Profile name", { exact: true }).fill("QA");
  await source.selectOption({ label: setupOptions.existing });
  await button(setup, "Review variables").click();
  const review = page.getByRole("dialog", { name: "Review profile variables" });
  await review.waitFor();
  assert.ok(await review.getByText(/original \.env stays unchanged/i).isVisible());
  assert.equal(await review.getByText(/^[•●*]{4,}$/).count(), importKeys.length, "show one masked value per key");
  const consent = review.getByRole("checkbox", { name: /I want to copy these values to the encrypted profile/i });
  const submit = button(review, "Create profile");
  assert.equal(await consent.isChecked(), false);
  assert.ok(await submit.isDisabled(), "explicit consent is required even with keys selected");
  await consent.check();
  for (const key of importKeys) {
    const selection = review.getByRole("checkbox", { name: key, exact: true });
    assert.ok(await selection.isChecked(), `${key} should come from the existing .env key source`);
    await selection.uncheck();
  }
  assert.ok(await submit.isDisabled(), "consent alone does not allow an empty selection");
  await review.getByRole("checkbox", { name: importKeys[0], exact: true }).check();
  assert.ok(await submit.isEnabled(), "consent and a selected key allow confirmation");
  await consent.uncheck();
  assert.ok(await submit.isDisabled(), "withdrawing consent disables confirmation again");
  assert.equal(await review.getByRole("button", { name: /reveal|show value/i }).count(), 0);
  assert.equal(await review.getByText(profileExample.key, { exact: true }).count(), 0, "template-only keys are not in the existing file");
  const previews = await calls(page, "environment_profile_import_preview");
  assert.ok(previews.length > 0, "review must request a revision-backed preview");
  for (const request of previews) assert.deepEqual(request, { projectId: "orbit", instanceId: "web" });
  await assertEnvironmentReadsOnly(page);
  await button(review, "Back").click();
  await button(setup, "Cancel").click();
  await assertEnvironmentReadsOnly(page);
});

test("New profile submits a consented .env import by key and revision only", async t => {
  const name = "QA";
  const [selected, skipped] = importKeys;
  const { page, pane, setup, source } = await openProfileSetup(t, {
    existing: true, responses: createdProfileResponses(name, [selected]),
  });
  await setup.getByLabel("Profile name", { exact: true }).fill(name);
  await source.selectOption({ label: setupOptions.existing });
  await button(setup, "Review variables").click();
  const review = page.getByRole("dialog", { name: "Review profile variables" });
  await review.waitFor();
  assert.ok(await review.getByText(/tracked by Git|Git tracks/i).isVisible());
  await review.getByRole("checkbox", { name: skipped, exact: true }).uncheck();
  await review.getByRole("checkbox", { name: /I want to copy these values to the encrypted profile/i }).check();
  await assertEnvironmentReadsOnly(page);
  await button(review, "Create profile").click();
  await review.waitFor({ state: "hidden" });
  assert.equal(await pane.getByRole("combobox", { name: /Configuration|Edit profile/i }).locator("option:checked").innerText(), name);
  const writes = await calls(page, "environment_profile_create_with_entries");
  assert.equal(writes.length, 1);
  const [{ projectId, instanceId, name: submittedName, entries, import: selection, ...extra }] = writes;
  assert.deepEqual({ projectId, instanceId, name: submittedName }, { projectId: "orbit", instanceId: "web", name });
  assert.ok(Array.isArray(entries) && entries.length === 0 && Object.keys(extra).length === 0, "import must not send values");
  assert.ok(selection?.consent === true && selection.expectedRevision === importRevision &&
    Array.isArray(selection.keys) && selection.keys.length === 1 && selection.keys[0] === selected &&
    Object.keys(selection).length === 3, "import must include only consent, revision, and the selected key");
  for (const command of ["environment_profile_create", "environment_profile_save", "environment_file_save"]) {
    assert.equal((await calls(page, command)).length, 0, `import must not invoke ${command}`);
  }
  await assertProfileWasNotApplied(page);
});

test("New profile saves only nonempty values explicitly typed for example keys", async t => {
  const name = "QA";
  const typed = "http://localhost:4321";
  const { page, pane, setup, source } = await openProfileSetup(t, {
    example: true, responses: createdProfileResponses(name, [profileExample.key]),
  });
  await setup.getByLabel("Profile name", { exact: true }).fill(name);
  await source.selectOption({ label: setupOptions.example });
  await button(setup, "Review variables").click();
  const review = page.getByRole("dialog", { name: "Review profile variables" });
  await review.waitFor();
  const entered = review.locator(`input[placeholder="${profileExample.placeholder}"]`);
  const untouched = review.locator(`input[placeholder="${unusedProfileExample.placeholder}"]`);
  assert.ok(await entered.inputValue() === "" && await untouched.inputValue() === "", "examples must stay as placeholders");
  await entered.fill(typed);
  await assertEnvironmentReadsOnly(page);
  await button(review, "Create profile").click();
  await review.waitFor({ state: "hidden" });
  assert.equal(await pane.getByRole("combobox", { name: /Configuration|Edit profile/i }).locator("option:checked").innerText(), name);
  const writes = await calls(page, "environment_profile_create_with_entries");
  assert.equal(writes.length, 1);
  const [{ projectId, instanceId, name: submittedName, entries, import: selection }] = writes;
  assert.deepEqual({ projectId, instanceId, name: submittedName }, { projectId: "orbit", instanceId: "web", name });
  assert.ok(Array.isArray(entries) && entries.length === 1, "only the entered key should be saved");
  const [{ type, key, value }] = entries;
  assert.ok(type === "set" && key === profileExample.key && value === typed, "save the explicitly typed value as a Set entry");
  assert.ok(selection == null, "example values must not use the import path");
  for (const command of ["environment_profile_create", "environment_profile_save", "environment_file_save"]) {
    assert.equal((await calls(page, command)).length, 0, `example save must not invoke ${command}`);
  }
  await assertProfileWasNotApplied(page);
});

test("App Settings replaces the search with its breadcrumb and aligns settings cards", async t => {
  const page = await openDesktop(t);
  await button(page.getByRole("complementary", { name: "Primary navigation" }), "App Settings").click();
  const settings = page.getByRole("region", { name: "App Settings" });
  const folder = settings.getByRole("region", { name: "Default Add Project folder" });
  const logs = settings.getByRole("region", { name: "Logs" });
  const layout = checkLayout();
  await layout.bounds("App Settings breadcrumb", page.locator(".topbar").getByText("App Settings", { exact: true }), { x: 272, y: 22 }, 4);
  layout.check(!await projectSearch(page).isVisible(), "App Settings should hide project search");
  await layout.bounds("default folder card", folder, { x: 272, y: 160, width: 1140 });
  await layout.bounds("Logs card", logs, { x: 272, y: 318, width: 1140 });
  await expectValue(folder.getByRole("textbox"), "C:\\dev");
  await button(logs, "Open logs folder").click();
  assert.equal((await calls(page, "app_settings_open_logs_folder")).length, 1);
  await screenshot(page, "app-settings");
  layout.done();
});

test("App Settings drops the Detail breadcrumb when entered from Add instance", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  const detailBreadcrumb = page.getByRole("navigation", { name: "Breadcrumb" });
  await detailBreadcrumb.getByText("Orbit workspace", { exact: true }).waitFor();
  await button(page, /Add instance/i).click();
  await addScreen(page).getByRole("heading", { name: "Add instance", exact: true }).waitFor();
  await button(page.getByRole("complementary", { name: "Primary navigation" }), "App Settings").click();
  await page.getByRole("heading", { name: "App Settings", exact: true }).waitFor();
  const topbar = page.locator(".topbar");
  assert.deepEqual({
    appSettings: await topbar.getByText("App Settings", { exact: true }).isVisible(),
    detail: await detailBreadcrumb.getByText("Orbit workspace", { exact: true }).isVisible(),
  }, { appSettings: true, detail: false }, "top bar should show only the App Settings breadcrumb");
});

// 02 Add Project and Instance, 08 Clone from URL.
test("Add entry separates source tabs from the folder card and hides empty Detected setup", async t => {
  const page = await openDesktop(t);
  await openAdd(page);
  const add = addScreen(page);
  const layout = checkLayout();
  await layout.bounds("source tabs", add.getByRole("group", { name: "Add project source" }), { x: 272, y: 157, height: 36 });
  await layout.bounds("folder picker card", add.locator("#folder-card"), { x: 272, y: 216, width: 1140, height: 82 });
  layout.check(!await add.locator("#detected-setup").isVisible(), "no folder should hide Detected setup");
  layout.check(await saveProject(page).isDisabled(), "Save should be disabled before choosing a folder");
  await layout.bounds("disabled Save slot", saveProject(page), { y: 783, height: 36 }, 4);
  await screenshot(page, "add-entry");
  layout.done();
});

test("Detected setup separates selection from labelled fields and preserves the Save slot", async t => {
  const page = await openDesktop(t);
  await openAdd(page);
  const initialSave = await saveProject(page).boundingBox();
  const add = addScreen(page);
  await button(add, "Browse folder").click();
  const card = add.getByRole("article").filter({ has: page.getByRole("checkbox", { name: /Frontend/ }) });
  const selection = card.getByRole("checkbox");
  await selection.waitFor();
  const layout = checkLayout();
  await layout.bounds("first detected card", card, { x: 272, y: 338, width: 1140, height: 124 });
  const inputs = [["Name", 288], ["Working directory", 524], ["Command", 820]];
  for (const [label, x] of inputs) {
    layout.check(await card.getByText(new RegExp(`^${label}$`, "i")).isVisible(), `detected card should show a visible ${label} label`);
    await layout.bounds(`${label} field`, card.getByRole("textbox", { name: new RegExp(label, "i") }), { x, y: 408, height: 38 }, 5);
  }
  const selectionBox = await selection.boundingBox();
  const nameBox = await card.getByRole("textbox", { name: /name/i }).boundingBox();
  layout.check(selectionBox && nameBox && selectionBox.y + selectionBox.height < nameBox.y, "instance selection should be on its own row above the fields");
  await layout.bounds("enabled Save slot", saveProject(page), { y: 783, height: initialSave.height, width: initialSave.width, x: initialSave.x }, 4);
  await screenshot(page, "add-detected");
  await viewportFit(page, layout, [["detected command", card.getByRole("textbox", { name: /command/i })], ["Save project", saveProject(page)]]);
  layout.done();
});

for (const [outcome, response] of [
  ["picker cancellation", { value: false }],
  ["success", { value: true }],
  ["unavailable index", {
    error: {
      code: "static_preview_unavailable",
      message: "Choose a standalone folder containing index.html.",
    },
  }],
]) {
  test(`Local HTML preview stays in Add Project after ${outcome}`, async t => {
    const page = await openDesktop(t, { open_local_html_preview: response });
    await openAdd(page);
    const add = addScreen(page);
    const folder = add.locator("#folder-card");
    const preview = button(folder, "Open local HTML");
    const browse = button(folder, "Browse folder");
    const clone = button(add, "Clone from URL");
    const requestCount = await page.evaluate(() => window.projectsFixture.requests.length);
    const originalUrl = page.url();
    assert.ok(await browse.isVisible());

    await preview.click();
    const alert = add.getByRole("alert");
    if (response.error) {
      await alert.filter({ hasText: /index\.html/i }).waitFor();
    } else {
      assert.equal(await alert.count(), 0, "success and cancellation should not display an error");
    }

    assert.ok(await add.getByRole("heading", { name: "Add project", exact: true }).isVisible());
    assert.equal(await add.locator("#detected-setup").isVisible(), false, "no folder should keep Detected setup hidden");
    assert.equal(await add.getByRole("article").count(), 0);
    assert.ok(await saveProject(page).isDisabled());
    assert.ok(await browse.isEnabled());
    assert.equal(await clone.getAttribute("aria-pressed"), "false");
    assert.equal(page.url(), originalUrl);
    assert.equal(page.context().pages().length, 1);

    const requests = await page.evaluate(start => window.projectsFixture.requests
      .slice(start).map(({ command, args }) => [command, args ?? {}]), requestCount);
    assert.deepEqual(requests, [["open_local_html_preview", {}]]);
  });
}

test("Local HTML picker cancellation preserves a deferred folder drop", async t => {
  const dropCommand = "add_project_detect_dropped_folder";
  const previewCommand = "open_local_html_preview";
  const page = await openDesktop(t, {
    [dropCommand]: { deferred: true },
    [previewCommand]: { value: false },
  });
  await openAdd(page);
  const add = addScreen(page);
  const folderCard = add.locator("#folder-card");
  const preview = button(folderCard, "Open local HTML");
  const requestCount = await folderCard.evaluate((card, path) => {
    const fixture = window.projectsFixture;
    const before = fixture.requests.length;
    const rect = card.getBoundingClientRect();
    fixture.emit("tauri://drag-drop", {
      paths: [path],
      position: {
        x: (rect.left + rect.width / 2) * devicePixelRatio,
        y: (rect.top + rect.height / 2) * devicePixelRatio,
      },
    });
    return before;
  }, draft.folder);
  assert.deepEqual(await calls(page, dropCommand), [{ paths: [draft.folder] }]);

  // Try while detection is pending; click() here must not wait for the button to become enabled.
  await preview.evaluate(button => button.click());
  const prematurePreviews = (await calls(page, previewCommand)).length;
  await page.evaluate(async ({ command, result }) => {
    window.projectsFixture.resolve(command, result);
    await new Promise(resolve => requestAnimationFrame(resolve));
  }, { command: dropCommand, result: draft });
  const droppedFolder = folderCard.getByText(draft.folder, { exact: true });
  assert.deepEqual({
    prematurePreviews,
    dropApplied: await droppedFolder.isVisible(),
  }, { prematurePreviews: 0, dropApplied: true });

  await preview.click();
  assert.ok(await droppedFolder.isVisible());
  assert.equal(await add.getByRole("alert").count(), 0);
  const cards = add.getByRole("article");
  assert.equal(await cards.count(), draft.instances.length);
  for (const [index, instance] of draft.instances.entries()) {
    const card = cards.nth(index);
    assert.equal(await card.getByRole("checkbox", { name: instance.name }).isChecked(), instance.selected);
    await expectValue(card.getByRole("textbox", { name: /name/i }), instance.name);
    await expectValue(card.getByRole("textbox", { name: /working directory/i }), instance.workingDir);
    await expectValue(card.getByRole("textbox", { name: /command/i }), [instance.executable, ...instance.args].join(" "));
  }
  assert.ok(await saveProject(page).isEnabled());

  const requests = await page.evaluate(start => window.projectsFixture.requests
    .slice(start)
    .map(({ command }) => command)
    .filter(command => !["draft_environment_example", "draft_environment_file_preview"].includes(command)), requestCount);
  assert.deepEqual(requests, [dropCommand, previewCommand]);
});

test("Add instance keeps a single selection and saves only the selected draft", async t => {
  const page = await openDesktop(t);
  await openDetail(page);
  await button(page, /Add instance/i).click();
  const add = addScreen(page);
  const first = add.getByRole("radio", { name: /Frontend/ });
  const second = add.getByRole("radio", { name: /Backend API/ });
  await first.waitFor();
  assert.equal(await first.isChecked(), true);
  await second.check();
  assert.equal(await first.isChecked(), false);
  assert.equal(await second.isChecked(), true);
  const layout = checkLayout();
  await layout.bounds("Add instance first card", add.getByRole("article").first(), { x: 272, y: 338, width: 1140, height: 124 });
  await layout.bounds("Save instance slot", button(add, "Save instance"), { y: 783, height: 36 }, 5);
  await button(add, "Save instance").click();
  assert.deepEqual(await calls(page, "project_instance_add"), [{
    projectId: "orbit", draft: { ...draft.instances[1], editedCommand: null },
  }]);
  layout.done();
});

const clonePreview = { value: { repository: "https://github.com/acme/orbit.git", branch: "preview", destinationName: "orbit" } };
const cloneInvalid = { error: "Clone request is invalid." };
const invalidRepository = "not-a-repository";
const clonePreviewResponse = { byRepository: { "": cloneInvalid, [invalidRepository]: cloneInvalid, [repository]: clonePreview } };
const cloneSection = page => page.getByRole("region", { name: /Clone from URL|Repository and destination/i });
const cloneUrl = page => addScreen(page).getByRole("textbox", { name: /repository URL/i });
const cloneStart = page => button(addScreen(page), /^Clone( repository)?$/i);
const cloneDestination = page => cloneSection(page).getByText(/^(?:Branch: preview\s*·\s*)?(?:Clone into )?C:\\dev\\orbit$/i);

async function openClone(page) {
  await openAdd(page);
  await button(addScreen(page), "Clone from URL").click();
  await cloneUrl(page).waitFor();
}

test("Clone form previews the valid destination and disables known-invalid requests", async t => {
  const page = await openDesktop(t, {
    github_clone_preview: clonePreviewResponse,
  });
  await openClone(page);
  const layout = checkLayout();
  await layout.bounds("clone form card", cloneSection(page), { x: 272, y: 216, width: 1140, height: 442 }, 6);
  layout.check(await cloneStart(page).isDisabled(), "Clone should be disabled for an empty URL");
  await cloneUrl(page).fill(repository);
  await cloneDestination(page).waitFor();
  layout.check(await cloneStart(page).isEnabled(), "valid preview and parent folder should enable Clone");
  await cloneUrl(page).fill(invalidRepository);
  await cloneDestination(page).waitFor({ state: "hidden" });
  layout.check(await cloneStart(page).isDisabled(), "Clone should be disabled once the invalid URL clears the valid preview");
  await cloneUrl(page).fill(repository);
  await cloneDestination(page).waitFor();
  layout.check(await cloneStart(page).isEnabled(), "valid preview and parent folder should enable Clone");
  assert.deepEqual(await calls(page, "github_clone_start"), []);
  await screenshot(page, "clone-ready");
  await viewportFit(page, layout, [["repository URL", cloneUrl(page)], ["folder name", addScreen(page).getByRole("textbox", { name: "Folder name" })],
    ["Clone", cloneStart(page)]]);
  layout.done();
});

test("Clone progress can cancel and retry without starting, and success opens an editable review", async t => {
  const page = await openDesktop(t, {
    github_clone_preview: clonePreviewResponse,
    github_clone_start: { sequence: [{ deferred: true }, { deferred: true }] },
  });
  await openClone(page);
  await cloneUrl(page).fill(repository);
  await cloneDestination(page).waitFor();
  await cloneStart(page).click();
  const layout = checkLayout();
  await layout.bounds("clone progress indicator", addScreen(page).getByRole("progressbar"), { x: 288, y: 348, width: 1108 }, 8);
  await screenshot(page, "clone-progress");
  // The current form exposes two Cancel buttons; the in-flight action is inside the clone region.
  const cancelClone = button(addScreen(page), "Cancel clone");
  await (await cancelClone.isVisible() ? cancelClone : button(cloneSection(page), "Cancel")).click();
  const [initial] = await calls(page, "github_clone_start");
  assert.deepEqual(await calls(page, "github_clone_cancel"), [{ operationId: initial.operationId }]);
  await addScreen(page).getByText(/Clone cancel(?:l)?ed/i).first().waitFor();
  const retry = button(addScreen(page), /Retry clone/i);
  layout.check(await retry.isVisible(), "canceled clone should show a dedicated Retry clone action");
  await screenshot(page, "clone-canceled");
  await (await retry.isVisible() ? retry : cloneStart(page)).click();
  const [, retried] = await calls(page, "github_clone_start");
  assert.notEqual(retried.operationId, initial.operationId);
  assert.equal(retried.repository, initial.repository);
  assert.equal(retried.parent, initial.parent);
  await page.evaluate(draft => window.projectsFixture.resolve("github_clone_start", draft), draft);
  const review = addScreen(page).getByRole("heading", { name: /Review cloned project/i });
  const edited = addScreen(page).getByRole("textbox", { name: /Instance 1 command/i });
  await edited.fill("npm run preview");
  layout.check(await review.isVisible(), "completed clone should explicitly enter a review state");
  await expectValue(edited, "npm run preview");
  assert.deepEqual(await calls(page, "project_add"), [], "clone and review should never save automatically");
  assert.deepEqual(await calls(page, "dependency_setup_install"), [], "clone and review should never install");
  assert.deepEqual(await calls(page, "project_run"), [], "clone and review should never run the project");
  await screenshot(page, "clone-review");
  layout.done();
});

test("Clone authentication failure explains Git credentials and offers a retry without saving, installing or starting", async t => {
  const page = await openDesktop(t, {
    github_clone_preview: clonePreviewResponse,
    github_clone_start: {
      sequence: [
        { error: { code: "clone_auth_required", message: "Authentication is required to access this repository." } },
        { error: { code: "clone_network_unavailable", message: "Network connection is unavailable." } },
      ],
    },
  });
  await openClone(page);
  await cloneUrl(page).fill(repository);
  await cloneDestination(page).waitFor();
  await cloneStart(page).click();
  const add = addScreen(page);
  const guidance = cloneSection(page).getByRole("alert").filter({ hasText: /Git credential helper or SSH key/i });
  await guidance.waitFor();
  assert.match(await guidance.innerText(), /authenticat.*retry/i);
  assert.equal(await add.getByRole("progressbar").isVisible(), false, "failed clone should stop showing progress");
  assert.equal(await cloneUrl(page).isEnabled(), true, "failed clone should allow editing the repository");
  await expectValue(cloneUrl(page), repository);
  assert.equal(await saveProject(page).isDisabled(), true, "failed clone should leave Save disabled");

  const retry = button(add, /Retry clone/i);
  const offersRetry = await retry.isVisible();
  await (offersRetry ? retry : cloneStart(page)).click();
  await cloneSection(page).getByRole("alert").filter({ hasText: /Network error\. Check your connection/i }).waitFor();
  const requests = await calls(page, "github_clone_start");
  assert.equal(requests.length, 2, "retry should start exactly one new clone");
  const [{ operationId: initialId, ...initial }, { operationId: retryId, ...retried }] = requests;
  assert.notEqual(retryId, initialId, "retry should use a new operation ID");
  assert.deepEqual(retried, initial, "retry should use the same repository and destination");
  assert.deepEqual(await calls(page, "project_add"), [], "authentication failure and retry should never save");
  assert.deepEqual(await calls(page, "dependency_setup_install"), [], "authentication failure and retry should never install");
  assert.deepEqual(await calls(page, "project_run"), [], "authentication failure and retry should never run the project");
  assert.deepEqual(await calls(page, "instance_start"), [], "authentication failure and retry should never start an instance");
  assert.ok(offersRetry, "authentication failure should show a dedicated Retry clone action");
});

// 06 Dialogs and dependency setup.
test("Delete uses an in-page dialog and submits only after confirmation", async t => {
  const page = await openDesktop(t, { project_remove: { value: null } });
  let nativeConfirm = false;
  page.on("dialog", async dialog => {
    nativeConfirm = true;
    await dialog.dismiss();
  });
  const remove = button(projectsPanel(page), "Delete Pocket mobile");
  await remove.click();
  const dialog = page.getByRole("dialog", { name: /Remove Pocket mobile|Delete Pocket mobile/i });
  assert.equal(nativeConfirm, false, "Delete should use the themed in-page dialog instead of native confirm");
  await dialog.waitFor();
  const layout = checkLayout();
  await centeredDialog(dialog, layout, "Delete");
  layout.check(await dialog.getByText(/files (are|will) not be deleted/i).isVisible(), "Delete should explain that project files stay on disk");
  await screenshot(page, "delete-project");
  await viewportFit(page, layout, [["Cancel delete", button(dialog, "Cancel")], ["Confirm delete", button(dialog, /^(Delete|Remove)$/i)]]);
  await button(dialog, "Cancel").click();
  assert.deepEqual(await calls(page, "project_remove"), []);
  await remove.click();
  await button(dialog, /^(Delete|Remove)$/i).click();
  assert.deepEqual(await calls(page, "project_remove"), [{ projectId: "pocket" }]);
  layout.done();
});

test("Dependency review updates the same rows and retries only the failed step", async t => {
  const ci = { workingDir: `${root}\\apps\\web`, executable: "npm", args: ["ci"], mayCreateLockfile: false };
  const install = { workingDir: `${root}\\apps\\api`, executable: "npm", args: ["install"], mayCreateLockfile: true };
  const page = await openDesktop(t, {
    dependency_setup_preview: { value: [ci, install] },
    dependency_setup_install: { sequence: [
      { value: [{ step: ci, succeeded: true }] },
      { deferred: true },
      { value: [{ step: install, succeeded: true }] },
    ] },
  });
  await openAdd(page);
  await button(addScreen(page), "Browse folder").click();
  await saveProject(page).click();
  const dialog = page.getByRole("dialog", { name: /Install project dependencies/i });
  await dialog.waitFor();
  const rows = dialog.getByRole("listitem");
  const web = rows.filter({ hasText: ci.workingDir });
  const api = rows.filter({ hasText: install.workingDir });
  const layout = checkLayout();
  await centeredDialog(dialog, layout, "Dependency review");
  assert.equal(await rows.count(), 2);
  layout.check(await web.getByText(/lockfile.*used|use.*lockfile/i).isVisible(), "review should explain the existing lockfile");
  layout.check(await api.getByText(/lockfile.*creat|creat.*lockfile/i).isVisible(), "review should identify the command that may create a lockfile");
  assert.deepEqual(await calls(page, "dependency_setup_install"), []);
  await screenshot(page, "dependencies-review");
  const approve = button(dialog, "Install and save");
  await viewportFit(page, layout, [["install and save", approve], ["save without installing", button(dialog, "Save without installing")],
    ["back to editing", button(dialog, "Back to editing")]]);
  await page.setViewportSize({ width: 1440, height: 900 });
  await approve.click();
  await page.waitForFunction(() => window.projectsFixture.requests.filter(({ command }) => command === "dependency_setup_install").length === 2);
  layout.check(await api.getByText(/^Installing(?:…|\.\.\.)?$/i).isVisible(), "installing state should be displayed in the active API step row");
  layout.check(await web.getByText(/^Installed$/i).isVisible(), "finished Web step should already show Installed in its row");
  await screenshot(page, "dependencies-installing");
  await page.evaluate(step => window.projectsFixture.resolve("dependency_setup_install", [{ step, succeeded: false }]), install);
  const retry = button(dialog, "Retry failed");
  await retry.waitFor();
  layout.check(await api.getByText(/^Failed$/i).isVisible(), "Failed should replace Installing inside the API step row");
  layout.check(await web.getByText(/^Installed$/i).isVisible(), "Web step should retain Installed in the same row");
  await screenshot(page, "dependencies-failed");
  await retry.click();
  await retry.waitFor({ state: "hidden" });
  layout.check(await rows.count() === 2 && await dialog.getByText(/^Installed$/i).count() === 2,
    "retry success should leave exactly two reviewed rows, both Installed, with no duplicate results");
  layout.check(!await dialog.getByText(/^Failed$/i).isVisible(), "successful retry should remove stale Failed state");
  assert.deepEqual((await calls(page, "dependency_setup_install")).map(call => call.steps), [[ci], [install], [install]]);
  assert.equal((await calls(page, "project_add")).length, 1, "Retry should not save the project a second time");
  assert.deepEqual(await calls(page, "project_run"), []);
  await screenshot(page, "dependencies-installed");
  await button(dialog, "Done").click();
  layout.done();
});

test("Plaintext .env confirmation uses the shared surface and cancel never writes", async t => {
  const page = await openDesktop(t);
  const pane = await openEnvironment(page);
  await pane.getByLabel("Variable value 1", { exact: true }).fill("http://localhost:3001");
  const save = button(pane, /^Save (Default|changes)$/i);
  await save.click();
  const dialog = page.getByRole("dialog", { name: /Write plaintext environment file/i });
  await dialog.waitFor();
  const layout = checkLayout();
  await centeredDialog(dialog, layout, "Write .env");
  layout.check(await dialog.getByText(/Git tracks|tracked by Git/i).isVisible(), "tracked destination should have a Git warning");
  await screenshot(page, "environment-write-confirmation");
  await viewportFit(page, layout, [["cancel write", button(dialog, "Cancel")], ["confirm write", button(dialog, "Write .env")]]);
  await button(dialog, "Cancel").click();
  assert.deepEqual(await calls(page, "environment_file_save"), []);
  await save.click();
  await button(dialog, "Write .env").click();
  const writes = await calls(page, "environment_file_save");
  assert.equal(writes.length, 1);
  assert.equal(writes[0].expectedRevision, "revision-1");
  layout.done();
});

test("Stale .env save replaces the normal callout and keeps edits available for reload", async t => {
  const page = await openDesktop(t, {
    environment_file_save: { error: { code: "environment_file_stale" } },
  });
  const pane = await openEnvironment(page);
  const normal = pane.getByText(/plaintext.*outside vault protection/i);
  await normal.waitFor();
  const value = pane.getByLabel("Variable value 1", { exact: true });
  const editedValue = "http://localhost:3001";
  const save = button(pane, /^Save (Default|changes)$/i);
  await value.fill(editedValue);
  await save.click();
  await button(page.getByRole("dialog", { name: /Write plaintext environment file/i }), "Write .env").click();
  const stale = pane.getByText(/(?:changed on disk|changed since preview).*reload/i);
  await stale.waitFor();
  const reload = button(pane, "Reload .env");
  await expectValue(value, editedValue);
  assert.deepEqual({
    normalCallout: await normal.isVisible(),
    addDisabled: await button(pane, /Add variable/i).isDisabled(),
    saveDisabled: await save.isDisabled(),
    reloadAvailable: await reload.isVisible() && await reload.isEnabled(),
  }, { normalCallout: false, addDisabled: true, saveDisabled: true, reloadAvailable: true });
});

test("Vault unlock is centered over the workspace and cancel keeps the launch stopped", async t => {
  const page = await openDesktop(t, { project_run: { error: { code: "vault_locked" } } });
  await button(projectsPanel(page), "Run Pocket mobile").click();
  const dialog = page.getByRole("dialog", { name: "Unlock vault" });
  await dialog.waitFor();
  const layout = checkLayout();
  const surface = dialog.locator("form");
  // A full-viewport backdrop can wrap the surface; only the visible card needs the shared geometry.
  const dialogWidth = (await dialog.boundingBox()).width;
  await centeredDialog(dialogWidth > 700 ? surface : dialog, layout, "Unlock vault");
  layout.check(await dialog.getByLabel("Password").getAttribute("type") === "password", "vault entry should mask the password");
  await screenshot(page, "vault-unlock");
  await button(dialog, "Cancel").click();
  await dialog.waitFor({ state: "hidden" });
  assert.equal((await calls(page, "project_run")).length, 1);
  assert.deepEqual(await calls(page, "vault_unlock"), []);
  layout.done();
});

test("Vault unlock uses a warm backdrop and a 20px lock while regular dialogs use black", async t => {
  const page = await openDesktop(t, { project_run: { error: { code: "vault_locked" } } });
  await button(projectsPanel(page), "Run Pocket mobile").click();
  const vault = page.getByRole("dialog", { name: "Unlock vault" });
  await vault.waitFor();
  const layout = checkLayout();
  const scrim = await vault.evaluate(dialog => {
    const backdrop = getComputedStyle(dialog, "::backdrop").backgroundColor;
    return backdrop === "rgba(0, 0, 0, 0)" ? getComputedStyle(dialog).backgroundColor : backdrop;
  });
  const [red, green, blue, alpha = 1] = scrim.match(/[\d.]+/g).map(Number);
  layout.check(red > blue && blue > green && alpha > 0 && alpha < 1, `vault backdrop should be translucent warm plum; got ${scrim}`);
  await layout.bounds("vault lock", vault.locator('svg[aria-hidden="true"], img[alt=""]'), { width: 20, height: 20 }, 0);
  await button(vault, "Cancel").click();
  const pane = await openEnvironment(page);
  await pane.getByLabel("Variable value 1", { exact: true }).fill("http://localhost:3001");
  await button(pane, /^Save (Default|changes)$/i).click();
  const regular = page.getByRole("dialog", { name: /Write plaintext environment file/i });
  await regular.waitFor();
  const backdrop = await regular.evaluate(dialog => getComputedStyle(dialog, "::backdrop").backgroundColor);
  layout.check(/^rgba\(0, 0, 0, 0\.\d+\)$/.test(backdrop) && backdrop !== "rgba(0, 0, 0, 0)", `regular backdrop should be translucent black; got ${backdrop}`);
  await button(regular, "Cancel").click();
  layout.done();
});

test("Quit confirmation fits the minimum window and respects cancel and confirm", async t => {
  const page = await openDesktop(t, {
    close_handshake_check: { value: false },
    close_handshake_reply: { value: null },
    close_handshake_confirm: { value: null },
  });
  const requestClose = request => page.evaluate(request => window.projectsFixture.emit("stackpad://close-request", request), request);
  await requestClose("close-1");
  const dialog = page.getByRole("dialog", { name: /Instances still running/i });
  await dialog.waitFor();
  const layout = checkLayout();
  await centeredDialog(dialog, layout, "Quit");
  await screenshot(page, "quit-confirmation");
  await viewportFit(page, layout, [["cancel quit", button(dialog, "Cancel")], ["stop all and quit", button(dialog, "Stop all and quit")]]);
  await button(dialog, "Cancel").click();
  assert.deepEqual(await calls(page, "close_handshake_reply"), [{ requestId: "close-1", allow: false }]);
  assert.deepEqual(await calls(page, "close_handshake_confirm"), []);
  await requestClose("close-2");
  await button(dialog, "Stop all and quit").click();
  assert.deepEqual(await calls(page, "close_handshake_confirm"), [{ requestId: "close-2" }]);
  layout.done();
});

const reviewedDependency = {
  workingDir: `${root}\\apps\\web`, executable: "npm", args: ["ci"], mayCreateLockfile: false,
};

async function openDependencyReview(page) {
  await openAdd(page);
  await button(addScreen(page), "Browse folder").click();
  await saveProject(page).click();
  const dialog = page.getByRole("dialog", { name: /Install project dependencies/i });
  await dialog.waitFor();
  return dialog;
}

test("Dependency review Escape returns to editing with the Add draft intact", async t => {
  const page = await openDesktop(t, { dependency_setup_preview: { value: [reviewedDependency] } });
  const dialog = await openDependencyReview(page);
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  assert.equal(await addScreen(page).isVisible(), true, "Escape should only dismiss dependency review");
  assert.equal(await saveProject(page).isEnabled(), true, "the selected project draft should still be saveable");
  await saveProject(page).click();
  await dialog.waitFor();
  assert.deepEqual(await calls(page, "project_add"), []);
  assert.deepEqual(await calls(page, "dependency_setup_install"), []);
});

test("Dependency install and retry keep the active dialog and Add screen on Escape", async t => {
  const page = await openDesktop(t, {
    dependency_setup_preview: { value: [reviewedDependency] },
    dependency_setup_install: { sequence: [{ deferred: true }, { deferred: true }] },
  });
  const dialog = await openDependencyReview(page);
  const pendingRuns = ["Install and save", "Retry failed"];
  for (const action of pendingRuns) {
    await button(dialog, action).click();
    await page.keyboard.press("Escape");
    assert.deepEqual(
      { dialog: await dialog.isVisible(), add: await addScreen(page).isVisible() },
      { dialog: true, add: true },
      `${action} must keep the active dialog and Add screen`,
    );
    await page.evaluate(({ step, succeeded }) => {
      window.projectsFixture.resolve("dependency_setup_install", [{ step, succeeded }]);
    }, { step: reviewedDependency, succeeded: action === "Retry failed" });
  }
  await button(dialog, "Done").click();
  assert.equal((await calls(page, "project_add")).length, 1);
});

test("Native close is blocked throughout dependency save and install", async t => {
  const second = { ...reviewedDependency, workingDir: `${root}\\apps\\api` };
  const page = await openDesktop(t, {
    dependency_setup_preview: { value: [reviewedDependency, second] },
    project_add: { deferred: true },
    dependency_setup_install: { sequence: [{ deferred: true }, { deferred: true }, { deferred: true }] },
    close_handshake_check: { value: true },
    close_handshake_reply: { value: null },
  });
  const dialog = await openDependencyReview(page);
  await page.evaluate(() => {
    const ipc = window.__TAURI_INTERNALS__;
    const invoke = ipc.invoke;
    let steps = 0;
    ipc.invoke = (command, args) => {
      if (command === "dependency_setup_install") {
        // Deliver native close before the next install command reaches the bridge.
        window.projectsFixture.emit("stackpad://close-request", `before-step-${++steps}`);
      }
      return invoke(command, args);
    };
  });
  await button(dialog, "Install and save").click();
  await page.evaluate(() => {
    window.projectsFixture.emit("stackpad://close-request", "saving");
    window.projectsFixture.resolve("project_add", "orbit");
  });
  const completeStep = (step, succeeded) => page.evaluate(({ step, succeeded }) => {
    window.projectsFixture.resolve("dependency_setup_install", [{ step, succeeded }]);
  }, { step, succeeded });
  await page.evaluate(() => window.projectsFixture.emit("stackpad://close-request", "installing"));
  await completeStep(reviewedDependency, true);
  await completeStep(second, false);
  await button(dialog, "Retry failed").click();
  await page.evaluate(() => window.projectsFixture.emit("stackpad://close-request", "retrying"));
  await completeStep(second, true);
  await button(dialog, "Done").waitFor();
  assert.deepEqual(await calls(page, "close_handshake_check"), [], "native close must never proceed during setup");
  assert.deepEqual(await calls(page, "close_handshake_reply"),
    ["saving", "before-step-1", "installing", "before-step-2", "before-step-3", "retrying"]
      .map(requestId => ({ requestId, allow: false })));
});

async function showAppSettings(page) {
  await button(page.getByRole("complementary", { name: "Primary navigation" }), "App Settings").click();
  await page.getByRole("heading", { name: "App Settings", exact: true }).waitFor();
}

test("Launch vault lookup does not open a prompt after leaving Projects", async t => {
  const page = await openDesktop(t, {
    project_run: { error: { code: "vault_locked" } },
    vault_get_state: { deferred: true },
  });
  await button(projectsPanel(page), "Run Pocket mobile").click();
  await page.waitForFunction(() => window.projectsFixture.requests.some(({ command }) => command === "vault_get_state"));
  await showAppSettings(page);
  await page.evaluate(() => window.projectsFixture.resolve("vault_get_state", { configured: true, unlocked: false }));
  assert.equal(await page.getByRole("dialog", { name: "Unlock vault" }).isVisible(), false);
  assert.equal((await calls(page, "project_run")).length, 1);
});

for (const action of ["Migrate encrypted Default", "Recover legacy values"]) {
  test(`${action} vault lookup does not prompt after switching profiles`, async t => {
    const page = await openDesktop(t, {
      environment_migration_sources: { value: { encryptedDefault: true, legacyOverrides: true } },
      vault_get_state: { sequence: [
        { value: { configured: true, unlocked: false } }, { deferred: true },
        { value: { configured: true, unlocked: true } },
      ] },
      environment_profile_editor: profileEditorResponse(["STAGING_KEY"]),
    });
    const pane = await openEnvironment(page);
    await button(pane, action).click();
    await page.waitForFunction(() =>
      window.projectsFixture.requests.filter(({ command }) => command === "vault_get_state").length === 2);
    await pane.getByRole("combobox", { name: "Configuration" }).selectOption({ label: "Staging" });
    await page.waitForFunction(() => document.querySelector('[aria-label="Variable name 1"]')?.value === "STAGING_KEY");
    await page.evaluate(() => window.projectsFixture.resolve("vault_get_state", { configured: true, unlocked: false }));
    assert.equal(await page.getByRole("dialog", { name: "Unlock vault" }).isVisible(), false, "Staging should not be interrupted");
    assert.deepEqual(await calls(page, "environment_file_migrate"), []);
    assert.deepEqual(await calls(page, "instance_environment_legacy_migrate"), []);
  });
}

test("Dialog name and password input boundaries contrast at least 3:1", async t => {
  const { page, pane, setup } = await openProfileSetup(t, { responses: {
    environment_migration_sources: { value: { encryptedDefault: false, legacyOverrides: true } },
    project_run: { error: { code: "vault_locked" } },
  } });
  const layout = checkLayout();
  async function checkBoundary(input, name) {
    const ratios = await input.evaluate(input => {
      input.blur();
      const style = getComputedStyle(input);
      let surface = input.parentElement;
      while (getComputedStyle(surface).backgroundColor === "rgba(0, 0, 0, 0)") surface = surface.parentElement;
      const luminance = color => {
        const [red, green, blue] = color.match(/[\d.]+/g).slice(0, 3).map(channel => {
          const component = Number(channel) / 255;
          return component <= 0.04045 ? component / 12.92 : ((component + 0.055) / 1.055) ** 2.4;
        });
        return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
      };
      const border = luminance(style.borderTopColor);
      const ratio = color => {
        const adjacent = luminance(color);
        return (Math.max(border, adjacent) + 0.05) / (Math.min(border, adjacent) + 0.05);
      };
      return { fill: ratio(style.backgroundColor), surface: ratio(getComputedStyle(surface).backgroundColor) };
    });
    for (const [adjacent, ratio] of Object.entries(ratios)) {
      layout.check(ratio >= 3, `${name} boundary against ${adjacent}: ${ratio.toFixed(2)}:1, expected at least 3:1`);
    }
  }
  await checkBoundary(setup.getByLabel("Profile name"), "Profile name");
  await button(setup, "Cancel").click();
  await button(pane, "Recover legacy values").click();
  const recovery = page.getByRole("dialog", { name: "Recover legacy values" });
  await checkBoundary(recovery.getByLabel("New profile name"), "Recovery name");
  await button(recovery, "Cancel").click();
  await button(page.getByRole("complementary", { name: "Primary navigation" }), "Projects").click();
  await button(projectsPanel(page), "Run Pocket mobile").click();
  const vault = page.getByRole("dialog", { name: "Unlock vault" });
  await checkBoundary(vault.getByLabel("Password"), "Password");
  layout.done();
});

for (const { label, initial, configured, submit } of [
  { label: "locked", initial: { value: { configured: true, unlocked: false } }, configured: true, submit: "Unlock" },
  { label: "unavailable", initial: { error: { code: "store_unavailable" } }, configured: false, submit: "Create password" },
]) {
  test(`New profile continues in the same context when vault state starts ${label}`, async t => {
    const page = await openDesktop(t, {
      vault_get_state: { sequence: [
        initial, { value: { configured, unlocked: false } }, { value: { configured: true, unlocked: true } },
      ] },
      vault_unlock: { value: null },
      environment_profile_create: { value: null },
      environment_profile_names: { sequence: [{ value: ["Default", "Staging"] }, { value: ["Default", "Staging", "QA"] }] },
      environment_profile_editor: profileEditorResponse([]),
    });
    const pane = await openEnvironment(page);
    const create = button(pane, "+ New profile");
    assert.equal(await create.isEnabled(), true, "profile creation must handle an initially inaccessible vault");
    await create.click();
    const vault = page.getByRole("dialog", { name: configured ? "Unlock vault" : "Create password" });
    await vault.getByLabel("Password").fill("synthetic browser passphrase");
    await button(vault, submit).click();
    const setup = page.getByRole("dialog", { name: "Set up environment profile" });
    await setup.getByLabel("Profile name").fill("QA");
    await button(setup, "Create profile").click();
    await setup.waitFor({ state: "hidden" });
    assert.deepEqual(await calls(page, "environment_profile_create"), [{ projectId: "orbit", instanceId: "web", name: "QA" }]);
  });
}

test("New manual profile editor loads when plaintext discovery fails", async t => {
  const page = await openDesktop(t, {
    vault_get_state: { value: { configured: true, unlocked: true } },
    instance_environment_example: { sequence: [
      desktopResponses.instance_environment_example, desktopResponses.instance_environment_example,
      { error: { code: "environment_file_unreadable" } }, { error: { code: "environment_file_unreadable" } },
    ] },
    environment_file_preview: { sequence: [
      desktopResponses.environment_file_preview, { error: { code: "environment_file_unreadable" } },
    ] },
    environment_profile_create: { value: null },
    environment_profile_names: { sequence: [{ value: ["Default", "Staging"] }, { value: ["Default", "Staging", "QA"] }] },
    environment_profile_editor: profileEditorResponse([]),
  });
  const pane = await openEnvironment(page);
  await button(pane, "+ New profile").click();
  const setup = page.getByRole("dialog", { name: "Set up environment profile" });
  await setup.getByText(/could not check environment files/i).waitFor();
  await setup.getByLabel("Profile name").fill("QA");
  await button(setup, "Create profile").click();
  await setup.waitFor({ state: "hidden" });
  const configuration = pane.getByRole("combobox", { name: "Configuration" });
  assert.equal(await configuration.locator("option:checked").innerText(), "QA");
  assert.deepEqual(await calls(page, "environment_profile_create"), [{ projectId: "orbit", instanceId: "web", name: "QA" }]);
  assert.deepEqual(await calls(page, "environment_profile_editor"), [{ projectId: "orbit", instanceId: "web", name: "QA" }],
    "encrypted profile keys should load independently of the plaintext sources");
  assert.equal(await button(pane, "+ Add variable").isEnabled(), true);
});

test("Disappearing .env returns focus to profile source without creating on Enter", async t => {
  const { page, setup, source } = await openProfileSetup(t, { existing: true, responses: {
    environment_profile_import_preview: { deferred: true },
    environment_profile_create: { value: null },
    environment_profile_editor: profileEditorResponse([]),
  } });
  await setup.getByLabel("Profile name").fill("QA");
  await source.selectOption({ label: setupOptions.existing });
  await button(setup, "Review variables").click();
  await page.evaluate(() => window.projectsFixture.resolve("environment_profile_import_preview",
    { exists: false, keys: [], revision: "missing", gitTracking: "unknown" }));
  await setup.getByText(/\.env file is no longer available/i).waitFor();
  const importOption = source.getByRole("option", { name: setupOptions.existing, exact: true });
  const importAvailable = await importOption.count() > 0 && await importOption.isEnabled();
  const sourceFocused = await source.evaluate(input => document.activeElement === input);
  await page.keyboard.press("Enter");
  assert.deepEqual({
    importAvailable, sourceFocused,
    emptyCreations: (await calls(page, "environment_profile_create")).length,
  }, { importAvailable: false, sourceFocused: true, emptyCreations: 0 });
  assert.deepEqual(await calls(page, "environment_profile_create_with_entries"), []);
});

// Slice 1 review regressions.
test("Projects shows Today and Yesterday with a time and keeps the full timestamp on hover", async t => {
  const recent = structuredClone(populated);
  const today = new Date();
  today.setHours(9, 37, 0, 0);
  const yesterday = new Date(today);
  yesterday.setDate(yesterday.getDate() - 1);
  const older = new Date(yesterday);
  older.setDate(older.getDate() - 1);
  for (const [i, date] of [today, yesterday, older].entries()) {
    recent.projects[i].lastRunUnixSeconds = date.getTime() / 1000;
  }
  const page = await openProjects(t, recent);
  for (const [i, label] of ["Today", "Yesterday", null].entries()) {
    const cell = projectsPanel(page).getByRole("row", { name: new RegExp(recent.projects[i].name) }).locator(".last-run");
    const date = [today, yesterday, older][i];
    const expected = await page.evaluate(({ stamp, label }) => {
      const date = new Date(stamp);
      return label ? `${label}, ${date.toLocaleTimeString(undefined, { timeStyle: "short" })}` :
        date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
    }, { stamp: date.getTime(), label });
    assert.equal(await cell.innerText(), expected);
    assert.ok(await cell.getAttribute("title"));
  }
  assert.equal(await projectsPanel(page).getByText("Never", { exact: true }).count(), 1);
});

test("Projects review 1: last-run values and row actions fit at 801px and 720px", async t => {
  const recent = structuredClone(populated);
  recent.projects[0].lastRunUnixSeconds = Math.floor(Date.now() / 1000) - 90;
  const page = await openProjects(t, recent);
  const panel = projectsPanel(page);
  const table = panel.getByRole("table");
  await table.waitFor();
  const layout = checkLayout();
  const index = (await table.getByRole("columnheader").allTextContents()).findIndex(text => /last run/i.test(text));
  assert.ok(index >= 0, "Last run column should remain discoverable");
  for (const width of [801, 720]) {
    await page.setViewportSize({ width, height: 480 });
    for (const [projectName, actions] of [["Orbit workspace", ["Stop", "Open"]], ["Pocket mobile", ["Run", "Open", "Delete"]]]) {
      const row = table.getByRole("row", { name: new RegExp(projectName) });
      const cell = row.getByRole("cell").nth(index);
      await cell.scrollIntoViewIfNeeded();
      const value = await cell.innerText();
      assert.ok(projectName === "Pocket mobile" ? /Never/i.test(value) : /\d/.test(value), `${projectName} should have a Last run value`);
      const readable = await cell.evaluate(el => {
        const range = document.createRange();
        range.selectNodeContents(el);
        let { left, right } = el.getBoundingClientRect();
        left = Math.max(left, 0);
        right = Math.min(right, innerWidth);
        for (let parent = el.parentElement; parent; parent = parent.parentElement) {
          if (getComputedStyle(parent).overflowX === "visible") continue;
          const box = parent.getBoundingClientRect();
          left = Math.max(left, box.left + parent.clientLeft);
          right = Math.min(right, box.left + parent.clientLeft + parent.clientWidth);
        }
        const lines = [...range.getClientRects()];
        return lines.length > 0 && lines.every(line => line.left >= left - 1 && line.right <= right + 1);
      });
      layout.check(readable, `${width}px: ${projectName} Last run value "${value}" should be readable after scrolling it into view`);
      for (const action of actions) {
        const control = button(row, `${action} ${projectName}`);
        await control.scrollIntoViewIfNeeded();
        const box = await control.boundingBox();
        layout.check(box && box.x >= 0 && box.x + box.width <= width, `${width}px: ${projectName} ${action} should be reachable`);
        await control.click({ trial: true });
      }
    }
  }
  layout.done();
});

test("Projects review 2: keyboard Retry moves focus into recovery; background recovery preserves focus", async t => {
  const layout = checkLayout();
  for (const keyboard of [true, false]) {
    const page = await openProjects(t, empty, "error");
    const panel = projectsPanel(page);
    const retry = button(panel, "Retry");
    await retry.waitFor();
    if (keyboard) {
      await retry.focus();
      await retry.evaluate(button => button.addEventListener("keydown", event => {
        if (event.key === "Enter") window.projectsFixture.finish();
      }, { once: true }));
      await page.keyboard.press("Enter");
    } else {
      await projectSearch(page).focus();
      await page.evaluate(() => {
        window.projectsFixture.finish();
        window.projectsFixture.emit("stackpad://app-event", null);
      });
    }
    await panel.getByRole("heading", { name: /No projects yet/i }).waitFor();
    if (keyboard) {
      const active = await panel.evaluate(el => {
        const focused = document.activeElement;
        return (el.contains(focused) || focused.matches("main :is(h1, h2)")) && focused.getBoundingClientRect().height > 0;
      });
      layout.check(active, "keyboard Retry should focus a visible recovery heading or control instead of dropping focus to the body");
    } else {
      layout.check(await projectSearch(page).evaluate(el => el === document.activeElement), "background recovery should preserve search focus");
    }
  }
  layout.done();
});

test("Projects polling preserves keyboard recovery focus when saved rows change", async t => {
  const page = await openProjects(t, populated, "error");
  const panel = projectsPanel(page);
  const retry = button(panel, "Retry");
  await retry.evaluate(button => button.addEventListener("keydown", event => {
    if (event.key === "Enter") window.projectsFixture.finish();
  }, { once: true }));
  await retry.press("Enter");
  await panel.getByRole("row", { name: /Orbit workspace/ }).waitFor();
  const focusedControl = () => panel.evaluate(el => {
    const active = document.activeElement;
    if (!el.contains(active) && !active.matches("main :is(h1, h2)")) return null;
    return [active.tagName, active.getAttribute("aria-label") ?? active.textContent];
  });
  const recoveredFocus = await focusedControl();
  assert.ok(recoveredFocus, "keyboard Retry should focus a recovery heading or control");
  const updated = structuredClone(populated);
  updated.projects[1].name = "Pocket mobile updated";
  await page.evaluate(snapshot => window.projectsFixture.finish(snapshot), updated);
  await panel.getByRole("row", { name: /Pocket mobile updated/ }).waitFor({ timeout: 5000 });
  assert.deepEqual(await focusedControl(), recoveredFocus, "a later poll replacing Projects rows should preserve recovery focus");
});

test("Projects review 3: keyboard Open icon and Back restore focus to the exact icon", async t => {
  const page = await openDesktop(t);
  const open = button(projectsPanel(page), "Open Orbit workspace");
  await open.focus();
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { name: "Orbit workspace", exact: true }).waitFor();
  await button(page, /Back to Projects/i).focus();
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { name: "Projects", exact: true }).waitFor();
  await open.waitFor();
  assert.equal(await open.evaluate(element => element === document.activeElement), true,
    "Back should restore focus to the exact Open icon used to open Detail");
});

test("title bar caption controls stay flush at 1440px and 720px and distinguish Restore", async t => {
  const page = await openProjects(t, empty, "ready", captionResponses);
  const layout = checkLayout();
  const minimize = button(page, "Minimize");
  const maximize = button(page, "Maximize");
  const close = button(page, "Close");
  const restore = button(page, "Restore");
  const controls = [["Minimize", minimize], ["Maximize", maximize], ["Close", close]];

  for (const [width, height] of [[1440, 900], [720, 480]]) {
    await page.setViewportSize({ width, height });
    for (const [index, [name, control]] of controls.entries()) {
      const label = `${width}px ${name}`;
      await layout.bounds(label, control, { x: width - (3 - index) * 46, width: 46 }, 0);
      const glyph = await control.locator("svg").boundingBox();
      layout.check(glyph && glyph.width >= 10 && glyph.width <= 12 && glyph.height >= 10 && glyph.height <= 12,
        `${label} should have a visible 10–12px SVG glyph`);
    }
  }

  const visibleGeometry = control => control.locator("svg").evaluate(svg =>
    Array.from(svg.querySelectorAll("*"))
      .filter(shape => shape instanceof SVGGeometryElement && shape.getClientRects().length
        && getComputedStyle(shape).visibility === "visible")
      .map(shape => {
        const { x, y, width, height } = shape.getBBox();
        return { x, y, width, height, length: shape.getTotalLength() };
      }));
  const maximizeGlyph = await visibleGeometry(maximize);
  await minimize.click();
  await maximize.click();
  await page.evaluate(() => {
    window.projectsFixture.setResponse("window_control_state", true);
    window.dispatchEvent(new Event("focus"));
  });
  await restore.waitFor();
  assert.equal(await maximize.count(), 0, "maximized window should replace the Maximize accessible name");
  const restoreGlyph = await visibleGeometry(restore);
  assert.ok(maximizeGlyph.length && restoreGlyph.length, "both states should draw a visible glyph");
  assert.notDeepEqual(restoreGlyph, maximizeGlyph, "Restore should draw a different glyph");
  await restore.click();
  await close.click();
  assert.deepEqual(await calls(page, "window_control"), [
    { action: "minimize" }, { action: "toggle-maximize" }, { action: "toggle-maximize" }, { action: "close" },
  ]);
  layout.done();
});
