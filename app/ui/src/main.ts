import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Row = { id: string; name: string; path: string; stackBadges: string[]; instanceNames: string[]; instanceCount: number; runningCount: number; status: string; lastRunUnixSeconds: number | null };
type Snapshot = { projects: Row[]; totalCount: number; runningCount: number; cpuPercent: number; memoryBytes: number };
const search = document.querySelector<HTMLInputElement>("#project-search")!;
const region = document.querySelector<HTMLElement>("#projects-region")!;
let snapshot: Snapshot | undefined, busy = false, dirty = false, loadFailed = false, liveUnavailable = false;
const text = (tag: string, value: string, className?: string) => { const el = document.createElement(tag); el.textContent = value; if (className) el.className = className; return el; };
const listError = document.querySelector<HTMLElement>("#list-error")!;
const actionError = document.querySelector<HTMLElement>("#action-error")!;
const retry = document.querySelector<HTMLButtonElement>("#retry-load")!;
const shutdownError = document.querySelector<HTMLElement>("#shutdown-error")!;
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
  region.className = rows.length ? "panel project-list" : "panel empty-panel";
  if (!rows.length) {
    const heading = snapshot.totalCount ? "No matching projects" : "No projects yet";
    const message = snapshot.totalCount ? "Try a different project, path, or instance name." : "Your saved local projects will appear here.";
    if (!snapshot.totalCount) {
      const content = document.createElement("div"); content.className = "empty-content";
      const icon = document.createElement("div"); icon.className = "empty-icon"; icon.setAttribute("aria-hidden", "true");
      icon.innerHTML = '<svg viewBox="0 0 24 24"><path d="M3.75 6.75h6l2 2h8.5v9.5h-16.5z" /></svg>';
      content.append(icon, text("h2", heading), text("p", message));
      const action = document.createElement("div"); action.className = "empty-action";
      const add = document.createElement("button"); add.className = "button button-primary button-empty"; add.type = "button"; add.disabled = true; add.textContent = "Add your first project"; add.setAttribute("aria-describedby", "empty-add-unavailable");
      action.append(add, text("span", "Project setup is coming soon."));
      content.append(action); region.replaceChildren(content);
    } else {
      const content = document.createElement("div"); content.className = "empty-content";
      content.append(text("h2", heading), text("p", message)); region.replaceChildren(content);
    }
  } else {
    const table = document.createElement("table"); table.className = "project-table";
    const head = document.createElement("tr");
    for (const name of ["Project", "Stack", "Instances", "Last run", "Actions"]) head.append(text("th", name));
    const thead = document.createElement("thead"); thead.append(head); const body = document.createElement("tbody");
    for (const row of rows) {
      const tr = document.createElement("tr");
      const project = document.createElement("td"); project.append(text("strong", row.name), text("small", row.path)); tr.append(project);
      const badges = document.createElement("td");
      for (const badge of row.stackBadges) badges.append(text("span", badge, "badge"));
      if (!row.stackBadges.length) badges.textContent = "—";
      tr.append(badges);
      const instances = document.createElement("td");
      instances.append(text("span", `${row.runningCount}/${row.instanceCount} running`), text("small", row.instanceNames.join(", ") || "No instances"));
      const instanceStatus = document.createElement("td");
      instanceStatus.className = "instance-status";
      instanceStatus.append(text("span", row.status, `status-pill status-${row.status.toLowerCase()}`), instances);
      tr.append(instanceStatus);
      tr.append(text("td", row.lastRunUnixSeconds === null ? "Never" : new Date(row.lastRunUnixSeconds * 1000).toLocaleString()));
      const actions = document.createElement("td"); actions.className = "row-actions";
      const run = action("Run", row, "project_run", row.instanceCount === 0 || ["running","starting","stopping"].includes(row.status.toLowerCase()));
      const stop = action("Stop", row, "project_stop", !["running","starting"].includes(row.status.toLowerCase()));
      const remove = document.createElement("button"); remove.className = "action-slot"; remove.type = "button"; remove.textContent = "Delete"; remove.setAttribute("aria-label", `Delete ${row.name}`); remove.disabled = pending.has(row.id) || row.runningCount > 0 || ["starting", "stopping"].includes(row.status.toLowerCase());
      remove.onclick = () => { if (confirm(`Remove ${row.name} from StackPad? Project files will not be deleted.`)) runAction(row, "project_remove"); };
      actions.append(run, stop, remove); tr.append(actions); body.append(tr);
    }
    table.append(thead, body); region.replaceChildren(table);
  }
  document.querySelector("#running-total")!.textContent = `${snapshot.runningCount} instances running`;
  document.querySelector("#cpu-total")!.textContent = `CPU  ${snapshot.cpuPercent.toFixed(1)}%`;
  document.querySelector("#memory-total")!.textContent = `Memory  ${(snapshot.memoryBytes / 1048576).toFixed(1)} MiB`;
  if (focused) region.querySelector<HTMLButtonElement>(`button[aria-label="${CSS.escape(focused)}"]`)?.focus();
}
const pending = new Set<string>();
function action(label: string, row: Row, command: string, disabled: boolean) {
  const button = document.createElement("button"); button.type = "button"; button.className = "action-slot"; button.textContent = label;
  button.setAttribute("aria-label", `${label} ${row.name}`); button.disabled = disabled || pending.has(row.id);
  button.onclick = () => runAction(row, command); return button;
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
void listen("stackpad://shutdown-error", () => { shutdownError.hidden = false; }).catch(() => {
  shutdownError.textContent = "Unable to monitor shutdown status. Close StackPad again to retry.";
  shutdownError.hidden = false;
});
search.addEventListener("input", render);
document.addEventListener("keydown", event => { if (event.ctrlKey && event.key.toLowerCase() === "k") { event.preventDefault(); search.focus(); search.select(); } });
void listen("stackpad://app-event", requestSnapshot).then(() => requestSnapshot()).catch(() => {
  liveUnavailable = true;
  if (busy) dirty = true;
  else requestSnapshot();
});
