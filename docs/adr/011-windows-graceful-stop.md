# ADR-011: Graceful stop on Windows

**Status: Draft — maintainer acceptance required**

## Decision

Launch each instance in its own Windows Job Object, with
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and in a new process group using
`CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`.

For graceful stop, temporarily attach the GUI process to the target process's
console, then send `CTRL_BREAK_EVENT` to that process group. Send only to a
verified, nonzero group ID; serialize console attachment, and restore the
host's standard handles after detaching. If attachment or verification fails,
do not broadcast: fall back to terminating only that instance's Job Object.
After the grace period, force-terminate that job if the process tree remains.

If the GUI process is already attached to a host console, or the target console
is shared, oversized, or otherwise unverified, skip Ctrl+Break and use only
the owned-job fallback. Never send a console-wide Ctrl+Break.

## Evidence

A scratch Windows GUI-style (`WinMain`/`SUBSYSTEM:WINDOWS`) host had no console:
`GetConsoleProcessList` returned 0 with error 6. Two testhelper jobs were
started in separate process groups. After signaling the first, it acknowledged
within 15 ms; the second remained unaffected during a 500 ms observation.
Signaling the second then produced its own acknowledgement. Standard handles
changed during console attachment and were restored afterward.

This proves targeted Ctrl+Break works in the tested detached-host case; it
does not establish that attaching to a console shared with unrelated processes
is safe. Existing job-isolation tests prove separate jobs and kill-on-close,
not graceful signaling. The current 500 ms observation is spike evidence, not
the production stop grace period.

## Consequences

- Ctrl+Break gives cooperative processes a chance to exit; the owned Job
  Object remains the containment and force-stop boundary.
- Console attachment is process-global, so attach/send/detach must be
  serialized and handle restoration must be checked.
- An already-attached host or any unverified console loses graceful stop and
  proceeds through the owned-job fallback; unrelated processes are never
  signaled.
