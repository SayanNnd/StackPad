# R1.3: Rust core public contracts

Status: approved by the maintainer for R1.4; resolved decisions below freeze
the public contract. No implementation is implied by this approval.

## Scope and design

Expose a UI-free `stackpad_core` library with public modules `model`, `detect`,
`process`, `logstore`, `store`, `urlscan`, `classify`, and `session`. Keep core
standard-library-only at this gate. In particular, do not expose Win32 handles,
PIDs, Job Objects, Tauri types, async runtimes, or callbacks tied to a UI.
The approved dependency candidates in `MIGRATION_PLAN.md` are not permission to
add them in R1.
The crate root exposes these modules only; public types remain module-qualified.

Use owned Rust values at module and thread boundaries, `PathBuf` for owned
paths, `Path` for borrowed path arguments, and typed errors for fallible
operations. Keep structs and enums small and make each module own its behavior:
detector owns discovery, backend owns process trees and output, log store owns
file format/capping, store owns persistence/vault state, scanners own line
interpretation, and session composes these services.

Dependency direction:

```text
model <- detect
model <- process
model + process <- logstore
model <- store
urlscan, classify (standalone)
model + process + store + logstore + urlscan + classify <- session
```

No module depends on `session`; no core module prints, calls the network, or
depends on the app/CLI. Keep platform implementation private to `process`.
The eventual Windows backend must assign each launched tree to a per-run Job
Object with kill-on-close and stop the whole tree; these are behavioral
requirements, not public Win32 concepts.

## Model

Propose the following public value types in `model`:

- `ProjectId` and `InstanceId`: owned newtypes around a private `String`, with
  clone, equality, ordering, hashing, and `Display`. Each has
  `new(value: String) -> Result<Self, IdError>` and `as_str() -> &str`;
  `IdError::Empty` rejects empty IDs. IDs are project-local for instances and
  globally unique for projects.
- `IdError::{Empty}`: returned when an ID constructor receives an empty value.
- `DetectedStack::{Unknown, Node, Vite, Expo}`.
- `Command { executable: PathBuf, args: Vec<String> }`. `args` are individual,
  unquoted UTF-8 argument tokens; never a pre-quoted command line. Instance
  flags append to `args` in order.
- `Instance { id, name, working_dir: PathBuf, stack, command, flags,
  environment: BTreeMap<String, String>, manual_url: Option<String> }`.
  Configured IDs are nonempty and unique within a project. Environment values
  override inherited process values; never format them into diagnostics.
- `Project { id, name, root: PathBuf, instances: Vec<Instance>,
  last_run: Option<SystemTime> }`. Instance vector order is user-visible and
  must be preserved. Store serialization may use a stable UTC representation
  compatible with the current file contract.
- `InstanceState::{Idle, Starting, Running, Exited, Failed, Stopped}`.
- `OutputStream::{Stdout, Stderr}`, `LogLine { stream, text }`,
  `ProcessExitCause::{Unrequested, RequestedStop}`,
  `ProcessExit { code: u32, forced: bool, cause }`, and
  `ProcessMetrics { cpu_percent: Option<f64>, working_set_bytes: u64 }`.
  CPU is 0–100 across the machine; absent before baseline/unavailable.

`model::InstanceStatus` is public with private fields and read-only `state()`
and `exit()` accessors; callers cannot construct or mutate it. Core uses a
checked internal transition operation. Valid transitions:
Idle/Exited/Failed/Stopped -> Starting -> Running, or Starting -> Failed
without exit details. Running with exit details becomes Stopped for a successful
requested stop, otherwise Exited for code zero or Failed for nonzero. Reject
invalid transitions without mutation.

## Errors

Do not expose `std::io::Error` as the only contract or stringify errors at
module boundaries. Prefer module-specific enums with `Display`/`Error` and
source chaining where useful:

- `DetectError`: `Io { path: PathBuf, source: std::io::Error }` for unreadable
  filesystem inputs. Malformed package metadata produces
  `Detection { stack: Unknown, command: None }`.
- `ProcessError`: launch, stop, foreign/invalid run token, ended run, and
  unavailable metrics. Preserve OS error sources without exposing OS handle
  types. A failed start invokes no callbacks.
- `LogStoreError`: create/open/append failures. Reaching the cap is not an
  error; appends after the marker are successful no-ops.
- `StoreError`: `Io`, `CorruptFile`, `UnsupportedVersion`, `InvalidProject`,
  `AlreadyExists`, `NotFound`, `VaultLocked`, `VaultAuthenticationFailed`, and
  `CryptoFailure`, with optional backup path and underlying source as
  applicable. Never include passphrases, environment values, or plaintext in
  errors.
- `SessionError`: operation-level failures, retaining relevant process/store
  source errors without secret-bearing context. Batch operations attempt all
  applicable instances and return the first error.

Use `Result<T, E>` throughout. A diagnostic's path may be included only where
safe; log-open warnings carry an error, not launch settings or secrets. Store
error taxonomy and encrypted vault details receive the R7 interface/dependency
gate; R1 types must not lock in a crypto crate or algorithm implementation.

## Module interfaces

### `detect`

```rust
pub enum PackageManager { Npm, Pnpm, Yarn, Bun }
pub struct Detection { pub stack: DetectedStack, pub command: Option<Command> }
pub struct Detector;

impl Detector {
    pub fn detect(&self, folder: &Path) -> Result<Detection, DetectError>;
    pub fn package_manager(&self, folder: &Path) -> Result<PackageManager, DetectError>;
    pub fn suggest_instances(&self, root: &Path) -> Result<Vec<Instance>, DetectError>;
}
```

Unknown/unrunnable input can be represented without a command. Malformed
metadata returns Unknown/no command; unreadable roots return `DetectError::Io`.
Package manager defaults to npm if no recognized lockfile exists. Discovery is bounded: root
depth zero through depth two, excluding dependency, VCS, and build directories.
Suggestions contain runnable drafts; the caller assigns IDs. Preserve discovery
order deterministically. Detection never panics for malformed metadata.

### `process`

```rust
pub struct LogLine { pub stream: OutputStream, pub text: String }
pub struct ProcessExit { pub code: u32, pub forced: bool, pub cause: ProcessExitCause }
pub struct ProcessMetrics { pub cpu_percent: Option<f64>, pub working_set_bytes: u64 }

pub trait ProcessHandle: Send + Sync { /* opaque, backend-issued run token */ }
pub trait ProcessBackend: Send + Sync {
    fn start(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError>;
    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError>;
    fn stop_all(&self) -> Result<(), ProcessError>;
    fn sample_metrics(&self, run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError>;
}
pub enum ProcessEvent { Line { instance_id: InstanceId, line: LogLine },
                        Exited { instance_id: InstanceId, exit: ProcessExit } }
```

This channel shape is proposed over borrowed callback closures: it transfers
owned events across worker threads, removes callback lifetime/reentrancy
hazards, and follows the settled `std::sync::mpsc` direction. An event channel
may be shared by a session; ordering is guaranteed per run, not across runs.
Lines exclude LF/CRLF, preserve stdout/stderr identity, and flush a final
partial line. Exit is the last event for that run, after its owned process tree
ends. A successful `start` may produce events before returning; failed start
produces none. Backend copies all launch inputs it needs before returning.

Handle is opaque and must not be a PID or detachable OS handle. Its ownership
must remain associated with the backend that created it; foreign handles fail
without action. Releasing/dropping an active token stops its entire tree and
drains that run's events. Backend outlives its tokens; dropping backend stops
all owned trees and joins delivery. Calls except metrics sampling and token
drop occur on one owner thread; metrics may be sampled from a worker thread,
but not concurrently with token drop. `stop` tries graceful termination, then
forces the tree after a bounded grace period. Success means tree termination
and event drain complete. A finished run is a successful no-op. Report
`RequestedStop` only if stop acted on a still-running launched process; retain
actual exit code and forced flag. Cleaning descendants after launcher exit
does not rewrite its cause. `stop_all` continues through all owned runs after
one error and returns the first error.

R1.4 approved this object-safe shape, its `Send + Sync` bounds, sender
ownership, and handle lifetime/drop behavior. Receivers can observe interleaved
runs; per-instance session order remains mandatory.

### `logstore`

```rust
pub struct LogStore { /* configured log directory */ }
pub struct LogFile { /* owned open file */ }
impl LogStore {
    pub fn new(directory: PathBuf) -> Self;
    pub fn open(&self, project: &ProjectId, instance: &InstanceId)
        -> Result<LogFile, LogStoreError>;
}
impl LogFile {
    pub fn path(&self) -> &Path;
    pub fn append(&mut self, line: &LogLine) -> Result<(), LogStoreError>;
}
```

Each open creates a new, never-replaced file identified by encoded project and
instance IDs plus start time; IDs are filename components, never paths. Persist
timestamps and stream tags; cap each file at 20 MB and write the truncation
marker once. Further appends succeed as no-ops. Only loggable process output is
accepted. Session keeps live output even when opening/appending a log fails.
Exact timestamp and disk encoding stay aligned with the existing format.

### `store`

```rust
pub struct ProjectSummary {
    pub project: Project, // environment maps empty
    pub has_saved_overrides: BTreeMap<InstanceId, bool>,
}
pub struct ProjectStore { /* path and private vault/key state */ }
impl ProjectStore {
    pub fn open(path: PathBuf) -> Self;
    pub fn is_unlocked(&self) -> bool;
    pub fn unlock(&mut self, passphrase: &str) -> Result<(), StoreError>;
    pub fn lock(&mut self);
    pub fn list(&self) -> Result<Vec<ProjectSummary>, StoreError>;
    pub fn list_unlocked(&self) -> Result<Vec<Project>, StoreError>;
    pub fn add(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn add_metadata(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn add_instance_metadata(&mut self, project: &ProjectId, instance: &Instance)
        -> Result<(), StoreError>;
    pub fn update(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn update_metadata(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn remove(&mut self, project: &ProjectId) -> Result<(), StoreError>;
}
```

Metadata stays readable while locked; full environment-bearing projects are
available only via `list_unlocked`. Full writes require unlock. Metadata writes
preserve ciphertext/vault state; add metadata creates project/instances without
overrides, add-instance metadata creates one instance without overrides, and
metadata update cannot add/remove IDs. Explicit project deletion is allowed
while locked. Unlocking a missing store prepares vault state in memory; first
write initializes it. Unlock never changes existing data. Wrong passphrase,
corruption, unsupported schema, and failed writes must not rewrite/alter
encrypted data. Persist schema-1 compatibility and atomic writes. Avoid `Clone`
for store/key-bearing values; locking and drop must clear sensitive buffers,
subject to R7 crypto approval.

The default per-user path constructor is intentionally omitted from core: path
policy belongs in the host adapter, keeping platform/app-data discovery out of
the portable contract. R1 freezes the full method signatures above; R7 gates
their persistence behavior, vault implementation, and crypto dependencies.

### `urlscan` and `classify`

```rust
pub struct InstanceUrls { pub browser: Option<String>, pub expo: Option<String> }
pub struct UrlScanner { /* per-run state */ }
impl UrlScanner {
    pub fn new(manual_url: Option<String>) -> Self;
    pub fn current(&self) -> &InstanceUrls;
    pub fn scan(&mut self, line: &str) -> Option<InstanceUrls>;
}
pub fn is_error_looking(line: &str) -> bool;
```

Create one scanner per instance run. Manual URL overrides only its matching
scheme slot. Scanning returns a new selection only when it changes; URL choice,
punctuation/ANSI handling, local-vs-network priority, and Expo `exp://` behavior
must match existing captured-log expectations. Classification highlights
suspicious lines only; it does not determine process state.

### `session`

```rust
pub struct SessionLogLine {
    pub line: LogLine,
    pub error_looking: bool,
    pub save_error: Option<LogStoreError>,
}
pub struct LogOpenWarning { pub error: LogStoreError }
pub enum SessionEventData {
    Status(InstanceStatus),
    Log(SessionLogLine),
    Urls(InstanceUrls),
    LogOpenWarning(LogOpenWarning),
}
pub struct SessionEvent { pub instance_id: InstanceId, pub data: SessionEventData }
pub struct Session<'a> { /* owns project/state; borrows service dependencies */ }
```

`Session::new(project, backend: &'a dyn ProcessBackend, logs: &'a LogStore,
store: &'a mut ProjectStore, events: Sender<SessionEvent>)` and methods
`run_all`, `stop_all`, `start`, `stop`, `restart`,
`add_instance`, `update_instance`, `status`, `log_path`, and `metrics`, with
typed `Result`s for operations and `Option` for unknown/unavailable lookups.
Session owns its project snapshot and per-instance run tokens; it borrows
backend, log store, and project store, which must outlive it. Public operations
run on one owner thread. Drop stops only this session's runs and waits for their
events to drain; it must not stop another session's runs.

Events are owned values sent through the channel. They are serialized per
session and per instance, but events for independent instances can interleave.
Starting status precedes output and terminal status follows all output. Batch
actions attempt every applicable instance and return the first error. Log-open
failure emits a warning but does not suppress live output or fail launch;
append failure is represented alongside live output and does not alter status.
`log_path` names the most recent launch attempt only, even after exit, and is
absent if no log opened for that attempt; never fall back to an older run.
Metrics are absent if unavailable or not running. A disconnected event receiver
ends event delivery without failing session operations; callers may share a
receiver across sessions. Adding a new-ID idle instance
persists before changing session state; failure leaves session unchanged.
Updating persists before accepting the edit, and running instances keep
settings captured at their current launch until next start.

R1.4 approved borrowed service references rather than `Arc`-owned services.
Event delivery uses the sender supplied to each session; callers may share a
receiver across sessions. Receiver disconnection is a terminal consumer
condition, not a session operation error.

## R1.5 interface-test plan

Integration tests should import and compile-use every exported module and
public surface, with no private-module access. Construct public data types and
compile-use every public method, error type, event variant, and approved trait
object bound. Use compile-only helper functions for methods whose behavior is
scheduled in a later R phase; do not exercise detection, process execution,
log persistence, vault, scanning, classification, or session behavior here.
Those behavior tests belong to R2–R9. Add no dependency, real secret, network
access, or skipped test. Keep R1.5 focused on API compatibility.

## R1.4 maintainer approval record

Approved choices: module-qualified public APIs only; `SystemTime` for
`Project.last_run`; validated ID constructors; malformed metadata yields
Unknown/no command while unreadable paths return typed I/O errors; full store
signatures freeze in R1 while persistence and crypto behavior remain gated at
R7; `InstanceStatus` is a read-only public model type; `Session` borrows its
services; disconnected event receivers stop delivery without failing
operations; diagnostics may include safe paths and typed underlying sources,
never commands, environment values, or passphrases.

R1.5 scope is compile/use coverage only; behavior tests remain in R2–R9.
These contracts are frozen. Changes require an approved migration proposal.
