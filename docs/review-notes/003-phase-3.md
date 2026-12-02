# Phase 3: Windows process start and streaming

## What changed
Added the Windows backend factory, suspended process creation and Job Object ownership, stream readers, exit events, `.cmd` resolution/quoting, and CLI `run`.
Stop-all/destruction cleanup and already-exited cause preservation were completed here as planned.

## Why it is built this way
The approved public API exposes only a Windows factory. Assigning to a kill-on-close Job Object before resume prevents children escaping ownership. Separate readers preserve stdout/stderr; cleanup waits outside the registry lock. `cmd.exe` handling is isolated at the Windows boundary.

## Tests by task: what they prove, and what they do NOT prove
- Windows tests cover cwd, environment including Unicode, pipes, Job assignment, foreign tokens, reader framing, cleanup, and exit causes; not every Win32 failure or real-project port release.
- Launcher tests cover PATH, `.cmd`, spaces, flags, and rejected metacharacters; `.bat` is unsupported.
- CLI tests cover labels, CRLF, stream routing, arguments, exit code 257, launch and usage errors.
- Final verification: 71 workspace tests; formatting, strict Clippy, diff checks passed.

## Red evidence by task
- Backend factory and Windows dependency were absent; foreign tokens were accepted and assignment-failure seam missing.
- Output channel closed before expected lines; natural completion lacked `Exited`.
- `.cmd` launches returned `NotFound`; cwd PATH lookup failed and parentheses were accepted.
- CLI `run` was unsupported, exit code 257 truncated to 255, and output used LF.

## Reviewer findings and how each was resolved
Resolved assignment-failure cleanup, Unicode handling, token-drop cleanup, lock discipline, already-exited cause, empty PATH entries, `.bat` rejection, argument validation, and CRLF output. Reviews approved all tasks.

## Manual check
No manual UI check. Real-project stop and port-release check was deferred.

## Things to look at first
1. `crates/stackpad-core/src/process/windows.rs`
2. `crates/stackpad-cli/src/main.rs`
3. `crates/stackpad-core/tests/windows_process.rs`

## Open questions
Graceful stop and maintainer real-project port-release verification were completed in Phase 6.
