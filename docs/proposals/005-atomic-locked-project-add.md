# Proposal 005: atomic locked project add

**Status:** Approved at the Phase 11 interface gate.

## Decision

Add one metadata-only operation that accepts a complete project and commits its project metadata and selected instance metadata together. The call is allowed while locked. It never initializes, unlocks, or otherwise changes vault state, and never accepts or writes environment values.

Extend `addMetadata(const Project&)` to accept a project containing instances. It already means locked metadata-only addition, and the on-disk representation stores instance metadata separately from the `environments` object. Do not chain `addMetadata` and `addInstanceMetadata` for this flow.

## Contract

`addMetadata(project)` accepts a valid, complete `Project` with zero or more instances, all with empty environment maps. It applies the existing project/instance validation, project-count limit, and duplicate-project-ID check. It rejects invalid IDs, duplicate instance IDs, malformed metadata, and any nonempty environment map with `InvalidProject`; duplicate project ID returns `AlreadyExists`. It performs one atomic store mutation. Failure leaves the persisted envelope and in-memory vault state unchanged.

The operation is valid whether the store is locked or unlocked. When unlocked with an initialized vault, it verifies the existing vault before writing, as current locked metadata writes do. When unlocked after `unlock()` on a missing store or an existing uninitialized metadata-only envelope, it still does not initialize the vault: retain the null vault, pending salt/key state, and `vaultInitialized_ == false`. Do not add a verifier or ciphertext. When locked, do not derive a key or touch vault state. In all cases, preserve the vault JSON and every existing environment ciphertext byte-for-byte; new project `environments` is empty. Persist the project and all its instances in a single atomic replacement, never a sequence of writes.

This is metadata-only even if invoked while unlocked: callers cannot use it to create overrides. Saving an Add Project draft must not prompt for vault setup/unlock, call `unlock()` or `lock()`, or read/import `.env`; the selected instances are saved with no overrides. Later explicit unlock follows existing behavior. On a fresh installation, the metadata-only envelope remains uninitialized until a later explicit unlock and first full write; that write creates the salt/verifier as already specified in Proposal 003. On a previously initialized store, later unlock authenticates normally and decrypts existing ciphertext unchanged.

## Existing schema and compatibility

No schema change is needed. Proposal 003 envelope already puts all instance metadata in `projects[].metadata.instances` and keeps per-instance environment ciphertext in `projects[].environments`; its first-write-after-unlock rule permits metadata-only records with a null vault and empty environment objects. `unlock()` already prepares key material without writing, and `listUnlocked()` already accepts a null-vault envelope when every environment object is empty. Current `addMetadata` emits this same representation, but rejects instances. Relaxing that restriction is sufficient.

Existing files remain readable without migration. Existing APIs and error kinds remain unchanged. Existing `addMetadata` callers with no instances retain behavior. Existing `addInstanceMetadata` remains available for its separate use; it is not part of Add Project save.

## Acceptance tests

- Locked fresh store: add a project with multiple instances; one project is visible from `list()`, all instance metadata round-trips, all override indicators are false, vault remains null, and one complete envelope is committed.
- Locked initialized store with existing encrypted overrides: add project with instances; old ciphertext and vault fields are byte-for-byte preserved and decrypt after a later successful unlock.
- Unlocked but uninitialized fresh/metadata-only store: add project with instances; operation leaves vault uninitialized and `listUnlocked()` succeeds with empty environments; no verifier is written.
- Reject nonempty environment maps, invalid project/instance, duplicate IDs within project, duplicate project ID, and store capacity overflow without changing the file.
- Inject/induce atomic save failure: previous file remains intact; no partial project or instances appear.
- Later explicit unlock of initialized store still authenticates and decrypts old overrides; later explicit unlock of fresh store followed by a full write initializes vault according to Proposal 003.
- Existing no-instance `addMetadata` behavior and metadata-only envelope round-trip remain covered.

## Rationale

Option A from Proposal 004 keeps Add Project a simple, explicit confirmed save and preserves the Phase 13 boundary for vault UX. A complete project passed to one existing metadata-only operation is the smallest compatible contract: no schema, method family, vault lifecycle, or partial-write semantics are introduced. The alternative—asking for vault setup/unlock now—moves secret handling into Add Project, conflicts with the approved direction, and is unnecessary for metadata persistence.
