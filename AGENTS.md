# AGENTS.md

Instructions for AI agents working on **StackPad**, a local dev environment launcher.
Read this file fully before touching anything. `PROJECT_BRIEF.md` says *what* the product is, `PLAN.md` says *what to build and in what order*, and this file says *how to work*.

Load the `chisle` skill and use the Chisle plugin when available. Apply both to concise communication and minimal code without cutting tests, validation, or review evidence. If neither is available, follow the same principles manually; do not install tooling without approval.

<!-- MIGRATION:START -->
Migration scope stops at R12A. After approved cutover, Phase 13 onward remains normal Rust work, unimplemented until cutover. Direct active migration work to `docs/migration/MIGRATION_PLAN.md`. Treat `legacy-cpp/` as frozen reference, except approved build-preservation fixes; keep `tests/fixtures/` shared. Verify Rust with `cargo test --workspace`, `cargo fmt --all -- --check`, and `cargo clippy --workspace --all-targets -- -D warnings`. Use a fresh `legacy-cpp/build`; never reuse root build directories. Remove these migration markers only at approved R-final cutover.
<!-- MIGRATION:END -->

## 1. How work is split

**AI agents write nearly all of the code**: production code, tests, fixtures, build files, and documentation drafts. **The maintainer** sets direction, approves interfaces, and reviews. The maintainer's time is the scarce resource, so:

- Work one **phase** per approved request. Complete its numbered tasks one at a time, in `PLAN.md` order. Keep each task small and independently reviewable.
- If a task needs more than ~400 changed lines of non-test code, split it into smaller reviewable changes within the phase.
- Prefer boring, readable code over clever code. Modern C++ idioms are welcome where they make code shorter and safer; no macro tricks, no template metaprogramming for its own sake.
- Every finished phase ends with one **review note** (section 7) covering all its tasks.
- Explain *why* in review notes, in plain language.

**Maintainer checkpoints** (agents stop and wait at each one):
1. **Interface gate:** stop where `PLAN.md` requires approval after the Architect proposes headers or module contracts.
2. **End of phase:** continue through all tasks in the approved phase without pausing between them. Stop at the end of the phase or earlier for an interface gate or another required maintainer decision.

## 2. Stack (decided)

| Layer | Choice |
|---|---|
| Language | **C++23** (latest standard supported by the toolchain; fall back to C++20 features only if the toolchain lacks something, and say so) |
| Platform | **Windows first** (Windows 10/11, x64). Linux comes later behind the same `ProcessBackend` interface |
| GUI | **Qt 6.11+** (Qt Quick / QML with C++ view-models). Install the MSVC 2022 64-bit kit via Qt Online Installer; 6.11.3 verified locally. |
| Core | Plain C++23 + Win32 API, **no Qt dependency** |
| Build | CMake (3.28+); Ninja by default |
| Toolchain | MSVC v143 from Visual Studio 2022 or Build Tools 2022, targeting x64. Scope MSVC flags to MSVC builds; Linux will use a separate toolchain. |
| Tests | Catch2 v3 for core, Qt Test / Qt Quick Test for view-models and QML |
| JSON | nlohmann/json via `FetchContent` |
| QR codes | a small vendored library (e.g. QR-Code-generator), added when task 13.x needs it |

New dependencies need maintainer approval (section 10).

## 3. Repository layout and ownership

```
core/include/stackpad/**   public headers (module contracts)
core/src/**                implementation
core/tests/**              Catch2 tests
cli/                       Qt-free command-line harness
app/                       Qt app: view-models (C++) and QML screens
app/tests/**               Qt tests
tests/fixtures/**          sample project folders and captured logs
tests/helpers/testhelper   tiny compiled helper program for process tests
docs/adr/**                decision records
docs/proposals/**          interface-change proposals
docs/review-notes/**       one note per finished phase
```

| Area | Rule |
|---|---|
| `core/include/**` | Drafted by the Architect, **approved by the maintainer at the interface gate, then frozen.** Later changes need a proposal in `docs/proposals/NNN-title.md` and approval. |
| `docs/adr/**` | Agents draft, maintainer accepts. |
| `PLAN.md`, `AGENTS.md`, `PROJECT_BRIEF.md` | Agents may tick `PLAN.md` checkboxes for fully finished tasks. Other edits require explicit maintainer direction. |
| `tests/fixtures/**` | Agents may add; never edit or delete existing fixtures without approval. |
| Everything else | Agents own it, within the TDD rules. |

## 4. Architecture rules

1. **Core is UI-free.** Modules: `detect` (stack detection), `process` (spawn, stop, stream), `logstore` (log files), `store` (JSON projects), `urlscan` (URL and Expo address extraction), `classify` (error-looking lines), `session` (ties the modules together for one project). Core never includes Qt headers and never prints directly; it returns data or calls injected callbacks.
2. **Dependencies point inward.** The Qt app depends on core, never the reverse. Core modules depend only on the public headers and the standard library. No module reaches into another module's `src/`.
3. **Process control is isolated** behind one interface (`ProcessBackend`). Unit tests use a fake backend where possible; a smaller set of integration tests uses real child processes via `testhelper`.
4. **Stopping is the hard part.** Commands like `npm run dev` spawn child processes of their own, so killing only the parent leaves orphans that keep holding ports. Each instance is assigned to its own **Job Object** with kill-on-close set, so the whole process tree ends together. Stop sequence: try a graceful stop first, wait a grace period, then `TerminateJobObject`. A GUI app has no console, so the graceful mechanism (e.g. Ctrl+Break to a new process group) is chosen in a short spike in task 6.2 and recorded in an ADR. A stop that leaves orphans holding ports is a bug.
5. **Threading:** process I/O runs on background threads; core delivers events through callbacks; the Qt layer marshals them to the UI thread. No Qt objects are touched from core threads.
6. **Secrets:** `.env` and environment values are never written to logs, test output, or review notes. The UI masks them by default.
7. **No network calls** in core or tests. Public sharing (tunnels) is out of scope until its own plan phase.
8. **Windows details live in one place** (the Windows backend and detection modules). Use `std::filesystem` for all paths (no hardcoded separators, handle spaces in paths). Tools like `npm`, `pnpm` and `yarn` are `.cmd` launchers on Windows, so commands are resolved or run through `cmd.exe /c`. Handle `\r\n` line endings and ANSI color codes when splitting output.
9. **QML stays thin.** Logic lives in C++ view-models that can be tested without a window. QML files contain layout, bindings, and styling only.

## 5. UI direction

The UI is a dark, dashboard-style desktop app: left sidebar navigation, rounded panels, tables with status pills, one accent color, monospace only for logs. The full visual spec is in `PROJECT_BRIEF.md` section 4. Define colors, spacing and radii once in a QML theme singleton (`Theme.qml`); no hardcoded colors elsewhere.

Buttons keep fixed dimensions for their shared variant or action slot; changing a label must not resize or shift a control. Size each variant for its longest current label and reuse it consistently. For UI copy, typography, or visual-cleanup work, load and follow the `de-slop` skill when available; do not install it without approval.

## 6. TDD rules (non-negotiable)

Every task follows **Red, Green, Refactor**, performed by different roles (section 7). Finish and verify each task before starting the next. Record evidence by task in the phase review note.

1. **Red:** write failing tests first from the task's acceptance criteria. Run them. They must fail *for the right reason* (missing behavior, not a typo or missing file). Record the failing output in the review note.
2. **Green:** write the *minimum* code that passes. No extra features, no speculative options.
3. **Refactor:** clean up with tests green. No behavior changes.
4. **Never weaken a test to make it pass.** If a test seems wrong, stop and say so in the review note.
5. **Never delete or skip a test** (`SKIP`, `DISABLED`, commenting out) without approval.
6. **Test against realistic inputs.** Detection and URL scanning use fixtures in `tests/fixtures/` that mirror real projects (Vite, Next.js, Expo, plain Node, monorepo) and captured real log output.
7. **Process tests use the compiled `testhelper` program** (built by CMake) with subcommands that print lines, exit with a code, ignore termination, or spawn a grandchild that sleeps. No `.sh` or `.bat` scripts, so tests are portable. Tests never depend on `npm`, the internet, or a specific port being free; use ephemeral ports.
8. **Flaky tests are bugs.** No `sleep(N)` guessing: poll with a timeout and a clear failure message.
9. **UI work is TDD too:** view-models are tested first. QML screens are covered by Qt Quick Test where practical, plus a short manual checklist in the review note for what cannot be automated.
10. After each task and before ticking its checkbox: full suite green, no warnings at the strict level set in task 1.1, nothing skipped.

## 7. Subagent workflow

The main agent is the **orchestrator**. It does not write production code itself. For each numbered task in the approved phase, it runs the task roles **in sequence** using the `Agent` tool. Give each role only the context listed below. Run the Architect at scheduled interface gates and the Explainer once at phase end.

For every provider, explicitly select a smaller chat model for subagents and use low reasoning effort when the launcher supports it. For OpenAI, prefer `openai/gpt-6-luna`, with `openai/gpt-6.1-terra` as fallback. For other providers, verify the exact smaller model ID before launching. Do not fall back to a flagship model without maintainer approval.

### Roles

**0. Architect** (interface gate only, where scheduled in `PLAN.md`)
- Input: the phase text in `PLAN.md`, `PROJECT_BRIEF.md`, existing headers.
- Allowed to edit: `core/include/**`, `docs/proposals/**`, `docs/adr/**` (drafts).
- Output: proposed headers and module contracts for the phase, with a short rationale. Then **stop for maintainer approval.**

**1. Test Author (Red)**
- Input: the phase and task text, relevant headers, section 6 of this file, existing fixtures.
- Allowed to edit: `core/tests/**`, `app/tests/**`, `tests/fixtures/**` (add only), `tests/helpers/**`.
- Forbidden: `core/src/**`, `app/` non-test code, `core/include/**`.
- Output: failing tests, the exact failing output, and a list of acceptance criteria each test covers.

**2. Implementer (Green)**
- Input: the phase and task text, the headers, the new tests (read-only).
- Allowed to edit: `core/src/**`, `app/` (non-test), build files.
- Forbidden: editing tests or public headers.
- Output: minimal implementation, all tests green, notes on any assumptions.

**3. Reviewer (read-only, fresh context)**
- Input: the diff only, the phase and task text, this file. It does NOT see the Implementer's reasoning.
- Allowed to edit: nothing. It reads code and runs tests.
- Checks: acceptance criteria met, tests assert behavior rather than implementation, edge cases, leaks, orphan processes, threading mistakes, secret leakage, scope creep, boundary violations.
- Output: verdict (`approve` or `changes requested`) with numbered findings.

**4. Explainer**
- Input: the final diff and the Reviewer's findings.
- Allowed to edit: `docs/review-notes/NNN-phase-<phase-id>.md` only.
- Output: one phase review note (template below), with evidence for each task.

### Loop

```
for the approved phase in PLAN.md:
  for each unfinished numbered task, in order:
    1. Test Author writes tests. Orchestrator runs them and verifies the expected Red failure.
    2. Implementer makes them pass and refactors. Orchestrator runs the full suite itself.
    3. Reviewer reviews the task diff.
         "changes requested": back to the Implementer (max 2 rounds), then verify and re-review
         tests need changing: back to step 1
    4. Once approved and green, record evidence and immediately tick this task in PLAN.md.
    5. Start the next task without waiting for another prompt.
  Explainer writes one phase review note. Stop at the phase checkpoint.
```

Never substitute a subagent's test report for the orchestrator's own run. If a numbered task is split into smaller changes, verify each change before moving on and tick the task only when all its changes pass review and tests. Required maintainer approval gates still apply.

### Parallelism

Run editing roles in sequence. Parallel subagents are allowed only for read-only exploration, research, or review.

### Review note template (`docs/review-notes/NNN-phase-<phase-id>.md`)

```
# Phase <phase id>: <title>
## What changed (3-5 lines, plain language)
## Why it is built this way (the design choice and the alternative not taken)
## Tests by task: what they prove, and what they do NOT prove
## Red evidence by task (failing output before implementation)
## Reviewer findings and how each was resolved
## Manual check (UI tasks: what to look at and what it should show)
## Things to look at first (max 3)
## Open questions
```

## 8. Commands

On Windows, build from the **x64 Native Tools Command Prompt for VS 2022**. `cl` must report `for x64`. Core builds do not require Qt. The first configure downloads nlohmann/json and fetches Catch2 with Git if tests are enabled. The tests run offline.

```
cmake -S . -B build -G Ninja -DCMAKE_BUILD_TYPE=Debug
cmake --build build
ctest --test-dir build --output-on-failure
```

## 9. Git workflow

- Start from a clean `main` and create one branch for the requested phase, e.g. `phase-2-detect`. Keep phase work on that branch.
- After creating the branch, run the `grilling` (Grill Me) skill with the maintainer before starting each new phase. Review the phase in `PLAN.md`, ask about unresolved scope, design, and acceptance criteria in rounds, and wait for the maintainer to confirm the agreed scope before drafting interfaces or writing tests or code. This does not replace any later approval gate.
- Only the maintainer stages and commits. Agents never stage, commit, amend, or push. Keep Red-before-Green verification and record both results in the phase review note; do not create test commits.
- When work is finished, report the branch and leave it checked out. After the maintainer commits and explicitly asks to merge, verify the working tree is clean, switch to `main`, and fast-forward with `git merge --ff-only`. If it cannot fast-forward, stop and ask. The maintainer pushes.
- Keep build output, runtime logs, `.env` files, and machine-specific paths out of version control.

## 10. When to stop and ask

Stop and ask the maintainer (do not guess) if:
- a public header or module boundary needs to change,
- a task is ambiguous or its acceptance criteria conflict,
- a test seems wrong,
- you are about to add a dependency,
- the work would exceed the task's scope or size limit,
- anything touches security (secrets, network exposure, terminating processes outside our own jobs).

## 11. Definition of done (per phase)

- [ ] Each task's tests written first and seen failing for the right reason
- [ ] Full suite green, no warnings, nothing skipped
- [ ] Reviewer approved
- [ ] Phase review note written
- [ ] No public headers, existing fixtures, or plan text changed without approval
- [ ] Each task's checkbox ticked in `PLAN.md` as soon as it passed tests and review; phase checkpoint applied
