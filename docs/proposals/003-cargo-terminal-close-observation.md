# Proposal 003: Reliable Cargo terminal-close observation

Status: maintainer approved for Phase 12B.5.

## Problem and evidence

Proposal 002 requires an observed user close to produce the existing requested-stop outcome, while explicitly forbidding inference from an exit code. Native red was reproduced twice with a scratch harness using the existing Cargo factory and two offline real Cargo 1.90 prompt programs blocked on stdin, each with a distinct console title. UI Automation invoked the exact Windows Terminal **Close tab** action using the debug app helper; `WM_CLOSE` was sent to the exact visible `ConsoleWindowClass` using the release app helper. In both cases the result was `ProcessExit { code: 3221225786 (0xc000013a), forced: false, cause: Unrequested }`. The sibling survived and was cleaned up separately. Full suite passed.

Microsoft Terminal's [`ProcessList.cpp`](https://github.com/microsoft/terminal/blob/main/src/server/ProcessList.cpp) says `GetTerminationRecordsByGroupId` dispatches closes newest-to-oldest; [`input.cpp`](https://github.com/microsoft/terminal/blob/main/src/host/input.cpp) shows `ProcessCtrlEvents` calls `EndTask` serially. The initial hypothesis was that Cargo can exit and the helper can finalize before its close callback receives `CTRL_CLOSE_EVENT`. A native spike later observed the child exit preceding the callback on both terminal hosts.

## Proposed private boundary

Before implementation, choose and verify a private Windows-only mechanism that observes the actual close of this run's console independently of the Cargo root's exit. Prefer investigating an owned observer registered after the child in the same trusted helper executable, so close dispatch may reach it before the child; prove console callback capacity and ordering on both supported terminal types. Specify how observer identity/ownership is restricted to this run, how unrelated/external consoles are excluded, and how natural exit, app Stop, callback races, and observer cleanup converge on one result. If safe reattachment offers a simpler verified solution, compare it; do not assume reattachment avoids dispatch-order or console-wide hazards.

Keep `ProcessBackend`, `ProcessEvent`, `ProcessExit`/`ProcessExitCause`, session/UI IPC, saved data, CLI, and Node behavior unchanged. The existing private Cargo backend/helper boundary may be adjusted only as needed. A close is requested stop only when actual close observation wins the lifecycle race; exit code `0xc000013a` alone remains `Unrequested`. Preserve Job Object ownership and sibling isolation under ADR-011. Any Win32 callback/console operations remain serialized and confined to the Windows backend/helper.

## Acceptance evidence

- Native Windows tests/manual checks close the exact run through Windows Terminal **Close tab** and classic console `WM_CLOSE`; each reports exactly one requested-stop exit and `Stopped`.
- With two live instances, closing one leaves its sibling alive; explicit cleanup stops only the targeted job.
- Natural exit with the same `0xc000013a` code as a child returning that value remains `Unrequested`; natural code 0 and ordinary nonzero exits retain existing classification.
- Race close against root completion and StackPad Stop; publish one result, clean the observer and owned descendants, and preserve unrelated processes. Verify observer registration/capacity/order rather than relying on source inspection or timing assumptions.
- No public API, IPC, storage, Node, or CLI behavior changes.

The maintainer approved implementation within this private boundary and its evidence plan. Public contract changes require separate approval.

Implementation kept the existing helper attached and its close handler active for up to 400 ms during the backend's existing 500 ms job drain. Native checks on both hosts observed callbacks after child exit; retaining the handler covered that gap without reattaching or adding a watcher. See the [Phase 12B review note](../review-notes/012b-phase-12b.md#12b5-interactive-terminal-input-and-lifecycle).
