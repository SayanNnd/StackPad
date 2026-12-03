# Proposal 001: Extensible stack detection

Status: approved for Phase 12B

## Scope

Define filesystem-only detection and persistence contracts for Phase 12B. Keep process launch, stop, monitoring, custom commands, UI layout, and vault behavior unchanged. This proposal does not alter the requested Figma-derived UI styling.

## Detector contract

Preserve existing public `Detector::detect(&Path)` and `Detector::package_manager(&Path)` methods and their behavior. `Detector::suggest_instances(&Path)` remains the existing multi-result entry point. Do not add a public detector trait or rule contract. Internally, the scanner visits directories using existing bounded traversal, exclusions, deterministic path ordering, and error policy, then invokes built-in rules in fixed order. A private rule receives one candidate directory and returns zero or more drafts plus rule-local diagnostics; malformed/unreadable child metadata skips that rule result, while existing root-folder I/O failures remain user-visible. Rules are filesystem-only: no process execution, package-manager invocation, downloads, or installed-toolchain probes. This internal seam shares traversal without freezing an unnecessary public extension API.

The public suggestion shape remains name, working directory, stack ID, executable, and argument vector. It is sufficient for the existing Add Project draft and process backend; no new launch abstraction is proposed. Implementations should separate rule matching from shared traversal without requiring a plugin registry.

## Coexistence, deduplication, ordering

Return suggestions in deterministic directory traversal order; within each directory retain established JS precedence (Expo, then Vite, then Node), followed by Cargo. Existing Node/Vite/Expo suggestions and package-manager choice remain unchanged. Keep distinct Cargo and JS suggestions; deduplicate only identical `(stack ID, working directory, executable, args)` tuples. Preserve existing JS naming for non-colliding results. For Cargo binaries sharing a package directory, use `<package>-<binary>`; if names still collide, append a stable numeric suffix after sorting by binary name then target path. For cross-stack same-directory name collisions, append stable stack labels (`rust`, `node`, `vite`, `expo`) to colliding names. This local collision handling does not otherwise rename current JS suggestions; the existing basename collision edge case across different directories remains unchanged.

## Cargo rule

Parse `Cargo.toml` as data only. Support package manifests and workspace manifests; include explicit `workspace.members` entries and paths matched by their globs, minus `workspace.exclude`. Resolve patterns relative to the workspace root and canonicalize only for containment/deduplication, not display. Workspace exclusions suppress that workspace's member candidates, not independent directories encountered by the scanner's bounded traversal; this preserves standalone Cargo or JS projects nested beneath an excluded path if otherwise discovered. A package is eligible only when it declares at least one runnable binary target: explicit `[[bin]]` (honoring its name/path), inferred `src/main.rs`, inferred `src/bin/<name>.rs`, or `src/bin/<name>/main.rs`. Respect `autobins = false`: only explicit `[[bin]]` targets count. Ignore feature-gated targets for discovery; do not evaluate feature sets or offer conditional targets. Library-only packages produce no suggestion.

Keep each package's own directory as suggestion working directory, preserving runtime-relative paths. For standalone and workspace packages alike, emit one suggestion per discovered binary, with `cargo run --bin <name>` so Cargo's full target set (including feature-gated targets we intentionally do not discover) cannot make an unqualified run ambiguous. A valid `default-run` selects exactly one suggestion even when multiple binaries exist; use `--bin <resolved-name>` explicitly. If `default-run` is present but does not resolve to a discovered runnable binary, treat the package as unresolved and emit no Cargo suggestion (do not silently substitute another binary). For workspace members, add `--package <package-name>` to select the explicit package while retaining the package directory cwd. For a workspace-root package, add `--package <root-package-name>` when necessary to select it against `default-members`; retain root package cwd. Consider a root package/member once.

Malformed TOML, unreadable manifests, invalid member globs, missing members, and unresolved `default-run` are fail-soft: skip the affected Cargo package/member and preserve unrelated suggestions. A malformed root Cargo manifest is ignored as a Cargo match. Workspace discovery is limited to explicit members and paths matched by their declared globs; no implicit recursive Cargo package discovery beyond the shared scanner's bounded visits. Workspace exclusions suppress that workspace's member candidates, not independent directories encountered by bounded scanning. Feature-gated binary targets remain intentionally excluded from discovery; explicit `--bin` arguments prevent Cargo's broader target set from causing ambiguous unqualified runs. Proposed direct dependencies, both subject to maintainer approval: `toml = "=1.2.3"` (locked as `1.2.3+spec-1.1.0`; cached manifest declares Rust 1.85) and `glob = "=0.3.4"` (cached manifest declares Rust 1.63.0). Regardless of declared MSRVs, require final `cargo +1.90.0 check --workspace --all-targets --locked` before acceptance. Cargo.lock presence confirms resolved versions, not that they are already direct dependencies.

## Storage compatibility

Keep existing `DetectedStack` IDs stable: Unknown=0, Node=1, Vite=2, Expo=3. Assign Cargo=4; never renumber or reuse IDs. Existing schema-version-1 projects and instance IDs remain unchanged; detector output does not introduce a persistence migration or regenerate IDs. New Cargo instances persist through the existing instance model and metadata path.

Encrypted environment records remain opaque to detector and storage changes: no vault schema, encryption, decryption, or record rewriting changes in this phase. Metadata updates must preserve encrypted records exactly, including when a vault is locked. Keep the current behavior for unknown future stack IDs: reject them.

## Public and IPC deltas

- Core model: add Cargo stack variant at numeric storage ID 4. The scanner/rule contract stays private.
- App IPC: no field-shape changes, but `InstanceDraft.stack` wire enum gains serialized value `"cargo"`: `DraftStack` uses `#[serde(rename_all = "camelCase")]`, so Rust variant `Cargo` serializes/deserializes as lowercase `"cargo"` (not `"Cargo"`). Update the frontend union/validation/badge mapping. Existing command, working directory, name, and args fields carry the suggestion.
- Storage: no schema-version bump; add stack ID 4 encoding/decoding while retaining IDs 0–3.
- Dependencies: propose direct `toml = "=1.2.3"` and `glob = "=0.3.4"`; both require approval. Lockfile contains TOML `0.8.2` and `1.2.3+spec-1.1.0`, plus glob `0.3.4`; cached manifests declare MSRVs Rust 1.85 and 1.63.0 respectively. Require final Rust 1.90 locked workspace check.

## Acceptance checks for implementation

1. Existing Node/Vite/Expo fixtures produce equivalent suggestions, ordering, and package-manager commands.
2. Package with `src/bin/<name>/main.rs`, explicit target path, `autobins=false`, feature-gated target, one/multiple binaries, valid/unresolved `default-run`, and library-only package follows specified behavior.
3. Workspace explicit members, matched globs, `exclude` versus independently scanned descendants, root package/member overlap, `default-members`, missing/malformed members, and mixed Cargo+JS projects behave deterministically and fail-soft.
4. Detection performs no process execution, network access, or toolchain availability checks.
5. Saved Cargo instance reloads with same stack ID, ID, command, args, and working directory; schema-1 saved IDs 0–3 remain unchanged.
6. Metadata CRUD with locked and unlocked vault preserves encrypted environment records byte-for-byte; existing vault vectors remain green.
7. Add Project IPC shape stays unchanged; `"cargo"` stack value round-trips, validates, and renders. Mixed stacks remain distinct/editable.

## Approved decisions

1. Use direct dependencies `toml = "=1.2.3"` and `glob = "=0.3.4"`; run the locked Rust 1.90 workspace check before acceptance.
2. Keep rejecting unknown future numeric stack IDs.
3. Discover workspace members from explicit paths and matched globs, respecting exclusions and skipping malformed Cargo metadata.
