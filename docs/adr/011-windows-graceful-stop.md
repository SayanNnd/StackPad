# ADR-011: Graceful stop on Windows

**Status: Accepted**

## Decision

Create each instance suspended, in a new process group. Assign it to its
own Windows Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` before
resuming it.

For graceful stop, temporarily attach the GUI process to the target process's
console, then send `CTRL_BREAK_EVENT` to that process group. Send only to a
verified, nonzero group ID; serialize console attachment, and restore the
host's standard handles after detaching. If attachment or verification fails,
do not broadcast: fall back to terminating only that instance's Job Object.
After a successful signal, wait up to 500 ms on a monotonic deadline for the
whole job to exit. Query errors do not shorten the grace period. At the
deadline, force-terminate only that job if the tree remains.

If the GUI process is already attached to a host console, or the target console
is shared, oversized, or otherwise unverified, skip Ctrl+Break and use only
the owned-job fallback. Never send a console-wide Ctrl+Break.

## Evidence

The detached-host integration test received a targeted Ctrl+Break, exited with
code 37 without forced termination, and verified standard handle restoration.
The attached-host test skipped the signal, terminated only the owned job, and
preserved the unrelated process and standard handles. Other tests cover a
descendant outliving the root during grace, forced stop after grace, sibling
isolation, and repeated stop. All 17 Windows process integration tests passed
in the fresh verification run.

The maintainer confirmed a real multi-instance CLI stop and port-release check
in [Phase 9](../review-notes/009-phase-9.md). The record does not contain
per-project results. The tests establish targeted signaling for the verified
detached-host case; shared or unverified consoles use the owned-job fallback.

## Consequences

- Ctrl+Break gives cooperative processes a chance to exit; the owned Job
  Object remains the containment and force-stop boundary.
- Console attachment is process-global, so attach/send/detach must be
  serialized and handle restoration must be checked.
- An already-attached host or any unverified console loses graceful stop and
  proceeds through the owned-job fallback; unrelated processes are never
  signaled.
