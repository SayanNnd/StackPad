# AGENTS.md

Read this file before editing StackPad. Read `PLAN.md` for the approved phase and its acceptance criteria; read `PROJECT_BRIEF.md` for product and UI decisions.

Load the `chisle` skill and use the Chisle plugin when available. Apply both to concise communication and minimal code without cutting tests, validation, or review evidence. If neither is available, follow the same principles manually; do not install tooling without approval.

## 1. How work is split

**AI agents write nearly all of the code**: production code, tests, fixtures, build files, and documentation drafts. **The maintainer** sets direction, approves interfaces, and reviews. The maintainer's time is the scarce resource, so:

- Work one **phase** per approved request. Complete its numbered tasks one at a time, in `PLAN.md` order. Keep each task small and independently reviewable.
- If a task needs more than ~400 changed lines of non-test code, split it into smaller reviewable changes within the phase.
- Prefer straightforward Rust. Production code returns or handles typed errors; no `unwrap()` or `expect()`. Every `unsafe` block needs a local safety comment and reviewer approval.
- Every finished phase ends with one **review note** (section 7) covering all its tasks.
- Explain *why* in review notes, in plain language.

**Maintainer checkpoints** (agents stop and wait at each one):
1. **Critical decisions:** ask only when a change needs maintainer direction, such as new dependencies, security-sensitive behavior, breaking public contracts, or an explicit approval gate in `PLAN.md`. Routine additive controller and IPC changes within an approved phase do not require a proposal.
2. **End of phase:** continue through all tasks in the approved phase without pausing between them. Stop at the end of the phase or earlier for an interface gate or another required maintainer decision.

## 2. Stack (decided)

| Layer | Choice |
|---|---|
| Language | **Rust 2024**, stable; minimum supported Rust version **1.90** |
| Platform | **Windows first** (Windows 10/11, x64). Linux comes later behind the same `ProcessBackend` interface |
| GUI | Tauri v2 and WebView2; TypeScript, HTML, CSS, and Vite |
| Core | UI-free Rust library; Win32 APIs via `windows-sys` |
| Build | Cargo workspace and locked npm dependencies for the desktop frontend |
| Toolchain | `x86_64-pc-windows-msvc` with Visual Studio 2022 or Build Tools 2022 |
| Tests | Cargo unit and integration tests; browser and native WebView2 checks for UI behavior |
| JSON | `serde` and `serde_json` |

New dependencies need maintainer approval (section 10).

## 3. Repository layout and ownership

```
crates/stackpad-core/src/   core implementation and public contracts
crates/stackpad-core/tests/ core integration tests
crates/stackpad-cli/        command-line harness and tests
app/src/, app/tests/        desktop controller, IPC, and tests
app/ui/                     HTML, TypeScript, and CSS
tests/fixtures/             sample projects and captured logs
tests/helpers/testhelper/   compiled process-test helper
docs/adr/                   decision records
docs/proposals/             interface-change proposals
docs/review-notes/          one note per finished phase
```

| Area | Rule |
|---|---|
| Public core and desktop IPC contracts | Keep existing callers compatible. Draft a proposal only when a critical decision requires maintainer approval. |
| `docs/adr/**` | Agents draft, maintainer accepts. |
| `PLAN.md`, `AGENTS.md`, `PROJECT_BRIEF.md` | Agents may tick `PLAN.md` checkboxes for fully finished tasks. Other edits require explicit maintainer direction. |
| `tests/fixtures/**` | Agents may add; never edit or delete existing fixtures without approval. |
| Everything else | Agents own it, within the TDD rules. |

## 4. Architecture rules

1. **Core is UI-free.** `detect`, `process`, `logstore`, `store`, `urlscan`, `classify`, and `session` own detection, process control, logs, persistence, URL extraction, classification, and project coordination. Core returns data and emits events; the CLI owns terminal output.
2. **Dependencies point inward.** The app and CLI depend on core. Core uses the standard library and approved dependencies, with no Tauri dependency.
3. **Process control is isolated** behind one interface (`ProcessBackend`). Unit tests use a fake backend where possible; a smaller set of integration tests uses real child processes via `testhelper`.
4. **Own the entire process tree.** Assign each instance to a kill-on-close Job Object before the process resumes. Follow [ADR-011](docs/adr/011-windows-graceful-stop.md) for targeted Ctrl+Break and the bounded owned-job fallback. A stop that leaves orphans holding ports is a bug.
5. **Threading:** core uses standard background threads and channels for process I/O and owned events. The app owns sessions across screen changes and forwards state to the webview through Tauri.
6. **Secrets:** `.env` and environment values are never written to logs, test output, or review notes. The UI masks them by default.
7. **No network calls** in core or tests. Public sharing (tunnels) is out of scope until its own plan phase.
8. **Windows process details stay in the backend.** Use `Path`/`PathBuf`/`OsStr`; preserve spaces and Unicode and use the existing `.cmd` resolution and argument handling. Process readers handle CRLF and LF; URL and classification logic account for ANSI output.
9. **Keep the frontend thin.** Use the Rust app controller for state and validation; TypeScript renders snapshots and invokes typed commands. Validate IPC inputs at the boundary.

## 5. UI direction

Use the dark desktop dashboard in [the visual brief](PROJECT_BRIEF.md#4-visual-direction). Define shared colors, spacing, and radii in `app/ui/src/theme.css` and reuse them across screens.

**Visual parity:** Before editing UI, open the relevant exports in `figma-images/`. Match their layout, alignment, spacing, typography hierarchy, and control states at the 1440×900 reference size. Style new elements after the closest reference pattern and reuse existing components and theme tokens. Preserve readability, keyboard access, and working controls where exact parity conflicts.

Compare rendered screens and affected states with the exports at 1440×900; verify fit and controls at the minimum and normal window sizes in `app/tauri.conf.json`. Record screenshots or measurements and intentional deviations in the phase review note.

Before closing every phase, use `agent-desktop` to inspect the running app and verify the appearance and controls of affected screens (smoke-check Projects if the phase has no UI changes). Load its skill, run `agent-desktop status`, and verify headlessly unless the maintainer explicitly requests headed mode. Record screenshots or measurements and any blocked checks in the phase review note. Use an isolated profile and synthetic inputs. Close the app, terminals, and Chromium instances you started, including on failure. Leave user-opened sessions alone unless the maintainer explicitly requests cleanup.

Buttons keep fixed dimensions for their shared variant or action slot; changing a label must not resize or shift a control. Size each variant for its longest current label and reuse it consistently. For UI copy, typography, or visual-cleanup work, load and follow the `de-slop` skill when available; do not install it without approval.

## 6. TDD rules (non-negotiable)

Every task follows **Red, Green, Refactor**, performed by different roles (section 7). Finish and verify each task before starting the next. Record evidence by task in the phase review note.

1. **Red:** write failing tests first from the task's acceptance criteria. Run them. They must fail *for the right reason* (missing behavior, not a typo or missing file). Record the failing output in the review note.
2. **Green:** write the *minimum* code that passes. No extra features, no speculative options.
3. **Refactor:** clean up with tests green. No behavior changes.
4. **Never weaken a test to make it pass.** If a test seems wrong, stop and say so in the review note.
5. **Never delete or skip a test** (`SKIP`, `DISABLED`, commenting out) without approval.
6. **Test against realistic inputs.** Detection and URL scanning use fixtures in `tests/fixtures/` that mirror real projects (Vite, Next.js, Expo, plain Node, monorepo) and captured real log output.
7. **Process tests use the Cargo-built `stackpad-testhelper`** for output, exit, and process-tree cases. Tests never depend on `npm`, the internet, or a specific port being free; use ephemeral ports. Generate temporary launcher shims only where testing Windows `.cmd` handling requires them.
8. **Flaky tests are bugs.** No `sleep(N)` guessing: poll with a timeout and a clear failure message.
9. **UI work is TDD too:** test the Rust controller first. Cover frontend behavior with browser checks where practical, and document native WebView2 checks in the phase note.
10. After each task and before ticking its checkbox: full suite green, no warnings at the strict level set in task 1.1, nothing skipped.
11. **Clean up test windows immediately.** Record which windows the test run opens. On failure, timeout, or cancellation, close its app and terminal windows, including Windows Terminal launch-error windows, before retrying or moving on. Verify they are gone; leave unrelated windows alone.

## 7. Subagent workflow

The main agent is the **orchestrator**. It does not write production code itself. For each numbered task in the approved phase, it runs the task roles **in sequence** using the `Agent` tool. Give each role only the context listed below. Run the Architect at scheduled interface gates and the Explainer once at phase end.

For every provider, explicitly select a smaller chat model for subagents and use low reasoning effort when the launcher supports it. For OpenAI, prefer `openai/gpt-6-luna`, with `openai/gpt-6.1-terra` as fallback. For other providers, verify the exact smaller model ID before launching. Do not fall back to a flagship model without maintainer approval.

### Roles

**0. Architect** (interface gate only, where scheduled in `PLAN.md`)
- Input: the phase text in `PLAN.md`, `PROJECT_BRIEF.md`, existing contracts.
- Allowed to edit: `docs/proposals/**`, `docs/adr/**` (drafts).
- Output: proposed API or IPC contracts with a short rationale. Then **stop for maintainer approval.**

**1. Test Author (Red)**
- Input: the phase and task text, relevant contracts, section 6 of this file, existing fixtures.
- Allowed to edit: integration tests under `crates/**/tests/` and `app/tests/`, `#[cfg(test)]` code, `tests/fixtures/**` (add only), and `tests/helpers/**`.
- Forbidden: production code and public contracts.
- Output: failing tests, the exact failing output, and a list of acceptance criteria each test covers.

**2. Implementer (Green)**
- Input: the phase and task text, approved contracts, and the new tests (read-only).
- Allowed to edit: production code under `crates/` and `app/`, and build files.
- Forbidden: editing tests or changing frozen contracts without approval.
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

See [README.md](README.md) for prerequisites and desktop commands. Run from the repository root:

```powershell
cargo test --workspace --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo +1.90.0 check --workspace --all-targets --locked
```

## 9. Git workflow

- Start from a clean `main` and create one branch for the requested phase, e.g. `phase-2-detect`. Keep phase work on that branch.
- After creating the branch, run the `grilling` (Grill Me) skill with the maintainer before starting each new phase. Review the phase in `PLAN.md`, ask about unresolved scope, design, and acceptance criteria in rounds, and wait for the maintainer to confirm the agreed scope before drafting interfaces or writing tests or code. This does not replace any later approval gate.
- Only the maintainer stages and commits. Agents never stage, commit, amend, or push. Keep Red-before-Green verification and record both results in the phase review note; do not create test commits.
- When work is finished, report the branch and leave it checked out. After the maintainer commits and explicitly asks to merge, verify the working tree is clean, switch to `main`, and fast-forward with `git merge --ff-only`. If it cannot fast-forward, stop and ask. The maintainer pushes.
- Keep build output, runtime logs, `.env` files, and machine-specific paths out of version control.

## 10. When to stop and ask

Stop and ask the maintainer (do not guess) if:
- a public contract needs a breaking change or a module boundary needs a critical architecture decision,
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
- [ ] Phase-end `agent-desktop` verification recorded (section 5)
- [ ] No public contracts, existing fixtures, or plan text changed without approval
- [ ] Each task's checkbox ticked in `PLAN.md` as soon as it passed tests and review; phase checkpoint applied
