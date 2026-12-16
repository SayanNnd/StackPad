import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
const eyeIcon = "./eye.svg", trashIcon = "./trash.svg";

type Row = { id: string; name: string; path: string; stackBadges: string[]; instanceNames: string[]; instanceCount: number; runningCount: number; status: string; lastRunUnixSeconds: number | null };
type Snapshot = { projects: Row[]; totalCount: number; runningCount: number; cpuPercent: number; memoryBytes: number };
type Detail = { id: string; name: string; path: string; status: string; uptimeSeconds: number | null; instances: { id: string; name: string; workingDir: string; stack: string; command: string; state: string; metrics: { cpuPercent: number | null; workingSetBytes: number } | null; loopbackPort: number | null; exitCode: number | null; canOpenBrowser: boolean; environmentAvailable: boolean; expoUrl: string | null; expoQr: { size: number; modules: boolean[] } | null }[] };
type Settings = { command: { executable: string; args: string[] }; workingDirectory: string; flags: string[]; manualUrl: string | null };
type DraftStack = "unknown" | "node" | "vite" | "expo" | "cargo";
type DraftInstance = { name: string; workingDir: string; executable: string; args: string[]; stack: DraftStack; selected: boolean; commandText: string };
type ProjectDraft = { folder: string; instances: Omit<DraftInstance, "commandText">[] };
type ExampleEntry = { key: string; placeholder: string };
type EnvironmentExample = { exists: boolean; hasEnv: boolean; gitTracking: "tracked" | "untracked" | "unknown"; entries: ExampleEntry[] };
type EnvironmentFilePreview = { path: string; exists: boolean; revision: string };
type ProfileImportPreview = { exists: boolean; keys: string[]; revision: string; gitTracking: EnvironmentExample["gitTracking"] };
type EnvironmentSetupMode = "import" | "example" | "manual";
function environmentSetupOptions(hasEnv: boolean, hasExample: boolean) {
  return [
    ...(hasEnv ? [new Option("Import .env (read-only)", "import")] : []),
    ...(hasExample ? [new Option("Use .env.example", "example")] : []),
    new Option("Enter manually", "manual")
  ];
}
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
const refreshProjects = document.querySelector<HTMLButtonElement>("#refresh-projects")!;
const shutdownError = document.querySelector<HTMLElement>("#shutdown-error")!;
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
const detailBreadcrumb = document.querySelector<HTMLElement>("#detail-breadcrumb")!;
const productName = document.querySelector<HTMLElement>(".product-name")!;
let detailOpener: string | undefined;
let selectedProject: string | undefined, detailGeneration = 0, selectionGeneration = 0, detailBusy = new Set<string>();
let projectsViewGeneration = 0;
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
const updateMaximizeControl = async () => {
  try {
    const maximized = await invoke<boolean>("window_control_state");
    maximizeControl.setAttribute("aria-label", maximized ? "Restore" : "Maximize");
    maximizeControl.title = maximized ? "Restore" : "Maximize";
    maximizeControl.toggleAttribute("data-maximized", maximized);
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
window.addEventListener("resize", () => { updateWindowControlBounds(); void updateMaximizeControl(); });
window.addEventListener("focus", () => { void updateMaximizeControl(); });
watchWindowScale();
updateWindowControlBounds();
void updateMaximizeControl();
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
type ProfileEditorIdentity = { workingDir: string; revision: string };
let profileEditor: (ProfileEditorIdentity & { target: EnvironmentTarget }) | undefined;
let environmentFileBacked = false, environmentHasFile = false, environmentGitTracking: EnvironmentExample["gitTracking"] = "unknown";
let environmentFilePreview: EnvironmentFilePreview | undefined;
let environmentFileStale = false;
let environmentValidationError = false;
type PendingEnvironmentFileSave =
  | { kind: "saved"; projectId: string; instanceId: string; generation: number; revision: string; intent: "create" | "edit"; changes: EnvironmentFileChange[] }
  | { kind: "migration"; projectId: string; instanceId: string; generation: number; revision: string; source: "encrypted_default" }
  | { kind: "draft"; root: string; workingDir: string; instance: DraftInstance; state: DraftEnvironment; generation: number; revision: string; intent: "create" | "edit"; changes: EnvironmentFileChange[] };
let pendingEnvironmentFileSave: PendingEnvironmentFileSave | undefined;
type ProfileDraft = { projectId: string; instanceId: string; generation: number; examples: ExampleEntry[]; preview?: ProfileImportPreview };
let profileCreating = false, profileDraftContext: ProfileDraft | undefined;
let legacyRecoveryContext: { projectId: string; instanceId: string; generation: number } | undefined;
let launchProfile: string | null = null, launchProfileBusy = false;
const environmentPanel = document.querySelector<HTMLElement>("#environment-panel")!;
const environmentError = document.querySelector<HTMLElement>("#environment-error")!;
const guardSave = document.querySelector<HTMLButtonElement>("#guard-save")!;
const environmentDirty = () => environment.some(row => row.example ? row.value !== undefined : row.original === undefined || row.removed || row.value !== undefined);
const environmentProfile = document.querySelector<HTMLSelectElement>("#environment-profile")!;
const launchProfileControl = document.querySelector<HTMLSelectElement>("#launch-profile")!;
const staleEnvironmentDraftMessage = "Discard your edits to reload .env, or choose Keep editing to retain the draft.";
const clearEnvironment = () => { if (environmentUnlock && unlockResolve) finishUnlock(false); dismissProfileSetup(); dismissProfileDeletion(); document.querySelector<HTMLDialogElement>("#environment-file-save-dialog")?.close(); document.querySelector<HTMLDialogElement>("#legacy-recovery-dialog")?.close(); pendingEnvironmentFileSave = undefined; legacyRecoveryContext = undefined; ++environmentGeneration; environmentBusy = false; launchProfileBusy = false; launchProfile = null; launchProfileControl.replaceChildren(); environmentReady = false; vaultUnlocked = undefined; environment = []; environmentTarget = defaultEnvironmentTarget(); environmentProfiles = []; profileEditor = undefined; environmentFileBacked = false; environmentHasFile = false; environmentFilePreview = undefined; environmentFileStale = false; environmentValidationError = false; environmentGitTracking = "unknown"; environmentProfile.replaceChildren(); deleteProfileTrigger.hidden = true; document.querySelector("#environment-rows")!.replaceChildren(); environmentError.hidden = true; renderEnvironmentNotice(); };
const vaultDialog = document.querySelector<HTMLDialogElement>("#vault-dialog")!;
const passphrase = document.querySelector<HTMLInputElement>("#vault-passphrase")!;
const vaultSubmit = document.querySelector<HTMLButtonElement>("#vault-submit")!;
const vaultCancel = document.querySelector<HTMLButtonElement>("#vault-cancel")!;
let unlockResolve: ((value: boolean) => void) | undefined, vaultBusy = false, environmentUnlock = false, unlockPending = false;
const canShowDialog = () => !closeRequest && !document.querySelector("dialog[open]");
const currentEnvironment = (projectId: string, instanceId: string, generation: number) =>
  generation === environmentGeneration && selectedProject === projectId && selectedInstance === instanceId && !environmentPanel.hidden;
async function unlock(configured: boolean | undefined, current: () => boolean, forEnvironment = false): Promise<boolean> {
  if (unlockResolve || vaultBusy || unlockPending || !current() || !canShowDialog()) return false;
  unlockPending = true;
  if (configured === undefined) {
    try { configured = (await invoke<{ configured: boolean }>("vault_get_state")).configured; }
    catch { unlockPending = false; return false; }
  }
  unlockPending = false;
  if (!current() || !canShowDialog()) return false;
  document.querySelector<HTMLElement>("#vault-title")!.textContent = configured ? "Unlock vault" : "Create password";
  document.querySelector<HTMLElement>("#vault-description")!.textContent = configured
    ? "Enter your password to use saved environment values."
    : "Set a password to protect saved environment values.";
  vaultSubmit.textContent = configured ? "Unlock" : "Create password";
  passphrase.autocomplete = configured ? "current-password" : "new-password";
  document.querySelector<HTMLElement>("#vault-error")!.hidden = true; passphrase.value = "";
  environmentUnlock = forEnvironment;
  vaultDialog.showModal(); passphrase.focus();
  return new Promise(resolve => { unlockResolve = resolve; });
}
function finishUnlock(value: boolean) {
  passphrase.value = "";
  vaultDialog.close();
  const resolve = unlockResolve;
  unlockResolve = undefined;
  environmentUnlock = false;
  resolve?.(value);
}
document.querySelector<HTMLFormElement>("#vault-form")!.onsubmit = async event => {
  event.preventDefault(); if (vaultBusy || !unlockResolve) return;
  vaultBusy = true; vaultSubmit.disabled = vaultCancel.disabled = true;
  const value = passphrase.value; passphrase.value = "";
  try { await invoke("vault_unlock", { passphrase: value }); if (vaultDialog.open) finishUnlock(true); }
  catch { if (vaultDialog.open) { const error = document.querySelector<HTMLElement>("#vault-error")!; error.textContent = "Could not unlock vault. Try again."; error.hidden = false; passphrase.focus(); } }
  finally { vaultBusy = false; vaultSubmit.disabled = vaultCancel.disabled = false; }
};
vaultCancel.onclick = () => { if (!vaultBusy) finishUnlock(false); };
vaultDialog.oncancel = event => { event.preventDefault(); if (!vaultBusy) finishUnlock(false); };
async function launch(command: string, args: Record<string, string>, current: () => boolean) {
  const generation = environmentGeneration;
  const currentView = () => generation === environmentGeneration && current();
  try { await invoke(command, args); }
  catch (reason) {
    if (!(typeof reason === "object" && reason !== null && "code" in reason && reason.code === "vault_locked")) throw reason;
    if (!await unlock(undefined, currentView) || !currentView()) return;
    if (!environmentPanel.hidden && !environmentReady && !environmentDirty() && !environmentBusy) void loadEnvironment(false);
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
  profileTrigger.disabled = environmentBusy || profileCreating;
  deleteProfileTrigger.hidden = !vaultUnlocked || environmentTarget.name === "Default";
  deleteProfileTrigger.disabled = environmentBusy || !environmentReady || profileEditor?.target !== environmentTarget || !environmentProfiles.includes(environmentTarget.name);
}
function renderEnvironmentNotice() {
  const notice = document.querySelector<HTMLElement>("#environment-file-notice")!;
  const callout = document.querySelector<HTMLElement>("#environment-callout")!;
  const status = document.querySelector<HTMLElement>("#environment-status")!;
  if (environmentFileStale) {
    callout.dataset.tone = "stale";
    status.textContent = "The .env changed on disk. Discard your edits to reload.";
    notice.textContent = "Your edits are still in the draft.";
    notice.hidden = false;
    return;
  }
  callout.dataset.tone = environmentFileBacked ? "warning" : vaultUnlocked ? "unlocked" : "locked";
  status.textContent = environmentFileBacked
    ? environmentHasFile ? "Reading from .env" : "No .env file"
    : environmentBusy ? "Checking vault…" : vaultUnlocked === undefined ? "Vault state unavailable" : vaultUnlocked ? "Vault unlocked" : "Vault locked";
  notice.textContent = !environmentFileBacked
    ? vaultUnlocked ? "Profile values are masked by default and apply on the next launch."
      : vaultUnlocked === false ? "Unlock the vault to view or edit saved profile values." : ""
    : !environmentHasFile ? "Add a variable, then confirm to create a plaintext file."
    : environmentGitTracking === "tracked"
    ? "This .env file is tracked by Git. Its values are plaintext and outside vault protection."
    : environmentGitTracking === "untracked"
      ? "Git does not track this .env file. Its values are plaintext and outside vault protection."
      : "Git tracking could not be verified. This .env file is plaintext and outside vault protection.";
  notice.hidden = !notice.textContent;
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
    const remove = document.createElement("button"); remove.type = "button"; remove.className = "action-slot"; remove.disabled = environmentBusy || !environmentReady; remove.setAttribute("aria-label", `Remove variable ${index + 1}`); remove.innerHTML = `<img src="${trashIcon}" alt="">`;
    remove.onclick = () => {
      const position = Array.from(container.children).indexOf(wrapper);
      row.revealGeneration = (row.revealGeneration ?? 0) + 1;
      if (row.original === undefined) environment.splice(index, 1);
      else { row.removed = true; row.value = undefined; row.revealed = undefined; }
      renderEnvironment();
      const neighbor = container.children[Math.min(position, container.childElementCount - 1)];
      (neighbor?.querySelector<HTMLButtonElement>("button:last-child") ?? document.querySelector<HTMLButtonElement>("#environment-add"))?.focus();
    };
    wrapper.append(key, value, reveal, remove); container.append(wrapper);
  });
  for (const id of ["environment-add", "environment-save"]) document.querySelector<HTMLButtonElement>(`#${id}`)!.disabled = environmentBusy || !environmentReady || environmentFileStale;
  document.querySelector<HTMLButtonElement>("#environment-save")!.textContent = environmentFileBacked ? "Save Default" : "Save changes";
  const lock = document.querySelector<HTMLButtonElement>("#environment-lock")!;
  lock.hidden = !vaultUnlocked;
  lock.disabled = environmentBusy;
  const reload = document.querySelector<HTMLButtonElement>("#environment-file-reload")!;
  reload.hidden = !environmentFileBacked;
  reload.disabled = environmentBusy;
  document.querySelector<HTMLButtonElement>("#environment-unlock")!.hidden = vaultUnlocked === true || environmentFileBacked;
  document.querySelector<HTMLButtonElement>("#environment-unlock")!.disabled = environmentBusy;
  renderEnvironmentNotice();
}
async function readProfileEditor(projectId: string, instanceId: string, name: string) {
  const editor = await invoke<ProfileEditorIdentity & { keys: string[] }>("environment_profile_editor", { projectId, instanceId, name });
  if (!Array.isArray(editor?.keys) || !editor.workingDir || !editor.revision) throw new Error("Invalid profile editor.");
  return editor;
}
async function loadEnvironment(prompt = true) {
  const projectId = selectedProject, instanceId = selectedInstance;
  if (!projectId || !instanceId || environmentDirty()) return;
  const generation = ++environmentGeneration;
  const target = environmentTarget;
  const current = () => target === environmentTarget && currentEnvironment(projectId, instanceId, generation);
  const fileTarget = target.name === "Default";
  profileEditor = undefined;
  if (!fileTarget) {
    environment = [];
    environmentReady = false;
  }
  const focus = document.activeElement;
  let loadError = "Could not load environment profiles.";
  environmentBusy = true; renderEnvironment();
  try {
    const [names, selection, state, fileInfo, filePreview] = await Promise.all([
      invoke<string[]>("environment_profile_names", { projectId, instanceId }),
      invoke<string | null>("instance_environment_profile", { projectId, instanceId }),
      invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state").catch(() => undefined),
      fileTarget ? invoke<EnvironmentExample>("instance_environment_example", { projectId, instanceId }).catch(() => undefined) : undefined,
      fileTarget ? invoke<EnvironmentFilePreview>("environment_file_preview", { projectId, instanceId }).catch(() => undefined) : undefined
    ]);
    if (!current()) return;
    environmentGitTracking = fileInfo?.gitTracking ?? "unknown";
    environmentFileBacked = fileTarget;
    environmentFilePreview = filePreview;
    environmentHasFile = filePreview?.exists ?? fileInfo?.hasEnv ?? false;
    vaultUnlocked = state?.unlocked;
    environmentProfiles = names;
    launchProfile = selection;
    environmentError.hidden = true;
    environmentBusy = false;
    renderEnvironmentProfiles();
    void refreshEnvironmentMigrations(projectId, instanceId, generation);
    loadError = fileTarget ? "Could not read Default .env." : "Could not load encrypted profile variables.";
    if (fileTarget && !filePreview) {
      environmentError.textContent = loadError;
      environmentError.hidden = false;
      environmentReady = false;
      return;
    }
    if (!fileTarget && !state?.unlocked && (!prompt || !await unlock(state?.configured, current, true))) return;
    if (!current()) return;
    if (!environmentFileBacked) vaultUnlocked = true;
    environmentBusy = true; renderEnvironment();
    const editor = fileTarget ? undefined : await readProfileEditor(projectId, instanceId, target.name);
    const keys = editor?.keys ?? await invoke<string[]>("default_environment_keys", { projectId, instanceId });
    if (current()) {
      environment = keys.map(key => ({ key, original: key }));
      if (editor) profileEditor = { target, workingDir: editor.workingDir, revision: editor.revision };
      if (environmentFileBacked) environment.push(...detailExampleEntries.filter(entry => !keys.some(key => key.toLocaleLowerCase() === entry.key.toLocaleLowerCase())).map(entry => ({ key: entry.key, example: true, placeholder: entry.placeholder })));
      environmentFileStale = false;
      environmentReady = true;
    }
  } catch (reason) {
    if (current()) {
      if (!fileTarget && typeof reason === "object" && reason !== null && "code" in reason && reason.code === "vault_locked") {
        vaultUnlocked = false;
      }
      environmentError.textContent = loadError;
      environmentError.hidden = false;
    }
  }
  finally {
    if (current()) {
      environmentBusy = false;
      renderEnvironment();
      if (focus instanceof HTMLElement && focus.matches("#environment-profile, #environment-unlock, #environment-file-reload")
        && document.activeElement === document.body) (focus.hidden ? environmentProfile : focus).focus();
    }
  }
}
document.querySelector<HTMLButtonElement>("#environment-add")!.onclick = () => { if (!environmentBusy && !environmentFileStale) { environment.push({ key: "", value: "" }); renderEnvironment(); document.querySelector<HTMLInputElement>(`[aria-label="Variable name ${environment.length}"]`)?.focus(); } };
document.querySelector<HTMLButtonElement>("#environment-unlock")!.onclick = async () => {
  if (!environmentDirty()) { await loadEnvironment(); return; }
  const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
  if (!projectId || !instanceId || environmentBusy) return;
  const current = () => currentEnvironment(projectId, instanceId, generation);
  if (!await unlock(undefined, current, true) || !current()) return;
  vaultUnlocked = environmentReady = true;
  environmentError.hidden = true;
  renderEnvironment();
  environmentProfile.focus();
};
environmentProfile.onchange = () => {
  const value = environmentProfile.value;
  environmentProfile.value = `profile:${encodeURIComponent(environmentTarget.name)}`;
  const target: EnvironmentTarget = { kind: "profile", name: decodeURIComponent(value.slice("profile:".length)) };
  guardDraft(() => {
    environmentTarget = target;
    environmentFileBacked = false;
    environmentHasFile = false;
    environmentFileStale = false;
    environmentReady = false; environment = []; environmentError.hidden = true;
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
    const restoreFocus = document.activeElement === launchProfileControl;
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
        if (restoreFocus && document.activeElement === document.body) launchProfileControl.focus();
      }
    }
  })());
};
const deleteProfileTrigger = document.querySelector<HTMLButtonElement>("#environment-profile-delete")!;
const deleteProfileDialog = document.querySelector<HTMLDialogElement>("#delete-profile-dialog")!;
const deleteProfileCancel = document.querySelector<HTMLButtonElement>("#delete-profile-cancel")!;
const deleteProfileConfirm = document.querySelector<HTMLButtonElement>("#delete-profile-confirm")!;
let pendingProfileDeletion: { projectId: string; instanceId: string; generation: number; target: EnvironmentTarget; expectedWorkingDir: string; expectedRevision: string } | undefined;

function dismissProfileDeletion() {
  pendingProfileDeletion = undefined;
  deleteProfileDialog.close();
  deleteProfileCancel.disabled = deleteProfileConfirm.disabled = false;
}
deleteProfileTrigger.onclick = () => {
  const projectId = selectedProject, instanceId = selectedInstance, editor = profileEditor;
  if (!projectId || !instanceId || editor?.target !== environmentTarget || deleteProfileTrigger.hidden || deleteProfileTrigger.disabled || !canShowDialog()) return;
  pendingProfileDeletion = {
    projectId, instanceId, generation: environmentGeneration, target: environmentTarget,
    expectedWorkingDir: editor.workingDir, expectedRevision: editor.revision,
  };
  document.querySelector("#delete-profile-description")!.textContent =
    `“${environmentTarget.name}” and its saved variables will be permanently deleted.`;
  document.querySelector<HTMLElement>("#delete-profile-draft")!.hidden = !environmentDirty();
  deleteProfileDialog.showModal();
  deleteProfileCancel.focus();
};
deleteProfileCancel.onclick = () => {
  if (environmentBusy) return;
  dismissProfileDeletion();
  deleteProfileTrigger.focus();
};
deleteProfileDialog.oncancel = event => {
  event.preventDefault();
  deleteProfileCancel.click();
};
deleteProfileConfirm.onclick = async () => {
  const pending = pendingProfileDeletion;
  if (!pending || !deleteProfileDialog.open || environmentBusy || closeRequest) return;
  const { projectId, instanceId, generation, target, expectedWorkingDir, expectedRevision } = pending;
  const current = () => pendingProfileDeletion === pending && target === environmentTarget && currentEnvironment(projectId, instanceId, generation);
  if (!current() || deleteProfileTrigger.hidden || deleteProfileTrigger.disabled) {
    dismissProfileDeletion();
    return;
  }
  environmentBusy = true;
  deleteProfileCancel.disabled = deleteProfileConfirm.disabled = true;
  renderEnvironment();
  try {
    await invoke("environment_profile_delete", { projectId, instanceId, name: target.name, expectedWorkingDir, expectedRevision });
  } catch (reason) {
    if (!current()) return;
    const code = typeof reason === "object" && reason !== null && "code" in reason ? reason.code : undefined;
    switch (code) {
      case "environment_profile_in_use":
        environmentError.textContent = "Change the launch profile on any instance using this profile, then try again.";
        break;
      case "vault_locked":
        profileEditor = undefined;
        vaultUnlocked = false;
        environmentReady = false;
        for (const row of environment) row.revealed = undefined;
        environmentError.textContent = "Unlock the vault before deleting this profile.";
        break;
      case "environment_profile_not_found":
        profileEditor = undefined;
        environmentError.textContent = "This profile no longer exists. Reopen the Environment tab to refresh the profile list.";
        break;
      case "environment_profile_stale":
        profileEditor = undefined;
        environmentError.textContent = "The profile or working folder changed. Reopen the Environment tab to reload before deleting.";
        break;
      default:
        environmentError.textContent = "Could not delete this profile. Check that StackPad can write to its data folder, then try again.";
    }
    environmentError.hidden = false;
    environmentBusy = false;
    dismissProfileDeletion();
    renderEnvironment();
    (deleteProfileTrigger.hidden || deleteProfileTrigger.disabled ? environmentProfile : deleteProfileTrigger).focus();
    return;
  }
  if (!current()) return;
  dismissProfileDeletion();
  environmentTarget = defaultEnvironmentTarget();
  environmentProfiles = environmentProfiles.filter(name => name !== target.name);
  environment = [];
  environmentReady = false;
  environmentBusy = false;
  renderEnvironment();
  environmentProfile.focus();
  void loadEnvironment(false);
};
const profileDialog = document.querySelector<HTMLDialogElement>("#environment-profile-dialog")!;
const profileTrigger = document.querySelector<HTMLButtonElement>("#environment-profile-create")!;
const profileForm = document.querySelector<HTMLFormElement>("#environment-profile-form")!;
const profileNameInput = document.querySelector<HTMLInputElement>("#environment-profile-name")!;
const profileMode = document.querySelector<HTMLSelectElement>("#environment-profile-mode")!;
const profileNotice = document.querySelector<HTMLElement>("#environment-profile-notice")!;
const profileError = document.querySelector<HTMLElement>("#environment-profile-error")!;
const profileSubmit = document.querySelector<HTMLButtonElement>("#environment-profile-submit")!;
const profileReview = document.querySelector<HTMLFormElement>("#environment-profile-review")!;
const profileReviewTitle = document.querySelector<HTMLElement>("#environment-profile-review-title")!;
const profileReviewDescription = document.querySelector<HTMLElement>("#environment-profile-review-description")!;
const profileReviewError = document.querySelector<HTMLElement>("#environment-profile-review-error")!;
const profileTracking = document.querySelector<HTMLElement>("#environment-profile-tracking")!;
const profileReviewRows = document.querySelector<HTMLElement>("#environment-profile-review-rows")!;
const profileConsent = document.querySelector<HTMLInputElement>("#environment-profile-consent")!;
const profileReviewSubmit = document.querySelector<HTMLButtonElement>("#environment-profile-review-submit")!;
const profileSetupNotices = {
  manual: ["Start with an empty profile", "Add and save variables in the Environment editor."],
  example: ["Review the suggested variable names", "Example values are placeholders. Enter your own values before saving."],
  import: ["Review before copying to the encrypted profile", "The original .env stays unchanged. Nothing is imported without confirmation."]
};
function currentProfileDraft(context: ProfileDraft) {
  return profileDraftContext === context && currentEnvironment(context.projectId, context.instanceId, context.generation);
}
function clearProfileReview() {
  for (const input of profileReviewRows.querySelectorAll<HTMLInputElement>('input[type="password"]')) input.value = "";
  profileReviewRows.replaceChildren();
  profileConsent.checked = false;
  if (profileDraftContext) profileDraftContext.preview = undefined;
}
function dismissProfileSetup() {
  if (profileCreating) disableProfileForm(profileReview.hidden ? profileForm : profileReview, false);
  clearProfileReview();
  profileDraftContext = undefined;
  profileCreating = false;
  profileNameInput.value = "";
  profileDialog.close();
}
function showProfileStep(review: boolean) {
  profileDialog.setAttribute("aria-labelledby", review ? profileReviewTitle.id : "environment-profile-title");
  profileDialog.setAttribute("aria-describedby", review ? profileReviewDescription.id : "environment-profile-description");
  profileForm.hidden = review;
  profileReview.hidden = !review;
  if (review) {
    profileNotice.querySelector("strong")!.textContent = "";
    profileNotice.querySelector("p")!.textContent = "";
  } else updateProfileMode();
}
function updateProfileMode() {
  const mode = profileMode.value as EnvironmentSetupMode;
  const [title, description] = profileSetupNotices[mode] ?? ["Choose a source", "Select a source before continuing."];
  profileNotice.querySelector("strong")!.textContent = title;
  profileNotice.querySelector("p")!.textContent = description;
  profileNotice.dataset.tone = mode === "import" ? "warning" : "";
  profileSubmit.textContent = mode === "manual" ? "Create profile" : "Review variables";
  profileSubmit.disabled = !mode;
  profileError.hidden = true;
}
async function openProfileSetup() {
  if (environmentBusy || profileDraftContext || !selectedProject || !selectedInstance) return;
  const context: ProfileDraft = { projectId: selectedProject, instanceId: selectedInstance, generation: environmentGeneration, examples: [] };
  profileDraftContext = context;
  const { projectId, instanceId } = context;
  try {
    const [state, files] = await Promise.all([
      invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state"),
      invoke<EnvironmentExample>("instance_environment_example", { projectId, instanceId }).catch(() => undefined)
    ]);
    const current = () => currentProfileDraft(context) && !environmentBusy && !environmentDirty() && !settingsDirty();
    if (!current() || !canShowDialog()) return;
    if (!state.unlocked && !await unlock(state.configured, current, true)) return;
    if (!current() || !canShowDialog()) return;
    vaultUnlocked = true;
    context.examples = files?.entries ?? [];
    profileMode.replaceChildren(...environmentSetupOptions(!!files?.hasEnv, !!files?.exists));
    profileMode.value = "manual";
    profileNameInput.disabled = profileMode.disabled = profileSubmit.disabled = false;
    showProfileStep(false);
    if (!files) {
      profileError.textContent = "Could not check environment files. You can create an empty profile.";
      profileError.hidden = false;
    }
    profileDialog.showModal();
    profileNameInput.focus();
  } catch {
    if (currentProfileDraft(context)) {
      environmentError.textContent = "Could not check vault state.";
      environmentError.hidden = false;
    }
  } finally {
    if (profileDraftContext === context && !profileDialog.open) profileDraftContext = undefined;
  }
}
profileTrigger.onclick = () => guardDraft(() => void openProfileSetup());
function cancelProfileSetup() {
  if (profileCreating) return;
  dismissProfileSetup();
  renderEnvironmentProfiles();
  profileTrigger.focus();
}
document.querySelector<HTMLButtonElement>("#environment-profile-cancel")!.onclick = cancelProfileSetup;
document.querySelector<HTMLButtonElement>("#environment-profile-review-cancel")!.onclick = cancelProfileSetup;
profileDialog.oncancel = event => { event.preventDefault(); cancelProfileSetup(); };
profileMode.onchange = updateProfileMode;
function updateProfileReviewSubmit() {
  profileReviewSubmit.disabled = !!profileDraftContext?.preview
    && (!profileConsent.checked || !profileReviewRows.querySelector("input:checked"));
}
profileReview.onchange = updateProfileReviewSubmit;
function showProfileReview(context: ProfileDraft) {
  const preview = context.preview;
  const importing = !!preview;
  profileReviewError.hidden = true;
  profileTracking.hidden = preview?.gitTracking !== "tracked";
  profileConsent.checked = false;
  profileConsent.closest("label")!.hidden = !importing;
  profileReviewDescription.textContent = importing
    ? "Choose which values to copy. The original .env stays unchanged."
    : "Example values are placeholders. Only values you enter will be saved.";
  for (const entry of preview?.keys.map(key => ({ key, placeholder: "" })) ?? context.examples) {
    const input = document.createElement("input");
    if (importing) {
      input.type = "checkbox";
      input.value = entry.key;
      input.checked = true;
      const label = document.createElement("label");
      label.className = "profile-check";
      label.append(input, text("code", entry.key));
      const mask = text("code", "••••••••");
      mask.setAttribute("aria-hidden", "true");
      const row = document.createElement("div");
      row.className = "profile-review-row";
      row.append(label, mask);
      profileReviewRows.append(row);
    } else {
      input.type = "password";
      input.autocomplete = "new-password";
      input.placeholder = entry.placeholder;
      input.dataset.key = entry.key;
      input.oninput = () => { input.dataset.edited = ""; };
      const label = document.createElement("label");
      label.className = "profile-review-row";
      label.append(text("code", entry.key), input);
      profileReviewRows.append(label);
    }
  }
  if (!profileReviewRows.childElementCount) {
    profileReviewRows.append(text("p", importing ? "No variables found in .env." : "No variable names found in .env.example."));
  }
  updateProfileReviewSubmit();
  showProfileStep(true);
  profileReviewTitle.focus();
}
function backToProfileSetup() {
  clearProfileReview();
  showProfileStep(false);
  profileSubmit.focus();
}
document.querySelector<HTMLButtonElement>("#environment-profile-back")!.onclick = backToProfileSetup;
profileForm.onsubmit = async event => {
  event.preventDefault();
  const context = profileDraftContext;
  if (!context || !currentProfileDraft(context) || !profileMode.value || profileSubmit.disabled || profileCreating) return;
  const name = profileNameInput.value.trim();
  if (!name) {
    profileError.textContent = "Enter a profile name.";
    profileError.hidden = false;
    profileNameInput.focus();
    return;
  }
  profileError.hidden = true;
  if (profileMode.value === "manual") {
    await createProfile(context, name);
    return;
  }
  if (profileMode.value === "example") {
    showProfileReview(context);
    return;
  }
  profileNameInput.disabled = profileMode.disabled = profileSubmit.disabled = true;
  const { projectId, instanceId } = context;
  try {
    const preview = await invoke<ProfileImportPreview>("environment_profile_import_preview", { projectId, instanceId });
    if (!currentProfileDraft(context)) return;
    if (preview.exists) {
      context.preview = preview;
      showProfileReview(context);
    } else {
      profileMode.querySelector('option[value="import"]')?.remove();
      const chooseSource = new Option("Choose a source", "");
      chooseSource.disabled = true;
      profileMode.prepend(chooseSource);
      profileMode.value = "";
      updateProfileMode();
      profileError.textContent = "The .env file is no longer available.";
      profileError.hidden = false;
    }
  } catch {
    if (currentProfileDraft(context)) {
      profileError.textContent = "Could not read an .env preview. Try again.";
      profileError.hidden = false;
    }
  } finally {
    if (currentProfileDraft(context)) {
      profileNameInput.disabled = profileMode.disabled = false;
      profileSubmit.disabled = !profileMode.value;
      if (!profileForm.hidden) (profileMode.value ? profileSubmit : profileMode).focus();
    }
  }
};
type ProfileContents = { entries: EnvironmentFileChange[]; import?: { keys: string[]; expectedRevision: string; consent: true } };
profileReview.onsubmit = event => {
  event.preventDefault();
  const context = profileDraftContext;
  if (!context || !currentProfileDraft(context) || profileReview.hidden || profileCreating) return;
  const entries: EnvironmentFileChange[] = [];
  const contents: ProfileContents = { entries };
  if (context.preview) {
    const keys = Array.from(profileReviewRows.querySelectorAll<HTMLInputElement>("input:checked"), input => input.value);
    if (!profileConsent.checked || !keys.length) return;
    contents.import = { keys, expectedRevision: context.preview.revision, consent: true };
  } else {
    for (const input of profileReviewRows.querySelectorAll<HTMLInputElement>("input[data-edited]")) {
      if (input.value.trim()) entries.push({ type: "set", key: input.dataset.key!, value: input.value });
    }
  }
  void createProfile(context, profileNameInput.value.trim(), contents);
};
function disableProfileForm(form: HTMLFormElement, disabled: boolean) {
  for (const control of form.querySelectorAll<HTMLInputElement | HTMLButtonElement | HTMLSelectElement>("input, button, select")) {
    control.disabled = disabled;
  }
}
async function createProfile(context: ProfileDraft, name: string, contents?: ProfileContents) {
  const { projectId, instanceId } = context;
  const form = contents ? profileReview : profileForm;
  const error = contents ? profileReviewError : profileError;
  error.hidden = true;
  profileCreating = true;
  disableProfileForm(form, true);
  try {
    if (contents) await invoke("environment_profile_create_with_entries", { projectId, instanceId, name, ...contents });
    else await invoke("environment_profile_create", { projectId, instanceId, name });
    if (!currentProfileDraft(context)) return;
    dismissProfileSetup();
    environmentTarget = { kind: "profile", name };
    environmentProfiles.push(name);
    environmentReady = false;
    environment = [];
    renderEnvironmentProfiles();
    environmentProfile.focus();
    void loadEnvironment(false);
  } catch (reason) {
    if (!currentProfileDraft(context)) return;
    if (contents?.import && typeof reason === "object" && reason !== null && "code" in reason && reason.code === "environment_file_stale") {
      backToProfileSetup();
      profileError.textContent = "The .env file changed. Review the current variables and confirm again.";
      profileError.hidden = false;
    } else {
      error.textContent = "Could not create profile. Check the name and vault state.";
      error.hidden = false;
    }
  } finally {
    if (currentProfileDraft(context)) {
      profileCreating = false;
      disableProfileForm(form, false);
      if (form === profileReview) updateProfileReviewSubmit();
      (profileReview.hidden ? profileSubmit : profileReviewSubmit).focus();
    }
  }
}
document.querySelector<HTMLButtonElement>("#environment-lock")!.onclick = () => {
  const target = environmentTarget;
  guardDraft(() => void (async () => {
    if (environmentBusy || vaultBusy) return;
    clearEnvironment(); environmentTarget = target; environmentBusy = true; renderEnvironment();
    let failed = false;
    try { await invoke("vault_lock"); vaultUnlocked = false; } catch { failed = true; }
    finally { environmentBusy = false; renderEnvironment(); }
    await loadEnvironment(false);
    if (failed) {
      environmentError.textContent = "Could not lock vault. Check vault state and try again."; environmentError.hidden = false;
    }
    if (!environmentPanel.hidden && document.activeElement === document.body) {
      const unlockButton = document.querySelector<HTMLButtonElement>("#environment-unlock")!;
      (unlockButton.hidden ? environmentProfile : unlockButton).focus();
    }
  })());
};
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
function showEnvironmentFileSave(path: string, tracking: EnvironmentExample["gitTracking"], warning = "This file is plaintext and outside vault protection.") {
  document.querySelector<HTMLElement>("#environment-file-destination")!.textContent = path;
  document.querySelector<HTMLElement>("#environment-file-tracking")!.textContent = tracking === "tracked"
    ? "Git tracks this destination"
    : tracking === "untracked" ? "Git does not track this destination" : "Git tracking could not be verified";
  document.querySelector<HTMLElement>("#environment-file-warning")!.textContent = warning;
  environmentFileSaveDialog.showModal();
  environmentFileCancel.focus();
}
async function requestEnvironmentMigration(source: "encrypted_default") {
  const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
  if (!projectId || !instanceId || !environmentFilePreview || environmentBusy) return;
  const revision = environmentFilePreview.revision;
  const current = () => currentEnvironment(projectId, instanceId, generation) && environmentFilePreview?.revision === revision;
  try {
    const state = await invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state");
    if (!current() || !canShowDialog()) return;
    if (!state.unlocked && !await unlock(state.configured, current, true)) return;
    if (!current() || !canShowDialog()) return;
    const keys = await invoke<string[]>("environment_profile_keys", { projectId, instanceId, name: "Default" });
    if (!current() || !canShowDialog() || !environmentFilePreview) return;
    if (!keys.length) { await loadEnvironment(false); return; }
    pendingEnvironmentFileSave = { kind: "migration", projectId, instanceId, generation, revision, source };
    document.querySelector<HTMLElement>("#environment-file-save-title")!.textContent = "Migrate encrypted values to plaintext .env?";
    showEnvironmentFileSave(environmentFilePreview.path, environmentGitTracking,
      "Existing .env values win; source values are removed only after a successful copy. Values become plaintext outside vault protection.");
  } catch {
    if (current()) {
      environmentError.textContent = "Could not prepare migration. Encrypted values remain unchanged.";
      environmentError.hidden = false;
    }
  }
}
document.querySelector<HTMLButtonElement>("#migrate-default")!.onclick = () => void requestEnvironmentMigration("encrypted_default");
document.querySelector<HTMLButtonElement>("#migrate-legacy")!.onclick = () => guardDraft(() => void openLegacyRecovery());
const legacyRecoveryDialog = document.querySelector<HTMLDialogElement>("#legacy-recovery-dialog")!;
const legacyRecoveryName = document.querySelector<HTMLInputElement>("#legacy-recovery-name")!;
async function openLegacyRecovery() {
  const projectId = selectedProject, instanceId = selectedInstance, generation = environmentGeneration;
  if (!projectId || !instanceId || environmentBusy) return;
  const current = () => currentEnvironment(projectId, instanceId, generation);
  try {
    const state = await invoke<{ configured: boolean; unlocked: boolean }>("vault_get_state");
    if (!current() || !canShowDialog()) return;
    if (!state.unlocked && !await unlock(state.configured, current, true)) return;
    if (!current() || !canShowDialog()) return;
    const sources = await invoke<{ legacyOverrides: boolean }>("environment_migration_sources", { projectId, instanceId });
    if (!current() || !canShowDialog() || !sources.legacyOverrides) return;
    legacyRecoveryContext = { projectId, instanceId, generation };
    legacyRecoveryName.value = "";
    document.querySelector<HTMLElement>("#legacy-recovery-error")!.hidden = true;
    legacyRecoveryDialog.showModal();
    legacyRecoveryName.focus();
  } catch {
    if (current()) {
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
  } catch (reason) {
    if (pending.generation === environmentGeneration) {
      const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
      environmentFileStale = code === "environment_file_stale" && !fileWritten;
      environmentError.textContent = fileWritten ? "The .env was saved, but could not be reloaded. Reload before editing again." : "Could not save .env. Your edits are still here.";
      environmentError.hidden = environmentFileStale;
      const guardError = document.querySelector<HTMLElement>("#guard-error")!;
      guardError.textContent = environmentFileStale ? staleEnvironmentDraftMessage : environmentError.textContent;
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
    if (guardDialog.open && environmentFileStale) {
      guardSave.disabled = true;
      document.querySelector<HTMLButtonElement>("#guard-keep")!.focus();
    }
    next?.();
  }
};
document.querySelector<HTMLButtonElement>("#environment-save")!.onclick = async () => {
  if (environmentBusy || environmentFileStale || !selectedProject || !selectedInstance) return;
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
    showEnvironmentFileSave(environmentFilePreview.path, environmentGitTracking);
    return;
  }
  if (!environmentReady) return;
  const target = environmentTarget;
  const current = () => target === environmentTarget && currentEnvironment(projectId, instanceId, generation);
  const changes = environment.flatMap(row => row.removed && row.original !== undefined ? [{ type: "remove", key: row.original }] : row.value !== undefined ? [{ type: "set", key: row.key, value: row.value }] : []);
  environmentBusy = true; renderEnvironment(); const dialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  for (const button of dialog.querySelectorAll("button")) button.disabled = true;
  let next: (() => void) | undefined;
  try {
    await invoke("environment_profile_save", { projectId, instanceId, name: target.name, changes });
    if (!current()) return;
    profileEditor = undefined;
    environment = environment.filter(row => !row.removed && (row.original !== undefined || row.value !== undefined))
      .map(row => ({ key: row.key, original: row.key }));
    environmentError.hidden = true;
    renderEnvironment();
    try {
      const editor = await readProfileEditor(projectId, instanceId, target.name);
      if (!current()) return;
      environment = editor.keys.map(key => ({ key, original: key }));
      profileEditor = { target, workingDir: editor.workingDir, revision: editor.revision };
    } catch (reason) {
      if (!current()) return;
      if (typeof reason === "object" && reason !== null && "code" in reason && reason.code === "vault_locked") vaultUnlocked = false;
      environmentReady = false;
      environmentError.textContent = "Profile saved, but could not be reloaded. Reopen the Environment tab to reload it.";
      environmentError.hidden = false;
    }
    if (guardedAction) { next = guardedAction; guardedAction = undefined; dialog.close(); }
    if (closeRequest) { clearEnvironment(); void proceedClose(); }
  } catch {
    if (current()) { environmentError.textContent = "Could not save environment. Your edits are still here."; environmentError.hidden = false; const error = document.querySelector<HTMLElement>("#guard-error")!; error.textContent = environmentError.textContent; error.hidden = !dialog.open; }
  } finally {
    if (current()) { environmentBusy = false; renderEnvironment(); }
    for (const button of dialog.querySelectorAll("button")) button.disabled = false;
    next?.();
  }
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
  if (profileCreating || profileDialog.open || deleteProfileDialog.open) return;
  if (settingsSaving || environmentBusy) return;
  if (!settingsDirty() && !environmentDirty()) { next(); return; }
  if (guardedAction) return;
  guardedAction = next;
  const dialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  guardSave.disabled = environmentFileStale && environmentDirty();
  const error = document.querySelector<HTMLElement>("#guard-error")!;
  error.textContent = guardSave.disabled ? staleEnvironmentDraftMessage : "";
  error.hidden = !guardSave.disabled;
  dialog.showModal(); document.querySelector<HTMLButtonElement>("#guard-keep")!.focus();
}
document.querySelector<HTMLButtonElement>("#add-arg")!.onclick = () => { if (settingsSaving) return; const draft = settingsDraft(); draft.command.args.push(""); renderSettings(draft, false); Array.from(document.querySelectorAll<HTMLInputElement>("#command-rows input")).at(-1)?.focus(); };
document.querySelector<HTMLButtonElement>("#add-flag")!.onclick = () => { if (settingsSaving) return; const draft = settingsDraft(); draft.flags.push(""); renderSettings(draft, false); Array.from(document.querySelectorAll<HTMLInputElement>("#flag-rows input")).at(-1)?.focus(); };
let detailBulkBusy = false;
type LogLine = { stream: string; timestamp: string; errorLooking: boolean; text: string };
let selectedInstance: string | undefined, logGeneration = 0, logBusy = false, logDirty = false, logSnapshot = "";
type ShareState = { status: "off"; origin: string | null; startGuard?: string | null } | { status: "starting"; origin: string; generation: number } | { status: "live"; origin: string; generation: number; url: string } | { status: "failed"; origin: string; generation: number; reason: string };
const sharePanel = document.querySelector<HTMLElement>("#share-panel")!;
let shareState: ShareState = { status: "off", origin: null }, shareGuard: string | undefined;
let shareContext = 0, shareRequest = 0, shareAction = 0, shareBusy = false, shareStartPending = false;
let shareLocalFailure = false;
let shareCopyWrite = 0;
let shareCopyTimer: ReturnType<typeof setTimeout> | undefined;
function shareCopyKey(state: Extract<ShareState, { status: "live" }>) {
  return `${shareContext}\0${selectedProject ?? ""}\0${selectedInstance ?? ""}\0${state.generation}\0${state.url}`;
}
function shareFailureReason(error: unknown) {
  const code = error && typeof error === "object" && "code" in error ? error.code : undefined;
  return typeof code === "string" && ["share_not_running", "share_origin_unavailable"].includes(code) ? code : "";
}
function startShare(origin: string) {
  const projectId = selectedProject, instanceId = selectedInstance, context = shareContext, startGuard = shareGuard, initialState = shareState;
  if (!projectId || !instanceId || !startGuard || shareBusy) return;
  shareLocalFailure = false;
  const action = ++shareAction; ++shareRequest;
  shareBusy = true; shareStartPending = true; renderShare();
  void invoke<ShareState>("share_start", { projectId, instanceId, consent: true, startGuard }).then(result => {
    if (action !== shareAction || context !== shareContext || selectedProject !== projectId || selectedInstance !== instanceId) return;
    shareBusy = false; shareStartPending = false;
    if (shareState === initialState || shareState.status === "off" || (shareState.status === "starting" && result.status !== "off" && result.generation === shareState.generation)) shareState = result;
    renderShare();
  }).catch(error => { if (action === shareAction && context === shareContext && selectedProject === projectId && selectedInstance === instanceId) { shareBusy = false; shareStartPending = false; shareLocalFailure = true; shareState = { status: "failed", origin, generation: 0, reason: shareFailureReason(error) }; renderShare(); } });
  const probe = () => { if (!shareStartPending || action !== shareAction || context !== shareContext || selectedProject !== projectId || selectedInstance !== instanceId) return; void invoke<ShareState>("share_status", { projectId, instanceId }).then(view => {
    if (!shareStartPending || action !== shareAction || context !== shareContext || selectedProject !== projectId || selectedInstance !== instanceId || view.status !== "starting" || shareState !== initialState || (initialState.status === "failed" && view.generation <= initialState.generation)) return;
    shareState = view; shareBusy = false; renderShare();
  }).catch(() => {}); };
  if (initialState.status !== "failed") probe();
}
const safeShareUrl = (value: string) => {
  try { const url = new URL(value); return url.protocol === "https:" && !!url.hostname && !url.username && !url.password && url.pathname === "/" && !url.search && !url.hash ? value : undefined; }
  catch { return undefined; }
};
function renderShare() {
  ++shareCopyWrite;
  if (shareCopyTimer) clearTimeout(shareCopyTimer);
  shareCopyTimer = undefined;
  const state = shareState;
  sharePanel.replaceChildren();
  const card = document.createElement("div"); card.className = "share-card";
  const badge = text("span", state.status === "off" ? "Not sharing" : state.status === "starting" ? "Starting" : state.status === "live" ? "Live" : "Could not start", `share-status${state.status === "starting" ? " share-status-starting" : ""}`); badge.setAttribute("role", "status");
  card.append(badge);
  card.append(text("h3", "Share this build"));
  card.append(text("p", "Anyone with the link can access this build while sharing is on. Only share it with people you trust.", "share-notice"));
  if (state.status === "off") {
    if (state.origin) {
      card.append(text("p", "Local origin", "share-label"));
      card.append(text("p", state.origin, "share-origin"));
      const row = document.createElement("div"); row.className = "share-action-row";
      const origin = document.createElement("input"); origin.readOnly = true; origin.value = state.origin; origin.setAttribute("aria-label", "Detected local origin");
      const start = document.createElement("button"); start.type = "button"; start.className = "button button-primary share-start"; start.textContent = "Share build"; start.disabled = shareBusy || shareStartPending || !shareGuard;
      start.onclick = () => startShare(state.origin!);
      row.append(origin, start); card.append(row);
    } else card.append(text("p", "No eligible local web origin detected. Start a supported web build to enable sharing.", "share-unavailable"));
  } else if (state.status === "starting") {
    card.append(text("p", state.origin, "share-origin"));
    const cancel = document.createElement("button"); cancel.type = "button"; cancel.className = "button button-secondary share-action"; cancel.textContent = "Cancel"; cancel.disabled = shareBusy;
    cancel.onclick = () => {
      const projectId = selectedProject, instanceId = selectedInstance, context = shareContext, generation = state.generation;
      if (!projectId || !instanceId || shareBusy || shareState !== state) return; shareLocalFailure = false; const action = ++shareAction; ++shareRequest; shareBusy = true; shareStartPending = false; renderShare();
      void invoke<ShareState>("share_stop", { projectId, instanceId, expectedGeneration: generation }).then(result => {
        if (action === shareAction && context === shareContext && selectedProject === projectId && selectedInstance === instanceId) { shareBusy = false; shareState = result; renderShare(); }
      }).catch(() => { if (action === shareAction && context === shareContext && selectedProject === projectId && selectedInstance === instanceId) { shareBusy = false; shareState = { status: "failed", origin: state.origin, generation, reason: "" }; renderShare(); } });
    };
    card.append(cancel);
  } else if (state.status === "live") {
    const url = safeShareUrl(state.url);
    if (url) {
      const copyKey = shareCopyKey(state);
      const row = document.createElement("div"); row.className = "share-action-row share-live-row";
      const field = document.createElement("input"); field.readOnly = true; field.value = url; field.setAttribute("aria-label", "Public share link");
      const stop = document.createElement("button"); stop.type = "button"; stop.className = "button button-secondary share-stop"; stop.textContent = "Stop sharing"; stop.disabled = shareBusy;
      const copy = document.createElement("button"); copy.type = "button"; copy.className = "button button-primary share-copy"; copy.disabled = shareBusy;
      const setCopyLabel = (copied: boolean) => {
        copy.replaceChildren();
        if (copied) {
          const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg"); icon.setAttribute("viewBox", "0 0 16 16"); icon.setAttribute("width", "16"); icon.setAttribute("height", "16"); icon.setAttribute("aria-hidden", "true");
          const path = document.createElementNS("http://www.w3.org/2000/svg", "path"); path.setAttribute("d", "m3 8 3 3 7-7"); path.setAttribute("fill", "none"); path.setAttribute("stroke", "currentColor"); path.setAttribute("stroke-width", "2"); path.setAttribute("stroke-linecap", "round"); path.setAttribute("stroke-linejoin", "round"); icon.append(path);
          copy.append(icon, document.createTextNode("Copied")); copy.setAttribute("aria-label", "Copied");
        } else { copy.textContent = "Copy link"; copy.removeAttribute("aria-label"); }
      };
      setCopyLabel(false);
      copy.onclick = async () => {
        if (shareState.status !== "live" || shareCopyKey(shareState) !== copyKey || !safeShareUrl(shareState.url)) return;
        const write = ++shareCopyWrite;
        if (shareCopyTimer) clearTimeout(shareCopyTimer);
        shareCopyTimer = undefined;
        setCopyLabel(false); copyError.hidden = true; copyStatus.textContent = "";
        const action = shareAction, context = shareContext;
        const current = () => write === shareCopyWrite && action === shareAction && context === shareContext && !shareBusy && copy.isConnected && shareState.status === "live" && shareCopyKey(shareState) === copyKey;
        try {
          await navigator.clipboard.writeText(url);
          if (!current()) return;
          setCopyLabel(true); copyStatus.textContent = "Link copied.";
          shareCopyTimer = setTimeout(() => {
            if (!current()) return;
            setCopyLabel(false); copyStatus.textContent = ""; shareCopyTimer = undefined;
          }, 2000);
        } catch {
          if (!current()) return;
          copyError.hidden = false;
        }
      };
      stop.onclick = () => {
      const projectId = selectedProject, instanceId = selectedInstance, context = shareContext;
        if (!projectId || !instanceId || shareBusy || shareState !== state) return; shareLocalFailure = false; ++shareAction; ++shareRequest; shareBusy = true; renderShare();
        void invoke<ShareState>("share_stop", { projectId, instanceId, expectedGeneration: state.generation }).then(result => {
          if (context === shareContext && selectedProject === projectId && selectedInstance === instanceId) { shareBusy = false; shareState = result; renderShare(); }
        }).catch(() => { if (context === shareContext) { shareBusy = false; shareState = { status: "failed", origin: state.origin, generation: state.generation, reason: "" }; renderShare(); } });
      };
      row.append(field, stop, copy); card.append(row);
      const copyError = text("p", "Could not copy the link. Try again.", "share-error"); copyError.id = "share-copy-error"; copyError.hidden = true; copyError.setAttribute("role", "alert"); card.append(copyError);
      const copyStatus = text("span", "", "visually-hidden"); copyStatus.setAttribute("role", "status"); copyStatus.setAttribute("aria-live", "polite"); card.append(copyStatus);
    } else card.append(text("p", "The share link is unavailable.", "share-error"));
  } else {
    const failure = state.reason === "share_provider_rate_limited"
      ? "The sharing provider is limiting requests. Wait a few minutes before trying again. Your build is still running."
      : state.reason === "share_invalid_endpoint" ? "Couldn’t verify the public link. Try again to request a new link."
      : state.reason === "share_unavailable" ? "Sharing is unavailable right now. Try again later."
      : state.reason === "share_not_running" ? "Start the instance before sharing."
      : state.reason === "share_origin_unavailable" ? "A supported web build must expose a local HTTP URL before sharing."
      : "Sharing couldn’t start. Your build is still running.";
    card.append(text("p", failure, "share-error"));
    const retry = document.createElement("button"); retry.type = "button"; retry.className = "button button-primary share-start"; retry.textContent = "Try again"; retry.disabled = !state.origin || shareBusy || shareStartPending;
    retry.onclick = async () => {
      const projectId = selectedProject, instanceId = selectedInstance, context = shareContext, action = shareAction;
      if (!projectId || !instanceId || !state.origin || shareBusy) return;
      shareLocalFailure = false;
      if (shareGuard) { startShare(state.origin); return; }
      try {
        const view = await invoke<ShareState & { startGuard?: string }>("share_status", { projectId, instanceId });
        if (action !== shareAction || context !== shareContext || selectedProject !== projectId || selectedInstance !== instanceId || shareState !== state || shareBusy) return;
        shareGuard = view.startGuard ?? undefined;
        if (shareGuard) { shareLocalFailure = false; startShare(state.origin); }
        else shareLocalFailure = true;
      } catch { /* keep the sanitized failure state */ }
    };
    card.append(retry);
  }
  sharePanel.append(card);
}
async function refreshShare() {
  const projectId = selectedProject, instanceId = selectedInstance, context = shareContext, action = shareAction;
  if (shareBusy && !shareStartPending) return;
  if (!projectId || !instanceId) return;
  const request = ++shareRequest;
  try {
    const view = await invoke<ShareState & { startGuard?: string }>("share_status", { projectId, instanceId });
    if (request !== shareRequest || action !== shareAction || context !== shareContext || selectedProject !== projectId || selectedInstance !== instanceId || (shareBusy && !shareStartPending)) return;
    if (shareLocalFailure && shareState.status === "failed" && view.status === "off") {
      shareGuard = view.startGuard ?? undefined;
      const origin = view.origin ?? "";
      if (origin !== shareState.origin) { shareState = { ...shareState, origin }; renderShare(); }
      return;
    }
    shareLocalFailure = false;
    if ((shareStartPending && (view.status === "off" || (shareState.status === "failed" && (view.status !== "starting" || view.generation <= shareState.generation)) || (shareState.status === "starting" && view.generation < shareState.generation))) || (shareState.status === "live" && view.status === "starting" && shareState.generation === view.generation)) return;
    const unchangedLive = shareState.status === "live" && view.status === "live" && shareState.origin === view.origin && shareState.generation === view.generation && shareState.url === view.url;
    shareState = view; shareGuard = view.startGuard ?? undefined; if (shareStartPending && view.status === "starting") shareBusy = false;
    if (!unchangedLive) renderShare();
  } catch { if (request === shareRequest && action === shareAction && context === shareContext && selectedProject === projectId && selectedInstance === instanceId && !shareBusy && shareState.status !== "starting" && !shareLocalFailure) { shareState = { status: "failed", origin: "", generation: 0, reason: "" }; shareGuard = undefined; renderShare(); } }
}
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
  if (id !== selectedInstance) { ++shareContext; ++shareRequest; ++shareAction; shareBusy = false; shareStartPending = false; shareLocalFailure = false; shareState = { status: "off", origin: null }; shareGuard = undefined; sharePanel.hidden = true; ++detailExampleGeneration; detailExampleFor = undefined; renderEnvironmentExample([], false); ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs"); ++settingsGeneration; settingsPanel.hidden = true; settings = undefined; }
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
async function showDetail(id: string, opener?: string) {
  if (opener && !addPage.hidden) return;
  if (!appSettingsPage.hidden) {
    if (appSettingsBusy) return;
    projectsNav.click();
  }
  const navigating = selectedProject !== id;
  if (navigating && (settingsDirty() || environmentDirty() || environmentBusy)) { guardDraft(() => { void showDetail(id, opener); }); return; }
  selectedProject = id;
  if (navigating) {
    detailOpener = opener;
    ++detailExampleGeneration;
    ++selectionGeneration; clearEnvironment(); environmentPanel.hidden = true; setInspectorTab("logs");
    ++shareContext; ++shareRequest; ++shareAction; shareBusy = false; shareStartPending = false; shareLocalFailure = false; shareState = { status: "off", origin: null }; shareGuard = undefined; sharePanel.hidden = true;
    ++detailGeneration; ++logGeneration; ++settingsGeneration; logSnapshot = ""; logOpen.disabled = true; detail = undefined; selectedInstance = undefined; settings = undefined; settingsPanel.hidden = true; settingsError.hidden = true; logPanel.hidden = true; logOutput.replaceChildren(); clearLogError();
    document.querySelector<HTMLElement>("#inspector")!.hidden = true;
    projectsOnly.hidden = summary.hidden = true; detailPage.hidden = false; page.classList.add("is-detail");
    renderTopbar();
    document.querySelector<HTMLElement>("#detail-crumb")!.textContent = snapshot?.projects.find(row => row.id === id)?.name ?? "";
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
  ++shareContext; ++shareRequest; ++shareAction; shareBusy = false; shareStartPending = false; shareLocalFailure = false; sharePanel.hidden = true;
  ++detailGeneration; ++logGeneration; ++settingsGeneration; selectedProject = undefined; selectedInstance = undefined; detail = undefined; settings = undefined; settingsPanel.hidden = true; settingsError.hidden = true; logPanel.hidden = true; document.querySelector<HTMLElement>("#inspector")!.hidden = true;
  detailPage.hidden = true; projectsOnly.hidden = summary.hidden = false; page.classList.remove("is-detail");
  renderTopbar();
  render();
  const opener = detailOpener ? document.querySelector<HTMLButtonElement>(detailOpener) : null;
  detailOpener = undefined;
  if (opener?.getClientRects().length) opener.focus();
  else (region.querySelector<HTMLButtonElement>(`.project-open[data-project-id="${CSS.escape(projectId ?? "")}"]`)
    ?? document.querySelector<HTMLButtonElement>("#add-project"))?.focus();
}
function renderDetail(detail: Detail) {
  const tableRegion = document.querySelector<HTMLElement>("#detail-instances")!;
  const focused = document.activeElement instanceof HTMLButtonElement && tableRegion.contains(document.activeElement)
    ? { label: document.activeElement.getAttribute("aria-label"), name: document.activeElement.classList.contains("log-select") ? document.activeElement.textContent : null } : null;
  const title = document.querySelector<HTMLElement>("#detail-title")!;
  title.textContent = detail.name;
  document.querySelector<HTMLElement>("#detail-crumb")!.textContent = detail.name;
  document.querySelector<HTMLElement>("#detail-path")!.textContent = detail.path;
  const status = document.querySelector<HTMLElement>("#detail-status")!;
  status.textContent = detail.status.charAt(0).toUpperCase() + detail.status.slice(1);
  status.className = `status-pill status-${detail.status.toLowerCase()}`;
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
    ["Memory", running.some(item => item.metrics) ? `${Number((memory / 1048576).toFixed(1))} MiB` : "—"],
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
    const stateLabel = item.exitCode === null ? instanceStateLabel(item.state) : `Exit ${item.exitCode}`;
    const name = document.createElement("td");
    const identity = document.createElement("div"); identity.className = "instance-identity";
    identity.append(select, text("small", stateLabel, "instance-state"));
    name.append(identity);
    const stack = text("td", item.stack, "detail-stack");
    row.append(name, stack, Object.assign(text("td", item.command, "detail-command"), { title: item.command }),
      text("td", item.loopbackPort === null ? "—" : String(item.loopbackPort)),
      text("td", item.metrics?.cpuPercent == null ? "—" : `${item.metrics.cpuPercent.toFixed(1)}%`),
      text("td", item.metrics ? `${Number((item.metrics.workingSetBytes / 1048576).toFixed(1))} MiB` : "—"));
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
  document.querySelector<HTMLElement>("#expo-status")!.textContent = selected?.expoUrl && selected.expoQr ? "Scan in Expo Go on the same Wi-Fi." : selected?.canOpenBrowser ? "No Expo Go address detected. A browser address is available." : "No Expo Go or browser address detected yet.";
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
    const state = document.querySelector<HTMLElement>("#settings-state")!;
    state.textContent = instanceStateLabel(selected.state);
    state.className = `status-pill status-${state.textContent.toLowerCase()}`;
  }
  document.querySelector<HTMLElement>("#inspector")!.hidden = !selected;
  logPanel.hidden = !selected || document.querySelector("#logs-tab")!.getAttribute("aria-selected") !== "true";
  settingsPanel.hidden = !selected || !settings || document.querySelector("#settings-tab")!.getAttribute("aria-selected") !== "true";
  sharePanel.hidden = !selected || document.querySelector("#share-tab")!.getAttribute("aria-selected") !== "true";
}
function instanceStateLabel(state: string) {
  return state.toLowerCase() === "idle" ? "Stopped" : state.charAt(0).toUpperCase() + state.slice(1);
}
const addPage = document.querySelector<HTMLElement>("#add-project-page")!;
const addError = document.querySelector<HTMLElement>("#draft-error")!;
const setupCards = document.querySelector<HTMLElement>("#setup-cards")!;
const selectedCount = document.querySelector<HTMLElement>("#selected-count")!;
const folderSummary = document.querySelector<HTMLElement>("#folder-summary")!;
const browse = document.querySelector<HTMLButtonElement>("#browse-folder")!;
const openLocalHtml = document.querySelector<HTMLButtonElement>("#open-local-html")!;
const addTitle = document.querySelector<HTMLElement>("#add-title")!;
const addBack = document.querySelector<HTMLButtonElement>("#add-back")!;
const addCancel = document.querySelector<HTMLButtonElement>("#add-cancel")!;
const addBreadcrumb = document.querySelector<HTMLElement>("#add-breadcrumb")!;
const addProjectsBack = document.querySelector<HTMLButtonElement>("#add-projects-back")!;
const clonePanel = document.querySelector<HTMLElement>("#clone-panel")!;
const cloneRepository = document.querySelector<HTMLInputElement>("#clone-repository")!;
const cloneParent = document.querySelector<HTMLInputElement>("#clone-parent")!;
const cloneName = document.querySelector<HTMLInputElement>("#clone-name")!;
const cloneError = document.querySelector<HTMLElement>("#clone-error")!;
const clonePreviewError = document.querySelector<HTMLElement>("#clone-preview-error")!;
const cloneStart = document.querySelector<HTMLButtonElement>("#clone-start")!;
const cloneCancel = document.querySelector<HTMLButtonElement>("#clone-cancel")!;
const cloneRetry = document.querySelector<HTMLButtonElement>("#clone-retry")!;
const cloneParentBrowse = document.querySelector<HTMLButtonElement>("#clone-parent-browse")!;
const cloneProgressMessage = document.querySelector<HTMLElement>("#clone-progress-message")!;
const cloneRecoveryTitle = document.querySelector<HTMLElement>("#clone-recovery-title")!;
type ClonePlan = { repository: string; branch: string | null; destinationName: string };
let clonePlan: ClonePlan | undefined;
let cloneView: "local" | "form" | "progress" | "recovery" | "review" = "local";
let cloneOperation: string | undefined;
let conflictingCloneDestination = "";
let clonePreviewGeneration = 0, cloneSession = 0, cloneNameEdited = false;
const clonePreview = document.querySelector<HTMLElement>("#clone-preview")!;
const localMode = document.querySelector<HTMLButtonElement>("#local-mode")!;
const cloneMode = document.querySelector<HTMLButtonElement>("#clone-mode")!;
const cloneFailures: Record<string, [string, string]> = {
  git_missing: ["Git is required", "Install Git for Windows, then retry. StackPad will not install Git."],
  clone_cancelled: ["Clone cancelled", "Your URL and destination are still here."],
  clone_auth_required: ["Authentication failed", "Authentication failed. Check your Git credential helper or SSH key, then retry."],
  clone_repository_unavailable: ["Repository not found", "Check the URL and your repository access, then retry."],
  clone_network_unavailable: ["Network unavailable", "Network error. Check your connection, then retry."],
  clone_destination_conflict: ["Destination already exists", "The destination folder is not empty. Choose another folder or change the folder name."],
};
function cloneDestination() {
  if (!clonePlan || !cloneParent.value) return "";
  const parent = cloneParent.value;
  return `${parent}${/[\\/]$/.test(parent) ? "" : "\\"}${clonePlan.destinationName}`;
}
function cloneRepositoryName() {
  return clonePlan?.repository?.replace(/^.*github\.com[:/]/, "").replace(/\.git$/, "") ?? "";
}
function resetClone() {
  const operation = cloneOperation;
  cloneOperation = undefined;
  clonePreviewGeneration++; cloneSession++;
  if (operation) void invoke("github_clone_cancel", { operationId: operation }).catch(() => {});
  cloneView = "local";
  cloneRepository.value = ""; cloneParent.value = ""; cloneName.value = "";
  clonePlan = undefined;
  conflictingCloneDestination = "";
  cloneNameEdited = false;
  clonePreviewError.hidden = cloneError.hidden = true;
  renderClonePreview();
}
localMode.onclick = () => {
  if (cloneView === "local" || cloneOperation) return;
  clonePreviewGeneration++; cloneSession++;
  cloneView = "local";
  addError.hidden = true;
  renderAddView();
};
cloneMode.onclick = async () => {
  if (cloneView !== "local" || draft || addInstanceProject || picking || openingLocalHtml || saving) return;
  dropGeneration++; draftGeneration++;
  cloneView = "form";
  addError.hidden = true;
  renderAddView();
  cloneRepository.focus();
  const generation = cloneSession;
  await refreshClonePreview();
  if (cloneParent.value || generation !== cloneSession || cloneView !== "form") return;
  try {
    const settings = await invoke<{ defaultAddProjectFolder: string | null }>("app_settings_get");
    if (generation !== cloneSession || cloneView !== "form" || cloneParent.value) return;
    cloneParent.value = settings.defaultAddProjectFolder ?? "";
    renderClonePreview();
  } catch {
    // The parent can still be selected directly.
  }
};
cloneName.oninput = () => { cloneNameEdited = true; refreshClonePreview(); };
cloneParent.oninput = () => refreshClonePreview();
cloneParentBrowse.onclick = async () => {
  const generation = cloneSession;
  try {
    const folder = await invoke<string | null>("app_settings_pick_folder");
    if (folder && generation === cloneSession && cloneView === "form") {
      cloneParent.value = folder;
      await refreshClonePreview();
    }
  } catch {
    if (generation === cloneSession && cloneView === "form") {
      clonePreviewError.textContent = "Could not choose a parent folder. Try again.";
      clonePreviewError.hidden = false;
    }
  }
};
function renderClonePreview() {
  const destination = cloneDestination();
  const repository = cloneRepositoryName();
  const branch = clonePlan?.branch ?? "Default branch";
  const conflict = !!destination && destination === conflictingCloneDestination;
  document.querySelector<HTMLElement>("#clone-repo-label")!.textContent = `Repository: ${repository || "—"}`;
  document.querySelector<HTMLElement>("#clone-branch")!.textContent = `Branch: ${clonePlan ? branch : "—"}`;
  document.querySelector<HTMLElement>("#clone-destination-path")!.textContent = destination || "—";
  clonePreview.textContent = destination ? `Clone preview: ${repository} · ${branch} · ${destination}` : "";
  if (conflict) clonePreviewError.textContent = cloneFailures.clone_destination_conflict[1];
  clonePreviewError.hidden = !conflict;
  cloneStart.disabled = cloneRetry.disabled = !destination || conflict;
}
async function refreshClonePreview() {
  const generation = ++clonePreviewGeneration, repository = cloneRepository.value.trim();
  const match = repository.match(/github\.com[:/]([^/]+)\/([^/]+?)(?:\.git)?(?:\/tree\/(.+))?\/?$/i)
    ?? repository.match(/^[^@]+@[^:]+:([^/]+)\/([^/]+?)(?:\.git)?$/);
  const derivedName = match?.[2]?.replace(/\.git$/i, "") ?? "";
  if (!cloneNameEdited || !cloneName.value) { cloneName.value = derivedName; cloneNameEdited = false; }
  clonePlan = undefined;
  clonePreviewError.hidden = true;
  renderClonePreview();
  if (!repository) return;
  try {
    const preview = await invoke<ClonePlan>("github_clone_preview", { repository, destinationName: cloneName.value });
    if (generation !== clonePreviewGeneration) return;
    clonePlan = preview;
    renderClonePreview();
  } catch {
    if (generation !== clonePreviewGeneration) return;
    clonePreviewError.textContent = "Enter a valid GitHub repository URL and folder name.";
    clonePreviewError.hidden = false;
  }
}
cloneRepository.oninput = async () => { await refreshClonePreview(); };
cloneCancel.onclick = async () => {
  const operation = cloneOperation;
  if (!operation || cloneCancel.disabled) return;
  cloneCancel.disabled = true;
  try {
    const cancelled = await invoke<boolean>("github_clone_cancel", { operationId: operation });
    if (cloneOperation === operation && cancelled) cloneProgressMessage.textContent = "Cancelling clone…";
  } catch {
    if (cloneOperation === operation) cloneProgressMessage.textContent = "Could not cancel yet. Try again.";
  } finally {
    if (cloneOperation === operation && cloneProgressMessage.textContent !== "Cancelling clone…") cloneCancel.disabled = false;
  }
};
function editCloneDetails() {
  cloneView = "form";
  renderAddView();
  cloneRepository.focus();
}
document.querySelector<HTMLButtonElement>("#clone-edit")!.onclick = editCloneDetails;
for (const control of [cloneRepository, cloneName, cloneParent, cloneParentBrowse]) {
  control.onfocus = () => {
    if (cloneView === "recovery") {
      cloneView = "form";
      renderAddView();
    }
  };
}
async function startClone() {
  if (cloneOperation || (cloneView !== "form" && cloneView !== "recovery")) return;
  const operation = crypto.randomUUID();
  cloneOperation = operation;
  cloneView = "progress";
  cloneError.hidden = true;
  cloneCancel.disabled = false;
  cloneProgressMessage.textContent = "Cloning repository";
  const destination = cloneDestination();
  document.querySelector<HTMLElement>("#clone-progress-path")!.textContent = destination ? `Cloning into ${destination}` : "";
  renderAddView();
  cloneCancel.focus();
  try {
    const result = await invoke<ProjectDraft | null>("github_clone_start", { operationId: operation, repository: cloneRepository.value.trim(), destinationName: cloneName.value, parent: cloneParent.value });
    if (cloneOperation !== operation) return;
    if (!result) throw { code: "clone_cancelled" };
    pickerGeneration++; dropGeneration++; draftGeneration++;
    cloneView = "review";
    applyProjectDraft(result);
    addTitle.focus();
  } catch (error) {
    if (cloneOperation !== operation) return;
    const code = typeof error === "object" && error !== null && "code" in error ? String(error.code) : "";
    const [title, guidance] = (Object.hasOwn(cloneFailures, code) ? cloneFailures[code] : undefined)
      ?? ["Could not clone repository", "Clone failed. Check the URL and destination, then retry."];
    cloneRecoveryTitle.textContent = title;
    cloneError.textContent = code === "clone_cancelled" ? `${title}. ${guidance}` : guidance;
    cloneError.hidden = false;
    document.querySelector<HTMLElement>("#clone-recovery-warning")!.hidden = code === "clone_cancelled";
    if (code === "clone_destination_conflict") {
      conflictingCloneDestination = cloneDestination();
      renderClonePreview();
    }
    cloneView = "recovery";
    renderAddView();
    cloneRecoveryTitle.focus();
  } finally {
    if (cloneOperation === operation) cloneOperation = undefined;
  }
}
cloneStart.onclick = cloneRetry.onclick = startClone;
const customButton = document.querySelector<HTMLButtonElement>("#add-custom-instance")!;
const save = document.querySelector<HTMLButtonElement>("#save-project")!;
let draft: { folder: string; instances: DraftInstance[] } | undefined;
const customInstances = new WeakSet<DraftInstance>();
let saving = false, draftFields: Record<string, string> = {};
let picking = false, pickerGeneration = 0;
let openingLocalHtml = false;
let addOpener: HTMLElement | null = null;
let dropGeneration = 0;
let pendingDropGeneration: number | undefined;
let draftGeneration = 0, draftEdited = false;
let draftExampleGeneration = 0;
let draftEnvironmentPending = false, draftEnvironmentWriting = false;
type ManualEnvironmentRow = { id: number; key: string; value: string };
type DraftEnvironment = { generation: number; hasEnv: boolean; hasExample: boolean; gitTracking: EnvironmentExample["gitTracking"]; importConfirmed: boolean; written?: boolean; stale?: boolean; writeError?: string; preview?: EnvironmentFilePreview; lookupFailed?: boolean; entries: ExampleEntry[]; mode: EnvironmentSetupMode; values: Map<string, string>; manual: ManualEnvironmentRow[] };
const draftEnvironment = new Map<DraftInstance, DraftEnvironment>();
let nextManualEnvironmentId = 0;
let addInstanceProject: string | undefined;
const dependencySetupDialog = document.querySelector<HTMLDialogElement>("#dependency-setup-dialog")!;
const dependencySetupList = document.querySelector<HTMLOListElement>("#dependency-setup-steps")!;
const dependencySetupProgress = document.querySelector<HTMLElement>("#dependency-setup-progress")!;
const dependencySetupError = document.querySelector<HTMLElement>("#dependency-setup-error")!;
const dependencySetupBusyButton = document.querySelector<HTMLButtonElement>("#dependency-setup-busy")!;
const dependencySetupInstallButton = document.querySelector<HTMLButtonElement>("#dependency-setup-install")!;
const dependencySetupSaveButton = document.querySelector<HTMLButtonElement>("#dependency-setup-save")!;
const dependencySetupRetryButton = document.querySelector<HTMLButtonElement>("#dependency-setup-retry")!;
const dependencySetupDoneButton = document.querySelector<HTMLButtonElement>("#dependency-setup-done")!;
const dependencySetupBackButton = document.querySelector<HTMLButtonElement>("#dependency-setup-back")!;
let dependencySetupDraft: ProjectDraft | undefined;
let dependencySetupSteps: DependencySetupStep[] = [];
let dependencySetupFailed: DependencySetupStep[] = [];
const dependencySetupOutcomes = new Map<DependencySetupStep, boolean>();
const dependencySetupPills = new Map<DependencySetupStep, HTMLElement>();
let dependencySetupSaved = false, dependencySetupBusy = false;
const folderCard = document.querySelector<HTMLElement>("#folder-card")!;
const isInsideFolderCard = (position: { x: number; y: number }) => {
  const rect = folderCard.getBoundingClientRect(), scale = window.devicePixelRatio || 1;
  const x = position.x / scale, y = position.y / scale;
  return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
};
function renderAddView() {
  const cloning = cloneView === "progress", recovering = cloneView === "recovery";
  const reviewing = cloneView === "review", local = cloneView === "local";
  const instance = !!addInstanceProject;
  const projectName = detail?.name ?? "project";
  const cloneForm = cloneView === "form";
  addPage.dataset.cloneView = cloneView;
  addPage.dataset.mode = instance ? "instance" : "project";
  addTitle.textContent = reviewing ? "Review cloned project" : cloning || recovering ? "Clone repository" : instance ? "Add instance" : "Add project";
  const cloneSummary = [cloneRepositoryName(), clonePlan?.branch ?? (clonePlan ? "Default branch" : ""), reviewing ? draft?.folder : ""].filter(Boolean).join(" · ");
  document.querySelector<HTMLElement>("#add-description")!.textContent = reviewing || cloning || recovering
    ? cloneSummary
    : instance ? `Choose a runnable instance to add to ${projectName}.`
      : draft ? "Choose a folder to detect runnable instances." : "Choose a local folder or clone a GitHub repository.";
  addProjectsBack.hidden = !instance;
  addBack.textContent = instance ? projectName : "Projects";
  addBack.setAttribute("aria-label", instance ? `Back to project: ${projectName}` : "Back to Projects");
  document.querySelector<HTMLElement>("#add-crumb-parent")!.hidden = local;
  document.querySelector<HTMLElement>("#add-crumb")!.textContent = reviewing ? "Review" : local ? addTitle.textContent : "Clone";
  document.querySelector<HTMLElement>("#add-source")!.hidden = instance || !!draft;
  localMode.setAttribute("aria-pressed", String(local));
  cloneMode.setAttribute("aria-pressed", String(!local));
  folderCard.hidden = !local;
  openLocalHtml.hidden = instance;
  clonePanel.hidden = local || reviewing;
  document.querySelector<HTMLElement>("#clone-form")!.hidden = !cloneForm && !recovering;
  for (const control of [cloneRepository, cloneName, cloneParent, cloneParentBrowse]) control.tabIndex = recovering ? -1 : 0;
  document.querySelector<HTMLElement>("#clone-progress")!.hidden = cloneCancel.hidden = !cloning;
  document.querySelector<HTMLElement>("#clone-recovery")!.hidden = !recovering;
  document.querySelector<HTMLElement>("#clone-review")!.hidden = !reviewing;
  document.querySelector<HTMLElement>("#detected-setup")!.hidden = !local && !reviewing;
  document.querySelector<HTMLElement>("#setup-placeholder")!.hidden = !!draft;
  document.querySelector<HTMLElement>("#setup-instruction")!.textContent = instance
    ? "Choose a folder to detect runnable instances."
    : "Choose a folder or clone a repository to detect runnable instances.";
  document.querySelector<HTMLElement>("#setup-heading")!.hidden = !draft;
  const setupDescription = document.querySelector<HTMLElement>("#setup-description")!;
  setupDescription.hidden = reviewing;
  setupDescription.textContent = instance ? "Select the instance to add." : "Select the instances to add to this project.";
  selectedCount.hidden = reviewing;
  customButton.hidden = !draft;
  const addNote = document.querySelector<HTMLElement>("#add-note")!;
  addNote.hidden = !draft;
  addNote.textContent = reviewing ? "Review commands before running anything from the repository." : "Edit names, folders, and commands before saving.";
  addCancel.hidden = instance || cloning || recovering;
  save.textContent = instance ? "Save instance" : "Save project";
  save.hidden = cloneForm || cloning;
  cloneStart.hidden = !cloneForm;
  renderTopbar();
  updateAddControls();
}
const applyProjectDraft = (result: ProjectDraft) => {
  draftFields = {};
  draft = { folder: result.folder, instances: result.instances.map((item, index) => ({ ...item, selected: addInstanceProject ? index === 0 : item.selected, commandText: commandText(item) })) };
  draftEnvironment.clear();
  draftEdited = false;
  renderDraft();
  void loadDraftEnvironments();
};
function showAdd() {
  if (saving || openingLocalHtml) return;
  ++projectsViewGeneration;
  resetClone();
  draftEnvironmentPending = false; draftEnvironmentWriting = false;
  draft = undefined; draftEdited = false; draftFields = {}; save.disabled = true; addError.hidden = true; pickerGeneration++; dropGeneration++; draftGeneration++;
  draftEnvironment.clear();
  projectsOnly.hidden = summary.hidden = true; page.classList.add("is-adding"); addPage.hidden = false;
  renderDraft();
  (picking || addInstanceProject ? addTitle : browse).focus({ preventScroll: true });
  page.parentElement?.scrollTo(0, 0);
}
function leaveAdd() {
  if (saving || draftEnvironmentWriting || openingLocalHtml) return;
  resetClone();
  draftEnvironmentPending = false; draftEnvironmentWriting = false;
  pickerGeneration++; dropGeneration++; draftGeneration++; draftExampleGeneration++; draft = undefined; addPage.hidden = true;
  browse.disabled = false; browse.textContent = "Browse folder";
  page.classList.remove("is-adding"); projectsOnly.hidden = summary.hidden = !detailPage.hidden;
  renderTopbar();
  addInstanceProject = undefined;
  (addOpener?.isConnected ? addOpener : document.querySelector<HTMLButtonElement>("#add-project"))?.focus();
}
function commandText(instance: Pick<ProjectDraft["instances"][number], "executable" | "args">) {
  return [instance.executable, ...instance.args].map(part => /\s/.test(part) || part.includes('"') || part === ""
    ? `"${part.replaceAll('"', '"""')}"` : part).join(" ");
}
const updateAddControls = () => {
  const busy = picking || openingLocalHtml || saving || draftEnvironmentWriting;
  browse.disabled = busy;
  openLocalHtml.disabled = busy || pendingDropGeneration === dropGeneration;
  browse.textContent = picking ? "Opening…" : "Browse folder";
  openLocalHtml.textContent = openingLocalHtml ? "Opening…" : "Open local HTML";
  customButton.disabled = !draft || busy;
  save.disabled = !draft || busy || draftEnvironmentPending;
  localMode.disabled = cloneMode.disabled = busy || cloneView === "progress";
  for (const control of setupCards.querySelectorAll<HTMLInputElement | HTMLSelectElement>("input, select, button:not(.draft-environment-write)")) control.disabled = busy;
  for (const [index, instance] of (draft?.instances ?? []).entries()) {
    const state = draftEnvironment.get(instance);
    if (!state || !(state.hasEnv || state.hasExample || state.lookupFailed)) continue;
    const write = (setupCards.children[index] as HTMLElement | undefined)?.querySelector<HTMLButtonElement>(".draft-environment-write");
    if (write) write.disabled = busy || draftEnvironmentPending || !state.preview || state.stale || !!state.written;
  }
  addCancel.disabled = addBack.disabled = addProjectsBack.disabled = saving || draftEnvironmentWriting || openingLocalHtml;
};
function clearFieldError(key: string, input: HTMLInputElement) {
  delete draftFields[key];
  input.removeAttribute("aria-invalid");
  input.removeAttribute("aria-describedby");
  input.parentElement?.querySelector(".field-error")?.remove();
  if (!Object.keys(draftFields).length) addError.hidden = true;
}
function renderDraft() {
  const folderName = text("span", draft ? draft.folder.split(/[\\/]/).filter(Boolean).at(-1) || draft.folder : "Choose a project folder", "folder-name");
  folderName.hidden = !!draft;
  folderSummary.replaceChildren(folderName);
  if (draft) folderSummary.append(text("span", draft.folder, "folder-name"));
  setupCards.replaceChildren();
  for (const [index, item] of (draft?.instances ?? []).entries()) {
    const group = document.createElement("div"); group.className = "setup-instance";
    const card = document.createElement("article"); card.className = "setup-card";
    const header = document.createElement("div"); header.className = "setup-card-header";
    const selection = document.createElement("label");
    const check = document.createElement("input");
    check.type = addInstanceProject ? "radio" : "checkbox";
    check.name = addInstanceProject ? "selected-instance" : "";
    check.checked = item.selected;
    const selectionName = text("span", item.name);
    check.onchange = () => {
      if (saving || picking || draftEnvironmentWriting) return;
      draftEdited = true; dropGeneration++; draftGeneration++;
      if (addInstanceProject) draft?.instances.forEach(row => row.selected = false);
      item.selected = check.checked;
      delete draftFields.instances;
      if (!Object.keys(draftFields).length) addError.hidden = true;
      renderDraft();
      (setupCards.children[index] as HTMLElement | undefined)?.querySelector<HTMLInputElement>(".setup-card-header input")?.focus();
      void loadDraftEnvironments();
    };
    selection.append(check, selectionName);
    header.append(selection);
    if (customInstances.has(item)) {
      const remove = document.createElement("button");
      remove.type = "button"; remove.className = "text-button"; remove.textContent = "Remove";
      remove.setAttribute("aria-label", `Remove custom instance ${index + 1}`);
      remove.onclick = () => {
        if (!draft || saving || picking || draftEnvironmentWriting) return;
        draftEdited = true; dropGeneration++; draftGeneration++;
        draftEnvironment.delete(item);
        draft.instances.splice(index, 1);
        if (addInstanceProject && item.selected && draft.instances.length) draft.instances[Math.min(index, draft.instances.length - 1)].selected = true;
        draftFields = {}; addError.hidden = true;
        renderDraft();
        customButton.focus();
        void loadDraftEnvironments();
      };
      header.append(remove);
    }
    const details = document.createElement("div"); details.className = "setup-details";
    const field = (key: "name" | "folder" | "command", label: string, value: string, change: (value: string) => void) => {
      const wrapper = document.createElement("label"); wrapper.className = "draft-field";
      const input = document.createElement("input"); input.value = value; input.setAttribute("aria-label", `Instance ${index + 1} ${label.toLowerCase()}`);
      if (key !== "name") input.className = "mono-input";
      if (key === "command" && customInstances.has(item)) input.placeholder = "Command required";
      input.oninput = () => {
        if (saving || picking || draftEnvironmentWriting) return;
        const dropPending = pendingDropGeneration === dropGeneration;
        draftEdited = true; dropGeneration++; draftGeneration++;
        if (dropPending) updateAddControls();
        change(input.value);
        clearFieldError(`${index}.${key}`, input);
        if (key === "folder") {
          draftEnvironment.delete(item);
          renderDraftEnvironmentAt(item, index);
          void loadDraftEnvironments();
        }
      };
      wrapper.append(text("span", label), input);
      const message = draftFields[`${index}.${key}`];
      if (message) { const id = `draft-${index}-${key}-error`; input.setAttribute("aria-invalid", "true"); input.setAttribute("aria-describedby", id); const error = text("small", message, "field-error"); error.id = id; wrapper.append(error); }
      return wrapper;
    };
    details.append(
      field("name", "Name", item.name, value => { item.name = value; selectionName.textContent = value || `Instance ${index + 1}`; }),
      field("folder", "Working directory", item.workingDir, value => item.workingDir = value),
      field("command", "Command", item.commandText, value => item.commandText = value),
    );
    card.append(header, details);
    group.append(card);
    setupCards.append(group);
    renderDraftEnvironmentAt(item, index);
  }
  selectedCount.textContent = `${draft?.instances.filter(item => item.selected).length ?? 0} selected`;
  renderAddView();
}
function renderDraftEnvironmentAt(instance: DraftInstance, index: number) {
  const group = setupCards.children[index] as HTMLElement;
  group.querySelector?.(".draft-environment")?.remove();
  const state = draftEnvironment.get(instance);
  if (instance.selected && state && (state.hasEnv || state.hasExample || state.lookupFailed)) {
    group.append(renderDraftEnvironmentCard(instance, state));
  }
}
async function loadDraftEnvironments() {
  const generation = ++draftExampleGeneration;
  const selected = draft?.instances.filter(item => item.selected) ?? [];
  const root = draft?.folder;
  if (!root || !selected.length) { draftEnvironmentPending = false; updateAddControls(); return; }
  const pending = selected.filter(instance => !draftEnvironment.has(instance));
  draftEnvironmentPending = pending.length > 0;
  updateAddControls();
  await Promise.all(pending.map(async instance => {
    const state: DraftEnvironment = { generation, hasEnv: false, hasExample: false, gitTracking: "unknown", importConfirmed: false, entries: [], mode: "manual", values: new Map(), manual: [] };
    const workingDir = instance.workingDir;
    try {
      const [result, preview] = await Promise.all([
        invoke<EnvironmentExample>("draft_environment_example", { folder: root, workingDir }),
        invoke<EnvironmentFilePreview>("draft_environment_file_preview", { folder: root, workingDir })
      ]);
      state.hasEnv = result.hasEnv; state.hasExample = result.exists; state.gitTracking = result.gitTracking; state.entries = result.entries;
      state.preview = preview;
      if (state.mode === "manual") state.mode = result.hasEnv ? "import" : result.exists ? "example" : "manual";
    } catch {
      state.lookupFailed = true;
      state.stale = true;
      state.writeError = "Could not inspect environment files. Reload the preview.";
    }
    if (generation !== draftExampleGeneration || draft?.folder !== root || instance.workingDir !== workingDir) return;
    const index = draft.instances.indexOf(instance);
    if (index < 0) return;
    draftEnvironment.set(instance, state);
    renderDraftEnvironmentAt(instance, index);
  }));
  if (generation === draftExampleGeneration && draft) {
    draftEnvironmentPending = false;
    updateAddControls();
  }
}
function renderDraftEnvironmentCard(instance: DraftInstance, state: DraftEnvironment) {
  const section = document.createElement("section"); section.className = "draft-environment";
  section.append(text("strong", `Environment · ${instance.name}`));
  const mode = document.createElement("select");
  mode.setAttribute("aria-label", `Environment setup for ${instance.name}`);
  mode.replaceChildren(...environmentSetupOptions(state.hasEnv, state.hasExample));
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
    renderDraftEnvironmentAt(instance, draft!.instances.indexOf(instance));
    updateAddControls();
    setupCards.querySelector<HTMLSelectElement>(`select[aria-label="${CSS.escape(`Environment setup for ${instance.name}`)}"]`)?.focus();
  };
  section.append(mode);
  const note = text("p", state.written
    ? "Values were written to .env and cleared from this draft."
    : state.mode === "import"
      ? `${state.gitTracking === "tracked" ? "Git tracks this .env. " : state.gitTracking === "untracked" ? "Git does not track this .env. " : "Git tracking could not be verified. "}The file is plaintext and outside vault protection. Import uses the existing file; it is not copied or rewritten.`
      : `${state.mode === "example" ? "Example values are placeholders only. They are never saved or applied. " : ""}Writing creates or updates a plaintext .env outside vault protection.`, "draft-environment-note");
  if (state.mode === "import") note.classList.add("draft-env-warning");
  note.setAttribute("role", "status");
  if (state.lookupFailed) note.textContent = "Could not check environment files. You can enter values manually.";
  section.append(note);
  if (state.mode === "import") {
    const consent = document.createElement("input"); consent.type = "checkbox"; consent.checked = state.importConfirmed;
    consent.setAttribute("aria-label", `Confirm use of existing .env for ${instance.name}`);
    consent.onchange = () => {
      state.importConfirmed = consent.checked;
      consent.classList.remove("environment-invalid");
      consent.removeAttribute("aria-invalid");
      const error = section.querySelector<HTMLElement>(".field-error");
      if (error) error.hidden = true;
    };
    const consentLabel = document.createElement("label"); consentLabel.className = "draft-env-consent"; consentLabel.append(consent, document.createTextNode("I consent to use values from this existing .env for this instance."));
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
     const remove = document.createElement("button"); remove.type = "button"; remove.className = "action-slot"; remove.innerHTML = `<img src="${trashIcon}" alt="">`; remove.setAttribute("aria-label", `Remove ${entry.key}`);
    remove.onclick = () => {
      state.written = false; clearWriteError();
      if (state.mode === "example") { state.values.set(entry.source, value.value); state.entries = state.entries.filter(item => item.key !== entry.source); state.values.delete(entry.source); }
      else if (manualRow) state.manual = state.manual.filter(row => row !== manualRow);
      renderDraft();
    };
     row.append(key, value, reveal, remove); rows.append(row);
  }
  section.append(rows);
  const actions = document.createElement("div"); actions.className = "draft-environment-actions";
  if (state.mode === "manual") {
    const add = document.createElement("button"); add.type = "button"; add.className = "button button-secondary"; add.textContent = "+ Add variable";
     add.onclick = () => { state.written = false; clearWriteError(); let key = `VARIABLE_${state.manual.length + 1}`; while (state.manual.some(row => row.key === key)) key += "_"; state.manual.push({ id: ++nextManualEnvironmentId, key, value: "" }); renderDraft(); setupCards.querySelector<HTMLInputElement>(`[aria-label="${CSS.escape(`${key} value`)}"]`)?.focus(); };
    actions.append(add);
  }
  const error = text("p", state.writeError ?? "", "field-error"); error.hidden = !state.writeError; section.append(error);
  if (state.stale) {
    const reload = document.createElement("button"); reload.type = "button"; reload.className = "button button-secondary draft-environment-reload"; reload.textContent = "Reload .env preview";
    reload.onclick = () => void reloadDraftEnvironmentPreview(instance, state);
    actions.append(reload);
  }
  if (state.mode !== "import") {
    const confirm = document.createElement("button"); confirm.type = "button"; confirm.className = "button button-secondary environment-action draft-environment-write"; confirm.textContent = "Write .env"; confirm.disabled = !state.preview || state.stale || draftEnvironmentPending || draftEnvironmentWriting || !!state.written;
    confirm.onclick = () => void prepareDraftEnvironmentWrite(instance, state);
    actions.append(confirm);
  }
  section.append(actions);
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
       const error = card?.querySelector<HTMLElement>(".draft-environment .field-error");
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
    const error = setupCards.children[draft.instances.indexOf(instance)]?.querySelector<HTMLElement>(".draft-environment .field-error");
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
  showEnvironmentFileSave(state.preview.path, state.gitTracking);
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
  if (picking || openingLocalHtml || saving || draftEnvironmentWriting || cloneView !== "local") return;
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
openLocalHtml.onclick = async () => {
  if (addPage.hidden || addInstanceProject || cloneView !== "local" || openLocalHtml.disabled) return;
  openingLocalHtml = true;
  addError.hidden = true;
  updateAddControls();
  try {
    await invoke<boolean>("open_local_html_preview");
  } catch (reason) {
    if (!addPage.hidden) {
      const code = typeof reason === "object" && reason !== null && "code" in reason ? reason.code : "";
      addError.textContent = code === "static_preview_unavailable"
        ? "Choose a standalone folder containing index.html."
        : "Could not open index.html. Try again.";
      addError.hidden = false;
    }
  } finally {
    openingLocalHtml = false;
    if (!addPage.hidden) {
      updateAddControls();
      if (document.activeElement === document.body || document.activeElement === openLocalHtml) {
        openLocalHtml.focus({ preventScroll: true });
      }
    }
  }
};
const requestSnapshot = () => {
  if (busy) { dirty = true; return; }
  busy = true;
  void invoke<Snapshot>("projects_list").then(value => {
    snapshot = value; loadFailed = false; render();
  }).catch(() => { loadFailed = true; render(); })
    .finally(() => {
      busy = false;
      listError.hidden = !snapshot || !(loadFailed || liveUnavailable);
      listError.textContent = loadFailed ? "Projects are temporarily unavailable." : "Live project updates are unavailable. Refresh to check for changes.";
      refreshProjects.textContent = loadFailed ? "Retry" : "Refresh";
      refreshProjects.hidden = listError.hidden;
      if (dirty) { dirty = false; requestSnapshot(); }
    });
};
function renderActiveRuns() {
  const running = snapshot?.projects.filter(row => row.runningCount > 0 || ["starting", "stopping"].includes(row.status.toLowerCase())) ?? [];
  const message = snapshot ? "No active deployments" : loadFailed ? "Local runs unavailable." : "Checking local runs…";
  const signature = JSON.stringify([message, running.map(row => [row.id, row.name, row.runningCount, row.status])]);
  if (activeRuns.dataset.signature === signature) return;
  activeRuns.dataset.signature = signature;
  const focused = document.activeElement instanceof HTMLButtonElement && activeRuns.contains(document.activeElement) ? document.activeElement.dataset.projectId : undefined;
  const heading = document.createElement("div"); heading.className = "active-run-heading";
  const count = text("span", snapshot ? String(running.length) : "—", "active-run-count");
  count.title = "Projects with active runs";
  heading.append(text("h2", "Live deployments"), count);
  activeRuns.replaceChildren(heading);
  if (running.length) {
    const list = document.createElement("ul"); list.className = "active-run-list";
    for (const row of running) {
      const item = document.createElement("li");
      const state = row.status.toLowerCase();
      const open = document.createElement("button"); open.type = "button"; open.className = "active-run"; open.dataset.projectId = row.id; open.dataset.state = state;
      const name = text("strong", row.name);
      name.title = row.name;
      const status = state === "stopping" ? "Stopping" : row.runningCount ? `${row.runningCount} running` : "Starting";
      const chevron = text("span", "›", "active-run-chevron"); chevron.setAttribute("aria-hidden", "true");
      open.append(name, text("small", status), chevron);
      open.onclick = () => void showDetail(row.id, `.active-run[data-project-id="${CSS.escape(row.id)}"]`);
      item.append(open); list.append(item);
    }
    activeRuns.append(list);
  } else {
    const empty = document.createElement("div"); empty.className = "active-run-empty";
    empty.append(text("strong", message));
    if (snapshot) empty.append(text("p", "Start a project to see it here."));
    activeRuns.append(empty);
  }
  if (focused) activeRuns.querySelector<HTMLButtonElement>(`button[data-project-id="${CSS.escape(focused)}"]`)?.focus();
}
function renderProjectsFallback(state: "empty" | "no-results" | "error") {
  if (region.dataset.signature === state) return;
  region.dataset.signature = state;
  region.className = "panel empty-panel";
  const [heading, message, iconPath] = {
    empty: ["No projects yet", "Choose a local folder to get started.", '<path d="M3.75 6.75h6l2 2h8.5v9.5h-16.5z"/>'],
    "no-results": ["No matching projects", "Try another project name, folder path, or instance name.", '<circle cx="10" cy="10" r="6"/><path d="m14.5 14.5 5 5"/>'],
    error: ["Could not load projects", "Retry to reload your saved projects.", '<path d="M12 4 22 20H2zM12 9v5m0 2.5v.5"/>'],
  }[state];
  const content = document.createElement("div"); content.className = "empty-content";
  const icon = document.createElement("div"); icon.className = "empty-icon"; icon.setAttribute("aria-hidden", "true");
  icon.innerHTML = `<svg viewBox="0 0 24 24">${iconPath}</svg>`;
  content.append(icon, text("h2", heading), text("p", message));
  if (state === "empty") {
    const add = document.createElement("button"); add.className = "button button-primary button-empty"; add.type = "button"; add.textContent = "Add your first project";
    add.onclick = () => { addOpener = add; showAdd(); };
    content.append(add);
  } else if (state === "error") {
    retry.hidden = false;
    content.append(retry);
  }
  region.replaceChildren(content);
}
function render() {
  renderActiveRuns();
  if (!snapshot) {
    if (loadFailed) {
      projectsOnly.dataset.state = "error";
      renderProjectsFallback("error");
    }
    return;
  }
  const previousFocus = document.activeElement;
  const focused = previousFocus instanceof HTMLButtonElement && region.contains(previousFocus) ? previousFocus.getAttribute("aria-label") : null;
  const query = search.value.trim().toLocaleLowerCase();
  const rows = snapshot.projects.filter(row => [row.name, row.path, ...row.instanceNames].some(value => value.toLocaleLowerCase().includes(query)));
  const memory = `${Number((snapshot.memoryBytes / 1048576).toFixed(1))} MiB`;
  const cpu = `${snapshot.cpuPercent.toFixed(1)}%`;
  summary.replaceChildren(...[
    ["Saved projects", String(snapshot.totalCount), "projects"],
    ["Running instances", String(snapshot.runningCount), "running"],
    ["CPU usage", cpu, "cpu"],
    ["Memory", memory, "memory"],
  ].map(([label, value, tone]) => {
    const card = document.createElement("article"); card.className = `summary-card summary-${tone}`;
    card.append(text("span", label, "summary-label"), text("strong", value, "summary-value"));
    return card;
  }));
  document.querySelector(".status-count")!.classList.toggle("has-running", snapshot.runningCount > 0);
  document.querySelector("#running-total")!.textContent = `${snapshot.runningCount} ${snapshot.runningCount === 1 ? "instance" : "instances"} running`;
  document.querySelector("#cpu-total")!.textContent = `CPU  ${snapshot.runningCount ? cpu : "—"}`;
  document.querySelector("#memory-total")!.textContent = `Memory  ${snapshot.runningCount ? memory : "—"}`;
  const count = query ? `${rows.length} of ${snapshot.totalCount} projects` : `${snapshot.totalCount} ${snapshot.totalCount === 1 ? "project" : "projects"}`;
  const yesterday = new Date();
  const todayLabel = yesterday.toDateString();
  yesterday.setDate(yesterday.getDate() - 1);
  const yesterdayLabel = yesterday.toDateString();
  const signature = rows.length ? JSON.stringify([count, rows, [...pending], todayLabel]) : snapshot.totalCount ? "no-results" : "empty";
  if (region.dataset.signature === signature) return;
  if (projectPointerId !== undefined) { deferredProjectRender = true; return; }
  projectsOnly.dataset.state = rows.length ? "ready" : signature;
  if (!rows.length) {
    renderProjectsFallback(snapshot.totalCount ? "no-results" : "empty");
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
      const path = text("small", row.path, "project-path");
      path.title = row.path;
      const open = document.createElement("button"); open.type = "button"; open.className = "text-button project-open"; open.setAttribute("aria-label", `View ${row.name}`);
      open.dataset.projectId = row.id;
      open.textContent = row.name;
      const openDetail = (source: string) => {
        if (!snapshot?.projects.some(item => item.id === row.id)) { render(); return; }
        void showDetail(row.id, `.${source}[data-project-id="${CSS.escape(row.id)}"]`);
      };
      open.onclick = () => openDetail("project-open");
      tr.onclick = event => {
        if (event.target instanceof Element && !event.target.closest("button")) open.click();
      };
      project.replaceChildren(open, path);
      tr.append(project);
      const stack = row.stackBadges.join(" · ");
      const stackCell = text("td", stack || "—", "project-stack"); stackCell.title = stack;
      tr.append(stackCell);
      const instanceStatus = document.createElement("td");
      const instanceSummary = text("small", `${row.runningCount} of ${row.instanceCount} running`);
      instanceSummary.title = row.instanceNames.join(", ");
      instanceStatus.append(text("span", state.charAt(0).toUpperCase() + state.slice(1), `status-pill status-${state}`), instanceSummary);
      tr.append(instanceStatus);
      const lastRun = row.lastRunUnixSeconds === null ? null : new Date(row.lastRunUnixSeconds * 1000);
      const date = text("td", "Never", "last-run");
      if (lastRun) {
        const day = lastRun.toDateString();
        const relative = day === todayLabel ? "Today" : day === yesterdayLabel ? "Yesterday" : "";
        date.textContent = relative ? `${relative}, ${lastRun.toLocaleTimeString(undefined, { timeStyle: "short" })}` :
          lastRun.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
        date.title = lastRun.toLocaleString();
      }
      tr.append(date);
      const actions = document.createElement("td");
      const buttons = document.createElement("div"); buttons.className = "row-actions";
      const canStop = ["running", "starting"].includes(state);
      const openAction = document.createElement("button"); openAction.type = "button"; openAction.className = "action-slot project-open-icon"; openAction.title = "Open";
      openAction.dataset.projectId = row.id;
      openAction.setAttribute("aria-label", `Open ${row.name}`);
      openAction.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M13 4h7v7m0-7-9 9m7 0v6H5V6h6"/></svg>';
      openAction.onclick = () => openDetail("project-open-icon");
      buttons.append(
        canStop || state === "stopping"
          ? action("Stop", row, "project_stop", !canStop)
          : action("Run", row, "project_run", row.instanceCount === 0),
        openAction,
        action("Delete", row, "project_remove", !canDeleteProject(row)),
      );
      actions.append(buttons); tr.append(actions); body.append(tr);
    }
    table.append(thead, body);
    const heading = document.createElement("header"); heading.className = "project-list-heading";
    heading.append(text("h2", "Saved projects"), text("span", count, "project-count"));
    region.dataset.signature = signature;
    region.className = "panel project-list";
    region.replaceChildren(heading, table);
  }
  if (document.activeElement === document.body && !projectsOnly.hidden) {
    if (previousFocus === retry) {
      document.querySelector<HTMLElement>("#page-title")!.focus();
    } else if (focused) region.querySelector<HTMLButtonElement>(`button[aria-label="${CSS.escape(focused)}"]`)?.focus();
  }
}
const pending = new Set<string>();
const deleteProjectDialog = document.querySelector<HTMLDialogElement>("#delete-project-dialog")!;
const deleteProjectTitle = document.querySelector<HTMLElement>("#delete-project-title")!;
let deleteProjectId: string | undefined;
function canDeleteProject(row: Row) {
  return !pending.has(row.id) && row.runningCount === 0 && !["running", "starting", "stopping"].includes(row.status.toLowerCase());
}
function closeDeleteProject() {
  const projectId = deleteProjectId;
  deleteProjectId = undefined;
  deleteProjectDialog.close();
  if (!projectId || projectsOnly.hidden) return;
  const opener = region.querySelector<HTMLButtonElement>(`button[data-delete-project="${CSS.escape(projectId)}"]:enabled`);
  (opener ?? document.querySelector<HTMLElement>("#page-title"))?.focus();
}
document.querySelector<HTMLButtonElement>("#delete-project-cancel")!.onclick = closeDeleteProject;
deleteProjectDialog.oncancel = event => { event.preventDefault(); closeDeleteProject(); };
document.querySelector<HTMLButtonElement>("#delete-project-confirm")!.onclick = () => {
  const latest = snapshot?.projects.find(item => item.id === deleteProjectId);
  closeDeleteProject();
  if (latest && canDeleteProject(latest)) void runAction(latest, "project_remove");
};
function action(label: "Run" | "Stop" | "Delete", row: Row, command: string, disabled: boolean) {
  const button = document.createElement("button"); button.type = "button"; button.title = label;
  if (label === "Delete") {
    button.className = "action-slot";
    button.innerHTML = `<img src="${trashIcon}" alt="">`;
    button.dataset.deleteProject = row.id;
  } else {
    button.className = `button button-project-action ${label === "Stop" ? "button-danger" : "button-secondary"}`;
    button.textContent = label;
  }
  button.setAttribute("aria-label", `${label} ${row.name}`); button.disabled = disabled || pending.has(row.id);
  button.onclick = () => {
    const latest = snapshot?.projects.find(item => item.id === row.id);
    if (!latest || pending.has(row.id)) return;
    const status = latest.status.toLowerCase();
    const unavailable = label === "Run"
      ? latest.instanceCount === 0 || ["running", "starting", "stopping"].includes(status)
      : label === "Stop"
        ? !["running", "starting"].includes(status)
        : !canDeleteProject(latest);
    if (unavailable) { render(); return; }
    if (label === "Delete") {
      deleteProjectId = latest.id;
      deleteProjectTitle.textContent = `Remove ${latest.name}?`;
      deleteProjectDialog.showModal();
    } else void runAction(latest, command);
  };
  return button;
}
async function runAction(row: Row, command: string) {
  if (pending.has(row.id)) return;
  const project = selectedProject, generation = detailGeneration, view = projectsViewGeneration;
  pending.add(row.id); render();
  try { if (command === "project_run") await launch(command, { projectId: row.id }, () => view === projectsViewGeneration && !projectsOnly.hidden && selectedProject === project && detailGeneration === generation && !!snapshot?.projects.some(item => item.id === row.id)); else await invoke(command, { projectId: row.id }); actionError.hidden = true; }
  catch (reason) {
    const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
    actionError.textContent = code === "vault_locked" ? "Unlock saved project settings before running this project." : "The project action failed. You can retry.";
    actionError.hidden = false;
  }
  finally { pending.delete(row.id); requestSnapshot(); }
}
retry.onclick = requestSnapshot;
refreshProjects.onclick = requestSnapshot;
document.querySelector<HTMLButtonElement>("#add-project")!.onclick = event => { addOpener = event.currentTarget as HTMLElement; showAdd(); };
document.querySelector<HTMLButtonElement>("#add-instance")!.onclick = event => {
  if (!selectedProject) return;
  if (settingsDirty() || environmentDirty() || environmentBusy) { guardDraft(() => document.querySelector<HTMLButtonElement>("#add-instance")!.click()); return; }
  addInstanceProject = selectedProject; addOpener = event.currentTarget as HTMLElement; showAdd();
  const generation = pickerGeneration, operation = ++draftGeneration, projectId = selectedProject;
  picking = true; updateAddControls();
  void invoke<ProjectDraft>("project_instance_detect", { projectId }).then(result => {
    if (generation !== pickerGeneration || operation !== draftGeneration || addPage.hidden) return;
    applyProjectDraft(result);
  }).catch(() => {
    if (generation === pickerGeneration && operation === draftGeneration && !addPage.hidden) { addError.textContent = "Could not detect instances. Browse for a folder to continue."; addError.hidden = false; }
  }).finally(() => { picking = false; if (!addPage.hidden) updateAddControls(); });
};
detailBack.onclick = leaveDetail;
const projectsNav = document.querySelector<HTMLButtonElement>(".nav-item:not(#app-settings-nav)")!;
function renderTopbar() {
  const inSettings = !appSettingsPage.hidden;
  addBreadcrumb.hidden = inSettings || addPage.hidden;
  detailBreadcrumb.hidden = inSettings || !addPage.hidden || detailPage.hidden;
  productName.hidden = !detailBreadcrumb.hidden || !addBreadcrumb.hidden;
  productName.textContent = inSettings ? "App Settings" : "Projects";
  search.closest("label")!.hidden = inSettings;
}
projectsNav.onclick = () => {
  if (appSettingsBusy || saving || draftEnvironmentWriting || openingLocalHtml) return;
  appSettingsPage.hidden = true;
  page.hidden = false;
  projectsOnly.hidden = summary.hidden = !addPage.hidden || !detailPage.hidden;
  renderTopbar();
  document.querySelectorAll(".nav-item").forEach(item => { item.classList.toggle("is-active", item === projectsNav); item.removeAttribute("aria-current"); });
  projectsNav.setAttribute("aria-current", "page");
  if (!addPage.hidden) leaveAdd();
  else if (!detailPage.hidden) leaveDetail();
};
const sidebarAdd = document.querySelector<HTMLButtonElement>("#sidebar-add-project")!;
sidebarAdd.onclick = () => {
  if (appSettingsBusy || saving || settingsSaving || !addPage.hidden) return;
  if (!detailPage.hidden && (settingsDirty() || environmentDirty() || environmentBusy)) {
    guardDraft(() => sidebarAdd.click());
    return;
  }
  if (!appSettingsPage.hidden) projectsNav.click();
  if (!detailPage.hidden) leaveDetail();
  addOpener = sidebarAdd;
  showAdd();
};
async function showAppSettings() {
  if (appSettingsBusy || saving || settingsSaving || environmentBusy || draftEnvironmentWriting || openingLocalHtml) return;
  if (!detailPage.hidden && (settingsDirty() || environmentDirty())) {
    guardDraft(() => { void showAppSettings(); });
    return;
  }
  if (!addPage.hidden) leaveAdd();
  if (!detailPage.hidden) leaveDetail();
  ++projectsViewGeneration;
  appSettingsBusy = true;
  appSettingsBrowse.disabled = appSettingsClear.disabled = appSettingsOpenLogs.disabled = true;
  page.hidden = true;
  projectsOnly.hidden = summary.hidden = true;
  appSettingsPage.hidden = false;
  renderTopbar();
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
  settingsSaving = true; const draft = settingsDraft(), expectedSettings = settings;
  const projectId = selectedProject, instanceId = selectedInstance, generation = settingsGeneration;
  const current = () => generation === settingsGeneration && selectedProject === projectId && selectedInstance === instanceId;
  const guardError = document.querySelector<HTMLElement>("#guard-error")!;
  guardError.hidden = true;
  renderSettings(draft, false);
  const dialog = document.querySelector<HTMLDialogElement>("#draft-guard")!;
  for (const control of dialog.querySelectorAll<HTMLButtonElement>("button")) control.disabled = true;
  let afterSave: (() => void) | undefined, runtimeFailed = false;
  try {
    const result = await invoke<string | { savedButRuntimeError: { stage: string; message: string } }>("instance_settings_save", { projectId, instanceId, settings: draft, expectedSettings });
    if (!current()) return;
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
    if (!current()) return;
    const value = typeof reason === "object" && reason !== null ? reason as { code?: string; message?: string } : {};
    settingsError.textContent = value.code === "instance_settings_stale"
      ? "Instance settings changed. Reopen the project to reload them before saving again."
      : value.message ?? "Settings could not be saved. Your edits are still here.";
    settingsError.hidden = false;
    guardError.textContent = settingsError.textContent; guardError.hidden = !document.querySelector<HTMLDialogElement>("#draft-guard")!.open;
    if (closeRequest && !dialog.open) { const requestId = closeRequest; closeRequest = undefined; void invoke("close_handshake_reply", { requestId, allow: false }); }
  } finally {
    settingsSaving = false;
    if (current()) renderSettings(settingsDraft(), false);
    for (const control of dialog.querySelectorAll<HTMLButtonElement>("button")) control.disabled = false;
    if (afterSave && !runtimeFailed) afterSave();
  }
};
const inspectorTabs = ["logs", "settings", "environment", "share"] as const;
function setInspectorTab(active: typeof inspectorTabs[number]) {
  if (active !== "share") sharePanel.hidden = true;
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
document.querySelector<HTMLButtonElement>("#share-tab")!.onclick = () => guardDraft(() => {
  clearEnvironment(); environmentPanel.hidden = true; settingsPanel.hidden = true; logPanel.hidden = true; sharePanel.hidden = false;
  setInspectorTab("share"); void refreshShare();
});
guardSave.onclick = () => { if (!settingsSaving && !environmentBusy) document.querySelector<HTMLButtonElement>(environmentDirty() ? "#environment-save" : "#settings-save")!.click(); };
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
  if (addPage.hidden || addInstanceProject || picking || openingLocalHtml || saving || draftEnvironmentWriting || cloneView !== "local") return;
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
  pendingDropGeneration = generation;
  const operation = ++draftGeneration;
  const currentDraft = draft;
  addError.hidden = true;
  openLocalHtml.disabled = true;
  void invoke<ProjectDraft>("add_project_detect_dropped_folder", { paths: event.payload.paths }).then(result => {
    if (generation !== dropGeneration || operation !== draftGeneration || addPage.hidden || picking || saving || draft !== currentDraft || draftEdited) return;
    applyProjectDraft(result);
  }).catch(reason => {
    if (generation !== dropGeneration || operation !== draftGeneration || addPage.hidden) return;
    const code = typeof reason === "object" && reason !== null && "code" in reason ? String(reason.code) : "";
    addError.textContent = code === "invalid_request" ? "Drop exactly one project folder." : code === "detection_failed" ? "Could not read project metadata. Check folder permissions and try again." : "The project folder could not be opened. Try again.";
    addError.hidden = false;
  }).finally(() => {
    if (pendingDropGeneration !== generation) return;
    pendingDropGeneration = undefined;
    if (generation === dropGeneration && !addPage.hidden) updateAddControls();
  });
}).catch(() => {});
addCancel.onclick = addBack.onclick = leaveAdd;
addProjectsBack.onclick = () => {
  leaveAdd();
  if (addPage.hidden && !detailPage.hidden) leaveDetail();
};
customButton.onclick = () => {
  if (!draft || picking || saving || draftEnvironmentWriting) return;
  draftEdited = true; dropGeneration++; draftGeneration++;
  if (addInstanceProject) draft.instances.forEach(item => item.selected = false);
  const instance: DraftInstance = { name: "Custom instance", workingDir: draft.folder, executable: "", args: [], stack: "unknown", selected: true, commandText: "" };
  customInstances.add(instance);
  draft.instances.push(instance);
  renderDraft(); setupCards.querySelector<HTMLInputElement>(`input[aria-label="Instance ${draft.instances.length} name"]`)?.focus();
  void loadDraftEnvironments();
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
  dependencySetupPills.clear();
  for (const [index, step] of dependencySetupSteps.entries()) {
    const item = document.createElement("li"); item.className = "dependency-setup-step";
    const details = document.createElement("div");
    details.append(text("code", `${index + 1}.  ${commandText(step)}`), text("code", step.workingDir, "dependency-setup-path"),
      text("small", step.mayCreateLockfile ? "A lockfile may be created." : "Existing lockfile will be used."));
    const pill = text("span", "", "status-pill");
    pill.hidden = true;
    dependencySetupPills.set(step, pill);
    item.append(details, pill);
    dependencySetupList.append(item);
  }
}
function renderDependencySetupStatus(active?: DependencySetupStep, queued?: Set<DependencySetupStep>) {
  for (const [step, pill] of dependencySetupPills) {
    const result = dependencySetupOutcomes.get(step);
    pill.textContent = step === active ? "Installing" : queued?.has(step) ? "Queued"
      : result === undefined ? "Queued" : result ? "Installed" : "Failed";
    pill.className = `status-pill status-${pill.textContent.toLowerCase()}`;
    pill.hidden = false;
  }
}
function showDependencySetupActions(phase: "review" | "busy" | "finished") {
  dependencySetupBackButton.hidden = dependencySetupSaveButton.hidden = dependencySetupInstallButton.hidden = phase !== "review";
  dependencySetupBusyButton.hidden = phase !== "busy";
  dependencySetupDoneButton.hidden = phase !== "finished";
  dependencySetupRetryButton.hidden = phase !== "finished" || dependencySetupFailed.length === 0;
  dependencySetupDoneButton.classList.toggle("button-secondary", !dependencySetupRetryButton.hidden);
  dependencySetupDoneButton.classList.toggle("button-primary", dependencySetupRetryButton.hidden);
}
function sameDependencyStep(left: DependencySetupStep, right: DependencySetupStep) {
  return left.workingDir === right.workingDir && left.executable === right.executable
    && left.mayCreateLockfile === right.mayCreateLockfile && left.args.length === right.args.length
    && left.args.every((arg, index) => arg === right.args[index]);
}
function finishDependencySetupDialog() {
  if (dependencySetupDialog.open) dependencySetupDialog.close();
  dependencySetupDraft = undefined; dependencySetupSteps = []; dependencySetupFailed = [];
  dependencySetupOutcomes.clear();
  dependencySetupSaved = false; dependencySetupBusy = false;
}
function backFromDependencySetup() {
  if (dependencySetupBusy) return;
  finishDependencySetupDialog();
  save.focus();
}
function leaveDependencySetup() {
  finishDependencySetupDialog();
  leaveAdd();
  requestSnapshot();
}
async function savePendingProject(): Promise<string> {
  if (!dependencySetupDraft) throw new Error("missing draft");
  return invoke<string>("project_add", { draft: dependencySetupDraft });
}
async function runDependencySetup(steps: DependencySetupStep[], saveFirst: boolean) {
  const pending = dependencySetupDraft;
  if (!pending || dependencySetupBusy) return;
  dependencySetupBusy = true;
  const title = document.querySelector<HTMLElement>("#dependency-setup-title")!;
  title.focus({ preventScroll: true });
  dependencySetupBusyButton.textContent = dependencySetupSaved ? "Installing…" : "Saving…";
  showDependencySetupActions("busy");
  dependencySetupError.hidden = true;
  dependencySetupProgress.dataset.tone = "warning";
  dependencySetupProgress.textContent = dependencySetupSaved ? "" : "Saving project…";
  const queued = new Set(steps);
  renderDependencySetupStatus(undefined, queued);
  try {
    if (saveFirst && !dependencySetupSaved) {
      saving = true; updateAddControls();
      await savePendingProject();
      dependencySetupSaved = true;
      dependencySetupBusyButton.textContent = "Installing…";
    }
    for (const [index, step] of steps.entries()) {
      queued.delete(step);
      renderDependencySetupStatus(step, queued);
      dependencySetupProgress.textContent = `Installing ${index + 1} of ${steps.length}: ${commandText(step)}`;
      const result = await invoke<DependencySetupOutcome[]>("dependency_setup_install", { draft: pending, steps: [step] });
      const outcome = result.find(item => sameDependencyStep(step, item.step));
      if (!outcome) throw new Error("Missing dependency setup result");
      dependencySetupOutcomes.set(step, outcome.succeeded);
    }
    const failed = dependencySetupSteps.filter(step => dependencySetupOutcomes.get(step) === false);
    const remaining = dependencySetupSteps.some(step => !dependencySetupOutcomes.has(step));
    dependencySetupProgress.dataset.tone = failed.length ? "danger" : remaining ? "warning" : "success";
    dependencySetupProgress.textContent = failed.length
      ? `${failed.length === 1 ? `${commandText(failed[0]!)} failed` : `${failed.length} setup steps failed`}. You can retry the failed ${failed.length === 1 ? "step" : "steps"} or keep the project.`
      : remaining ? "Project saved. Some steps did not run." : "Dependencies installed. Project saved.";
  } catch (reason) {
    if (!dependencySetupSaved && saveFirst) {
      saving = false;
      finishDependencySetupDialog();
      updateAddControls();
      applyAddFailure(reason);
      return;
    }
    dependencySetupProgress.textContent = "";
    dependencySetupError.textContent = "Dependency setup could not continue. Project metadata may have changed; review it before retrying.";
    dependencySetupError.hidden = false;
  } finally {
    dependencySetupBusy = false;
    saving = false;
    if (!addPage.hidden) updateAddControls();
    if (dependencySetupDialog.open) {
      dependencySetupFailed = dependencySetupSteps.filter(step => dependencySetupOutcomes.get(step) === false);
      renderDependencySetupStatus();
      showDependencySetupActions("finished");
      dependencySetupDoneButton.focus();
    }
  }
}
dependencySetupInstallButton.onclick = () => void runDependencySetup(dependencySetupSteps, true);
dependencySetupSaveButton.onclick = async () => {
  if (!dependencySetupDraft || dependencySetupBusy) return;
  dependencySetupBusy = true;
  dependencySetupBusyButton.textContent = "Saving…";
  document.querySelector<HTMLElement>("#dependency-setup-title")!.focus({ preventScroll: true });
  showDependencySetupActions("busy");
  try {
    saving = true; updateAddControls();
    await savePendingProject();
    saving = false; leaveDependencySetup();
  } catch (reason) {
    saving = false;
    finishDependencySetupDialog();
    updateAddControls();
    applyAddFailure(reason);
  } finally {
    dependencySetupBusy = false;
    if (!addPage.hidden) updateAddControls();
  }
};
dependencySetupRetryButton.onclick = () => void runDependencySetup(dependencySetupFailed, false);
dependencySetupDoneButton.onclick = leaveDependencySetup;
dependencySetupBackButton.onclick = backFromDependencySetup;
dependencySetupDialog.addEventListener("cancel", event => {
  event.preventDefault();
  if (dependencySetupBusy) return;
  if (dependencySetupSaved) leaveDependencySetup();
  else backFromDependencySetup();
});
save.onclick = async () => {
  if (!draft || saving || picking || draftEnvironmentPending || draftEnvironmentWriting) return;
  if (!validateDraftEnvironments()) {
    const card = setupCards.querySelector<HTMLElement>(".environment-invalid")?.closest(".draft-environment");
    const importing = draft.instances.some(instance => instance.selected && draftEnvironment.get(instance)?.mode === "import" && !draftEnvironment.get(instance)?.importConfirmed);
    const writeRequired = draft.instances.some(instance => instance.selected && !!draftEnvironment.get(instance)?.writeError);
    const message = importing ? "Confirm use of the existing .env before saving." : writeRequired ? "Write supplied values to .env before saving the project." : "Enter a value or remove the variable before saving.";
    const error = card?.querySelector<HTMLElement>(".field-error");
    if (error) {
      error.textContent = message;
      error.hidden = false;
    }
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
        dependencySetupOutcomes.clear();
        dependencySetupSaved = false;
        dependencySetupProgress.textContent = "";
        dependencySetupError.hidden = true;
        showDependencySetupActions("review");
        renderDependencySetup();
        dependencySetupDialog.showModal();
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
  if (openingLocalHtml || dependencySetupBusy || saving || environmentBusy || profileCreating || deleteProfileDialog.open || environmentFileSaveDialog.open || draftEnvironmentPending || settingsSaving || vaultBusy || unlockResolve || unlockPending) { closeRequest = undefined; void invoke("close_handshake_reply", { requestId, allow: false }); }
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
    if (!sharePanel.hidden && (!shareBusy || shareStartPending)) void refreshShare();
  }
}, 1500);
document.addEventListener("keydown", event => { if (event.ctrlKey && event.key.toLowerCase() === "k") { event.preventDefault(); search.focus(); search.select(); } });
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && !event.defaultPrevented && !addPage.hidden && !saving && !document.querySelector("dialog[open]")) leaveAdd();
});
void listen("stackpad://app-event", () => {
  requestSnapshot();
  if (selectedProject) {
    if (detailRefreshBusy) detailDirty = true;
    else void showDetail(selectedProject);
    if (!sharePanel.hidden && (!shareBusy || shareStartPending)) void refreshShare();
  }
}).then(() => requestSnapshot()).catch(() => {
  liveUnavailable = true;
  if (busy) dirty = true;
  else requestSnapshot();
});
