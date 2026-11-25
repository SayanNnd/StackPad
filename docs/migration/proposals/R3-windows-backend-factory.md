# R3 proposal: Windows process backend factory

Status: approved by maintainer on 2026-11-25.

## Change

R1 freezes the `ProcessBackend` trait but does not provide a public way for
`stackpad-cli` or the later Tauri app to construct the approved Windows
implementation. Add one Windows-only factory to `stackpad-core`:

```rust
#[cfg(windows)]
pub fn make_windows_backend() -> Box<dyn ProcessBackend>;
```

Place it in the public `process` module. The concrete backend type and all
Win32 implementation details remain private. The function is available only
when compiling for Windows; non-Windows callers cannot name or invoke it.

## Rationale and impact

This is a public API extension to the R1-frozen process contract: it adds an
exported function and changes what downstream crates can compile against. It
does not change `ProcessBackend`, `ProcessHandle`, event or error types, or
their R1 ownership and lifetime rules. The returned boxed backend owns its
runs; callers keep it alive longer than any handles and may use the trait
object without depending on Win32 types. Dropping it retains the R1 behavior
of stopping owned trees and joining event delivery.

Construction has no fallible setup contract, so the factory returns the
backend directly rather than adding a new error type or reusing
`ProcessError`, whose variants describe run operations. Launch and runtime
failures continue through existing `ProcessError` results and process events.
Any platform initialization that can fail must be deferred to operations and
reported through those existing channels.

## Alternatives rejected

- Making the concrete Windows backend public would expose implementation
  details and couple clients to its representation.
- Adding a platform-neutral default factory would imply a backend exists on
  unsupported platforms and expand the contract beyond Windows-first scope.
- Requiring each executable to construct a backend internally or duplicate
  Win32 setup would couple clients to platform details and prevent shared
  construction.
- Returning `Result` would require defining a construction failure not
  established by the current contract; no eager fallible initialization is
  needed for this factory.

## Tests needed

- On Windows, a public-contract integration test imports and calls
  `stackpad_core::process::make_windows_backend()` and uses the result as
  `Box<dyn ProcessBackend>`.
- On non-Windows, verify the function is absent through a target-specific
  compile check, or ensure the crate and downstream public-contract tests
  compile without referencing it.
- Existing backend/process tests continue to verify launch, stop, event,
  ownership, and drop behavior; the factory test alone proves construction and
  public visibility, not process semantics.
