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
type ExampleEntry = { key: string; placeholder: string };
type EnvironmentExample = { exists: boolean; hasEnv: boolean; gitTracking: "tracked" | "untracked" | "unknown"; entries: ExampleEntry[] };
type EnvironmentFilePreview = { path: string; exists: boolean; revision: string };
type DependencySetupStep = { workingDir: string; executable: string; args: string[]; mayCreateLockfile: boolean };
type DependencySetupOutcome = { step: DependencySetupStep; succeeded: boolean };
const formatUptime = (seconds: number | null) => seconds === null ? "—" : seconds < 60 ? `${seconds}s` : seconds < 3600 ? `${Math.floor(seconds / 60)}m ${seconds % 60}s` : `${Math.floor(seconds / 3600)}h ${Math.floor(seconds / 60) % 60}m`;
const search = document.querySelector<HTMLInputElement>("#project-search")!;
const region = document.querySelector<HTMLElement>("#projects-region")!;
const summary = document.querySelector<HTMLElement>("#projects-summary")!;
const projectsOnly = document.querySelector<HTMLElement>("#projects-only")!;
const activeRuns = document.querySelector<HTMLElement>("#active-local-runs")!;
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
const aboutTrigger = document.querySelector<HTMLButtonElement>("#app-settings-about")!;
const aboutDialog = document.querySelector<HTMLDialogElement>("#about-dialog")!;
const aboutVersion = document.querySelector<HTMLElement>("#about-version")!;
const aboutClose = document.querySelector<HTMLButtonElement>("#about-close")!;
let aboutVersionLoaded = false;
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
type EnvironmentRow = { key: string; original?: string; value?: string; revealed?: string; removed?: boolean; revealGeneration?: number; example?: boolean; placeholder?: string };
type EnvironmentFileChange = { type: "set"; key: string; value: string } | { type: "remove"; key: string };
let environment: EnvironmentRow[] = [], environmentGeneration = 0, environmentBusy = false, environmentReady = false, vaultUnlocked: boolean | undefined;
type EnvironmentTarget = { kind: "profile"; name: string };
const defaultEnvironmentTarget = (): EnvironmentTarget => ({ kind: "profile", name: "Default" });
let environmentTarget: EnvironmentTarget = defaultEnvironmentTarget(), environmentProfiles: string[] = [];
let environmentFileBacked = false, environmentHasFile = false, environmentGitTracking: EnvironmentExample["gitTracking"] = "unknown";
let environmentFilePreview: EnvironmentFilePreview | undefined;
let environmentValidationError = false;
type PendingEnvironmentFileSave =
  | { kind: "saved"; projectId: string; instanceId: string; generation: number; revision: string; intent: "create" | "edit"; changes: EnvironmentFileChange[] }
  | { kind: "migration"; projectId: string; instanceId: string; generation: number; revision: string; source: "encrypted_default" }
  | { kind: "draft"; root: string; workingDir: string; instance: DraftInstance; state: DraftEnvironment; generation: number; revision: string; intent: "create" | "edit"; changes: EnvironmentFileChange[] };
let pendingEnvironmentFileSave: PendingEnvironmentFileSave | undefined;
let profileCreating = false, profileDraftContext: { projectId: string; instanceId: string; generation: number } | undefined;
let legacyRecoveryContext: { projectId: string; instanceId: string; generation: number } | undefined;
let launchProfile: string | null = null, launchProfileBusy = false;
const environmentPanel = document.querySelector<HTMLElement>("#environment-panel")!;
const environmentError = document.querySelector<HTMLElement>("#environment-error")!;
const environmentDirty = () => environment.some(row => row.example ? row.value !== undefined : row.original === undefined || row.removed || row.value !== undefined);
const environmentProfile = document.querySelector<HTMLSelectElement>("#environment-profile")!;
const launchProfileControl = document.querySelector<HTMLSelectElement>("#launch-profile")!;
const clearEnvironment = () => { if (environmentUnlock && unlockResolve) finishUnlock(false); document.querySelector<HTMLDialogElement>("#environment-profile-dialog")?.close(); document.querySelector<HTMLDialogElement>("#environment-file-save-dialog")?.close(); document.querySelector<HTMLDialogElement>("#legacy-recovery-dialog")?.close(); pendingEnvironmentFileSave = undefined; profileDraftContext = undefined; legacyRecoveryContext = undefined; ++environmentGeneration; environmentBusy = false; launchProfileBusy = false; launchProfile = null; launchProfileControl.replaceChildren(); environmentReady = false; vaultUnlocked = undefined; environment = []; environmentTarget = defaultEnvironmentTarget(); environmentProfiles = []; environmentFileBacked = false; environmentHasFile = false; environmentFilePreview = undefined; environmentValidationError = false; environmentGitTracking = "unknown"; environmentProfile.replaceChildren(); document.querySelector("#environment-rows")!.replaceChildren(); environmentError.hidden = true; renderEnvironmentFileNotice(); };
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
    ...environmentProfiles.map(name => new Option(name === "Default" ? "Default (.env)" : name, `profile:${encodeURIComponent(name)}`))
  ]);
  environmentProfile.value = `profile:${encodeURIComponent(environmentTarget.name)}`;
  environmentProfile.disabled = environmentBusy;
  launchProfileControl.replaceChildren(...[
    ...environmentProfiles.map(name => new Option(name, `profile:${encodeURIComponent(name)}`))
  ]);
  launchProfileControl.value = `profile:${encodeURIComponent(launchProfile ?? "Default")}`;
  launchProfileControl.disabled = environmentBusy || launchProfileBusy;
  document.querySelector<HTMLButtonElement>("#environment-profile-create")!.disabled = environmentBusy || profileCreating || !vaultUnlocked;
}
function renderEnvironmentFileNotice(tracking: EnvironmentExample["gitTracking"] = "unknown") {
  const notice = document.querySelector<HTMLElement>("#environment-file-notice")!;
  notice.hidden = !environmentHasFile;
  notice.textContent = !environmentHasFile ? "" : tracking === "tracked"
    ? "This .env file is tracked by Git. Its values are plaintext and outside vault protection."
    : tracking === "untracked"
      ? "Git does not track this .env file. Its values are plaintext and outside vault protection."
      : "Git tracking could not be verified. This .env file is plaintext and outside vault protection.";
}
let recoveredLegacyContext: { projectId: string; instanceId: string; name: string } | undefined;
async function refreshEnvironmentMigrations(projectId: string, instanceId: string, generation: number) {
  if (generation !== environmentGeneration || selectedProject !== projectId || selectedInstance !== instanceId) return;
  const area = document.querySelector<HTMLElement>("#environment-migrations")!;
  const defaultButton = document.querySelector<HTMLButtonElement>("#migrate-default")!;
    const legacyButton = document.querySelector<HTMLButtonElement>("#migrate-legacy")!;
  defaultButton.hidden = legacyButton.hidden = true;
  defaultButton.hidden = true;
  try {
    const sources = await invoke<{ encryptedDefault: boolean; legacyOverrides: boolean }>("environment_migration_sources", { projectId, instanceId });
    if (generation !== environmentGeneration || selectedProject !== projectId || selectedInstance !== instanceId) return;
    defaultButton.hidden = !sources.encryptedDefault || !environmentFilePreview || environmentTarget.kind !== "profile" || environmentTarget.name !== "Default";
    legacyButton.hidden = !sources.legacyOverrides || recoveredLegacyContext?.projectId === projectId && recoveredLegacyContext.instanceId === instanceId;
    area.hidden = defaultButton.hidden && legacyButton.hidden;
  } catch {
    area.hidden = true;
  }
}
function renderEnvironment() {
  renderEnvironmentProfiles();
  const container = document.querySelector<HTMLElement>("#environment-rows")!;
  container.replaceChildren();
  environment.forEach((row, index) => {
    if (row.removed) return;
    const wrapper = document.createElement("div"); wrapper.className = "environment-row";
    const key = document.createElement("input"); key.value = row.key; key.readOnly = row.original !== undefined || !!row.example; key.disabled = environmentBusy || !environmentReady; key.setAttribute("aria-label", `Variable name ${index + 1}`); key.oninput = () => { row.key = key.value; };
    const value = document.createElement("input"); value.type = row.revealed !== undefined ? "text" : "password"; value.value = row.value ?? row.revealed ?? ""; value.placeholder = row.example ? row.placeholder ?? "Value" : row.original === undefined ? "Value" : "••••••••••••"; value.autocomplete = "off"; value.disabled = environmentBusy || !environmentReady; value.classList.toggle("environment-invalid", environmentFileBacked && row.value !== undefined && !row.value.trim()); value.setAttribute("aria-label", `Variable value ${index + 1}`); value.oninput = () => { row.value = value.value; row.revealGeneration = (row.revealGeneration ?? 0) + 1; value.classList.toggle("environment-invalid", environmentFileBacked && !value.value.trim()); value.setAttribute("aria-invalid", String(environmentFileBacked && !value.value.trim())); if (environmentValidationError && !environment.some(item => !item.removed && (item.original === undefined || item.value !== undefined) && !(item.value ?? "").trim())) clearEnvironmentValidationError(); };
    const reveal = document.createElement("button"); reveal.type = "button"; reveal.className = "action-slot"; reveal.disabled = environmentBusy || !environmentReady; reveal.setAttribute("aria-label", `${row.revealed !== undefined ? "Hide" : "Reveal"} variable ${index + 1}`); reveal.innerHTML = `<img src="${eyeIcon}" alt="">`;
    let revealPending = false;
    reveal.onclick = async () => {
      if (row.revealed !== undefined) { row.revealed = undefined; value.value = row.value ?? ""; value.type = "password"; reveal.setAttribute("aria-label", `Reveal variable ${index + 1}`); return; }
      if (row.value !== undefined) { row.revealed = row.value; value.type = "text"; reveal.setAttribute("aria-label", `Hide variable ${index + 1}`); return; }
      const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration, rowGeneration = row.revealGeneration ?? 0, target = environmentTarget;
      if (!projectId || !instanceId || !row.original || revealPending) return;
      const current = () => generation === environmentGeneration && target === environmentTarget && rowGeneration === (row.revealGeneration ?? 0) && environment.includes(row) && !row.removed && wrapper.isConnected;
      revealPending = true; reveal.setAttribute("aria-busy", "true");
        try { const result = environmentFileBacked
            ? await invoke<string>("default_environment_reveal", { projectId, instanceId, key: row.original })
            : await invoke<string>("environment_profile_reveal", { projectId, instanceId, name: target.name, key: row.original });
         if (current()) { row.revealed = result; value.value = result; value.type = "text"; reveal.setAttribute("aria-label", `Hide variable ${index + 1}`); } }
      catch { if (current()) { environmentError.textContent = "Could not reveal variable."; environmentError.hidden = false; } }
      finally { revealPending = false; reveal.removeAttribute("aria-busy"); }
    };
    const remove = document.createElement("button"); remove.type = "button"; remove.className = "action-slot"; remove.disabled = environmentBusy || !environmentReady; remove.setAttribute("aria-label", `Remove variable ${index + 1}`); remove.innerHTML = `<img src="${trashIcon}" alt="">`; remove.onclick = () => { row.revealGeneration = (row.revealGeneration ?? 0) + 1; if (row.original === undefined) environment.splice(index, 1); else { row.removed = true; row.value = undefined; row.revealed = undefined; } renderEnvironment(); };
    wrapper.append(key, value, reveal, remove); container.append(wrapper);
  });
  for (const id of ["environment-add", "environment-save"]) document.querySelector<HTMLButtonElement>(`#${id}`)!.disabled = environmentBusy || !environmentReady;
  document.querySelector<HTMLButtonElement>("#environment-save")!.textContent = environmentFileBacked ? "Save Default" : "Save changes";
  for (const lock of document.querySelectorAll<HTMLButtonElement>("#environment-lock")) lock.disabled = environmentBusy || !vaultUnlocked;
  const reload = document.querySelector<HTMLButtonElement>("#environment-file-reload")!;
  reload.hidden = !environmentFileBacked;
  reload.disabled = environmentBusy;
  document.querySelector<HTMLButtonElement>("#environment-unlock")!.hidden = vaultUnlocked === true || environmentFileBacked;
  document.querySelector<HTMLButtonElement>("#environment-unlock")!.disabled = environmentBusy;
  document.querySelector<HTMLElement>("#environment-status")!.textContent = environmentFileBacked ? environmentHasFile ? "Reading from .env" : "No .env file" : environmentBusy ? "Checking vault…" : vaultUnlocked === undefined ? "Vault state unavailable" : vaultUnlocked ? "" : "Vault locked";
}
async function loadEnvironment(prompt = true) {
  const projectId = selectedProject, instanceId = selectedInstance;
    if (!projectId || !instanceId || environmentDirty()) return;
  const generation = ++environmentGeneration;
  const target = environmentTarget;
  const fileTarget = target.kind === "profile" && target.name === "Default";
  environmentBusy = true; renderEnvironment();
  try {
    const [fileInfo, state, filePreview] = await Promise.all([
      invoke<EnvironmentExample>("instance_environment_example", { projectId, instanceId }),
      invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state").catch(() => undefined),
      invoke<EnvironmentFilePreview>("environment_file_preview", { projectId, instanceId })
    ]);
    if (generation !== environmentGeneration) return;
    environmentGitTracking = fileInfo.gitTracking;
    environmentFileBacked = fileTarget;
    environmentFilePreview = filePreview;
    environmentHasFile = filePreview?.exists ?? fileInfo.hasEnv;
    renderEnvironmentFileNotice(environmentGitTracking);
    vaultUnlocked = state?.unlocked;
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
    void refreshEnvironmentMigrations(projectId, instanceId, generation);
    if (!environmentFileBacked && !state?.unlocked && (!prompt || !await unlock(state?.configured, true))) return;
    if (generation !== environmentGeneration) return;
    if (!environmentFileBacked) vaultUnlocked = true;
    environmentBusy = true; renderEnvironment();
    const keys = environmentFileBacked
      ? await invoke<string[]>("default_environment_keys", { projectId, instanceId })
      : await invoke<string[]>("environment_profile_keys", { projectId, instanceId, name: target.name });
    if (generation === environmentGeneration) {
      environment = keys.map(key => ({ key, original: key }));
      if (environmentFileBacked) environment.push(...detailExampleEntries.filter(entry => !keys.some(key => key.toLocaleLowerCase() === entry.key.toLocaleLowerCase())).map(entry => ({ key: entry.key, example: true, placeholder: entry.placeholder })));
      environmentReady = true;
    }
  } catch { if (generation === environmentGeneration) { environmentError.textContent = "Could not load environment."; environmentError.hidden = false; } }
  finally { if (generation === environmentGeneration) { environmentBusy = false; renderEnvironment(); } }
}
document.querySelector<HTMLButtonElement>("#environment-add")!.onclick = () => { if (!environmentBusy) { environment.push({ key: "", value: "" }); renderEnvironment(); document.querySelector<HTMLInputElement>(`[aria-label="Variable name ${environment.length}"]`)?.focus(); } };
document.querySelector<HTMLButtonElement>("#environment-unlock")!.onclick = () => void loadEnvironment();
environmentProfile.onchange = () => {
  const value = environmentProfile.value;
  environmentProfile.value = `profile:${encodeURIComponent(environmentTarget.name)}`;
  const target: EnvironmentTarget = { kind: "profile", name: decodeURIComponent(value.slice("profile:".length)) };
  guardDraft(() => {
    environmentTarget = target;
    environmentFileBacked = false;
    environmentHasFile = false;
    environmentReady = false; environment = []; environmentError.hidden = true;
    renderEnvironmentFileNotice(environmentGitTracking);
    void loadEnvironment();
  });
};
launchProfileControl.onchange = () => {
  const value = launchProfileControl.value;
  launchProfileControl.value = `profile:${encodeURIComponent(launchProfile ?? "Default")}`;
  const next = decodeURIComponent(value.slice("profile:".length));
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
function validateEnvironmentFileValues(): boolean {
  const inputs = document.querySelectorAll<HTMLInputElement>("#environment-rows input[aria-label^='Variable value ']");
  let first: HTMLInputElement | undefined;
  for (const row of environment) {
    if (row.removed || row.original !== undefined && row.value === undefined) continue;
    const input = Array.from(inputs).find(item => item.getAttribute("aria-label") === `Variable value ${environment.indexOf(row) + 1}`);
    const invalid = !(row.value ?? "").trim();
    input?.classList.toggle("environment-invalid", invalid);
    input?.setAttribute("aria-invalid", String(invalid));
    if (invalid && !first) first = input;
  }
  if (first) {
    environmentValidationError = true;
    environmentError.textContent = "Enter a value or remove each empty variable.";
    environmentError.hidden = false;
  } else clearEnvironmentValidationError();
  first?.focus();
  return first === undefined;
}
function clearEnvironmentValidationError() {
  if (!environmentValidationError) return;
  environmentValidationError = false;
  if (environmentError.textContent === "Enter a value or remove each empty variable.") environmentError.hidden = true;
}
const environmentFileSaveDialog = document.querySelector<HTMLDialogElement>("#environment-file-save-dialog")!;
const environmentFileCancel = document.querySelector<HTMLButtonElement>("#environment-file-cancel")!;
const dismissEnvironmentFileSave = () => { pendingEnvironmentFileSave = undefined; environmentFileSaveDialog.close(); document.querySelector<HTMLElement>("#environment-file-save-title")!.textContent = "Write plaintext environment file?"; };
environmentFileCancel.onclick = dismissEnvironmentFileSave;
environmentFileSaveDialog.oncancel = event => { event.preventDefault(); dismissEnvironmentFileSave(); };
async function requestEnvironmentMigration(source: "encrypted_default") {
  const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
  if (!projectId || !instanceId || !environmentFilePreview || environmentBusy) return;
  const revision = environmentFilePreview.revision;
  try {
    const state = await invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state");
    if (!state.unlocked && !await unlock(state.configured, true)) return;
    if (generation !== environmentGeneration || selectedProject !== projectId || selectedInstance !== instanceId) return;
    const keys = await invoke<string[]>("environment_profile_keys", { projectId, instanceId, name: "Default" });
    if (generation !== environmentGeneration || selectedProject !== projectId || selectedInstance !== instanceId || environmentFilePreview?.revision !== revision) return;
    if (!keys.length) { await loadEnvironment(false); return; }
    pendingEnvironmentFileSave = { kind: "migration", projectId, instanceId, generation, revision, source };
    document.querySelector<HTMLElement>("#environment-file-save-title")!.textContent = "Migrate encrypted values to plaintext .env?";
    document.querySelector<HTMLElement>("#environment-file-destination")!.textContent = environmentFilePreview.path;
    document.querySelector<HTMLElement>("#environment-file-warning")!.textContent =
      `${environmentGitTracking === "tracked" ? "Git tracks this destination. " : environmentGitTracking === "untracked" ? "Git does not track this destination. " : "Git tracking could not be verified. "}Existing .env values win; source values are removed only after a successful copy. Values become plaintext outside vault protection.`;
    environmentFileSaveDialog.showModal();
    document.querySelector<HTMLButtonElement>("#environment-file-confirm")!.focus();
  } catch {
    environmentError.textContent = "Could not prepare migration. Encrypted values remain unchanged.";
    environmentError.hidden = false;
  }
}
document.querySelector<HTMLButtonElement>("#migrate-default")!.onclick = () => void requestEnvironmentMigration("encrypted_default");
document.querySelector<HTMLButtonElement>("#migrate-legacy")!.onclick = () => guardDraft(() => void openLegacyRecovery());
const legacyRecoveryDialog = document.querySelector<HTMLDialogElement>("#legacy-recovery-dialog")!;
const legacyRecoveryName = document.querySelector<HTMLInputElement>("#legacy-recovery-name")!;
async function openLegacyRecovery() {
  const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
  if (!projectId || !instanceId || environmentBusy) return;
  try {
    const state = await invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state");
    if (!state.unlocked && !await unlock(state.configured, true)) return;
    if (generation !== environmentGeneration || selectedProject !== projectId || selectedInstance !== instanceId) return;
    const sources = await invoke<{ legacyOverrides: boolean }>("environment_migration_sources", { projectId, instanceId });
    if (generation !== environmentGeneration || selectedProject !== projectId || selectedInstance !== instanceId || !sources.legacyOverrides) return;
    legacyRecoveryContext = { projectId, instanceId, generation };
    legacyRecoveryName.value = "";
    document.querySelector<HTMLElement>("#legacy-recovery-error")!.hidden = true;
    legacyRecoveryDialog.showModal();
    legacyRecoveryName.focus();
  } catch {
    if (generation === environmentGeneration) {
      environmentError.textContent = "Could not prepare recovery. Legacy values remain unchanged.";
      environmentError.hidden = false;
    }
  }
}
document.querySelector<HTMLButtonElement>("#legacy-recovery-cancel")!.onclick = () => {
  if (legacyRecoverySubmitting) return;
  legacyRecoveryContext = undefined;
  legacyRecoveryDialog.close();
};
let legacyRecoverySubmitting = false;
legacyRecoveryDialog.oncancel = event => { event.preventDefault(); if (!legacyRecoverySubmitting) { legacyRecoveryContext = undefined; legacyRecoveryDialog.close(); } };
document.querySelector<HTMLFormElement>("#legacy-recovery-form")!.onsubmit = async event => {
  event.preventDefault();
  const context = legacyRecoveryContext;
  const name = legacyRecoveryName.value.trim();
  if (!context || !name || environmentBusy) return;
  const submit = document.querySelector<HTMLButtonElement>("#legacy-recovery-submit")!;
  const cancel = document.querySelector<HTMLButtonElement>("#legacy-recovery-cancel")!;
  if (context.generation !== environmentGeneration || context.projectId !== selectedProject || context.instanceId !== selectedInstance) return;
  legacyRecoverySubmitting = true;
  environmentBusy = true;
  renderEnvironment();
  submit.disabled = true;
  cancel.disabled = true;
  legacyRecoveryName.disabled = true;
  try {
    await invoke("instance_environment_legacy_migrate", { projectId: context.projectId, instanceId: context.instanceId, name });
    legacyRecoveryDialog.close();
    legacyRecoveryContext = undefined;
    if (context.generation === environmentGeneration && context.projectId === selectedProject && context.instanceId === selectedInstance) {
      environmentTarget = { kind: "profile", name };
      recoveredLegacyContext = { projectId: context.projectId, instanceId: context.instanceId, name };
      if (!environmentProfiles.some(profile => profile.toLocaleLowerCase() === name.toLocaleLowerCase())) environmentProfiles.push(name);
      renderEnvironmentProfiles();
      environmentReady = false; environment = [];
      try {
        const names = await invoke<string[]>("environment_profile_names", { projectId: context.projectId, instanceId: context.instanceId });
        if (context.generation !== environmentGeneration || context.projectId !== selectedProject || context.instanceId !== selectedInstance) return;
        environmentProfiles = names.some(profile => profile.toLocaleLowerCase() === name.toLocaleLowerCase()) ? names : [...names, name];
        renderEnvironmentProfiles();
        await loadEnvironment(false);
      } catch {
        if (context.generation === environmentGeneration) {
          environmentError.textContent = "Values recovered, but the profile list could not be refreshed.";
          environmentError.hidden = false;
        }
      }
    }
  } catch {
    if (context.generation === environmentGeneration && context.projectId === selectedProject && context.instanceId === selectedInstance) {
      const error = document.querySelector<HTMLElement>("#legacy-recovery-error")!;
      error.textContent = "Could not recover legacy values. They remain unchanged.";
      error.hidden = false;
    }
  } finally { legacyRecoverySubmitting = false; submit.disabled = false; cancel.disabled = false; legacyRecoveryName.disabled = false; if (context.generation === environmentGeneration) { environmentBusy = false; renderEnvironment(); } }
};
document.querySelector<HTMLButtonElement>("#environment-file-reload")!.onclick = () => guardDraft(() => {
  environment = []; environmentReady = false; environmentFilePreview = undefined;
  void loadEnvironment(false);
});
document.querySelector<HTMLButtonElement>("#environment-file-confirm")!.onclick = async () => {
  const pending = pendingEnvironmentFileSave;
  if (!pending || environmentBusy) return;
  pendingEnvironmentFileSave = undefined;
  environmentFileSaveDialog.close();
  document.querySelector<HTMLElement>("#environment-file-save-title")!.textContent = "Write plaintext environment file?";
  if (pending.kind === "migration") {
    if (pending.generation !== environmentGeneration || pending.projectId !== selectedProject || pending.instanceId !== selectedInstance) return;
    environmentBusy = true; renderEnvironment();
    try {
      await invoke("environment_file_migrate", { projectId: pending.projectId, instanceId: pending.instanceId, source: pending.source, expectedRevision: pending.revision });
      if (pending.generation === environmentGeneration) await loadEnvironment(false);
    } catch (reason) {
      if (pending.generation === environmentGeneration) {
        const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
        environmentError.textContent = code === "environment_file_stale"
          ? "The .env changed since preview. Reload it before retrying; encrypted values remain."
          : code === "environment_migration_partial"
            ? "Values were copied, but source cleanup failed. Review .env before retrying; existing file values win."
            : "Migration failed. Encrypted values remain available.";
        environmentError.hidden = false; environmentReady = false;
      }
    } finally { if (pending.generation === environmentGeneration) { environmentBusy = false; renderEnvironment(); } }
    return;
  }
  if (pending.kind === "draft") {
    if (pending.generation !== draftGeneration || draft?.folder !== pending.root || !draft.instances.includes(pending.instance)) return;
    draftEnvironmentWriting = true; updateAddControls(); renderDraft();
    try {
      await invoke("draft_environment_file_save", {
        folder: pending.root,
        workingDir: pending.workingDir,
        intent: pending.intent,
        expectedRevision: pending.revision,
        changes: pending.changes
      });
      if (pending.generation !== draftGeneration || draftEnvironment.get(pending.instance) !== pending.state) return;
      pending.state.written = true; pending.state.stale = false; pending.state.writeError = undefined;
      pending.state.values.clear(); pending.state.manual = [];
      await refreshDraftFolderPreviews(pending.state.preview?.path ?? "", pending.generation);
    } catch (reason) {
      if (pending.generation === draftGeneration && draftEnvironment.get(pending.instance) === pending.state) {
        const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
        pending.state.stale = code === "environment_file_stale";
        pending.state.writeError = pending.state.stale
          ? "The .env changed since preview. Reload its preview before writing again."
          : "Could not write .env. Your draft values are still here.";
      }
    } finally {
      if (pending.generation === draftGeneration) { draftEnvironmentWriting = false; updateAddControls(); renderDraft(); }
    }
    return;
  }
  if (pending.generation !== environmentGeneration || pending.projectId !== selectedProject || pending.instanceId !== selectedInstance) return;
  environmentBusy = true; renderEnvironment();
  const guardDialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  for (const button of guardDialog.querySelectorAll("button")) button.disabled = true;
  let fileWritten = false, next: (() => void) | undefined;
  try {
    await invoke("environment_file_save", {
      projectId: pending.projectId,
      instanceId: pending.instanceId,
      intent: pending.intent,
      expectedRevision: pending.revision,
      changes: pending.changes
    });
    if (pending.generation !== environmentGeneration) return;
    fileWritten = true;
    environment = environment.filter(row => !row.removed).map(row => ({ key: row.key, original: row.key }));
    environmentReady = false;
    environmentFilePreview = undefined;
    const [preview, metadata, keys] = await Promise.all([
      invoke<EnvironmentFilePreview>("environment_file_preview", { projectId: pending.projectId, instanceId: pending.instanceId }),
      invoke<EnvironmentExample>("instance_environment_example", { projectId: pending.projectId, instanceId: pending.instanceId }),
      invoke<string[]>("default_environment_keys", { projectId: pending.projectId, instanceId: pending.instanceId })
    ]);
    if (pending.generation !== environmentGeneration) return;
    environmentFilePreview = preview; environmentHasFile = preview.exists; environmentGitTracking = metadata.gitTracking;
    environment = keys.map(key => ({ key, original: key })); environmentReady = true; environmentError.hidden = true;
    renderEnvironmentFileNotice(environmentGitTracking);
  } catch (reason) {
    if (pending.generation === environmentGeneration) {
      const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
      environmentError.textContent = code === "environment_file_stale"
        ? "The .env changed after this editor opened. Reload the file before saving again."
        : fileWritten ? "The .env was saved, but could not be reloaded. Reload before editing again." : "Could not save .env. Your edits are still here.";
      environmentError.hidden = false;
      const guardError = document.querySelector<HTMLElement>("#guard-error")!;
      guardError.textContent = environmentError.textContent;
      guardError.hidden = !guardDialog.open;
      if (fileWritten) environmentReady = false;
    }
  } finally {
    if (fileWritten && pending.generation === environmentGeneration) {
      if (guardedAction) { next = guardedAction; guardedAction = undefined; guardDialog.close(); }
      if (closeRequest) { clearEnvironment(); void proceedClose(); }
    }
    if (pending.generation === environmentGeneration) { environmentBusy = false; renderEnvironment(); }
    for (const button of guardDialog.querySelectorAll("button")) button.disabled = false;
    next?.();
  }
};
document.querySelector<HTMLButtonElement>("#environment-save")!.onclick = async () => {
  if (environmentBusy || !selectedProject || !selectedInstance) return;
  const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
  if (environmentFileBacked) {
    if (!environmentFilePreview || !validateEnvironmentFileValues()) return;
    const changes: EnvironmentFileChange[] = [];
    for (const row of environment) {
      if (row.removed && row.original !== undefined) changes.push({ type: "remove", key: row.original });
      else if (row.value !== undefined) changes.push({ type: "set", key: row.key, value: row.value });
    }
    if (!changes.length) return;
    pendingEnvironmentFileSave = {
      kind: "saved", projectId, instanceId, generation,
      revision: environmentFilePreview.revision,
      intent: environmentFilePreview.exists ? "edit" : "create",
      changes: changes as EnvironmentFileChange[]
    };
    document.querySelector<HTMLElement>("#environment-file-destination")!.textContent = environmentFilePreview.path;
    document.querySelector<HTMLElement>("#environment-file-warning")!.textContent =
      `${environmentGitTracking === "tracked" ? "Git tracks this destination. " : environmentGitTracking === "untracked" ? "Git does not track this destination. " : "Git tracking could not be verified. "}This file is plaintext and outside vault protection.`;
    environmentFileSaveDialog.showModal();
    document.querySelector<HTMLButtonElement>("#environment-file-confirm")!.focus();
    return;
  }
  const changes = environment.flatMap(row => row.removed && row.original !== undefined ? [{ type: "remove", key: row.original }] : row.value !== undefined ? [{ type: "set", key: row.key, value: row.value }] : []);
  environmentBusy = true; renderEnvironment(); const dialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  for (const button of dialog.querySelectorAll("button")) button.disabled = true;
  let next: (() => void) | undefined;
  try {
    await invoke("environment_profile_save", { projectId, instanceId, name: environmentTarget.name, changes });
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
let detailExampleGeneration = 0;
let detailExampleFor: string | undefined;
let detailExampleEntries: ExampleEntry[] = [];
async function loadDetailExample(projectId: string, instanceId: string) {
  const generation = ++detailExampleGeneration;
  detailExampleFor = undefined;
  renderEnvironmentExample([]);
  try {
    const result = await invoke<EnvironmentExample>("instance_environment_example", { projectId, instanceId });
    if (generation !== detailExampleGeneration || selectedProject !== projectId || selectedInstance !== instanceId) return;
    detailExampleFor = `${projectId}:${instanceId}`;
    detailExampleEntries = result.entries;
    renderEnvironmentExample(result.entries, result.exists || result.hasEnv);
    if (environmentFileBacked && environmentReady && !environmentDirty()) {
      const keys = new Set(environment.map(row => row.key.toLocaleLowerCase()));
      environment.push(...result.entries.filter(entry => !keys.has(entry.key.toLocaleLowerCase())).map(entry => ({ key: entry.key, example: true, placeholder: entry.placeholder })));
      renderEnvironment();
    }
  } catch {
    if (generation === detailExampleGeneration && selectedProject === projectId && selectedInstance === instanceId) { detailExampleEntries = []; renderEnvironmentExample([], false); }
  }
}
function renderEnvironmentExample(entries: ExampleEntry[], available = false) {
  const panel = document.querySelector<HTMLElement>("#environment-example")!;
  const rows = document.querySelector<HTMLElement>("#environment-example-rows")!;
  rows.replaceChildren();
  panel.hidden = true;
}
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
  if (id !== selectedInstance) { ++detailExampleGeneration; detailExampleFor = undefined; renderEnvironmentExample([], false); ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs"); ++settingsGeneration; settingsPanel.hidden = true; settings = undefined; }
  selectedInstance = id; ++logGeneration; logSnapshot = ""; logOpen.disabled = true; logOutput.replaceChildren(); clearLogError();
  if (selectedProject) void loadDetailExample(selectedProject, id);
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
    ++detailExampleGeneration;
    ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs");
    ++detailGeneration; ++logGeneration; ++settingsGeneration; logSnapshot = ""; logOpen.disabled = true; detail = undefined; selectedInstance = undefined; settings = undefined; settingsPanel.hidden = true; settingsError.hidden = true; logPanel.hidden = true; logOutput.replaceChildren(); clearLogError();
    document.querySelector<HTMLElement>("#inspector")!.hidden = true;
     projectsOnly.hidden = summary.hidden = true; detailPage.hidden = false; page.classList.add("is-detail"); search.closest("label")!.hidden = false;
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
  ++detailExampleGeneration; detailExampleFor = undefined; renderEnvironmentExample([], false); ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs");
  const projectId = selectedProject;
  ++detailGeneration; ++logGeneration; ++settingsGeneration; selectedProject = undefined; selectedInstance = undefined; detail = undefined; settings = undefined; settingsPanel.hidden = true; settingsError.hidden = true; logPanel.hidden = true; document.querySelector<HTMLElement>("#inspector")!.hidden = true;
   detailPage.hidden = true; projectsOnly.hidden = summary.hidden = false; page.classList.remove("is-detail"); search.closest("label")!.hidden = false; render();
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
const clonePanel = document.querySelector<HTMLElement>("#clone-panel")!;
const cloneRepository = document.querySelector<HTMLInputElement>("#clone-repository")!;
const cloneParent = document.querySelector<HTMLInputElement>("#clone-parent")!;
const cloneName = document.querySelector<HTMLInputElement>("#clone-name")!;
const cloneError = document.querySelector<HTMLElement>("#clone-error")!;
let cloneOperation: string | undefined;
let clonePreviewGeneration = 0, cloneSession = 0, cloneNameEdited = false;
const clonePreview = document.querySelector<HTMLElement>("#clone-preview")!;
const localMode = document.querySelector<HTMLButtonElement>("#local-mode")!;
const cloneMode = document.querySelector<HTMLButtonElement>("#clone-mode")!;
function resetClone() {
  const operation = cloneOperation;
  cloneOperation = undefined;
  clonePreviewGeneration++; cloneSession++;
  if (operation) void invoke("github_clone_cancel", { operationId: operation }).catch(() => {});
  clonePanel.hidden = true;
  localMode.setAttribute("aria-pressed", "true"); cloneMode.setAttribute("aria-pressed", "false");
  cloneRepository.value = ""; cloneParent.value = ""; cloneName.value = "";
  cloneNameEdited = false; clonePreview.textContent = ""; cloneError.textContent = ""; cloneError.hidden = true;
  document.querySelector<HTMLElement>("#clone-progress")!.hidden = true;
  document.querySelector<HTMLButtonElement>("#clone-cancel")!.hidden = true;
  for (const input of [cloneRepository, cloneParent, cloneName, document.querySelector<HTMLButtonElement>("#clone-parent-browse")!, document.querySelector<HTMLButtonElement>("#clone-start")!]) input.disabled = false;
}
localMode.onclick = () => resetClone();
cloneMode.onclick = async () => {
  resetClone();
  clonePanel.hidden = false;
  localMode.setAttribute("aria-pressed", "false"); cloneMode.setAttribute("aria-pressed", "true");
  const generation = cloneSession;
  const settings = await invoke<{ defaultAddProjectFolder: string | null }>("app_settings_get");
  if (generation !== cloneSession || clonePanel.hidden) return;
  if (!cloneParent.value) cloneParent.value = settings.defaultAddProjectFolder ?? "";
  await refreshClonePreview();
  if (generation === cloneSession && !clonePanel.hidden) cloneRepository.focus();
};
  cloneName.oninput = () => { cloneNameEdited = true; refreshClonePreview(); };
cloneParent.oninput = () => refreshClonePreview();
document.querySelector<HTMLButtonElement>("#clone-parent-browse")!.onclick = async () => {
  const generation = clonePreviewGeneration;
  const folder = await invoke<string | null>("app_settings_pick_folder");
  if (folder && generation === clonePreviewGeneration && !clonePanel.hidden) { cloneParent.value = folder; await refreshClonePreview(); }
};
async function refreshClonePreview() {
  const generation = ++clonePreviewGeneration, repository = cloneRepository.value.trim();
  const match = repository.match(/github\.com[:/]([^/]+)\/([^/]+?)(?:\.git)?(?:\/tree\/(.+))?\/?$/i)
    ?? repository.match(/^[^@]+@[^:]+:([^/]+)\/([^/]+?)(?:\.git)?$/);
  const derivedName = match?.[2]?.replace(/\.git$/i, "") ?? "";
  if (!cloneNameEdited || !cloneName.value) { cloneName.value = derivedName; cloneNameEdited = false; }
  try {
    const preview = await invoke<{ branch: string | null; destinationName: string }>("github_clone_preview", { repository, destinationName: cloneName.value });
    if (generation === clonePreviewGeneration) {
      const branch = preview.branch ? `Branch: ${preview.branch} · ` : "";
      const destination = cloneParent.value ? `${cloneParent.value}\\${preview.destinationName}` : preview.destinationName;
      clonePreview.textContent = `${branch}Clone into ${destination}`;
    }
  } catch {
    if (generation === clonePreviewGeneration) clonePreview.textContent = "";
  }
}
cloneRepository.oninput = async () => { await refreshClonePreview(); };
document.querySelector<HTMLButtonElement>("#clone-cancel")!.onclick = async () => {
  if (cloneOperation) await invoke("github_clone_cancel", { operationId: cloneOperation });
};
document.querySelector<HTMLButtonElement>("#clone-start")!.onclick = async () => {
  if (cloneOperation) return;
  const operation = crypto.randomUUID();
  cloneOperation = operation;
  cloneError.hidden = true;
  document.querySelector<HTMLElement>("#clone-progress")!.hidden = false;
  document.querySelector<HTMLButtonElement>("#clone-cancel")!.hidden = false;
  const start = document.querySelector<HTMLButtonElement>("#clone-start")!;
  const inputs = [cloneRepository, cloneParent, cloneName, document.querySelector<HTMLButtonElement>("#clone-parent-browse")!, start];
  inputs.forEach(input => { input.disabled = true; });
  try {
    const result = await invoke<ProjectDraft | null>("github_clone_start", { operationId: operation, repository: cloneRepository.value, destinationName: cloneName.value, parent: cloneParent.value });
    if (cloneOperation === operation && result) {
      pickerGeneration++; dropGeneration++; draftGeneration++;
      applyProjectDraft(result);
      clonePanel.hidden = true;
    }
  } catch (error) {
    if (cloneOperation === operation) {
      const code = typeof error === "object" && error !== null && "code" in error ? String(error.code) : "";
      cloneError.textContent = code === "git_missing"
        ? "Install Git for Windows, then retry. StackPad will not install Git."
        : code === "clone_cancelled"
          ? "Clone cancelled. Retry when ready."
        : code === "clone_auth_required"
          ? "Authentication failed. Check your Git credential helper or SSH key, then retry."
          : code === "clone_repository_unavailable"
            ? "Repository not found. Check the URL and your access, then retry."
            : code === "clone_network_unavailable"
                ? "Network error. Check your connection, then retry."
                : code === "clone_destination_conflict"
                  ? "Destination folder already exists and is not empty. Choose another folder."
                  : "Clone failed. Check the URL and destination, then retry.";
      cloneError.hidden = false;
    }
  } finally {
    if (cloneOperation === operation) {
      cloneOperation = undefined;
      document.querySelector<HTMLElement>("#clone-progress")!.hidden = true;
      document.querySelector<HTMLButtonElement>("#clone-cancel")!.hidden = true;
      inputs.forEach(input => { input.disabled = false; });
    }
  }
};
const customButton = document.querySelector<HTMLButtonElement>("#add-custom-instance")!;
const save = document.querySelector<HTMLButtonElement>("#save-project")!;
let draft: { folder: string; instances: DraftInstance[] } | undefined;
let saving = false, draftFields: Record<string, string> = {};
let picking = false, pickerGeneration = 0;
let addOpener: HTMLElement | null = null;
let dropGeneration = 0;
let draftGeneration = 0, draftEdited = false;
let draftExampleGeneration = 0, draftExamples: ExampleEntry[] = [];
let draftEnvironmentPending = false, draftEnvironmentWriting = false;
type ManualEnvironmentRow = { id: number; key: string; value: string };
type DraftEnvironment = { generation: number; hasEnv: boolean; hasExample: boolean; gitTracking: EnvironmentExample["gitTracking"]; importConfirmed: boolean; written?: boolean; stale?: boolean; writeError?: string; preview?: EnvironmentFilePreview; lookupFailed?: boolean; entries: ExampleEntry[]; mode: "import" | "example" | "manual"; values: Map<string, string>; manual: ManualEnvironmentRow[] };
const draftEnvironment = new Map<DraftInstance, DraftEnvironment>();
let nextManualEnvironmentId = 0;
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
  draftEnvironment.clear();
  draftEdited = false;
  renderDraft();
  void loadDraftEnvironments();
};
function showAdd() {
  if (saving) return;
  resetClone();
  draftEnvironmentPending = false; draftEnvironmentWriting = false;
  draft = undefined; draftEdited = false; draftFields = {}; save.disabled = true; addError.hidden = true; pickerGeneration++; dropGeneration++; draftGeneration++;
  draftExamples = []; document.querySelector<HTMLElement>("#draft-environment")!.hidden = true;
  draftEnvironment.clear();
  document.querySelector<HTMLElement>("#add-title")!.textContent = addInstanceProject ? "Add instance" : "Add project";
  addPage.dataset.mode = addInstanceProject ? "instance" : "project";
  document.querySelector<HTMLElement>("#add-back")!.textContent = addInstanceProject ? "← Back to project" : "← Back to Projects";
  save.textContent = addInstanceProject ? "Save instance" : "Save project";
  projectsOnly.hidden = summary.hidden = true; page.classList.add("is-adding"); addPage.hidden = false; search.closest("label")!.hidden = false;
  renderDraft();
  browse.disabled = picking; browse.textContent = picking ? "Opening…" : "Browse folder";
  (picking ? document.querySelector<HTMLButtonElement>("#add-cancel")! : browse).focus();
}
function leaveAdd() {
  if (saving) return;
  resetClone();
  draftEnvironmentPending = false; draftEnvironmentWriting = false;
  pickerGeneration++; dropGeneration++; draftGeneration++; draftExampleGeneration++; draft = undefined; draftExamples = []; addPage.hidden = true;
  browse.disabled = false; browse.textContent = "Browse folder";
  page.classList.remove("is-adding"); projectsOnly.hidden = summary.hidden = false; search.closest("label")!.hidden = false;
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
  customButton.disabled = !draft || picking || saving || draftEnvironmentWriting;
  save.disabled = !draft || picking || saving || draftEnvironmentPending || draftEnvironmentWriting;
  for (const control of setupCards.querySelectorAll<HTMLInputElement | HTMLSelectElement>("input, select")) control.disabled = picking || saving || draftEnvironmentWriting;
  for (const button of setupCards.querySelectorAll<HTMLButtonElement>("button")) button.disabled = picking || saving || draftEnvironmentWriting;
  for (const button of [document.querySelector<HTMLButtonElement>("#add-cancel")!, document.querySelector<HTMLButtonElement>("#add-back")!]) button.disabled = saving || draftEnvironmentWriting;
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
      const check = document.createElement("input"); check.type = addInstanceProject ? "radio" : "checkbox"; check.name = addInstanceProject ? "selected-instance" : ""; check.checked = item.selected; check.setAttribute("aria-label", `Select instance ${index + 1}: ${item.name}`); check.onchange = () => { if (saving || picking) return; draftEdited = true; dropGeneration++; draftGeneration++; if (addInstanceProject) draft?.instances.forEach(row => row.selected = false); item.selected = check.checked; delete draftFields.instances; if (!Object.keys(draftFields).length) addError.hidden = true; renderDraft(); void loadDraftEnvironments(); setupCards.querySelector<HTMLInputElement>(`input[aria-label="${CSS.escape(check.getAttribute("aria-label")!)}"]`)?.focus(); };
    const details = document.createElement("div"); details.className = "setup-details";
    const field = (key: "name" | "folder", label: string, value: string, oninput: (value: string) => void) => {
      const wrapper = document.createElement("label"); wrapper.className = "draft-field";
      const input = document.createElement("input"); input.value = value; input.setAttribute("aria-label", `Instance ${index + 1} ${label}`); input.oninput = () => { if (!saving && !picking) { draftEdited = true; dropGeneration++; draftGeneration++; oninput(input.value); if (key === "folder") { draftEnvironment.delete(item); void loadDraftEnvironments(); } clearFieldError(`${index}.${key}`, input); } };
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
      const badge = text("span", stackLabel(item.stack), "badge"); card.append(check, details, command, badge);
      const env = draftEnvironment.get(item);
      if (item.selected && env && (env.hasEnv || env.hasExample || env.lookupFailed)) card.append(renderDraftEnvironmentCard(item, env));
      setupCards.append(card);
  }
  selectedCount.textContent = `${draft?.instances.filter(item => item.selected).length ?? 0} of ${draft?.instances.length ?? 0} selected`;
  updateAddControls();
}
async function loadDraftEnvironments() {
  const generation = ++draftExampleGeneration;
  const selected = draft?.instances.filter(item => item.selected) ?? [];
  const root = draft?.folder;
  if (!root || !selected.length) { draftEnvironmentPending = false; updateAddControls(); return; }
  draftEnvironmentPending = selected.some(instance => !draftEnvironment.has(instance));
  updateAddControls();
  await Promise.all(selected.map(async instance => {
    const old = draftEnvironment.get(instance);
    if (old) return;
    const state: DraftEnvironment = old ?? { generation, hasEnv: false, hasExample: false, gitTracking: "unknown", importConfirmed: false, entries: [], mode: "manual", values: new Map(), manual: [] };
    state.generation = generation;
    const workingDir = instance.workingDir;
    try {
      const [result, preview] = await Promise.all([
        invoke<EnvironmentExample>("draft_environment_example", { folder: root, workingDir }),
        invoke<EnvironmentFilePreview>("draft_environment_file_preview", { folder: root, workingDir })
      ]);
      if (generation !== draftExampleGeneration || draft?.folder !== root || !draft.instances.includes(instance) || instance.workingDir !== workingDir) return;
      state.hasEnv = result.hasEnv; state.hasExample = result.exists; state.gitTracking = result.gitTracking; state.entries = result.entries;
      state.preview = preview;
      if (state.mode === "manual") state.mode = result.hasEnv ? "import" : result.exists ? "example" : "manual";
      draftEnvironment.set(instance, state);
    } catch {
      if (generation === draftExampleGeneration) { state.entries = []; state.hasEnv = false; state.hasExample = false; state.lookupFailed = true; state.stale = true; state.writeError = "Could not inspect environment files. Reload the preview."; state.mode = "manual"; draftEnvironment.set(instance, state); }
    }
  }));
  if (generation === draftExampleGeneration) { draftEnvironmentPending = false; renderDraft(); }
}
function renderDraftEnvironmentCard(instance: DraftInstance, state: DraftEnvironment) {
  const section = document.createElement("section"); section.className = "draft-environment";
  section.append(text("strong", "Environment"));
  const mode = document.createElement("select");
  mode.setAttribute("aria-label", `Environment setup for ${instance.name}`);
  mode.replaceChildren(...[
    ...(state.hasEnv ? [new Option("Import .env (read-only)", "import")] : []),
    ...(state.hasExample ? [new Option("Use .env.example", "example")] : []),
    new Option("Enter manually", "manual")
  ]);
  if (state.mode === "import" && !state.hasEnv) state.mode = "example";
  mode.value = state.mode;
  mode.onchange = () => {
    const next = mode.value as DraftEnvironment["mode"];
    const hasTypedValues = !state.written && (state.mode === "example"
      ? [...state.values.values()].some(value => value.trim())
      : state.mode === "manual" && state.manual.some(row => row.value.trim()));
    if (hasTypedValues) {
      mode.value = state.mode; state.writeError = "Write or remove these values before changing environment mode.";
      const error = section.querySelector<HTMLElement>(".field-error");
      if (error) { error.textContent = state.writeError; error.hidden = false; }
      return;
    }
    state.mode = next; state.writeError = undefined;
    if (next === "import") state.importConfirmed = false;
    renderDraft();
  };
  section.append(mode);
  const note = text("p", state.written
    ? "Values were written to .env and cleared from this draft."
    : state.mode === "import"
      ? `${state.gitTracking === "tracked" ? "Git tracks this .env. " : state.gitTracking === "untracked" ? "Git does not track this .env. " : "Git tracking could not be verified. "}The file is plaintext and outside vault protection. Import uses the existing file; it is not copied or rewritten.`
      : "Values stay in this draft until you explicitly write .env. The file is plaintext and outside vault protection.", "draft-environment-note");
  note.setAttribute("role", "status");
  if (state.lookupFailed) note.textContent = "Could not check environment files. You can enter values manually.";
  section.append(note);
  if (state.mode === "import") {
    const consent = document.createElement("input"); consent.type = "checkbox"; consent.checked = state.importConfirmed;
    consent.setAttribute("aria-label", `Confirm use of existing .env for ${instance.name}`);
    consent.onchange = () => { state.importConfirmed = consent.checked; };
    const consentLabel = document.createElement("label"); consentLabel.append(consent, document.createTextNode("I consent to use values from this existing .env for this instance."));
    section.append(consentLabel);
  }
  const rows = document.createElement("div"); rows.className = "draft-environment-rows";
  const clearWriteError = () => { state.writeError = undefined; const error = section.querySelector<HTMLElement>(".field-error"); if (error) error.hidden = true; };
  const variables = state.mode === "example"
    ? state.entries.map(entry => ({ key: entry.key, placeholder: entry.placeholder, value: state.values.get(entry.key) ?? "", source: entry.key }))
      : state.mode === "manual"
      ? state.manual.map(row => ({ key: row.key, placeholder: "", value: row.value, source: String(row.id) }))
      : [];
  for (const entry of variables) {
    const row = document.createElement("div"); row.className = "environment-row";
    const key = document.createElement("input"); key.value = entry.key; key.readOnly = state.mode === "example"; key.setAttribute("aria-label", `Environment key ${entry.key}`);
    const manualRow = state.mode === "manual" ? state.manual.find(row => String(row.id) === entry.source) : undefined;
    key.oninput = () => { if (manualRow) { manualRow.key = key.value; state.written = false; clearWriteError(); } };
     const value = document.createElement("input"); value.type = "password"; value.autocomplete = "new-password"; value.value = entry.value; value.placeholder = entry.placeholder; value.setAttribute("aria-label", `${entry.key} value`);
     value.oninput = () => { state.written = false; clearWriteError(); if (state.mode === "example") state.values.set(entry.source, value.value); else if (manualRow) manualRow.value = value.value; };
     const reveal = document.createElement("button"); reveal.type = "button"; reveal.className = "action-slot"; reveal.setAttribute("aria-label", `Reveal ${entry.key} value`); reveal.innerHTML = `<img src="${eyeIcon}" alt="">`;
     reveal.onclick = () => {
       const showing = value.type === "text";
       value.type = showing ? "password" : "text";
       reveal.setAttribute("aria-label", `${showing ? "Reveal" : "Hide"} ${entry.key} value`);
     };
    const remove = document.createElement("button"); remove.type = "button"; remove.className = "action-slot"; remove.textContent = "×"; remove.setAttribute("aria-label", `Remove ${entry.key}`);
    remove.onclick = () => {
      state.written = false; clearWriteError();
      if (state.mode === "example") { state.values.set(entry.source, value.value); state.entries = state.entries.filter(item => item.key !== entry.source); state.values.delete(entry.source); }
      else if (manualRow) state.manual = state.manual.filter(row => row !== manualRow);
      renderDraft();
    };
     row.append(key, value, reveal, remove); rows.append(row);
  }
  section.append(rows);
  if (state.mode === "manual") {
    const add = document.createElement("button"); add.type = "button"; add.className = "button button-secondary"; add.textContent = "+ Add variable";
     add.onclick = () => { state.written = false; clearWriteError(); let key = `VARIABLE_${state.manual.length + 1}`; while (state.manual.some(row => row.key === key)) key += "_"; state.manual.push({ id: ++nextManualEnvironmentId, key, value: "" }); renderDraft(); setupCards.querySelector<HTMLInputElement>(`[aria-label="${CSS.escape(`${key} value`)}"]`)?.focus(); };
    section.append(add);
  }
  const error = text("p", state.writeError ?? "", "field-error"); error.hidden = !state.writeError; section.append(error);
  if (state.stale) {
    const reload = document.createElement("button"); reload.type = "button"; reload.className = "button button-secondary draft-environment-reload"; reload.textContent = "Reload .env preview";
    reload.onclick = () => void reloadDraftEnvironmentPreview(instance, state);
    section.append(reload);
  }
  if (state.mode !== "import") {
    const confirm = document.createElement("button"); confirm.type = "button"; confirm.className = "button button-secondary environment-action draft-environment-write"; confirm.textContent = "Write .env"; confirm.disabled = !state.preview || state.stale || draftEnvironmentPending || draftEnvironmentWriting || !!state.written;
    confirm.onclick = () => void prepareDraftEnvironmentWrite(instance, state);
    section.append(confirm);
  }
  return section;
}
function validateDraftEnvironments(only?: DraftInstance, writing = false): boolean {
  let first: HTMLElement | undefined;
  for (const instance of (draft?.instances.filter(item => item.selected) ?? []).filter(item => !only || item === only)) {
    const state = draftEnvironment.get(instance);
    if (!state) continue;
    if (state.mode === "import") {
      const consent = setupCards.children[draft!.instances.indexOf(instance)]?.querySelector<HTMLInputElement>(".draft-environment input[type=checkbox]");
      consent?.classList.toggle("environment-invalid", !state.importConfirmed);
      consent?.setAttribute("aria-invalid", String(!state.importConfirmed));
      if (!state.importConfirmed) first = consent ?? first;
      continue;
    }
    if (state.written) continue;
    const values = state.mode === "example" ? state.entries.map(item => state.values.get(item.key) ?? "") : state.manual.map(row => row.value);
    const card = setupCards.children[draft!.instances.indexOf(instance)] as HTMLElement | undefined;
    const inputs = Array.from(card?.querySelectorAll<HTMLInputElement>(".draft-environment .environment-row input:not([readonly])") ?? []);
    inputs.forEach(input => {
      const invalid = !input.value.trim();
      input.classList.toggle("environment-invalid", invalid);
      input.setAttribute("aria-invalid", String(invalid));
      if (invalid && !first) first = input;
    });
    if (values.some(value => !value.trim()) && !first) first = inputs.find(input => !input.value.trim());
    else if (!writing && values.length) {
      state.writeError = state.stale || !state.preview
        ? state.writeError ?? "Reload the .env preview before writing."
        : "Write these values to .env before saving the project.";
      const error = card?.querySelector<HTMLElement>(".field-error");
      if (error) { error.textContent = state.writeError; error.hidden = false; }
      first ??= card?.querySelector<HTMLButtonElement>(state.stale || !state.preview ? ".draft-environment-reload" : ".draft-environment-write") ?? undefined;
    }
  }
  first?.focus();
  return !first;
}
function draftFileChanges(state: DraftEnvironment): EnvironmentFileChange[] {
  const entries = state.mode === "example"
    ? state.entries.map(entry => ({ key: entry.key, value: state.values.get(entry.key) ?? "" }))
    : state.manual;
  return entries.map(entry => ({ type: "set", key: entry.key, value: entry.value }));
}
async function prepareDraftEnvironmentWrite(instance: DraftInstance, state: DraftEnvironment) {
  if (!draft || saving || draftEnvironmentPending || draftEnvironmentWriting || !state.preview) return;
  if (!validateDraftEnvironments(instance, true)) {
    state.writeError = "Enter a value for each variable before writing .env.";
    const error = setupCards.children[draft.instances.indexOf(instance)]?.querySelector<HTMLElement>(".field-error");
    if (error) { error.textContent = state.writeError; error.hidden = false; }
    return;
  }
  const changes = draftFileChanges(state);
  if (!changes.length) return;
  pendingEnvironmentFileSave = {
    kind: "draft", root: draft.folder, workingDir: instance.workingDir, instance, state,
    generation: draftGeneration, revision: state.preview.revision,
    intent: state.preview.exists ? "edit" : "create", changes
  };
  document.querySelector<HTMLElement>("#environment-file-destination")!.textContent = state.preview.path;
  document.querySelector<HTMLElement>("#environment-file-warning")!.textContent =
    `${state.gitTracking === "tracked" ? "Git tracks this destination. " : state.gitTracking === "untracked" ? "Git does not track this destination. " : "Git tracking could not be verified. "}This file is plaintext and outside vault protection.`;
  environmentFileSaveDialog.showModal();
  document.querySelector<HTMLButtonElement>("#environment-file-confirm")!.focus();
}
async function reloadDraftEnvironmentPreview(instance: DraftInstance, state: DraftEnvironment) {
  const root = draft?.folder, workingDir = instance.workingDir, generation = draftGeneration;
  if (!root || saving || draftEnvironmentPending || draftEnvironmentWriting) return;
  draftEnvironmentWriting = true; updateAddControls(); renderDraft();
  try {
    const [preview, metadata] = await Promise.all([
      invoke<EnvironmentFilePreview>("draft_environment_file_preview", { folder: root, workingDir }),
      invoke<EnvironmentExample>("draft_environment_example", { folder: root, workingDir })
    ]);
    if (generation !== draftGeneration || draft?.folder !== root || instance.workingDir !== workingDir || draftEnvironment.get(instance) !== state) return;
    state.preview = preview; state.hasEnv = metadata.hasEnv; state.gitTracking = metadata.gitTracking; state.stale = false; state.writeError = undefined;
  } catch {
    if (generation === draftGeneration && draftEnvironment.get(instance) === state) { state.preview = undefined; state.stale = true; state.writeError = "Could not reload the .env preview."; }
  } finally {
    if (generation === draftGeneration) { draftEnvironmentWriting = false; updateAddControls(); renderDraft(); }
  }
}
async function refreshDraftFolderPreviews(path: string, generation: number) {
  const root = draft?.folder;
  if (!root) return;
  const pathKey = (value: string) => value.replaceAll("\\", "/").replace(/\/+$/, "").toLocaleLowerCase();
  const peers = [...draftEnvironment.entries()].filter(([, state]) => state.preview && pathKey(state.preview.path) === pathKey(path));
  draftEnvironmentWriting = true; updateAddControls(); renderDraft();
  await Promise.all(peers.map(async ([instance, state]) => {
    const workingDir = instance.workingDir;
    try {
      const [preview, metadata] = await Promise.all([
        invoke<EnvironmentFilePreview>("draft_environment_file_preview", { folder: root, workingDir }),
        invoke<EnvironmentExample>("draft_environment_example", { folder: root, workingDir })
      ]);
      if (generation === draftGeneration && draftEnvironment.get(instance) === state) {
        state.preview = preview; state.hasEnv = metadata.hasEnv; state.gitTracking = metadata.gitTracking; state.stale = false;
      }
    } catch {
      if (generation === draftGeneration && draftEnvironment.get(instance) === state) { state.preview = undefined; state.stale = true; state.writeError = "File changed, but its preview could not be refreshed. Reload before writing again."; }
    }
  }));
  if (generation === draftGeneration) renderDraft();
}
async function pickFolder() {
  if (picking || saving) return;
  resetClone();
  dropGeneration++; draftGeneration++;
  picking = true; const generation = pickerGeneration; updateAddControls(); addError.hidden = true;
  try {
    const result = await invoke<ProjectDraft | null>("add_project_pick_folder");
    if (generation !== pickerGeneration || addPage.hidden) return;
    if (result) { resetClone(); draftGeneration++; applyProjectDraft(result); }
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
    summary.replaceChildren();
    activeRuns.replaceChildren(text("h2", "Active local runs"), text("p", loadFailed ? "Local runs unavailable." : "Loading local runs…"));
    if (loadFailed) region.replaceChildren(text("p", "Projects could not be loaded."));
    else region.replaceChildren(text("p", "Loading projects…"));
    return;
  }
  const query = search.value.trim().toLocaleLowerCase();
  const rows = snapshot.projects.filter(row => [row.name, row.path, ...row.instanceNames].some(value => value.toLocaleLowerCase().includes(query)));
  const failedCount = snapshot.projects.filter(row => row.status.toLowerCase() === "failed").length;
  summary.className = "projects-summary";
  summary.replaceChildren(...[
    ["Saved projects", String(snapshot.totalCount), "projects"],
    ["Running instances", String(snapshot.runningCount), "running"],
    ["CPU usage", `${snapshot.cpuPercent.toFixed(1)}%`, "cpu"],
    ["Memory", `${(snapshot.memoryBytes / 1048576).toFixed(1)} MiB`, "memory"],
  ].map(([label, value, tone]) => {
    const card = document.createElement("article"); card.className = `summary-card summary-${tone}`;
    card.append(text("span", label, "summary-label"), text("strong", value, "summary-value"));
    return card;
  }));
  const running = snapshot.projects.filter(row => row.runningCount > 0);
  const activeSignature = JSON.stringify(running.map(row => [row.id, row.name, row.runningCount]));
  const activeFocus = document.activeElement instanceof HTMLButtonElement && activeRuns.contains(document.activeElement) ? document.activeElement.dataset.projectId : undefined;
  if (activeRuns.dataset.signature !== activeSignature) {
  activeRuns.dataset.signature = activeSignature;
  activeRuns.replaceChildren(text("h2", "Active local runs"));
  if (running.length) {
    const list = document.createElement("ul"); list.className = "active-run-list";
    for (const row of running) {
      const item = document.createElement("li");
      const open = document.createElement("button"); open.type = "button"; open.className = "active-run"; open.dataset.projectId = row.id; open.setAttribute("aria-label", `Open ${row.name}`); open.append(text("span", row.name), text("small", `${row.runningCount} running`)); open.onclick = () => void showDetail(row.id);
      item.append(open); list.append(item);
    }
    activeRuns.append(list);
  } else activeRuns.append(text("p", "No active local runs."));
  if (activeFocus) activeRuns.querySelector<HTMLButtonElement>(`button[data-project-id="${CSS.escape(activeFocus)}"]`)?.focus();
  }
  privacyNote.hidden = snapshot.totalCount === 0;
  region.className = rows.length ? "panel project-list" : "panel empty-panel";
  if (!rows.length) {
    const heading = snapshot.totalCount ? "No matching projects" : "No projects yet";
    const message = snapshot.totalCount ? "Try a different project, path, or instance name." : "Add a project folder to detect and run its development instances.";
    const signature = JSON.stringify([heading, message]);
    if (region.dataset.signature !== signature) {
    region.dataset.signature = signature;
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
  if (focused && document.activeElement === document.body) region.querySelector<HTMLButtonElement>(`button[aria-label="${CSS.escape(focused)}"]`)?.focus();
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
  projectsOnly.hidden = summary.hidden = !addPage.hidden || !detailPage.hidden;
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
  projectsOnly.hidden = summary.hidden = true;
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
aboutTrigger.onclick = async () => {
  aboutDialog.showModal();
  aboutClose.focus();
  if (aboutVersionLoaded) return;
  try {
    const info = await invoke<{ name: string; version: string }>("app_info");
    aboutVersion.textContent = info.version;
    aboutVersionLoaded = true;
  } catch {
    aboutVersion.textContent = "Unavailable";
  }
};
aboutClose.onclick = () => aboutDialog.close();
// Native Escape closes the modal and fires "close"; return focus to the About action.
aboutDialog.addEventListener("close", () => aboutTrigger.focus());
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
  resetClone();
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
  if (!draft || saving || picking || draftEnvironmentPending) return;
  if (!validateDraftEnvironments()) {
    const card = setupCards.querySelector<HTMLElement>(".environment-invalid")?.closest(".draft-environment");
    const importing = draft.instances.some(instance => instance.selected && draftEnvironment.get(instance)?.mode === "import" && !draftEnvironment.get(instance)?.importConfirmed);
    const writeRequired = draft.instances.some(instance => instance.selected && !!draftEnvironment.get(instance)?.writeError);
    const message = importing ? "Confirm use of the existing .env before saving." : writeRequired ? "Write supplied values to .env before saving the project." : "Enter a value or remove the variable before saving.";
    card?.querySelector<HTMLElement>(".field-error")?.replaceChildren(document.createTextNode(message));
    return;
  }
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
  if (environmentBusy || environmentFileSaveDialog.open || draftEnvironmentPending || settingsSaving || vaultBusy || unlockResolve || unlockPending) { closeRequest = undefined; void invoke("close_handshake_reply", { requestId, allow: false }); }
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
