# Proposal 002: Interactive Cargo terminals

## Scope

For each desktop Cargo run, open one Windows console that accepts keyboard input while StackPad captures child stdout/stderr, including prompts without a newline. Closing that console requests stop of only its run and produces the existing requested-stop outcome (`Stopped`). StackPad Stop closes the console and stops the run's owned process tree. CLI and Node launches retain current behavior. Keep the launch mode reusable for future CMake targets; CMake detection/build/preset selection remain out of scope.

This proposal adds no dependency. Cargo detection already supplies executable, arguments, and working directory; terminal mode is desktop launch metadata, not a detector rewrite. Preserve saved project records by deriving mode from stack identity at desktop launch time, unless the existing model's definitions make that impossible.

## Proposed architecture and evidence

Use a separate opt-in Windows backend factory for desktop Cargo launches. It receives the trusted current app executable path and starts that same executable in a minimal helper mode; no sidecar binary or new dependency. Keep `make_windows_backend`, `ProcessBackend`, events, IPC, and storage contracts unchanged. The app controller selects this factory only for desktop Cargo; CLI and Node use the existing factory/path.

The helper owns one console and one run. It may call `AllocConsole` for a detached helper, or use explicit console creation when launching the helper; implementation must choose and document the exact startup mechanism and verify it natively. It opens `CONIN$` and passes the same-console console input handle to the suspended child. Two pipes capture child stdout and stderr independently; the helper tees each byte stream to the corresponding console output (`CONOUT$`) and to the backend. This captures standard-stream writes only: it does not capture direct console-buffer writes, reproduce a faithful terminal screen, or promise TUI mirroring. StackPad does not capture keyboard input.

The 12B.5 scratch spike confirmed a child `read_line` received `X\r\n` through same-console input and that its combined stdout/stderr stream included `prompt>` without a newline. It does not prove prompt timing, terminal-close behavior, descendant cleanup, or screen mirroring. Implementation must verify real console close and StackPad Stop behavior natively before claiming them.

## Contracts and ownership

Current core contract: `ProcessBackend::{start,stop,stop_all,sample_metrics}`, `ProcessEvent::{Line,Exited}`, and `ProcessExit` / `ProcessExitCause` already represent output and requested stop. Session consumes lines into the existing log store and maps requested stop to `Stopped`. Reuse these semantics.

Required boundary and signatures (names illustrative only where app naming conventions differ):

```rust
pub fn make_windows_cargo_terminal_backend(
    app_exe: PathBuf,
) -> Result<Box<dyn ProcessBackend>, ProcessError>;

// Early in the same executable's startup, before normal app initialization:
pub fn run_cargo_terminal_helper(args: &[OsString]) -> Result<Option<u32>, ProcessError>;
```

The factory is desktop-only and receives the trusted current app executable path from the app itself, never from project input or IPC. It validates the path as an existing regular executable, canonicalizes it, and launches only that path with a private helper discriminator and a typed handshake protocol. Helper parsing strictly validates the discriminator and protocol/version, rejects malformed or duplicate arguments, and requires the expected inherited handle set; ordinary app startup continues when the discriminator is absent. Do not expose helper mode through user-facing IPC. Use an explicit allowlist of inheritable handles and clear inheritance on all others. Startup handshake reports typed ready/failure status before backend start succeeds; malformed, missing, or failed handshake is a launch error with full partial-start cleanup.

The backend starts the helper suspended and assigns it to the run's kill-on-close Job Object before resuming it. The backend retains job ownership; the Cargo child and its descendants inherit membership. Preserve the existing executable resolution, arguments, working directory, and environment semantics. A successful helper invocation returns `Some(exit_code)`; ordinary app startup gets `None`.

Keep stdout and stderr separate in `ProcessEvent::Line`, which carries complete logical lines or the final text at EOF. Interactive readers also send `ProcessEvent::LogPreview { instance_id, line }` as a cumulative snapshot of the current incomplete line. Preserve split UTF-8 and CRLF across reads. Session redacts each preview, withholding any trailing text that could complete a known secret on the next read, and forwards it as `SessionEventData::LogPreview`. The desktop keeps one transient preview per stream, replaces it with the completed line, and clears it on run exit. Only completed lines reach the saved log, URL scanner, and error classifier. The desktop's log query keeps its existing IPC shape.

The helper's console-close handler signals a dedicated event without console I/O. The backend observes close and root completion independently, records any observed close before publishing the exit, and stops the owned descendants even if the helper has already exited. App Stop closes the helper's console by stopping the same owned tree. Never infer requested stop from an exit code.

Future CMake can opt into the same launch path after its target-resolution work. Public core additions are the two functions above and the transient process and session log-preview variants.

## Input, echo, and secrets

Keyboard input must reach the child without being copied into StackPad Logs or diagnostics. The OS terminal may echo input, including passwords; do not mirror terminal input or echoed terminal screen content into logs. Capture child output only. A program that deliberately writes a secret to stdout/stderr remains subject to existing logging policy; redact known environment overrides where the existing path supports it, and never add input capture as a workaround. State clearly that terminal echo behavior is controlled by the child/console mode and cannot be universally suppressed without breaking interactive programs.

## Typed outcomes and hard limits

Keep `ProcessExit` as the single terminal lifecycle result: observed user console close → requested stop → `Stopped`; app Stop → requested stop → `Stopped`; natural code 0 → `Exited`; nonzero → `Failed`. Startup/setup failures should be typed launch errors, not fabricated exit events. Stop/cleanup errors remain typed stop errors. If close races with natural exit or app Stop, publish exactly one exit result and make repeated stop harmless. Event observation must precede status sampling; an exit code alone never establishes requested stop.

Windows console applications can use console APIs, standard streams, or both; GUI-subsystem programs may not attach/use a console as expected. Direct console-buffer writes are outside captured output. Programs may change console modes, render control sequences, require resize/VT behavior, or launch descendants. A byte-log mirror is not a faithful terminal screen; cursor movement, carriage-return progress, colors, and full-screen TUIs are not promised. Define encoding and invalid-sequence handling consistently with existing log processing. Closing terminal must not leave descendants: the instance Job Object remains authoritative. Confirm actual Job Object behavior against ADR-011.

## Win32 safety and packaging approvals

All Win32 calls and handle ownership stay in the Windows backend/helper module. Each `unsafe` block needs a local safety comment and reviewer approval. Validate handles, ownership transfer, partial-start cleanup, and serialized console operations. No helper packaging path is needed: helper is the same app executable. Preserve trusted executable selection in development and installed builds.

## Reliability and verification plan

Architecture is frozen subject to implementation verification. Native tests/manual checks must prove: child stdin round-trip; separate stdout/stderr capture including non-newline prompt; real console close produces one requested-stop result; app Stop closes console and cleans owned descendants; sibling and unrelated processes survive; natural/nonzero exits remain classified correctly; malformed helper startup and partial failures clean every acquired handle. Do not claim timing guarantees or terminal-screen mirroring based on the spike.

Automated Windows tests: fake backend/controller tests for Cargo-only mode selection and unchanged Node/CLI behavior; helper integration tests for input round-trip, fragmented/non-newline output, terminal-close stop, app-stop cleanup, natural and nonzero exits, sibling isolation, descendant cleanup, repeated/racing stops, and startup failures. Use polling with deadlines, ephemeral resources, compiled helper, no sleeps or npm/network. Add no tests that depend on foreground focus or human typing; provide a small real Cargo smoke test for manual verification. Record unsupported TUI/encoding cases explicitly. Run full workspace tests, fmt, clippy with warnings denied, and MSRV check.

## Task sizing

1. Freeze this desktop-only factory/helper boundary; maintainer approves proposal.
2. Add controller coverage for Cargo-only factory selection; prove Node and CLI unchanged.
3. Implement helper startup/typed handshake, console input, separate output tee, suspended job assignment, and focused Windows tests.
4. Implement observed console-close and app Stop lifecycle; verify native close, race, and descendant cleanup.
5. Run full verification and real Cargo interactive smoke test; record evidence and limits in phase review note.

Split any task exceeding roughly 400 lines of non-test code. Follow phase TDD role sequence and stop at required maintainer gates.
