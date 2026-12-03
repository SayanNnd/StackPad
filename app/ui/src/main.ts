import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Row = { id: string; name: string; path: string; stackBadges: string[]; instanceNames: string[]; instanceCount: number; runningCount: number; status: string; lastRunUnixSeconds: number | null };
type Snapshot = { projects: Row[]; totalCount: number; runningCount: number; cpuPercent: number; memoryBytes: number };
type Detail = { id: string; name: string; path: string; status: string; uptimeSeconds: number | null; instances: { id: string; name: string; stack: string; command: string; state: string; metrics: { cpuPercent: number | null; workingSetBytes: number } | null; loopbackPort: number | null; exitCode: number | null }[] };
type DraftStack = "unknown" | "node" | "vite" | "expo" | "cargo";
type DraftInstance = { name: string; workingDir: string; executable: string; args: string[]; stack: DraftStack; selected: boolean; commandText: string };
type ProjectDraft = { folder: string; instances: Omit<DraftInstance, "commandText">[] };
const formatUptime = (seconds: number | null) => seconds === null ? "—" : seconds < 60 ? `${seconds}s` : seconds < 3600 ? `${Math.floor(seconds / 60)}m ${seconds % 60}s` : `${Math.floor(seconds / 3600)}h ${Math.floor(seconds / 60) % 60}m`;
const search = document.querySelector<HTMLInputElement>("#project-search")!;
const region = document.querySelector<HTMLElement>("#projects-region")!;
let snapshot: Snapshot | undefined, busy = false, dirty = false, loadFailed = false, liveUnavailable = false;
const text = (tag: string, value: string, className?: string) => { const el = document.createElement(tag); el.textContent = value; if (className) el.className = className; return el; };
const listError = document.querySelector<HTMLElement>("#list-error")!;
const actionError = document.querySelector<HTMLElement>("#action-error")!;
const retry = document.querySelector<HTMLButtonElement>("#retry-load")!;
const shutdownError = document.querySelector<HTMLElement>("#shutdown-error")!;
const privacyNote = document.querySelector<HTMLElement>(".privacy-note")!;
const page = document.querySelector<HTMLElement>(".page")!;
const detailPage = document.querySelector<HTMLElement>("#project-detail-page")!;
const detailBack = document.querySelector<HTMLButtonElement>("#detail-back")!;
let selectedProject: string | undefined, detailGeneration = 0, detailBusy = new Set<string>();
let detail: Detail | undefined, detailRefreshBusy = false, detailDirty = false;
let detailBulkBusy = false;
type LogLine = { stream: string; timestamp: string; errorLooking: boolean; text: string };
let selectedInstance: string | undefined, logGeneration = 0, logBusy = false, logDirty = false, logSnapshot = "";
const logPanel = document.querySelector<HTMLElement>("#log-panel")!;
const logSearch = document.querySelector<HTMLInputElement>("#log-search")!;
const logErrors = document.querySelector<HTMLInputElement>("#log-errors")!;
const logAuto = document.querySelector<HTMLInputElement>("#log-auto")!;
const logOutput = document.querySelector<HTMLElement>("#log-output")!;
const logError = document.querySelector<HTMLElement>("#log-error")!;
const logOpen = document.querySelector<HTMLButtonElement>("#log-open")!;
let logErrorSource: "load" | "action" | undefined;
function setLogError(message: string, source: "load" | "action") {
  if (source === "load" && logErrorSource === "action") return;
  logErrorSource = source; logError.textContent = message; logError.hidden = false;
}
function clearLogError() { logErrorSource = undefined; logError.hidden = true; }
async function refreshLogs() {
  const projectId = selectedProject, instanceId = selectedInstance;
  if (!projectId || !instanceId) return;
  if (logBusy) { logDirty = true; return; }
  logBusy = true;
  const generation = logGeneration;
  try {
    const [lines, available] = await Promise.all([
      invoke<LogLine[]>("instance_logs", { projectId, instanceId, search: logSearch.value, errorsOnly: logErrors.checked }),
      invoke<boolean>("instance_log_available", { projectId, instanceId })
    ]);
    if (generation !== logGeneration) return;
    logOpen.disabled = !available;
    if (logErrorSource === "load") clearLogError();
    const snapshot = JSON.stringify(lines);
    if (snapshot === logSnapshot) return;
    logSnapshot = snapshot;
    const scrollTop = logOutput.scrollTop;
    logOutput.replaceChildren(...lines.map(line => {
      const row = document.createElement("div"); row.className = line.errorLooking ? "log-line log-line-error" : "log-line";
      const timestamp = new Date(Number(line.timestamp));
      row.append(text("time", Number.isNaN(timestamp.getTime()) ? line.timestamp : timestamp.toLocaleTimeString()), text("span", line.stream), text("span", line.text));
      return row;
    }));
    if (!lines.length) logOutput.append(text("p", "No logs to display.", "log-empty"));
    logOutput.scrollTop = logAuto.checked ? logOutput.scrollHeight : scrollTop;
  } catch {
    if (generation === logGeneration) setLogError("Could not load logs.", "load");
  } finally {
    logBusy = false;
    if (logDirty) { logDirty = false; void refreshLogs(); }
  }
}
function selectInstance(id: string) {
  if (id === selectedInstance) return;
  selectedInstance = id; ++logGeneration; logSnapshot = ""; logOpen.disabled = true; logOutput.replaceChildren(); clearLogError();
  if (detail) { renderDetail(detail); void refreshLogs(); }
}
logSearch.oninput = () => { ++logGeneration; void refreshLogs(); };
logErrors.onchange = () => { ++logGeneration; void refreshLogs(); };
document.querySelector<HTMLButtonElement>("#log-clear")!.onclick = async () => {
  const projectId = selectedProject, instanceId = selectedInstance;
  if (!projectId || !instanceId) return;
  ++logGeneration;
  try { await invoke("clear_instance_logs", { projectId, instanceId }); if (selectedProject === projectId && selectedInstance === instanceId) { clearLogError(); void refreshLogs(); } }
  catch { if (selectedProject === projectId && selectedInstance === instanceId) setLogError("Could not clear logs.", "action"); }
};
logOpen.onclick = async () => {
  const projectId = selectedProject, instanceId = selectedInstance;
  if (!projectId || !instanceId) return;
  try { await invoke("open_instance_log", { projectId, instanceId }); if (selectedProject === projectId && selectedInstance === instanceId) clearLogError(); }
  catch { if (selectedProject === projectId && selectedInstance === instanceId) setLogError("Could not open log file.", "action"); }
};
async function showDetail(id: string) {
  const navigating = selectedProject !== id;
  selectedProject = id;
  if (navigating) {
    ++detailGeneration; ++logGeneration; logSnapshot = ""; logOpen.disabled = true; detail = undefined; selectedInstance = undefined; logPanel.hidden = true; logOutput.replaceChildren(); clearLogError();
    detailPage.hidden = false; page.classList.add("is-detail"); search.closest("label")!.hidden = false;
    document.querySelector<HTMLElement>("#detail-error")!.hidden = true;
    detailBack.focus();
  }
  if (detailRefreshBusy) { detailDirty = true; return; }
  const generation = detailGeneration;
  detailRefreshBusy = true;
  try {
    const result = await invoke<Detail>("project_detail", { projectId: id });
    if (generation !== detailGeneration || selectedProject !== id) return;
    detail = result;
    if (!result.instances.some(item => item.id === selectedInstance)) selectedInstance = result.instances[0]?.id;
    renderDetail(result); void refreshLogs();
  } catch {
    if (generation === detailGeneration) {
      const error = document.querySelector<HTMLElement>("#detail-error")!;
      error.textContent = detail ? "Could not refresh project details." : "Project details are unavailable.";
      error.hidden = false;
    }
  } finally {
    detailRefreshBusy = false;
    if (detailDirty) {
      detailDirty = false;
      if (selectedProject) void showDetail(selectedProject);
    }
  }
}
function leaveDetail() {
  const projectId = selectedProject;
  ++detailGeneration; ++logGeneration; selectedProject = undefined; selectedInstance = undefined; detail = undefined; detailPage.hidden = true; logPanel.hidden = true;
  page.classList.remove("is-detail"); search.closest("label")!.hidden = false; render();
  const opener = region.querySelector<HTMLButtonElement>(`.project-open[data-project-id="${CSS.escape(projectId ?? "")}"]`);
  (opener ?? document.querySelector<HTMLButtonElement>("#add-project"))?.focus();
}
function renderDetail(detail: Detail) {
  const tableRegion = document.querySelector<HTMLElement>("#detail-instances")!;
  const focused = document.activeElement instanceof HTMLButtonElement && tableRegion.contains(document.activeElement)
    ? { label: document.activeElement.getAttribute("aria-label"), name: document.activeElement.classList.contains("log-select") ? document.activeElement.textContent : null } : null;
  const title = document.querySelector<HTMLElement>("#detail-title")!;
  title.textContent = detail.name;
  document.querySelector<HTMLElement>("#detail-path")!.textContent = detail.path;
  const status = document.querySelector<HTMLElement>("#detail-status")!;
  status.textContent = detail.status; status.className = `status-pill status-${detail.status.toLowerCase()}`;
  const runningNow = detail.instances.some(item => item.state === "running" || item.state === "starting");
  const runAll = document.querySelector<HTMLButtonElement>("#detail-run-all")!;
  const stopAll = document.querySelector<HTMLButtonElement>("#detail-stop-all")!;
  runAll.hidden = runningNow;
  stopAll.hidden = !runningNow;
  runAll.disabled = detail.instances.length === 0 || detailBusy.size > 0 || detailBulkBusy || detail.status === "stopping";
  stopAll.disabled = !runningNow || detailBusy.size > 0 || detailBulkBusy || detail.status === "stopping";
  const running = detail.instances.filter(item => item.state === "running");
  const cpu = running.reduce((sum, item) => sum + (item.metrics?.cpuPercent ?? 0), 0);
  const memory = running.reduce((sum, item) => sum + (item.metrics?.workingSetBytes ?? 0), 0);
  const stats = document.querySelector<HTMLElement>("#detail-stats")!;
  stats.replaceChildren(...[
    ["Instances", `${running.length} / ${detail.instances.length}`],
    ["Uptime", formatUptime(detail.uptimeSeconds)],
    ["CPU", running.some(item => item.metrics?.cpuPercent != null) ? `${cpu.toFixed(1)}%` : "—"],
    ["Memory", running.some(item => item.metrics) ? `${(memory / 1048576).toFixed(1)} MiB` : "—"],
  ].map(([label, value]) => { const card = document.createElement("article"); card.className = "project-card"; card.append(text("small", label!), text("strong", value!)); return card; }));
  const table = document.createElement("table"); table.className = "project-table detail-table";
  const head = document.createElement("tr");
  for (const label of ["Instance", "Stack", "Command", "Port", "CPU", "Memory", "Actions"]) head.append(Object.assign(text("th", label), { scope: "col" }));
  const thead = document.createElement("thead"); thead.append(head);
  const body = document.createElement("tbody");
  for (const item of detail.instances) {
    const row = document.createElement("tr"); row.className = "selectable-row"; row.dataset.state = item.state.toLowerCase();
    const select = document.createElement("button"); select.type = "button"; select.className = "log-select"; select.textContent = item.name;
    select.title = item.name;
    if (item.id === selectedInstance) select.setAttribute("aria-current", "true");
    select.onclick = () => selectInstance(item.id);
    row.onclick = event => {
      if (event.target instanceof Element && !event.target.closest("button")) select.click();
    };
    const stateLabel = item.exitCode === null ? `${item.state[0]?.toUpperCase()}${item.state.slice(1)}` : `Exit ${item.exitCode}`;
    const name = document.createElement("td");
    const identity = document.createElement("div"); identity.className = "instance-identity";
    identity.append(select, text("small", stateLabel, "instance-state"));
    name.append(identity);
    const stack = document.createElement("td"); stack.append(text("span", item.stack, "badge"));
    row.append(name, stack, Object.assign(text("td", item.command, "detail-command"), { title: item.command }),
      text("td", item.loopbackPort === null ? "—" : String(item.loopbackPort)),
      text("td", item.metrics?.cpuPercent == null ? "—" : `${item.metrics.cpuPercent.toFixed(1)}%`),
      text("td", item.metrics ? `${(item.metrics.workingSetBytes / 1048576).toFixed(1)} MiB` : "—"));
    const actions = document.createElement("td"); const button = document.createElement("button");
    button.className = "button button-secondary button-instance-action"; button.type = "button";
    button.textContent = item.state === "running" || item.state === "starting" ? "Stop" : "Start";
     button.disabled = detailBusy.has(item.id) || detailBulkBusy; button.setAttribute("aria-label", `${button.textContent} ${item.name}`);
    button.onclick = async () => {
      if (detailBusy.has(item.id)) return; detailBusy.add(item.id); renderDetail(detail);
      try { await invoke(button.textContent === "Stop" ? "instance_stop" : "instance_start", { projectId: detail.id, instanceId: item.id }); }
      catch { const error = document.querySelector<HTMLElement>("#detail-error")!; error.textContent = `Could not ${button.textContent!.toLowerCase()} ${item.name}.`; error.hidden = false; }
      finally { detailBusy.delete(item.id); if (selectedProject === detail.id) void showDetail(detail.id); requestSnapshot(); }
    };
    actions.append(button); row.append(actions); body.append(row);
  }
  table.append(thead, body); tableRegion.replaceChildren(table);
  if (focused) Array.from(tableRegion.querySelectorAll("button")).find(button =>
    focused.label ? button.getAttribute("aria-label") === focused.label : button.classList.contains("log-select") && button.textContent === focused.name
  )?.focus();
  const selected = detail.instances.find(item => item.id === selectedInstance);
  logPanel.hidden = !selected;
  document.querySelector<HTMLElement>("#log-title")!.textContent = selected ? `${selected.name} logs` : "";
  document.querySelector<HTMLElement>("#log-stack")!.textContent = selected?.stack ?? "";
  const logStatus = document.querySelector<HTMLElement>("#log-status")!;
  logStatus.hidden = selected?.state.toLowerCase() !== "failed";
  logStatus.textContent = selected && !logStatus.hidden ? (selected.exitCode === null ? "Failed" : `Exit ${selected.exitCode}`) : "";
  logStatus.className = `status-pill status-${selected?.state.toLowerCase() ?? "stopped"} log-status`;
}
const addPage = document.querySelector<HTMLElement>("#add-project-page")!;
const addError = document.querySelector<HTMLElement>("#draft-error")!;
const setupCards = document.querySelector<HTMLElement>("#setup-cards")!;
const selectedCount = document.querySelector<HTMLElement>("#selected-count")!;
const folderSummary = document.querySelector<HTMLElement>("#folder-summary")!;
const browse = document.querySelector<HTMLButtonElement>("#browse-folder")!;
const customButton = document.querySelector<HTMLButtonElement>("#add-custom-instance")!;
const save = document.querySelector<HTMLButtonElement>("#save-project")!;
let draft: { folder: string; instances: DraftInstance[] } | undefined;
let saving = false, draftFields: Record<string, string> = {};
let picking = false, pickerGeneration = 0;
let addOpener: HTMLElement | null = null;
function showAdd() {
  if (saving) return;
  draft = undefined; draftFields = {}; save.disabled = true; addError.hidden = true; pickerGeneration++;
  page.classList.add("is-adding"); addPage.hidden = false; search.closest("label")!.hidden = false;
  renderDraft();
  browse.disabled = picking; browse.textContent = picking ? "Opening…" : "Browse folder";
  (picking ? document.querySelector<HTMLButtonElement>("#add-cancel")! : browse).focus();
}
function leaveAdd() {
  if (saving) return;
  pickerGeneration++; draft = undefined; addPage.hidden = true;
  browse.disabled = false; browse.textContent = "Browse folder";
  page.classList.remove("is-adding"); search.closest("label")!.hidden = false;
  (addOpener?.isConnected ? addOpener : document.querySelector<HTMLButtonElement>("#add-project"))?.focus();
}
function commandText(instance: ProjectDraft["instances"][number]) {
  return [instance.executable, ...instance.args].map(part => /\s/.test(part) || part.includes('"') || part === ""
    ? `"${part.replaceAll('"', '"""')}"` : part).join(" ");
}
const stackLabel = (stack: DraftStack) => ({ unknown: "Unknown", node: "Node", vite: "Vite", expo: "Expo", cargo: "Cargo" })[stack];
const updateAddControls = () => {
  browse.disabled = picking || saving;
  browse.textContent = picking ? "Opening…" : "Browse folder";
  customButton.disabled = !draft || picking || saving;
  save.disabled = !draft || picking || saving;
  for (const control of setupCards.querySelectorAll<HTMLInputElement>("input")) control.disabled = picking || saving;
  for (const button of [document.querySelector<HTMLButtonElement>("#add-cancel")!, document.querySelector<HTMLButtonElement>("#add-back")!]) button.disabled = saving;
};
function clearFieldError(key: string, input: HTMLInputElement) {
  delete draftFields[key];
  input.removeAttribute("aria-invalid");
  input.removeAttribute("aria-describedby");
  input.parentElement?.querySelector(".field-error")?.remove();
  if (!Object.keys(draftFields).length) addError.hidden = true;
}
function renderDraft() {
  folderSummary.replaceChildren(
    text("span", draft ? draft.folder.split(/[\\/]/).filter(Boolean).at(-1) || draft.folder : "Choose a project folder", "folder-name"),
    text("span", draft?.folder ?? "Detected setup will appear here.", "folder-path")
  );
  setupCards.replaceChildren();
  for (const [index, item] of (draft?.instances ?? []).entries()) {
    const card = document.createElement("article"); card.className = "setup-card";
    const check = document.createElement("input"); check.type = "checkbox"; check.checked = item.selected; check.setAttribute("aria-label", `Select instance ${index + 1}: ${item.name}`); check.onchange = () => { if (saving || picking) return; item.selected = check.checked; delete draftFields.instances; if (!Object.keys(draftFields).length) addError.hidden = true; renderDraft(); setupCards.querySelector<HTMLInputElement>(`input[aria-label="${CSS.escape(check.getAttribute("aria-label")!)}"]`)?.focus(); };
    const details = document.createElement("div"); details.className = "setup-details";
    const field = (key: "name" | "folder", label: string, value: string, oninput: (value: string) => void) => {
      const wrapper = document.createElement("label"); wrapper.className = "draft-field";
      const input = document.createElement("input"); input.value = value; input.setAttribute("aria-label", `Instance ${index + 1} ${label}`); input.oninput = () => { if (!saving && !picking) { oninput(input.value); clearFieldError(`${index}.${key}`, input); } };
      const message = draftFields[`${index}.${key}`];
      if (message) { const id = `draft-${index}-${key}-error`; input.setAttribute("aria-invalid", "true"); input.setAttribute("aria-describedby", id); const error = text("small", message, "field-error"); error.id = id; wrapper.append(input, error); }
      else wrapper.append(input);
      return { wrapper, input };
    };
    const nameField = field("name", "name", item.name, value => item.name = value);
    const dirField = field("folder", "working directory", item.workingDir, value => item.workingDir = value);
    details.append(nameField.wrapper, dirField.wrapper);
    const command = document.createElement("label"); command.className = "command-field"; command.append(text("span", "COMMAND"));
    const commandInput = document.createElement("input"); commandInput.value = item.commandText; commandInput.setAttribute("aria-label", `Instance ${index + 1} command`); commandInput.oninput = () => { if (!saving && !picking) { item.commandText = commandInput.value; clearFieldError(`${index}.command`, commandInput); } };
    const commandError = draftFields[`${index}.command`]; if (commandError) { const error = text("small", commandError, "field-error"); error.id = `draft-${index}-command-error`; commandInput.setAttribute("aria-invalid", "true"); commandInput.setAttribute("aria-describedby", error.id); command.append(commandInput, error); }
    else command.append(commandInput);
    const badge = text("span", stackLabel(item.stack), "badge"); card.append(check, details, command, badge); setupCards.append(card);
  }
  selectedCount.textContent = `${draft?.instances.filter(item => item.selected).length ?? 0} of ${draft?.instances.length ?? 0} selected`;
  updateAddControls();
}
async function pickFolder() {
  if (picking || saving) return;
  picking = true; const generation = pickerGeneration; updateAddControls(); addError.hidden = true;
  try {
    const result = await invoke<ProjectDraft | null>("add_project_pick_folder");
    if (generation !== pickerGeneration) return;
    if (result) { draftFields = {}; draft = { folder: result.folder, instances: result.instances.map(item => ({ ...item, commandText: commandText(item) })) }; renderDraft(); }
  } catch (reason) {
    if (generation === pickerGeneration) {
      const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
      addError.textContent = code === "folder_required" || code === "invalid_request"
        ? "Choose an existing project folder."
        : code === "detection_failed"
          ? "Could not read project metadata. Check folder permissions and try again."
          : "The project folder could not be opened. Try again.";
      addError.hidden = false;
    }
  } finally {
    picking = false;
    if (!addPage.hidden) updateAddControls();
  }
}
const requestSnapshot = () => {
  if (busy) { dirty = true; return; }
  busy = true;
  void invoke<Snapshot>("projects_list").then(value => {
    snapshot = value; loadFailed = false; render();
  }).catch(() => { loadFailed = true; render(); })
    .finally(() => {
      busy = false;
      listError.hidden = !(loadFailed || liveUnavailable);
      listError.textContent = loadFailed ? "Projects are temporarily unavailable." : "Live project updates are unavailable. Refresh to check for changes.";
      retry.textContent = liveUnavailable && !loadFailed ? "Refresh" : "Retry";
      retry.hidden = !(loadFailed || liveUnavailable);
      if (dirty) { dirty = false; requestSnapshot(); }
    });
};
function render() {
  const focused = document.activeElement instanceof HTMLButtonElement ? document.activeElement.getAttribute("aria-label") : null;
  if (!snapshot) {
    if (loadFailed) region.replaceChildren(text("p", "Projects could not be loaded."));
    else region.replaceChildren(text("p", "Loading projects…"));
    return;
  }
  const query = search.value.trim().toLocaleLowerCase();
  const rows = snapshot.projects.filter(row => [row.name, row.path, ...row.instanceNames].some(value => value.toLocaleLowerCase().includes(query)));
  privacyNote.hidden = snapshot.totalCount === 0;
  region.className = rows.length ? "panel project-list" : "panel empty-panel";
  if (!rows.length) {
    const heading = snapshot.totalCount ? "No matching projects" : "No projects yet";
    const message = snapshot.totalCount ? "Try a different project, path, or instance name." : "Add a project folder to detect and run its development instances.";
    if (!snapshot.totalCount) {
      const content = document.createElement("div"); content.className = "empty-content";
      const icon = document.createElement("div"); icon.className = "empty-icon"; icon.setAttribute("aria-hidden", "true");
      icon.innerHTML = '<svg viewBox="0 0 24 24"><path d="M3.75 6.75h6l2 2h8.5v9.5h-16.5z" /></svg>';
      content.append(icon, text("h2", heading), text("p", message));
      const action = document.createElement("div"); action.className = "empty-action";
      const add = document.createElement("button"); add.className = "button button-primary button-empty"; add.type = "button"; add.textContent = "Add your first project"; add.onclick = () => { addOpener = add; showAdd(); };
      action.append(add, text("p", "Open a project to manage its instances and view logs."));
      content.append(action); region.replaceChildren(content);
    } else {
      const content = document.createElement("div"); content.className = "empty-content";
      content.append(text("h2", heading), text("p", message)); region.replaceChildren(content);
    }
  } else {
    const table = document.createElement("table"); table.className = "project-table";
    const head = document.createElement("tr");
    for (const name of ["Project", "Stack", "Instances", "Last run", "Actions"]) {
      const header = text("th", name) as HTMLTableCellElement;
      header.scope = "col";
      head.append(header);
    }
    const thead = document.createElement("thead"); thead.append(head); const body = document.createElement("tbody");
    for (const row of rows) {
      const tr = document.createElement("tr");
      tr.className = "selectable-row";
      const state = row.status.toLowerCase();
      tr.dataset.state = state;
      const project = document.createElement("td");
      const path = text("small", row.path);
      path.title = row.path;
      const open = document.createElement("button"); open.type = "button"; open.className = "text-button project-open"; open.setAttribute("aria-label", `Open ${row.name}`);
      open.dataset.projectId = row.id;
      open.textContent = row.name;
      open.onclick = () => void showDetail(row.id);
      tr.onclick = event => {
        if (event.target instanceof Element && !event.target.closest("button")) open.click();
      };
      project.replaceChildren(open, path);
      tr.append(project);
      const badges = document.createElement("td");
      for (const badge of row.stackBadges) badges.append(text("span", badge, "badge"));
      if (!row.stackBadges.length) badges.textContent = "—";
      tr.append(badges);
      const instanceStatus = document.createElement("td");
      const instanceSummary = text("small", `${row.runningCount} of ${row.instanceCount} running`);
      instanceSummary.title = row.instanceNames.join(", ");
      instanceStatus.append(text("span", state.charAt(0).toUpperCase() + state.slice(1), `status-pill status-${state}`), instanceSummary);
      tr.append(instanceStatus);
      const lastRun = row.lastRunUnixSeconds === null ? null : new Date(row.lastRunUnixSeconds * 1000);
      const date = text("td", lastRun?.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) ?? "Never", "last-run");
      if (lastRun) date.title = lastRun.toLocaleString();
      tr.append(date);
      const actions = document.createElement("td");
      const buttons = document.createElement("div"); buttons.className = "row-actions";
      buttons.append(
        action("Run", row, "project_run", row.instanceCount === 0 || ["running", "starting", "stopping"].includes(state)),
        action("Stop", row, "project_stop", !["running", "starting"].includes(state)),
        action("Delete", row, "project_remove", row.runningCount > 0 || ["starting", "stopping"].includes(state)),
      );
      actions.append(buttons); tr.append(actions); body.append(tr);
    }
    const count = query ? `${rows.length} of ${snapshot.totalCount} projects` : `${snapshot.totalCount} ${snapshot.totalCount === 1 ? "project" : "projects"}`;
    table.append(thead, body);
    region.replaceChildren(text("p", count, "project-count"), table);
  }
  document.querySelector(".status-count")!.classList.toggle("has-running", snapshot.runningCount > 0);
  document.querySelector("#running-total")!.textContent = `${snapshot.runningCount} ${snapshot.runningCount === 1 ? "instance" : "instances"} running`;
  document.querySelector("#cpu-total")!.textContent = `CPU  ${snapshot.cpuPercent.toFixed(1)}%`;
  document.querySelector("#memory-total")!.textContent = `Memory  ${(snapshot.memoryBytes / 1048576).toFixed(1)} MiB`;
  if (focused) region.querySelector<HTMLButtonElement>(`button[aria-label="${CSS.escape(focused)}"]`)?.focus();
}
const pending = new Set<string>();
const actionIcons = {
  Run: '<path d="m8 5 11 7-11 7z"/>',
  Stop: '<rect x="6" y="6" width="12" height="12" rx="1"/>',
  Delete: '<path d="M4 6h16M9 6V3h6v3M7 6l1 15h8l1-15M10 10v7m4-7v7"/>',
};
function action(label: keyof typeof actionIcons, row: Row, command: string, disabled: boolean) {
  const button = document.createElement("button"); button.type = "button"; button.className = "action-slot"; button.title = label;
  button.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true">${actionIcons[label]}</svg>`;
  button.setAttribute("aria-label", `${label} ${row.name}`); button.disabled = disabled || pending.has(row.id);
  button.onclick = () => {
    if (label !== "Delete" || confirm(`Remove ${row.name} from StackPad? Project files will not be deleted.`)) void runAction(row, command);
  };
  return button;
}
async function runAction(row: Row, command: string) {
  if (pending.has(row.id)) return;
  pending.add(row.id); render();
  try { await invoke(command, { projectId: row.id }); actionError.hidden = true; }
  catch (reason) {
    const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
    actionError.textContent = code === "vault_locked" ? "Unlock saved project settings before running this project." : "The project action failed. You can retry.";
    actionError.hidden = false;
  }
  finally { pending.delete(row.id); requestSnapshot(); }
}
retry.onclick = requestSnapshot;
document.querySelector<HTMLButtonElement>("#add-project")!.onclick = event => { addOpener = event.currentTarget as HTMLElement; showAdd(); };
detailBack.onclick = leaveDetail;
document.querySelector<HTMLButtonElement>(".nav-item")!.onclick = () => {
  if (!addPage.hidden) leaveAdd();
  else if (!detailPage.hidden) leaveDetail();
};
document.querySelector<HTMLButtonElement>("#detail-run-all")!.onclick = async () => {
  if (!selectedProject || detailBusy.size) return;
  const projectId = selectedProject, generation = detailGeneration;
  detailBulkBusy = true; renderDetail(detail!);
  try { await invoke("project_run", { projectId }); }
  catch { if (selectedProject === projectId && detailGeneration === generation) { const error = document.querySelector<HTMLElement>("#detail-error")!; error.textContent = "Could not start all project instances."; error.hidden = false; } }
  finally { detailBulkBusy = false; if (selectedProject === projectId && detailGeneration === generation) void showDetail(projectId); requestSnapshot(); }
};
document.querySelector<HTMLButtonElement>("#detail-stop-all")!.onclick = async () => {
  if (!selectedProject || detailBusy.size) return;
  const projectId = selectedProject, generation = detailGeneration;
  detailBulkBusy = true; renderDetail(detail!);
  try { await invoke("project_stop", { projectId }); }
  catch { if (selectedProject === projectId && detailGeneration === generation) { const error = document.querySelector<HTMLElement>("#detail-error")!; error.textContent = "Could not stop all project instances."; error.hidden = false; } }
  finally { detailBulkBusy = false; if (selectedProject === projectId && detailGeneration === generation) void showDetail(projectId); requestSnapshot(); }
};
browse.onclick = () => void pickFolder();
document.querySelector<HTMLButtonElement>("#add-cancel")!.onclick = () => leaveAdd();
document.querySelector<HTMLButtonElement>("#add-back")!.onclick = () => leaveAdd();
customButton.onclick = () => {
  if (!draft || picking || saving) return;
  draft.instances.push({ name: "Custom instance", workingDir: draft.folder, executable: "", args: [], stack: "unknown", selected: true, commandText: "" });
  renderDraft(); setupCards.querySelector<HTMLInputElement>(`input[aria-label="Instance ${draft.instances.length} name"]`)?.focus();
};
save.onclick = async () => {
  if (!draft || saving || picking) return;
  saving = true; draftFields = {}; addError.hidden = true;
  updateAddControls();
  try {
    await invoke<string>("project_add", { draft: { folder: draft.folder, instances: draft.instances.map(({ commandText: _text, ...item }) => ({ ...item, editedCommand: commandText(item) === _text ? null : _text })) } });
    saving = false; search.value = ""; leaveAdd(); requestSnapshot();
  } catch (reason) {
    const value = typeof reason === "object" && reason !== null ? reason as { fields?: Record<string, string>; message?: string } : {};
    draftFields = value.fields ?? {};
    const summary = draftFields.folder ?? draftFields.instances;
    if (summary) { addError.textContent = summary; addError.hidden = false; }
    else if (!Object.keys(draftFields).length) { addError.textContent = "The project could not be saved. Your changes are still here; try again."; addError.hidden = false; }
    saving = false;
    renderDraft();
    const first = Object.keys(draftFields)[0];
    if (first) setupCards.querySelector<HTMLInputElement>(`[aria-label="${CSS.escape(first.endsWith(".name") ? `Instance ${Number(first.split(".")[0]) + 1} name` : first.endsWith(".folder") ? `Instance ${Number(first.split(".")[0]) + 1} working directory` : `Instance ${Number(first.split(".")[0]) + 1} command`)}"]`)?.focus();
  } finally {
    saving = false;
    if (!addPage.hidden) updateAddControls();
  }
};
void listen("stackpad://shutdown-error", () => { shutdownError.hidden = false; }).catch(() => {
  shutdownError.textContent = "Unable to monitor shutdown status. Close StackPad again to retry.";
  shutdownError.hidden = false;
});
search.addEventListener("input", render);
window.setInterval(() => {
  if (!addPage.hidden) return;
  requestSnapshot();
  if (selectedProject) {
    if (detailRefreshBusy) detailDirty = true;
    else void showDetail(selectedProject);
  }
}, 1500);
document.addEventListener("keydown", event => { if (event.ctrlKey && event.key.toLowerCase() === "k") { event.preventDefault(); search.focus(); search.select(); } });
document.addEventListener("keydown", event => { if (event.key === "Escape" && !addPage.hidden && !saving) leaveAdd(); });
void listen("stackpad://app-event", () => {
  requestSnapshot();
  if (selectedProject) {
    if (detailRefreshBusy) detailDirty = true;
    else void showDetail(selectedProject);
  }
}).then(() => requestSnapshot()).catch(() => {
  liveUnavailable = true;
  if (busy) dirty = true;
  else requestSnapshot();
});
