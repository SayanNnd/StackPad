import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
const eyeIcon = "./eye.svg", trashIcon = "./trash.svg";

type Row = { id: string; name: string; path: string; stackBadges: string[]; instanceNames: string[]; instanceCount: number; runningCount: number; status: string; lastRunUnixSeconds: number | null };
type Snapshot = { projects: Row[]; totalCount: number; runningCount: number; cpuPercent: number; memoryBytes: number };
type Detail = { id: string; name: string; path: string; status: string; uptimeSeconds: number | null; instances: { id: string; name: string; stack: string; command: string; state: string; metrics: { cpuPercent: number | null; workingSetBytes: number } | null; loopbackPort: number | null; exitCode: number | null; canOpenBrowser: boolean; environmentAvailable: boolean; expoUrl: string | null; expoQr: { size: number; modules: boolean[] } | null }[] };
type Settings = { command: { executable: string; args: string[] }; workingDirectory: string; flags: string[]; manualUrl: string | null };
type DraftStack = "unknown" | "node" | "vite" | "expo" | "cargo";
type DraftInstance = { name: string; workingDir: string; executable: string; args: string[]; stack: DraftStack; selected: boolean; commandText: string };
type ProjectDraft = { folder: string; instances: Omit<DraftInstance, "commandText">[] };
type DependencySetupStep = { workingDir: string; executable: string; args: string[]; mayCreateLockfile: boolean };
type DependencySetupOutcome = { step: DependencySetupStep; succeeded: boolean };
const formatUptime = (seconds: number | null) => seconds === null ? "—" : seconds < 60 ? `${seconds}s` : seconds < 3600 ? `${Math.floor(seconds / 60)}m ${seconds % 60}s` : `${Math.floor(seconds / 3600)}h ${Math.floor(seconds / 60) % 60}m`;
const search = document.querySelector<HTMLInputElement>("#project-search")!;
const region = document.querySelector<HTMLElement>("#projects-region")!;
let projectPointerId: number | undefined, deferredProjectRender = false;
region.addEventListener("pointerdown", event => {
  if (event.button === 0 && event.isPrimary && event.target instanceof Element && event.target.closest(".selectable-row")) projectPointerId = event.pointerId;
});
function finishProjectPointer(pointerId?: number) {
  if (projectPointerId === undefined || (pointerId !== undefined && pointerId !== projectPointerId)) return;
  projectPointerId = undefined;
  if (!deferredProjectRender) return;
  deferredProjectRender = false;
  setTimeout(() => { if (snapshot && detailPage.hidden && addPage.hidden && appSettingsPage.hidden) render(); }, 0);
}
window.addEventListener("pointerup", event => finishProjectPointer(event.pointerId));
window.addEventListener("pointercancel", event => finishProjectPointer(event.pointerId));
window.addEventListener("blur", () => finishProjectPointer());
let snapshot: Snapshot | undefined, busy = false, dirty = false, loadFailed = false, liveUnavailable = false;
const text = (tag: string, value: string, className?: string) => { const el = document.createElement(tag); el.textContent = value; if (className) el.className = className; return el; };
const listError = document.querySelector<HTMLElement>("#list-error")!;
const actionError = document.querySelector<HTMLElement>("#action-error")!;
const retry = document.querySelector<HTMLButtonElement>("#retry-load")!;
const shutdownError = document.querySelector<HTMLElement>("#shutdown-error")!;
const privacyNote = document.querySelector<HTMLElement>(".privacy-note")!;
const page = document.querySelector<HTMLElement>(".page")!;
const appSettingsPage = document.querySelector<HTMLElement>("#app-settings-page")!;
const appSettingsNav = document.querySelector<HTMLButtonElement>("#app-settings-nav")!;
const appSettingsFolder = document.querySelector<HTMLInputElement>("#app-settings-folder")!;
const appSettingsError = document.querySelector<HTMLElement>("#app-settings-error")!;
const appSettingsBrowse = document.querySelector<HTMLButtonElement>("#app-settings-browse")!;
const appSettingsClear = document.querySelector<HTMLButtonElement>("#app-settings-clear")!;
const appSettingsOpenLogs = document.querySelector<HTMLButtonElement>("#app-settings-open-logs")!;
let appSettingsBusy = false;
const detailPage = document.querySelector<HTMLElement>("#project-detail-page")!;
const detailBack = document.querySelector<HTMLButtonElement>("#detail-back")!;
let selectedProject: string | undefined, detailGeneration = 0, selectionGeneration = 0, detailBusy = new Set<string>();
let detail: Detail | undefined, detailRefreshBusy = false, detailDirty = false;
let settings: Settings | undefined, settingsSaving = false, guardedAction: (() => void) | undefined, settingsGeneration = 0;
let closeRequest: string | undefined;
document.querySelectorAll<HTMLButtonElement>("[data-window-action]").forEach(button => {
  button.addEventListener("click", () => {
    const action = button.dataset.windowAction!;
    void invoke("window_control", { action });
  });
});
const maximizeControl = document.querySelector<HTMLButtonElement>('[data-window-action="toggle-maximize"]')!;
const updateMaximizeLabel = async () => {
  try {
    const maximized = await invoke<boolean>("window_control_state");
    maximizeControl.setAttribute("aria-label", maximized ? "Restore" : "Maximize");
    maximizeControl.title = maximized ? "Restore" : "Maximize";
    maximizeControl.querySelector("svg")!.innerHTML = maximized
      ? '<rect x="3.5" y="5.5" width="7" height="7"/><path d="M5.5 3.5h7v7"/>'
      : '<rect x="3.5" y="3.5" width="9" height="9"/>';
  } catch { /* setup page and non-Windows builds retain usable controls */ }
};
const updateWindowControlBounds = () => {
  const rect = maximizeControl.getBoundingClientRect();
  const scale = window.devicePixelRatio || 1;
  void invoke("window_control_bounds", {
    left: rect.left * scale, top: rect.top * scale,
    right: rect.right * scale, bottom: rect.bottom * scale,
  }).catch(() => {});
};
const watchWindowScale = () => {
  const media = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
  media.addEventListener("change", () => {
    updateWindowControlBounds();
    watchWindowScale();
  }, { once: true });
};
new ResizeObserver(updateWindowControlBounds).observe(maximizeControl);
window.addEventListener("resize", () => { updateWindowControlBounds(); void updateMaximizeLabel(); });
window.addEventListener("focus", () => { void updateMaximizeLabel(); });
watchWindowScale();
updateWindowControlBounds();
void updateMaximizeLabel();
const settingsPanel = document.querySelector<HTMLElement>("#settings-panel")!;
const settingsError = document.querySelector<HTMLElement>("#settings-error")!;
const browserButton = document.querySelector<HTMLButtonElement>("#settings-open-browser")!;
const expoBrowserButton = document.querySelector<HTMLButtonElement>("#expo-open-browser")!;
let browserOpening = false;
async function openBrowser() {
  const projectId = selectedProject, instanceId = selectedInstance;
  if (!projectId || !instanceId || browserOpening) return;
  browserOpening = true; browserButton.disabled = true;
  try { await invoke("instance_open_browser", { projectId, instanceId }); }
  catch { if (selectedProject === projectId && selectedInstance === instanceId) { const error = settingsPanel.hidden ? document.querySelector<HTMLElement>("#expo-error")! : settingsError; error.textContent = "Could not open the browser."; error.hidden = false; } }
  finally { browserOpening = false; if (detail) renderDetail(detail); }
}
browserButton.onclick = openBrowser;
expoBrowserButton.onclick = openBrowser;
const settingsDraft = (): Settings => ({
  command: { executable: document.querySelector<HTMLInputElement>("#settings-executable")!.value, args: Array.from(document.querySelectorAll<HTMLInputElement>("#command-rows input")).map(input => input.value) },
  workingDirectory: document.querySelector<HTMLInputElement>("#settings-folder")!.value,
  flags: Array.from(document.querySelectorAll<HTMLInputElement>("#flag-rows input")).map(input => input.value),
  manualUrl: document.querySelector<HTMLInputElement>("#settings-url")!.value || null
});
const settingsDirty = () => !!settings && JSON.stringify(settingsDraft()) !== JSON.stringify(settings);
type EnvironmentRow = { key: string; original?: string; value?: string; revealed?: string; removed?: boolean; revealGeneration?: number };
let environment: EnvironmentRow[] = [], environmentGeneration = 0, environmentBusy = false, environmentReady = false, vaultUnlocked: boolean | undefined;
type EnvironmentTarget = { kind: "legacy" } | { kind: "profile"; name: string };
const legacyEnvironmentTarget = (): EnvironmentTarget => ({ kind: "legacy" });
let environmentTarget: EnvironmentTarget = legacyEnvironmentTarget(), environmentProfiles: string[] = [];
let profileCreating = false, profileDraftContext: { projectId: string; instanceId: string; generation: number } | undefined;
let launchProfile: string | null = null, launchProfileBusy = false;
const environmentPanel = document.querySelector<HTMLElement>("#environment-panel")!;
const environmentError = document.querySelector<HTMLElement>("#environment-error")!;
const environmentDirty = () => environment.some(row => row.original === undefined || row.removed || row.value !== undefined);
const environmentProfile = document.querySelector<HTMLSelectElement>("#environment-profile")!;
const launchProfileControl = document.querySelector<HTMLSelectElement>("#launch-profile")!;
const clearEnvironment = () => { if (environmentUnlock && unlockResolve) finishUnlock(false); document.querySelector<HTMLDialogElement>("#environment-profile-dialog")?.close(); profileDraftContext = undefined; ++environmentGeneration; environmentBusy = false; launchProfileBusy = false; launchProfile = null; launchProfileControl.replaceChildren(); environmentReady = false; vaultUnlocked = undefined; environment = []; environmentTarget = legacyEnvironmentTarget(); environmentProfiles = []; environmentProfile.replaceChildren(); document.querySelector("#environment-rows")!.replaceChildren(); environmentError.hidden = true; };
const vaultDialog = document.querySelector<HTMLDialogElement>("#vault-dialog")!;
const vaultHome = vaultDialog.parentElement!;
const environmentContent = document.querySelector<HTMLElement>("#environment-content")!;
const passphrase = document.querySelector<HTMLInputElement>("#vault-passphrase")!;
let unlockResolve: ((value: boolean) => void) | undefined, vaultBusy = false, environmentUnlock = false, unlockPending = false;
const vaultBackground = [document.querySelector<HTMLElement>("main.app")!, document.querySelector<HTMLElement>(".side-nav")!];
let backgroundInert: boolean[] = [];
function restoreVaultBackground() { vaultBackground.forEach((element, index) => { element.inert = backgroundInert[index] ?? false; }); backgroundInert = []; }
async function unlock(configured?: boolean, forEnvironment = false): Promise<boolean> {
  if (unlockResolve || vaultBusy || unlockPending) return false;
  unlockPending = true;
  if (configured === undefined) {
    try { configured = (await invoke<{ configured: boolean }>("vault_get_state")).configured; }
    catch { unlockPending = false; return false; }
  }
  environmentUnlock = forEnvironment;
  document.querySelector<HTMLElement>("#vault-title")!.textContent = configured ? "Unlock vault" : "Create password";
  document.querySelector<HTMLButtonElement>("#vault-submit")!.textContent = configured ? "Unlock" : "Create password";
  passphrase.autocomplete = configured ? "current-password" : "new-password";
  document.querySelector<HTMLElement>("#vault-error")!.hidden = true; passphrase.value = "";
  if (forEnvironment) {
    environmentPanel.append(vaultDialog);
    vaultDialog.classList.add("vault-in-environment");
    backgroundInert = [environmentContent.inert];
    environmentContent.inert = true;
  } else {
    backgroundInert = vaultBackground.map(element => element.inert);
    vaultBackground.forEach(element => { element.inert = true; });
  }
  vaultDialog.show(); passphrase.focus();
  unlockPending = false;
  return new Promise(resolve => { unlockResolve = resolve; });
}
function finishUnlock(value: boolean) { passphrase.value = ""; vaultDialog.close(); if (vaultDialog.classList.contains("vault-in-environment")) { environmentContent.inert = backgroundInert[0] ?? false; backgroundInert = []; vaultDialog.classList.remove("vault-in-environment"); vaultHome.append(vaultDialog); } else restoreVaultBackground(); const resolve = unlockResolve; unlockResolve = undefined; environmentUnlock = false; resolve?.(value); }
document.querySelector<HTMLFormElement>("#vault-form")!.onsubmit = async event => {
  event.preventDefault(); if (vaultBusy) return;
  vaultBusy = true; document.querySelector<HTMLButtonElement>("#vault-submit")!.disabled = true;
  const value = passphrase.value; passphrase.value = "";
  try { await invoke("vault_unlock", { passphrase: value }); if (unlockResolve) finishUnlock(true); }
  catch { if (unlockResolve) { const error = document.querySelector<HTMLElement>("#vault-error")!; error.textContent = "Could not unlock vault. Try again."; error.hidden = false; passphrase.focus(); } }
  finally { vaultBusy = false; document.querySelector<HTMLButtonElement>("#vault-submit")!.disabled = false; }
};
document.querySelector<HTMLButtonElement>("#vault-cancel")!.onclick = () => { if (!vaultBusy) finishUnlock(false); };
vaultDialog.oncancel = event => { event.preventDefault(); if (!vaultBusy) finishUnlock(false); };
vaultDialog.onkeydown = event => { if (event.key === "Escape") { event.preventDefault(); if (!vaultBusy) finishUnlock(false); } };
async function launch(command: string, args: Record<string, string>, current: () => boolean) {
  try { await invoke(command, args); }
  catch (reason) {
    if (!(typeof reason === "object" && reason !== null && "code" in reason && reason.code === "vault_locked")) throw reason;
    if (!current() || !await unlock()) return;
    if (!environmentPanel.hidden && !environmentReady && !environmentDirty() && !environmentBusy) void loadEnvironment(false);
    if (!current()) return;
    await invoke(command, args);
  }
}
function renderEnvironmentProfiles() {
  environmentProfile.replaceChildren(...[
    new Option("Legacy instance overrides", "legacy"),
    ...environmentProfiles.map(name => new Option(name, `profile:${encodeURIComponent(name)}`))
  ]);
  environmentProfile.value = environmentTarget.kind === "legacy"
    ? "legacy"
    : `profile:${encodeURIComponent(environmentTarget.name)}`;
  environmentProfile.disabled = environmentBusy;
  launchProfileControl.replaceChildren(...[
    new Option("Legacy overrides", "legacy"),
    ...environmentProfiles.map(name => new Option(name, `profile:${encodeURIComponent(name)}`))
  ]);
  launchProfileControl.value = launchProfile === null
    ? "legacy"
    : `profile:${encodeURIComponent(launchProfile)}`;
  launchProfileControl.disabled = environmentBusy || launchProfileBusy;
  document.querySelector<HTMLButtonElement>("#environment-profile-create")!.disabled = environmentBusy || profileCreating || !vaultUnlocked;
}
function renderEnvironment() {
  renderEnvironmentProfiles();
  const container = document.querySelector<HTMLElement>("#environment-rows")!;
  container.replaceChildren();
  environment.forEach((row, index) => {
    if (row.removed) return;
    const wrapper = document.createElement("div"); wrapper.className = "environment-row";
    const key = document.createElement("input"); key.value = row.key; key.readOnly = row.original !== undefined; key.disabled = environmentBusy; key.setAttribute("aria-label", `Variable name ${index + 1}`); key.oninput = () => { row.key = key.value; };
    const value = document.createElement("input"); value.type = row.revealed !== undefined ? "text" : "password"; value.value = row.value ?? row.revealed ?? ""; value.placeholder = row.original === undefined ? "Value" : "••••••••••••"; value.autocomplete = "off"; value.disabled = environmentBusy; value.setAttribute("aria-label", `Variable value ${index + 1}`); value.oninput = () => { row.value = value.value; row.revealGeneration = (row.revealGeneration ?? 0) + 1; };
    const reveal = document.createElement("button"); reveal.type = "button"; reveal.className = "action-slot"; reveal.disabled = environmentBusy; reveal.setAttribute("aria-label", `${row.revealed !== undefined ? "Hide" : "Reveal"} variable ${index + 1}`); reveal.innerHTML = `<img src="${eyeIcon}" alt="">`;
    let revealPending = false;
    reveal.onclick = async () => {
      if (row.revealed !== undefined) { row.revealed = undefined; value.value = row.value ?? ""; value.type = "password"; reveal.setAttribute("aria-label", `Reveal variable ${index + 1}`); return; }
      if (row.value !== undefined) { row.revealed = row.value; value.type = "text"; reveal.setAttribute("aria-label", `Hide variable ${index + 1}`); return; }
      const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration, rowGeneration = row.revealGeneration ?? 0, target = environmentTarget;
      if (!projectId || !instanceId || !row.original || revealPending) return;
      const current = () => generation === environmentGeneration && target === environmentTarget && rowGeneration === (row.revealGeneration ?? 0) && environment.includes(row) && !row.removed && wrapper.isConnected;
      revealPending = true; reveal.setAttribute("aria-busy", "true");
        try { const result = target.kind === "legacy"
          ? await invoke<string>("instance_environment_reveal", { projectId, instanceId, key: row.original })
          : await invoke<string>("environment_profile_reveal", { projectId, instanceId, name: target.name, key: row.original });
         if (current()) { row.revealed = result; value.value = result; value.type = "text"; reveal.setAttribute("aria-label", `Hide variable ${index + 1}`); } }
      catch { if (current()) { environmentError.textContent = "Could not reveal variable."; environmentError.hidden = false; } }
      finally { revealPending = false; reveal.removeAttribute("aria-busy"); }
    };
    const remove = document.createElement("button"); remove.type = "button"; remove.className = "action-slot"; remove.disabled = environmentBusy; remove.setAttribute("aria-label", `Remove variable ${index + 1}`); remove.innerHTML = `<img src="${trashIcon}" alt="">`; remove.onclick = () => { row.revealGeneration = (row.revealGeneration ?? 0) + 1; if (row.original === undefined) environment.splice(index, 1); else { row.removed = true; row.value = undefined; row.revealed = undefined; } renderEnvironment(); };
    wrapper.append(key, value, reveal, remove); container.append(wrapper);
  });
  for (const id of ["environment-add", "environment-save"]) document.querySelector<HTMLButtonElement>(`#${id}`)!.disabled = environmentBusy || !environmentReady;
  for (const lock of document.querySelectorAll<HTMLButtonElement>("#environment-lock")) lock.disabled = environmentBusy || !vaultUnlocked;
  document.querySelector<HTMLButtonElement>("#environment-unlock")!.hidden = vaultUnlocked === true;
  document.querySelector<HTMLButtonElement>("#environment-unlock")!.disabled = environmentBusy;
  document.querySelector<HTMLElement>("#environment-status")!.textContent = environmentBusy ? "Checking vault…" : vaultUnlocked === undefined ? "Vault state unavailable" : vaultUnlocked ? "" : "Vault locked";
}
async function loadEnvironment(prompt = true) {
  const projectId = selectedProject, instanceId = selectedInstance;
  if (!projectId || !instanceId || environmentDirty()) return;
  const generation = ++environmentGeneration;
  environmentBusy = true; renderEnvironment();
  try {
    const state = await invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state");
    if (generation !== environmentGeneration) return;
    vaultUnlocked = state.unlocked;
    const [names, selection] = await Promise.all([
      invoke<string[]>("environment_profile_names", { projectId, instanceId }),
      invoke<string | null>("instance_environment_profile", { projectId, instanceId })
    ]);
    if (generation !== environmentGeneration) return;
    environmentProfiles = names;
    launchProfile = selection;
    environmentError.hidden = true;
    environmentBusy = false;
    renderEnvironmentProfiles();
    if (!state.unlocked && (!prompt || !await unlock(state.configured, true))) return;
    if (generation !== environmentGeneration) return;
    vaultUnlocked = true;
    environmentBusy = true; renderEnvironment();
    const target = environmentTarget;
    const keys = target.kind === "legacy"
      ? await invoke<string[]>("instance_environment_list", { projectId, instanceId })
      : await invoke<string[]>("environment_profile_keys", { projectId, instanceId, name: target.name });
    if (generation === environmentGeneration) { environment = keys.map(key => ({ key, original: key })); environmentReady = true; }
  } catch { if (generation === environmentGeneration) { environmentError.textContent = "Could not load environment."; environmentError.hidden = false; } }
  finally { if (generation === environmentGeneration) { environmentBusy = false; renderEnvironment(); } }
}
document.querySelector<HTMLButtonElement>("#environment-add")!.onclick = () => { if (!environmentBusy) { environment.push({ key: "", value: "" }); renderEnvironment(); document.querySelector<HTMLInputElement>(`[aria-label="Variable name ${environment.length}"]`)?.focus(); } };
document.querySelector<HTMLButtonElement>("#environment-unlock")!.onclick = () => void loadEnvironment();
environmentProfile.onchange = () => {
  const value = environmentProfile.value;
  environmentProfile.value = environmentTarget.kind === "legacy"
    ? "legacy"
    : `profile:${encodeURIComponent(environmentTarget.name)}`;
  const target: EnvironmentTarget = value === "legacy"
    ? legacyEnvironmentTarget()
    : { kind: "profile", name: decodeURIComponent(value.slice("profile:".length)) };
  guardDraft(() => {
    environmentTarget = target;
    environmentReady = false; environment = []; environmentError.hidden = true;
    void loadEnvironment();
  });
};
launchProfileControl.onchange = () => {
  const value = launchProfileControl.value;
  launchProfileControl.value = launchProfile === null
    ? "legacy"
    : `profile:${encodeURIComponent(launchProfile)}`;
  const next = value === "legacy" ? null : decodeURIComponent(value.slice("profile:".length));
  guardDraft(() => void (async () => {
    const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
    if (!projectId || !instanceId) return;
    environmentBusy = true; launchProfileBusy = true; renderEnvironment();
    try {
      await invoke("instance_environment_profile_select", { projectId, instanceId, profileName: next });
      if (generation !== environmentGeneration || selectedProject !== projectId || selectedInstance !== instanceId) return;
      launchProfile = next; environmentError.hidden = true;
    } catch {
      if (generation === environmentGeneration) {
        environmentError.textContent = "Could not save launch profile selection.";
        environmentError.hidden = false;
      }
    } finally {
      if (generation === environmentGeneration) {
        environmentBusy = false; launchProfileBusy = false; renderEnvironment();
      }
    }
  })());
};
const profileDialog = document.querySelector<HTMLDialogElement>("#environment-profile-dialog")!;
const profileNameInput = document.querySelector<HTMLInputElement>("#environment-profile-name")!;
document.querySelector<HTMLButtonElement>("#environment-profile-create")!.onclick = () => guardDraft(() => { void (async () => {
  if (environmentBusy || !selectedProject || !selectedInstance) return;
  const context = { projectId: selectedProject, instanceId: selectedInstance, generation: environmentGeneration };
  const state = await invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state").catch(() => undefined);
  if (!state) { environmentError.textContent = "Could not check vault state."; environmentError.hidden = false; return; }
  vaultUnlocked = state.unlocked;
  if (!state.unlocked && !await unlock(state.configured, true)) return;
  if (context.generation !== environmentGeneration || selectedProject !== context.projectId || selectedInstance !== context.instanceId) return;
  profileDraftContext = context;
  profileNameInput.value = "";
  document.querySelector<HTMLElement>("#environment-profile-error")!.hidden = true;
  profileDialog.showModal(); profileNameInput.focus();
})(); });
document.querySelector<HTMLButtonElement>("#environment-profile-cancel")!.onclick = () => {
  if (!profileCreating) { profileDraftContext = undefined; profileDialog.close(); }
};
profileDialog.oncancel = event => {
  event.preventDefault();
  if (!profileCreating) { profileDraftContext = undefined; profileDialog.close(); }
};
document.querySelector<HTMLFormElement>("#environment-profile-form")!.onsubmit = async event => {
  event.preventDefault();
  const context = profileDraftContext;
  if (!context || profileCreating) return;
  const { projectId, instanceId, generation } = context;
  const name = profileNameInput.value.trim();
  if (!name || environmentBusy) return;
  const submit = document.querySelector<HTMLButtonElement>("#environment-profile-submit")!;
  const cancel = document.querySelector<HTMLButtonElement>("#environment-profile-cancel")!;
  profileCreating = true;
  submit.disabled = true;
  cancel.disabled = true;
  profileNameInput.disabled = true;
  try {
    await invoke("environment_profile_create", { projectId, instanceId, name });
    profileDialog.close(); profileDraftContext = undefined;
    if (generation === environmentGeneration && selectedProject === projectId && selectedInstance === instanceId) {
      environmentTarget = { kind: "profile", name };
      if (!environmentProfiles.some(profile => profile.toLocaleLowerCase() === name.toLocaleLowerCase())) environmentProfiles.push(name);
      environmentReady = false; environment = [];
      renderEnvironmentProfiles();
    }
    try {
      const names = await invoke<string[]>("environment_profile_names", { projectId, instanceId });
      if (generation === environmentGeneration && selectedProject === projectId && selectedInstance === instanceId) {
        environmentProfiles = names;
        environmentError.hidden = true;
        renderEnvironmentProfiles();
      }
    } catch {
      if (generation === environmentGeneration && selectedProject === projectId && selectedInstance === instanceId) {
        environmentError.textContent = "Profile created, but the profile list could not be refreshed.";
        environmentError.hidden = false;
      }
    }
    if (generation === environmentGeneration && selectedProject === projectId && selectedInstance === instanceId) void loadEnvironment(false);
  } catch {
    if (generation === environmentGeneration && selectedProject === projectId && selectedInstance === instanceId) {
      const error = document.querySelector<HTMLElement>("#environment-profile-error")!;
      error.textContent = "Could not create profile. Check the name and vault state."; error.hidden = false;
    }
  } finally {
    profileCreating = false;
    submit.disabled = false; cancel.disabled = false; profileNameInput.disabled = false;
  }
};
document.querySelectorAll<HTMLButtonElement>("#environment-lock").forEach(button => button.onclick = () => guardDraft(() => { void (async () => {
  if (environmentBusy || vaultBusy) return;
  clearEnvironment(); environmentBusy = true; renderEnvironment();
  let failed = false;
  try { await invoke("vault_lock"); vaultUnlocked = false; } catch { failed = true; }
  finally { environmentBusy = false; renderEnvironment(); }
  if (failed) {
    await loadEnvironment(false);
    environmentError.textContent = "Could not lock vault. Check vault state and try again."; environmentError.hidden = false;
  }
  else void loadEnvironment();
})(); }));
document.querySelector<HTMLButtonElement>("#environment-save")!.onclick = async () => {
  if (environmentBusy || !selectedProject || !selectedInstance) return;
  const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
  const changes = environment.flatMap(row => row.removed && row.original !== undefined ? [{ type: "remove", key: row.original }] : row.value !== undefined ? [{ type: "set", key: row.key, value: row.value }] : []);
  environmentBusy = true; renderEnvironment(); const dialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  for (const button of dialog.querySelectorAll("button")) button.disabled = true;
  let next: (() => void) | undefined;
  try {
    if (environmentTarget.kind === "legacy") {
      await invoke("instance_environment_save", { projectId, instanceId, changes });
    } else {
      await invoke("environment_profile_save", { projectId, instanceId, name: environmentTarget.name, changes });
    }
    if (generation !== environmentGeneration) return;
    environment = environment.filter(row => !row.removed).map(row => ({ key: row.key, original: row.key }));
    environmentError.hidden = true;
    if (guardedAction) { next = guardedAction; guardedAction = undefined; dialog.close(); }
    if (closeRequest) { clearEnvironment(); void proceedClose(); }
  } catch {
    if (generation === environmentGeneration) { environmentError.textContent = "Could not save environment. Your edits are still here."; environmentError.hidden = false; const error = document.querySelector<HTMLElement>("#guard-error")!; error.textContent = environmentError.textContent; error.hidden = !dialog.open; }
  } finally { environmentBusy = false; for (const button of dialog.querySelectorAll("button")) button.disabled = false; if (generation === environmentGeneration) renderEnvironment(); next?.(); }
};
function tokenRows(container: HTMLElement, values: string[], label: string) {
  container.replaceChildren(...values.map((value, index) => {
    const row = document.createElement("div"); row.className = "token-row";
    const input = document.createElement("input"); input.value = value; input.setAttribute("aria-label", `${label} ${index + 1}`); input.oninput = () => { settingsError.hidden = true; };
    if (!settingsSaving) { const remove = document.createElement("button"); remove.className = "button button-secondary token-remove"; remove.type = "button"; remove.textContent = "Remove"; remove.setAttribute("aria-label", `Remove ${label.toLowerCase()} ${index + 1}`);
    remove.onclick = () => { if (settingsSaving) return; const draft = settingsDraft(); if (label === "Argument") draft.command.args.splice(index, 1); else draft.flags.splice(index, 1); renderSettings(draft, false); };
    row.append(input, remove); } else row.append(input);
    return row;
  }));
}
function renderSettings(value: Settings, baseline = true) {
  if (baseline) settings = structuredClone(value);
  const command = document.querySelector<HTMLElement>("#command-rows")!;
  document.querySelector<HTMLInputElement>("#settings-executable")!.value = value.command.executable;
  tokenRows(command, value.command.args, "Argument");
  tokenRows(document.querySelector<HTMLElement>("#flag-rows")!, value.flags, "Flag");
  document.querySelector<HTMLInputElement>("#settings-folder")!.value = value.workingDirectory;
  document.querySelector<HTMLInputElement>("#settings-url")!.value = value.manualUrl ?? "";
  for (const input of settingsPanel.querySelectorAll<HTMLInputElement>("input")) input.oninput = () => { settingsError.hidden = true; };
  for (const input of settingsPanel.querySelectorAll<HTMLInputElement>("input, button")) input.disabled = settingsSaving;
  settingsPanel.hidden = document.querySelector("#settings-tab")!.getAttribute("aria-selected") !== "true";
}
function guardDraft(next: () => void) {
  if (profileCreating || profileDialog.open) return;
  if (settingsSaving || environmentBusy) return;
  if (!settingsDirty() && !environmentDirty()) { next(); return; }
  if (guardedAction) return;
  guardedAction = next;
  const dialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  dialog.showModal(); document.querySelector<HTMLButtonElement>("#guard-keep")!.focus();
}
document.querySelector<HTMLButtonElement>("#add-arg")!.onclick = () => { if (settingsSaving) return; const draft = settingsDraft(); draft.command.args.push(""); renderSettings(draft, false); Array.from(document.querySelectorAll<HTMLInputElement>("#command-rows input")).at(-1)?.focus(); };
document.querySelector<HTMLButtonElement>("#add-flag")!.onclick = () => { if (settingsSaving) return; const draft = settingsDraft(); draft.flags.push(""); renderSettings(draft, false); Array.from(document.querySelectorAll<HTMLInputElement>("#flag-rows input")).at(-1)?.focus(); };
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
  if (id === selectedInstance && settings) return;
  if (settingsDirty() || environmentDirty() || environmentBusy) { guardDraft(() => selectInstance(id)); return; }
  if (id !== selectedInstance) { ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs"); ++settingsGeneration; settingsPanel.hidden = true; settings = undefined; }
  selectedInstance = id; ++logGeneration; logSnapshot = ""; logOpen.disabled = true; logOutput.replaceChildren(); clearLogError();
  const projectId = selectedProject, generation = ++settingsGeneration;
  if (projectId) void invoke<Settings>("instance_settings_get", { projectId, instanceId: id }).then(value => {
    if (generation === settingsGeneration && selectedProject === projectId && selectedInstance === id && !settingsDirty()) renderSettings(value);
  }).catch(() => { if (generation === settingsGeneration && selectedProject === projectId && selectedInstance === id) { settingsError.textContent = "Settings could not be loaded."; settingsError.hidden = false; } });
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
  if (navigating && (settingsDirty() || environmentDirty() || environmentBusy)) { guardDraft(() => { void showDetail(id); }); return; }
  selectedProject = id;
  if (navigating) {
    ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs");
    ++detailGeneration; ++logGeneration; ++settingsGeneration; logSnapshot = ""; logOpen.disabled = true; detail = undefined; selectedInstance = undefined; settings = undefined; settingsPanel.hidden = true; settingsError.hidden = true; logPanel.hidden = true; logOutput.replaceChildren(); clearLogError();
    document.querySelector<HTMLElement>("#inspector")!.hidden = true;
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
    if (!result.instances.some(item => item.id === selectedInstance)) { ++selectionGeneration; clearEnvironment(); selectedInstance = result.instances[0]?.id; }
    if (selectedInstance && !settings) selectInstance(selectedInstance);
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
  if (settingsDirty() || environmentDirty() || environmentBusy) { guardDraft(leaveDetail); return; }
  ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs");
  const projectId = selectedProject;
  ++detailGeneration; ++logGeneration; ++settingsGeneration; selectedProject = undefined; selectedInstance = undefined; detail = undefined; settings = undefined; settingsPanel.hidden = true; settingsError.hidden = true; logPanel.hidden = true; document.querySelector<HTMLElement>("#inspector")!.hidden = true;
  detailPage.hidden = true; page.classList.remove("is-detail"); search.closest("label")!.hidden = false; render();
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
  const openAll = document.querySelector<HTMLButtonElement>("#detail-open-browser")!;
  runAll.hidden = runningNow;
  stopAll.hidden = !runningNow;
  openAll.hidden = !runningNow;
  openAll.disabled = browserOpening || !detail.instances.some(item => item.state === "running" && item.canOpenBrowser && !(item.stack === "Expo" && item.expoUrl && item.expoQr));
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
    const actions = document.createElement("td"), actionGroup = document.createElement("div");
    actionGroup.className = "detail-actions";
    const running = item.state === "running" || item.state === "starting";
    const perform = async (action: "start" | "stop" | "restart") => {
      if (detailBusy.has(item.id)) return;
      detailBusy.add(item.id); renderDetail(detail);
      const generation = detailGeneration, selection = selectionGeneration;
      try {
        if (action === "stop") await invoke("instance_stop", { projectId: detail.id, instanceId: item.id });
        else if (action === "restart") await invoke("instance_restart", { projectId: detail.id, instanceId: item.id });
        else await launch("instance_start", { projectId: detail.id, instanceId: item.id }, () => selectedProject === detail.id && generation === detailGeneration && selection === selectionGeneration);
      } catch {
        const error = document.querySelector<HTMLElement>("#detail-error")!;
        error.textContent = `Could not ${action} ${item.name}.`; error.hidden = false;
      } finally { detailBusy.delete(item.id); if (selectedProject === detail.id) void showDetail(detail.id); requestSnapshot(); }
    };
    if (item.state === "running") {
      const restart = document.createElement("button");
      restart.className = "button button-secondary button-instance-action"; restart.type = "button"; restart.textContent = "Restart";
      restart.disabled = detailBusy.has(item.id) || detailBulkBusy;
      restart.setAttribute("aria-label", `Restart ${item.name}`);
      restart.onclick = () => void perform("restart");
      actionGroup.append(restart);
    }
    const button = document.createElement("button");
    button.className = "button button-secondary button-instance-action"; button.type = "button";
    button.textContent = running ? "Stop" : "Start";
    button.disabled = detailBusy.has(item.id) || detailBulkBusy;
    button.setAttribute("aria-label", `${button.textContent} ${item.name}`);
    button.onclick = () => void perform(running ? "stop" : "start");
    actionGroup.append(button); actions.append(actionGroup); row.append(actions); body.append(row);
  }
  table.append(thead, body); tableRegion.replaceChildren(table);
  if (focused) Array.from(tableRegion.querySelectorAll("button")).find(button =>
    focused.label ? button.getAttribute("aria-label") === focused.label : button.classList.contains("log-select") && button.textContent === focused.name
  )?.focus();
  const selected = detail.instances.find(item => item.id === selectedInstance);
  const environmentTab = document.querySelector<HTMLButtonElement>("#environment-tab")!;
  environmentTab.hidden = selected?.environmentAvailable !== true;
  if (environmentTab.hidden && environmentTab.getAttribute("aria-selected") === "true") {
    setInspectorTab("logs"); environmentPanel.hidden = true; settingsPanel.hidden = true; logPanel.hidden = false;
    if (environmentDirty()) guardDraft(clearEnvironment);
    else clearEnvironment();
  }
  const expoCard = document.querySelector<HTMLElement>("#expo-card")!;
  const expoQr = document.querySelector<SVGSVGElement>("#expo-qr")!;
  expoCard.hidden = selected?.stack !== "Expo";
  document.querySelector<HTMLElement>("#expo-status")!.textContent = selected?.expoUrl && selected.expoQr ? "Scan the QR code in Expo Go. Connect your phone to the same Wi-Fi as this computer." : selected?.canOpenBrowser ? "No Expo Go address detected. A browser address is available." : "No Expo Go or browser address detected yet.";
  document.querySelector<HTMLElement>("#expo-url")!.textContent = selected?.expoUrl ?? "";
  expoQr.replaceChildren();
  expoQr.style.display = selected?.expoQr ? "" : "none";
  if (selected?.expoUrl && selected.expoQr) {
    const { size, modules } = selected.expoQr;
    const dimension = size + 8;
    expoQr.setAttribute("viewBox", `0 0 ${dimension} ${dimension}`);
    expoQr.setAttribute("width", String(dimension * 4));
    expoQr.setAttribute("height", String(dimension * 4));
    expoQr.setAttribute("aria-label", `Expo Go QR code for ${selected.expoUrl}`);
    const background = document.createElementNS("http://www.w3.org/2000/svg", "rect");
    background.setAttribute("width", String(dimension)); background.setAttribute("height", String(dimension)); background.setAttribute("fill", "white");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("fill", "black");
    path.setAttribute("d", modules.flatMap((dark, index) => dark ? [`M${index % size + 4} ${Math.floor(index / size) + 4}h1v1h-1z`] : []).join(""));
    expoQr.append(background, path);
  }
  browserButton.disabled = browserOpening || !selected?.canOpenBrowser;
  expoBrowserButton.hidden = !selected?.canOpenBrowser;
  expoBrowserButton.disabled = browserOpening || !selected?.canOpenBrowser;
  if (selected && selectedInstance && !settings && !settingsPanel.hidden) selectInstance(selectedInstance);
  if (selected) {
    document.querySelector<HTMLElement>("#settings-instance")!.textContent = selected.name;
    document.querySelector<HTMLElement>("#settings-stack")!.textContent = selected.stack;
    const state = document.querySelector<HTMLElement>("#settings-state")!;
    state.textContent = selected.state; state.className = `status-pill status-${selected.state.toLowerCase()}`;
  }
  document.querySelector<HTMLElement>("#inspector")!.hidden = !selected;
  logPanel.hidden = !selected || document.querySelector("#logs-tab")!.getAttribute("aria-selected") !== "true";
  settingsPanel.hidden = !selected || !settings || document.querySelector("#settings-tab")!.getAttribute("aria-selected") !== "true";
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
let dropGeneration = 0;
let draftGeneration = 0, draftEdited = false;
let addInstanceProject: string | undefined;
const dependencySetupDialog = document.querySelector<HTMLDialogElement>("#dependency-setup-dialog")!;
const dependencySetupList = document.querySelector<HTMLOListElement>("#dependency-setup-steps")!;
const dependencySetupProgress = document.querySelector<HTMLElement>("#dependency-setup-progress")!;
const dependencySetupError = document.querySelector<HTMLElement>("#dependency-setup-error")!;
const dependencySetupResults = document.querySelector<HTMLElement>("#dependency-setup-results")!;
const dependencySetupInstallButton = document.querySelector<HTMLButtonElement>("#dependency-setup-install")!;
const dependencySetupSaveButton = document.querySelector<HTMLButtonElement>("#dependency-setup-save")!;
const dependencySetupRetryButton = document.querySelector<HTMLButtonElement>("#dependency-setup-retry")!;
const dependencySetupDoneButton = document.querySelector<HTMLButtonElement>("#dependency-setup-done")!;
const dependencySetupBackButton = document.querySelector<HTMLButtonElement>("#dependency-setup-back")!;
let dependencySetupDraft: ProjectDraft | undefined;
let dependencySetupSteps: DependencySetupStep[] = [];
let dependencySetupFailed: DependencySetupStep[] = [];
let dependencySetupOutcomes: DependencySetupOutcome[] = [];
let dependencySetupSaved = false, dependencySetupBusy = false;
const folderCard = document.querySelector<HTMLElement>("#folder-card")!;
const isInsideFolderCard = (position: { x: number; y: number }) => {
  const rect = folderCard.getBoundingClientRect(), scale = window.devicePixelRatio || 1;
  const x = position.x / scale, y = position.y / scale;
  return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
};
const applyProjectDraft = (result: ProjectDraft) => {
  draftFields = {};
  draft = { folder: result.folder, instances: result.instances.map((item, index) => ({ ...item, selected: addInstanceProject ? index === 0 : item.selected, commandText: commandText(item) })) };
  draftEdited = false;
  renderDraft();
};
function showAdd() {
  if (saving) return;
  draft = undefined; draftEdited = false; draftFields = {}; save.disabled = true; addError.hidden = true; pickerGeneration++; dropGeneration++; draftGeneration++;
  document.querySelector<HTMLElement>("#add-title")!.textContent = addInstanceProject ? "Add instance" : "Add project";
  addPage.dataset.mode = addInstanceProject ? "instance" : "project";
  document.querySelector<HTMLElement>("#add-back")!.textContent = addInstanceProject ? "← Back to project" : "← Back to Projects";
  save.textContent = addInstanceProject ? "Save instance" : "Save project";
  page.classList.add("is-adding"); addPage.hidden = false; search.closest("label")!.hidden = false;
  renderDraft();
  browse.disabled = picking; browse.textContent = picking ? "Opening…" : "Browse folder";
  (picking ? document.querySelector<HTMLButtonElement>("#add-cancel")! : browse).focus();
}
function leaveAdd() {
  if (saving) return;
  pickerGeneration++; dropGeneration++; draftGeneration++; draft = undefined; addPage.hidden = true;
  browse.disabled = false; browse.textContent = "Browse folder";
  page.classList.remove("is-adding"); search.closest("label")!.hidden = false;
  addInstanceProject = undefined;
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
     const check = document.createElement("input"); check.type = addInstanceProject ? "radio" : "checkbox"; check.name = addInstanceProject ? "selected-instance" : ""; check.checked = item.selected; check.setAttribute("aria-label", `Select instance ${index + 1}: ${item.name}`); check.onchange = () => { if (saving || picking) return; draftEdited = true; dropGeneration++; draftGeneration++; if (addInstanceProject) draft?.instances.forEach(row => row.selected = false); item.selected = check.checked; delete draftFields.instances; if (!Object.keys(draftFields).length) addError.hidden = true; renderDraft(); setupCards.querySelector<HTMLInputElement>(`input[aria-label="${CSS.escape(check.getAttribute("aria-label")!)}"]`)?.focus(); };
    const details = document.createElement("div"); details.className = "setup-details";
    const field = (key: "name" | "folder", label: string, value: string, oninput: (value: string) => void) => {
      const wrapper = document.createElement("label"); wrapper.className = "draft-field";
      const input = document.createElement("input"); input.value = value; input.setAttribute("aria-label", `Instance ${index + 1} ${label}`); input.oninput = () => { if (!saving && !picking) { draftEdited = true; dropGeneration++; draftGeneration++; oninput(input.value); clearFieldError(`${index}.${key}`, input); } };
      const message = draftFields[`${index}.${key}`];
      if (message) { const id = `draft-${index}-${key}-error`; input.setAttribute("aria-invalid", "true"); input.setAttribute("aria-describedby", id); const error = text("small", message, "field-error"); error.id = id; wrapper.append(input, error); }
      else wrapper.append(input);
      return { wrapper, input };
    };
    const nameField = field("name", "name", item.name, value => item.name = value);
    const dirField = field("folder", "working directory", item.workingDir, value => item.workingDir = value);
    details.append(nameField.wrapper, dirField.wrapper);
    const command = document.createElement("label"); command.className = "command-field"; command.append(text("span", "COMMAND"));
    const commandInput = document.createElement("input"); commandInput.value = item.commandText; commandInput.setAttribute("aria-label", `Instance ${index + 1} command`); commandInput.oninput = () => { if (!saving && !picking) { draftEdited = true; dropGeneration++; draftGeneration++; item.commandText = commandInput.value; clearFieldError(`${index}.command`, commandInput); } };
    const commandError = draftFields[`${index}.command`]; if (commandError) { const error = text("small", commandError, "field-error"); error.id = `draft-${index}-command-error`; commandInput.setAttribute("aria-invalid", "true"); commandInput.setAttribute("aria-describedby", error.id); command.append(commandInput, error); }
    else command.append(commandInput);
    const badge = text("span", stackLabel(item.stack), "badge"); card.append(check, details, command, badge); setupCards.append(card);
  }
  selectedCount.textContent = `${draft?.instances.filter(item => item.selected).length ?? 0} of ${draft?.instances.length ?? 0} selected`;
  updateAddControls();
}
async function pickFolder() {
  if (picking || saving) return;
  dropGeneration++; draftGeneration++;
  picking = true; const generation = pickerGeneration; updateAddControls(); addError.hidden = true;
  try {
    const result = await invoke<ProjectDraft | null>("add_project_pick_folder");
    if (generation !== pickerGeneration || addPage.hidden) return;
    if (result) { draftGeneration++; applyProjectDraft(result); }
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
    delete region.dataset.signature;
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
      open.onclick = () => {
        if (!snapshot?.projects.some(item => item.id === row.id)) { render(); return; }
        void showDetail(row.id);
      };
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
    const signature = JSON.stringify([count, rows, [...pending]]);
    if (region.dataset.signature !== signature) {
      if (projectPointerId !== undefined) { deferredProjectRender = true; return; }
      region.dataset.signature = signature;
      region.replaceChildren(text("p", count, "project-count"), table);
    }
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
    const latest = snapshot?.projects.find(item => item.id === row.id);
    if (!latest || pending.has(row.id)) return;
    const status = latest.status.toLowerCase();
    const unavailable = label === "Run"
      ? latest.instanceCount === 0 || ["running", "starting", "stopping"].includes(status)
      : label === "Stop"
        ? !["running", "starting"].includes(status)
        : latest.runningCount > 0 || ["starting", "stopping"].includes(status);
    if (unavailable) { render(); return; }
    if (label !== "Delete" || confirm(`Remove ${latest.name} from StackPad? Project files will not be deleted.`)) void runAction(latest, command);
  };
  return button;
}
async function runAction(row: Row, command: string) {
  if (pending.has(row.id)) return;
  const project = selectedProject, generation = detailGeneration;
  pending.add(row.id); render();
  try { if (command === "project_run") await launch(command, { projectId: row.id }, () => selectedProject === project && detailGeneration === generation && !!snapshot?.projects.some(item => item.id === row.id)); else await invoke(command, { projectId: row.id }); actionError.hidden = true; }
  catch (reason) {
    const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
    actionError.textContent = code === "vault_locked" ? "Unlock saved project settings before running this project." : "The project action failed. You can retry.";
    actionError.hidden = false;
  }
  finally { pending.delete(row.id); requestSnapshot(); }
}
retry.onclick = requestSnapshot;
document.querySelector<HTMLButtonElement>("#add-project")!.onclick = event => { addOpener = event.currentTarget as HTMLElement; showAdd(); };
document.querySelector<HTMLButtonElement>("#add-instance")!.onclick = event => {
  if (!selectedProject) return;
  if (settingsDirty() || environmentDirty() || environmentBusy) { guardDraft(() => document.querySelector<HTMLButtonElement>("#add-instance")!.click()); return; }
  addInstanceProject = selectedProject; addOpener = event.currentTarget as HTMLElement; showAdd();
  const generation = pickerGeneration, operation = ++draftGeneration, projectId = selectedProject;
  picking = true; updateAddControls();
  void invoke<ProjectDraft>("project_instance_detect", { projectId }).then(result => {
    if (generation !== pickerGeneration || operation !== draftGeneration || addPage.hidden) return;
    draft = { folder: result.folder, instances: result.instances.map((item, index) => ({ ...item, selected: index === 0, commandText: commandText(item) })) };
    renderDraft();
  }).catch(() => {
    if (generation === pickerGeneration && operation === draftGeneration && !addPage.hidden) { addError.textContent = "Could not detect instances. Browse for a folder to continue."; addError.hidden = false; }
  }).finally(() => { picking = false; if (!addPage.hidden) updateAddControls(); });
};
detailBack.onclick = leaveDetail;
const projectsNav = document.querySelector<HTMLButtonElement>(".nav-item:not(#app-settings-nav)")!;
projectsNav.onclick = () => {
  if (appSettingsBusy || saving) return;
  appSettingsPage.hidden = true;
  page.hidden = false;
  search.closest("label")!.hidden = false;
  document.querySelectorAll(".nav-item").forEach(item => { item.classList.toggle("is-active", item === projectsNav); item.removeAttribute("aria-current"); });
  projectsNav.setAttribute("aria-current", "page");
  if (!addPage.hidden) leaveAdd();
  else if (!detailPage.hidden) leaveDetail();
};
async function showAppSettings() {
  if (appSettingsBusy || saving || settingsSaving || environmentBusy) return;
  if (!detailPage.hidden && (settingsDirty() || environmentDirty())) {
    guardDraft(() => { void showAppSettings(); });
    return;
  }
  if (!addPage.hidden) leaveAdd();
  else if (!detailPage.hidden) leaveDetail();
  appSettingsBusy = true;
  appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = true;
  page.hidden = true;
  appSettingsPage.hidden = false;
  search.closest("label")!.hidden = true;
  document.querySelectorAll(".nav-item").forEach(item => { item.classList.toggle("is-active", item === appSettingsNav); item.removeAttribute("aria-current"); });
  appSettingsNav.setAttribute("aria-current", "page");
  try {
    const value = await invoke<{ defaultAddProjectFolder: string | null }>("app_settings_get");
    appSettingsFolder.value = value.defaultAddProjectFolder ?? "";
    appSettingsError.hidden = true;
  } catch {
    appSettingsError.textContent = "App settings could not be loaded. Existing settings were left unchanged.";
    appSettingsError.hidden = false;
  } finally {
    appSettingsBusy = false;
    appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = false;
  }
}
appSettingsNav.onclick = () => { void showAppSettings(); };
async function updateAppSettings(folder: string | null, alreadyBusy = false) {
  if (appSettingsBusy && !alreadyBusy) return;
  appSettingsBusy = true;
  appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = true;
  appSettingsError.hidden = true;
  try {
    await invoke("app_settings_set_default_add_project_folder", { folder });
    const confirmed = await invoke<{ defaultAddProjectFolder: string | null }>("app_settings_get");
    appSettingsFolder.value = confirmed.defaultAddProjectFolder ?? "";
  } catch {
    appSettingsError.textContent = "App settings could not be saved. Your current value was kept.";
    appSettingsError.hidden = false;
  } finally {
    appSettingsBusy = false;
    appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = false;
  }
}
appSettingsBrowse.onclick = async () => {
  if (appSettingsBusy) return;
  appSettingsBusy = true;
  appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = true;
  try {
    const folder = await invoke<string | null>("app_settings_pick_folder");
    if (folder) await updateAppSettings(folder, true);
  } catch {
    appSettingsError.textContent = "The folder could not be selected. Your current value was kept.";
    appSettingsError.hidden = false;
  } finally {
    appSettingsBusy = false;
    appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = false;
  }
};
appSettingsClear.onclick = () => { void updateAppSettings(null); };
appSettingsOpenLogs.onclick = async () => {
  if (appSettingsBusy) return;
  appSettingsBusy = true;
  appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = true;
  try { await invoke("app_settings_open_logs_folder"); appSettingsError.hidden = true; }
  catch { appSettingsError.textContent = "The logs folder could not be opened."; appSettingsError.hidden = false; }
  finally {
    appSettingsBusy = false;
    appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = false;
  }
};
document.querySelector<HTMLInputElement>("#settings-folder")!.oninput = () => { settingsError.hidden = true; };
document.querySelector<HTMLInputElement>("#settings-url")!.oninput = () => { settingsError.hidden = true; };
document.querySelector<HTMLButtonElement>("#settings-save")!.onclick = async () => {
  if (!settings || settingsSaving || !selectedProject || !selectedInstance) return;
  settingsSaving = true; const draft = settingsDraft(); const projectId = selectedProject, instanceId = selectedInstance;
  const guardError = document.querySelector<HTMLElement>("#guard-error")!;
  guardError.hidden = true;
  renderSettings(draft, false);
  const dialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  for (const control of dialog.querySelectorAll<HTMLButtonElement>("button")) control.disabled = true;
  let afterSave: (() => void) | undefined, runtimeFailed = false;
  try {
    const result = await invoke<string | { savedButRuntimeError: { stage: string; message: string } }>("instance_settings_save", { projectId, instanceId, settings: draft });
    if (selectedProject !== projectId || selectedInstance !== instanceId) return;
    settings = structuredClone(draft);
    void showDetail(projectId);
    if (typeof result === "object") {
      runtimeFailed = true;
      settingsError.textContent = result.savedButRuntimeError.message; settingsError.hidden = false;
      guardedAction = undefined; document.querySelector<HTMLDialogElement>("#draft-guard")!.close();
      if (closeRequest) { const requestId = closeRequest; closeRequest = undefined; void invoke("close_handshake_reply", { requestId, allow: false }); }
    } else {
      settingsError.hidden = true;
      if (guardedAction) { afterSave = guardedAction; guardedAction = undefined; document.querySelector<HTMLDialogElement>("#draft-guard")!.close(); }
      if (closeRequest) { clearEnvironment(); void proceedClose(); }
    }
  } catch (reason) {
    const value = typeof reason === "object" && reason !== null ? reason as { message?: string } : {};
    settingsError.textContent = value.message ?? "Settings could not be saved. Your edits are still here.";
    settingsError.hidden = false;
    guardError.textContent = settingsError.textContent; guardError.hidden = !document.querySelector<HTMLDialogElement>("#draft-guard")!.open;
    if (closeRequest && !dialog.open) { const requestId = closeRequest; closeRequest = undefined; void invoke("close_handshake_reply", { requestId, allow: false }); }
  } finally {
    settingsSaving = false;
    if (selectedProject === projectId && selectedInstance === instanceId) renderSettings(settingsDraft(), false);
    for (const control of dialog.querySelectorAll<HTMLButtonElement>("button")) control.disabled = false;
    if (afterSave && !runtimeFailed) afterSave();
  }
};
const inspectorTabs = ["logs", "settings", "environment"] as const;
function setInspectorTab(active: typeof inspectorTabs[number]) {
  for (const tab of inspectorTabs) {
    const button = document.querySelector<HTMLButtonElement>(`#${tab}-tab`)!;
    button.setAttribute("aria-selected", String(tab === active));
    button.tabIndex = tab === active ? 0 : -1;
  }
}
document.querySelector<HTMLElement>("#inspector-tabs")!.onkeydown = event => {
  const availableTabs = inspectorTabs.filter(tab => !document.querySelector<HTMLButtonElement>(`#${tab}-tab`)!.hidden);
  const index = availableTabs.findIndex(tab => document.activeElement === document.querySelector(`#${tab}-tab`));
  if (index < 0 || !["ArrowRight", "ArrowLeft", "Home", "End"].includes(event.key)) return;
  event.preventDefault();
  const next = event.key === "Home" ? 0 : event.key === "End" ? availableTabs.length - 1 : (index + (event.key === "ArrowRight" ? 1 : -1) + availableTabs.length) % availableTabs.length;
  const button = document.querySelector<HTMLButtonElement>(`#${availableTabs[next]}-tab`)!;
  button.click();
  if (button.getAttribute("aria-selected") === "true") button.focus();
};
setInspectorTab("logs");
document.querySelector<HTMLButtonElement>("#logs-tab")!.onclick = () => guardDraft(() => {
  clearEnvironment(); environmentPanel.hidden = true;
  settingsPanel.hidden = true; logPanel.hidden = false;
  setInspectorTab("logs");
});
document.querySelector<HTMLButtonElement>("#settings-tab")!.onclick = () => guardDraft(() => {
  clearEnvironment(); environmentPanel.hidden = true;
  logPanel.hidden = true; settingsPanel.hidden = !settings;
  setInspectorTab("settings");
});
document.querySelector<HTMLButtonElement>("#environment-tab")!.onclick = () => guardDraft(() => {
  if (document.querySelector("#environment-tab")!.getAttribute("aria-selected") === "true") return;
  logPanel.hidden = true; settingsPanel.hidden = true; environmentPanel.hidden = false;
  setInspectorTab("environment");
  void loadEnvironment();
});
document.querySelector<HTMLButtonElement>("#guard-save")!.onclick = () => { if (!settingsSaving && !environmentBusy) document.querySelector<HTMLButtonElement>(environmentDirty() ? "#environment-save" : "#settings-save")!.click(); };
document.querySelector<HTMLButtonElement>("#guard-discard")!.onclick = () => {
  if (settingsSaving || environmentBusy) return;
  const next = guardedAction; guardedAction = undefined; document.querySelector<HTMLDialogElement>("#draft-guard")!.close();
  if (settings) renderSettings(settings, false);
  clearEnvironment();
  if (closeRequest) void proceedClose();
  next?.();
};
document.querySelector<HTMLButtonElement>("#guard-keep")!.onclick = () => {
  if (settingsSaving || environmentBusy) return;
  guardedAction = undefined; document.querySelector<HTMLDialogElement>("#draft-guard")!.close();
  if (closeRequest) { const requestId = closeRequest; closeRequest = undefined; void invoke("close_handshake_reply", { requestId, allow: false }); }
  document.querySelector<HTMLInputElement>("#command-rows input")?.focus();
};
document.querySelector<HTMLDialogElement>("#draft-guard")!.addEventListener("cancel", event => {
  event.preventDefault();
  document.querySelector<HTMLButtonElement>("#guard-keep")!.click();
});
document.querySelector<HTMLButtonElement>("#detail-run-all")!.onclick = async () => {
  if (!selectedProject || detailBusy.size) return;
  const projectId = selectedProject, generation = detailGeneration, selection = selectionGeneration;
  detailBulkBusy = true; renderDetail(detail!);
  try { await launch("project_run", { projectId }, () => selectedProject === projectId && detailGeneration === generation && selectionGeneration === selection); }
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
void listen<{ paths: string[]; position: { x: number; y: number } }>("tauri://drag-drop", event => {
  if (addPage.hidden || addInstanceProject || picking || saving) return;
  if (!isInsideFolderCard(event.payload.position)) return;
  if (event.payload.paths.length !== 1) {
    addError.textContent = "Drop exactly one project folder.";
    addError.hidden = false;
    return;
  }
  if (draftEdited) {
    addError.textContent = "Your edits are still here. Use Browse folder to replace this project folder.";
    addError.hidden = false;
    return;
  }
  const generation = ++dropGeneration;
  const operation = ++draftGeneration;
  const currentDraft = draft;
  addError.hidden = true;
  void invoke<ProjectDraft>("add_project_detect_dropped_folder", { paths: event.payload.paths }).then(result => {
    if (generation !== dropGeneration || operation !== draftGeneration || addPage.hidden || picking || saving || draft !== currentDraft || draftEdited) return;
    applyProjectDraft(result);
  }).catch(reason => {
    if (generation !== dropGeneration || operation !== draftGeneration || addPage.hidden) return;
    const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
    addError.textContent = code === "invalid_request" ? "Drop exactly one project folder." : code === "detection_failed" ? "Could not read project metadata. Check folder permissions and try again." : "The project folder could not be opened. Try again.";
    addError.hidden = false;
  });
}).catch(() => {});
document.querySelector<HTMLButtonElement>("#add-cancel")!.onclick = () => leaveAdd();
document.querySelector<HTMLButtonElement>("#add-back")!.onclick = () => leaveAdd();
customButton.onclick = () => {
  if (!draft || picking || saving) return;
  draftEdited = true; dropGeneration++; draftGeneration++;
  if (addInstanceProject) draft.instances.forEach(item => item.selected = false);
  draft.instances.push({ name: "Custom instance", workingDir: draft.folder, executable: "", args: [], stack: "unknown", selected: true, commandText: "" });
  renderDraft(); setupCards.querySelector<HTMLInputElement>(`input[aria-label="Instance ${draft.instances.length} name"]`)?.focus();
};
function applyAddFailure(reason: unknown) {
  const value = typeof reason === "object" && reason !== null ? reason as { fields?: Record<string, string>; message?: string } : {};
  draftFields = value.fields ?? {};
  if (addInstanceProject && draft) {
    const index = draft.instances.findIndex(item => item.selected);
    for (const key of ["name", "folder", "command"]) if (draftFields[key]) { draftFields[`${index}.${key}`] = draftFields[key]; delete draftFields[key]; }
  }
  const summary = draftFields.folder ?? draftFields.instances;
  if (summary) { addError.textContent = summary; addError.hidden = false; }
  else if (!Object.keys(draftFields).length) { addError.textContent = value.message ?? "Could not save. Your changes are still here; try again."; addError.hidden = false; }
  renderDraft();
  const first = Object.keys(draftFields)[0];
  if (first) setupCards.querySelector<HTMLInputElement>(`[aria-label="${CSS.escape(first.endsWith(".name") ? `Instance ${Number(first.split(".")[0]) + 1} name` : first.endsWith(".folder") ? `Instance ${Number(first.split(".")[0]) + 1} working directory` : `Instance ${Number(first.split(".")[0]) + 1} command`)}"]`)?.focus();
}
function renderDependencySetup() {
  dependencySetupList.replaceChildren();
  for (const step of dependencySetupSteps) {
    const item = document.createElement("li"); item.className = "dependency-setup-step";
    const command = [step.executable, ...step.args].map(part => /\s/.test(part) || part.includes('"') ? `"${part.replaceAll('"', '"""')}"` : part).join(" ");
    item.append(text("code", command), text("small", `Working folder: ${step.workingDir}`), text("small", step.mayCreateLockfile ? "A lockfile may be created." : "Existing lockfile will be used."));
    dependencySetupList.append(item);
  }
}
function renderDependencySetupResults(outcomes: DependencySetupOutcome[]) {
  dependencySetupResults.replaceChildren();
  for (const outcome of outcomes) {
    const item = text("div", `${outcome.succeeded ? "Installed" : "Failed"}: ${outcome.step.executable} ${outcome.step.args.join(" ")}`, "dependency-setup-result");
    item.dataset.success = String(outcome.succeeded);
    dependencySetupResults.append(item);
  }
}
function sameDependencyStep(left: DependencySetupStep, right: DependencySetupStep) {
  return left.workingDir === right.workingDir && left.executable === right.executable
    && left.mayCreateLockfile === right.mayCreateLockfile && left.args.length === right.args.length
    && left.args.every((arg, index) => arg === right.args[index]);
}
function finishDependencySetupDialog() {
  if (dependencySetupDialog.open) dependencySetupDialog.close();
  dependencySetupDraft = undefined; dependencySetupSteps = []; dependencySetupFailed = []; dependencySetupOutcomes = [];
  dependencySetupSaved = false; dependencySetupBusy = false;
}
function backFromDependencySetup() {
  if (dependencySetupBusy) return;
  finishDependencySetupDialog();
  save.focus();
}
async function savePendingProject(): Promise<string> {
  if (!dependencySetupDraft) throw new Error("missing draft");
  return invoke<string>("project_add", { draft: dependencySetupDraft });
}
async function runDependencySetup(steps: DependencySetupStep[], saveFirst: boolean) {
  const pending = dependencySetupDraft;
  if (!pending || dependencySetupBusy) return;
  dependencySetupBusy = true;
  for (const button of dependencySetupDialog.querySelectorAll<HTMLButtonElement>("button")) button.disabled = true;
  dependencySetupError.hidden = true;
  try {
    if (saveFirst && !dependencySetupSaved) {
      saving = true; updateAddControls();
      const projectId = await savePendingProject();
      dependencySetupSaved = true;
      saving = false; leaveAdd(); requestSnapshot();
    }
    for (let index = 0; index < steps.length; index++) {
      const step = steps[index]!;
      dependencySetupProgress.textContent = `Installing ${index + 1} of ${steps.length}: ${step.executable} ${step.args.join(" ")}`;
      dependencySetupProgress.hidden = false;
      const result = await invoke<DependencySetupOutcome[]>("dependency_setup_install", { draft: pending, steps: [step] });
      for (const outcome of result) {
        const existing = dependencySetupOutcomes.findIndex(item => sameDependencyStep(item.step, outcome.step));
        if (existing < 0) dependencySetupOutcomes.push(outcome);
        else dependencySetupOutcomes[existing] = outcome;
      }
      dependencySetupFailed = dependencySetupOutcomes.filter(outcome => !outcome.succeeded).map(outcome => outcome.step);
      renderDependencySetupResults(dependencySetupOutcomes);
    }
    dependencySetupProgress.textContent = dependencySetupFailed.length
      ? `Project saved. ${dependencySetupFailed.length} setup step${dependencySetupFailed.length === 1 ? "" : "s"} failed.`
      : "Dependencies installed successfully. Project saved.";
    dependencySetupRetryButton.hidden = dependencySetupFailed.length === 0;
    dependencySetupDoneButton.hidden = false;
    dependencySetupInstallButton.hidden = true;
    dependencySetupSaveButton.hidden = true;
    dependencySetupBackButton.hidden = true;
    dependencySetupDoneButton.focus();
  } catch (reason) {
    if (!dependencySetupSaved && saveFirst) {
      saving = false;
      dependencySetupDialog.close();
      applyAddFailure(reason);
      return;
    }
    dependencySetupError.textContent = "Dependency setup could not continue. Project metadata may have changed; review it before retrying.";
    dependencySetupError.hidden = false;
    dependencySetupDoneButton.hidden = false;
    dependencySetupDoneButton.focus();
  } finally {
    dependencySetupBusy = false;
    saving = false;
    for (const button of dependencySetupDialog.querySelectorAll<HTMLButtonElement>("button")) button.disabled = false;
    if (!addPage.hidden) updateAddControls();
  }
}
dependencySetupInstallButton.onclick = () => void runDependencySetup(dependencySetupSteps, true);
dependencySetupSaveButton.onclick = async () => {
  if (!dependencySetupDraft || dependencySetupBusy) return;
  dependencySetupBusy = true;
  dependencySetupSaveButton.disabled = true;
  try {
    saving = true; updateAddControls();
    await savePendingProject();
    saving = false; leaveAdd(); requestSnapshot();
    finishDependencySetupDialog();
  } catch (reason) {
    saving = false;
    dependencySetupDialog.close();
    applyAddFailure(reason);
  } finally {
    dependencySetupBusy = false;
    if (!addPage.hidden) updateAddControls();
  }
};
dependencySetupRetryButton.onclick = () => void runDependencySetup(dependencySetupFailed, false);
dependencySetupDoneButton.onclick = () => { finishDependencySetupDialog(); requestSnapshot(); };
dependencySetupBackButton.onclick = backFromDependencySetup;
dependencySetupDialog.addEventListener("cancel", event => {
  event.preventDefault();
  backFromDependencySetup();
});
save.onclick = async () => {
  if (!draft || saving || picking) return;
  dropGeneration++; draftGeneration++;
  const savedDraft = draft, saveGeneration = draftGeneration;
  saving = true; draftFields = {}; addError.hidden = true;
  updateAddControls();
  try {
    const projectId = addInstanceProject;
    const rows = draft.instances.map(({ commandText: _text, ...item }) => ({ ...item, editedCommand: commandText(item) === _text ? null : _text }));
    const index = rows.findIndex(item => item.selected);
    if (projectId && index < 0) throw { fields: { instances: "Select an instance." } };
    const projectDraft = { folder: draft.folder, instances: rows };
    if (!projectId) {
      const steps = await invoke<DependencySetupStep[]>("dependency_setup_preview", { draft: projectDraft });
      if (draft !== savedDraft || draftGeneration !== saveGeneration || addPage.hidden) return;
      if (steps.length) {
        dependencySetupDraft = projectDraft;
        dependencySetupSteps = steps;
        dependencySetupFailed = [];
        dependencySetupOutcomes = [];
        dependencySetupSaved = false;
        dependencySetupProgress.hidden = true;
        dependencySetupError.hidden = true;
        dependencySetupResults.replaceChildren();
        dependencySetupInstallButton.hidden = false;
        dependencySetupSaveButton.hidden = false;
        dependencySetupRetryButton.hidden = true;
        dependencySetupDoneButton.hidden = true;
        dependencySetupBackButton.hidden = false;
        renderDependencySetup();
        dependencySetupDialog.showModal();
        dependencySetupInstallButton.focus();
        return;
      }
    }
    const id = projectId ? await invoke<string>("project_instance_add", { projectId, draft: rows[index] }) : await invoke<string>("project_add", { draft: projectDraft });
    if (draft !== savedDraft || draftGeneration !== saveGeneration) return;
    saving = false; search.value = ""; leaveAdd(); requestSnapshot();
    if (projectId) { selectInstance(id); void showDetail(projectId); }
  } catch (reason) {
    if (draft !== savedDraft || draftGeneration !== saveGeneration || addPage.hidden) return;
    applyAddFailure(reason);
    saving = false;
  } finally {
    saving = false;
    if (!addPage.hidden) updateAddControls();
  }
};
void listen("stackpad://shutdown-error", () => { shutdownError.hidden = false; }).catch(() => {
  shutdownError.textContent = "Unable to monitor shutdown status. Close StackPad again to retry.";
  shutdownError.hidden = false;
});
const quitDialog = document.querySelector<HTMLDialogElement>("#quit-dialog")!;
async function proceedClose() {
  const requestId = closeRequest;
  if (!requestId) return;
  try {
    const closed = await invoke<boolean>("close_handshake_check", { requestId });
    if (closeRequest !== requestId) return;
    if (closed) closeRequest = undefined;
    else { quitDialog.showModal(); document.querySelector<HTMLButtonElement>("#quit-cancel")!.focus(); }
  } catch {
    if (closeRequest === requestId) closeRequest = undefined;
    shutdownError.hidden = false;
  }
}
function cancelQuit() {
  const requestId = closeRequest;
  closeRequest = undefined;
  if (quitDialog.open) quitDialog.close();
  if (requestId) void invoke("close_handshake_reply", { requestId, allow: false }).catch(() => { shutdownError.hidden = false; });
}
document.querySelector<HTMLButtonElement>("#quit-cancel")!.onclick = cancelQuit;
document.querySelector<HTMLButtonElement>("#quit-close")!.onclick = cancelQuit;
quitDialog.addEventListener("cancel", event => { event.preventDefault(); cancelQuit(); });
document.querySelector<HTMLButtonElement>("#quit-confirm")!.onclick = () => {
  const requestId = closeRequest;
  if (!requestId) return;
  closeRequest = undefined;
  quitDialog.close();
  void invoke("close_handshake_confirm", { requestId }).catch(() => { shutdownError.hidden = false; });
};
document.querySelector<HTMLButtonElement>("#detail-open-browser")!.onclick = async () => {
  if (!selectedProject || browserOpening) return;
  const projectId = selectedProject, generation = detailGeneration;
  browserOpening = true; if (detail) renderDetail(detail);
  try { await invoke("project_open_browser", { projectId }); }
  catch { if (selectedProject === projectId && detailGeneration === generation) { const error = document.querySelector<HTMLElement>("#detail-error")!; error.textContent = "Could not open all browser addresses."; error.hidden = false; } }
  finally { browserOpening = false; if (detail && selectedProject === projectId) renderDetail(detail); }
};
void listen<string>("stackpad://close-request", event => {
  const requestId = event.payload;
  if (closeRequest === requestId) return;
  if (guardedAction || closeRequest) { void invoke("close_handshake_reply", { requestId, allow: false }); return; }
  closeRequest = requestId;
  if (environmentBusy || settingsSaving || vaultBusy || unlockResolve || unlockPending) { closeRequest = undefined; void invoke("close_handshake_reply", { requestId, allow: false }); }
  else if (settingsDirty() || environmentDirty()) guardDraft(() => {});
  else { clearEnvironment(); void proceedClose(); }
}).then(() => invoke("close_handshake_ready")).catch(() => {});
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
