# Phase 6: Windows process-tree stop

## What changed
Implemented targeted graceful stop for a console-less Windows host, a 500 ms grace period, and owned-Job termination fallback. Added adversarial tree, stubborn-child, sibling-isolation, repeat-stop, and completion-order checks.
Stop-all and destruction cleanup, plus already-exited cause preservation, were verified from their earlier implementation tasks.

## Why it is built this way
The GUI host serializes console attachment, verifies a nonzero process-group ID, sends Ctrl+Break only when safe, and restores standard handles. Unverified/shared consoles never receive a broadcast; only the owned Job Object is terminated. Whole-job activity is polled through the grace period, including query errors.

## Tests by task: what they prove, and what they do NOT prove
- Console-less-host test confirms targeted acknowledgement, natural cooperative exit, and restored handles; it passed 15 consecutive runs.
- Tree tests prove root exit does not finish stop while a descendant remains; stubborn-process tests prove fallback and sibling-job isolation.
- Repeat-stop and stop-all tests verify completed runs are not terminated again. Query failures suppress unverified completion events and trigger owned-job cleanup.
- Release-readiness rerun: `cargo test --locked -p stackpad-core --test windows_process` passed all 17 tests, with none failed or ignored.
- Maintainer-confirmed manual check at the Phase 9.5 checkpoint covered 3–5 real projects, multi-instance Ctrl+C, and port release for the earlier Phase 6.7 check. Names, individual results, and port details were not supplied.

## Red evidence by task
- Force-only stop failed the console-less acknowledgement check.
- Root-first test showed immediate Job termination bypassed graceful descendant cleanup.
- Timing regression returned from stop in 1.7718 ms, before the required grace period.
- Repeated stop returned `InvalidRunToken`; stop-all terminated an already-stopped run.
- Completion event arrived before the full Job emptied; wrong-kind Job handle left a worker beyond its deadline.

## Reviewer findings and how each was resolved
Waits are bounded; query errors no longer shorten grace; cleanup is attempted for query failures; sibling isolation and handle retention are covered. Re-review approved. ADR-011 was accepted by the maintainer subject to parity verification; fresh workspace verification, including Windows tests, passed. This evidence does not establish every console configuration or provide per-project manual details.

## Manual check
Agent smoke test ran a dependency-free `npm run dev` server: HTTP responded and its loopback port could be rebound after stop (`code=1`, `forced=true`, `RequestedStop`). Maintainer later confirmed the Phase 9.5 real-project and multi-instance Ctrl+C/port-release check; per-project details were not recorded.

## Things to look at first
1. `crates/stackpad-core/src/process/windows.rs`
2. `crates/stackpad-core/tests/windows_process.rs`
3. `docs/adr/011-windows-graceful-stop.md`

## Open questions
No per-project manual results are available. Verification is limited to recorded automated cases and maintainer confirmation.
