# AGENTS.md

Read this file before editing StackPad. Read `PLAN.md` for phases and acceptance criteria; read `PROJECT_BRIEF.md` for product and UI decisions.

Load the `chisle` skill and use the Chisle plugin when available. Apply both to concise communication and minimal code without cutting tests, validation, or review evidence. If neither is available, follow the same principles manually; do not install tooling without approval.

## 0. Know your role first

- **Worker:** your prompt starts with `Role:`. Do only that role and its task. Never delegate, change branches, commit, push, or tick `PLAN.md`. If blocked, report it and end.
- **Orchestrator:** any other prompt that asks you to preflight, run, or resume the plan. Load the `tdd-loop` skill and follow it with the project rules below. If the skill is unavailable, stop and say so.

Delegate TDD roles through OpenCode's built-in subagent tool in the current session. Set the `model` argument for every call using section 7. Start a fresh subagent for each role with a `Role:` brief, allowed write paths, acceptance criteria, and required evidence. Run editing roles one at a time and independently verify their results. This replaces the `tdd-loop` skill's separate `opencode run` commands and CLI-worker preflight. If native delegation is unavailable, report the blocker rather than launching another OpenCode process.

## 1. How work is split

**AI agents write nearly all of the code**: production code, tests, fixtures, build files, and documentation drafts. **The maintainer** sets direction, approves interfaces, and reviews.

- Prefer straightforward Rust. Production code returns or handles typed errors; no `unwrap()` or `expect()`. Every `unsafe` block needs a local safety comment and reviewer approval.
- Explain *why* in review notes, in plain language.
- Routine additive controller and IPC changes within a planned phase do not need a proposal.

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
.orchestrator/              local loop state, never committed
```

| Area | Rule |
|---|---|
| Public core and desktop IPC contracts | Keep existing callers compatible. Breaking changes need an approved proposal. |
| `docs/adr/**` | Agents draft, maintainer accepts. |
| `PLAN.md`, `AGENTS.md`, `PROJECT_BRIEF.md` | The orchestrator may tick finished tasks and move completed phases in `PLAN.md` as described in section 11. Other edits need explicit maintainer direction. |
| `tests/fixtures/**` | Agents may add; never edit or delete existing fixtures without approval. |
| Everything else | Agents own it, within the TDD rules. |

## 4. Architecture rules

1. **Core is UI-free.** `detect`, `process`, `logstore`, `store`, `urlscan`, `classify`, and `session` own detection, process control, logs, persistence, URL extraction, classification, and project coordination. Core returns data and emits events; the CLI owns terminal output.
2. **Dependencies point inward.** The app and CLI depend on core. Core uses the standard library and approved dependencies, with no Tauri dependency.
3. **Process control is isolated** behind one interface (`ProcessBackend`). Unit tests use a fake backend where possible; a smaller set of integration tests uses real child processes via `testhelper`.
4. **Own the entire process tree.** Assign each instance to a kill-on-close Job Object before the process resumes. Follow [ADR-011](docs/adr/011-windows-graceful-stop.md) for targeted Ctrl+Break and the bounded owned-job fallback. A stop that leaves orphans holding ports is a bug.
5. **Threading:** core uses standard background threads and channels for process I/O and owned events. The app owns sessions across screen changes and forwards state to the webview through Tauri.
6. **Secrets:** `.env` and environment values are never written to logs, test output, review notes, worker prompts, or loop state. The UI masks them by default.
7. **No network calls** in core or tests. Public sharing (tunnels) is out of scope until its own plan phase.
8. **Windows process details stay in the backend.** Use `Path`/`PathBuf`/`OsStr`; preserve spaces and Unicode and use the existing `.cmd` resolution and argument handling. Process readers handle CRLF and LF; URL and classification logic account for ANSI output.
9. **Keep the frontend thin.** Use the Rust app controller for state and validation; TypeScript renders snapshots and invokes typed commands. Validate IPC inputs at the boundary.

## 5. UI direction and verification

**Design reference:** Before editing UI, open [StackPad UI.fig](docs/StackPad%20UI.fig) in OpenPencil. It is the approved Ember reference and takes precedence over the written brief. Define shared colors, spacing, and radii in `app/ui/src/theme.css` and reuse them.

**Design sync:** For every UI change in the app, update the affected screens and states in `docs/StackPad UI.fig` using OpenPencil in the same change. Verify the saved file matches the app before marking the task done.

**Visual parity:** before editing UI, open the relevant screens. Aim for an exact match of layout, alignment, spacing, typography hierarchy, and control states at 1440×900. Style new elements after the closest reference pattern. Where exact parity conflicts with readability, keyboard access, or working controls, keep those. Verify fit at the minimum and normal window sizes in `app/tauri.conf.json`. Fix every remaining difference or list it in the review note with its reason.

Buttons keep fixed dimensions for their shared variant or action slot; changing a label must not resize or shift a control. Size each variant for its longest label. For UI copy, typography, or visual cleanup, load the `de-slop` skill when available.

**Native UI preview:** At the end of each UI task and before closing a phase, inspect a fresh build with `agent-desktop`. Check the changed controls in the visible window at normal and minimum sizes; smoke-check Projects if the phase has no UI changes. Load its skill, run `agent-desktop status`, and verify headlessly unless the maintainer asks for headed mode. Use an isolated app profile. Record screenshots or measurements and any blocked checks.

**Phase-end real-stack check:** try the app against the different stacks in `C:\Users\sayan\Documents\Larp`.

- Work on copies in a scratch folder outside the repo. Never modify the originals.
- Never print or record `.env` values.
- Package installs and network access need approval.
- Stop only processes you started, and verify their ports are free afterwards.
- This is a manual check. Automated tests never depend on these folders.

Close the app, terminals, and Chromium instances you started, including on failure. Leave user-opened sessions alone.

Defects found in either check go back through the loop, starting with a failing test where one is practical.

## 6. TDD rules (non-negotiable)

Every task uses separate Test Author, Implementer, and Reviewer roles. Follow `tdd-loop` for the role handoffs, using the built-in subagents in section 0. Record these gates in `.orchestrator/state.md`:

1. **Red — reproduce missing behavior.** Start with acceptance tests. The orchestrator runs the exact target, confirms the intended tests ran and failed at the expected assertions, and records the command, count, exit code, and failure. Compile errors, broken fixtures, and zero selected tests are not Red. If a signature is needed, the Implementer adds an empty stub first. Record passing characterization tests as such.
2. **Yellow — implement and verify the slice.** Freeze the Red tests. The Implementer makes the minimum behavior change and refactors only while tests pass. The orchestrator independently reruns the focused tests and checks that the implementation diff left tests and existing fixtures intact. Yellow stays unticked while any check, review, or approval is outstanding.
3. **Green — verify and close the task.** The orchestrator runs every command in section 8 on the final snapshot, with no warnings or skipped tests. The independent Reviewer approves the diff against the acceptance criteria. Record the verdict and evidence, then tick the task. Any fix after review needs fresh verification and re-review.

Snapshot before Red, after the Test Author, and after the Implementer. Use a temporary Git index so snapshots include untracked files without touching the real index. Compare each worker's changes to its allowed paths. Record approvals, remaining checks, review rounds, and blockers. Work one task at a time; split large changes into reviewable slices. Start the next authorized step after a gate passes.

- **Never weaken, delete, or skip a test** to make it pass. If a test needs correction, follow section 10 and keep the original acceptance criteria.
- **Use realistic, deterministic tests.** Detection and URL scanning use representative projects and captured logs. Exercise both orderings of a race through the production side-effect path. Use gates and bounded condition waits instead of fixed sleeps.
- **Process tests use the Cargo-built `stackpad-testhelper`.** Rebuild it before tests that launch its executable directly. Tests never depend on `npm`, the internet, or a fixed free port. Generate temporary launcher shims only to test Windows `.cmd` handling.
- **UI work is TDD too.** Test the Rust controller first. For browser checks, use a fresh frontend build, exercise real UI handlers with mocked IPC where needed, and assert visible behavior and forbidden side effects. Label DOM-shim evidence separately from browser or native evidence.
- **Close test-created terminal tabs and windows immediately when each run ends**, including launch errors and cancellations. Inventory windows before a run that can open them and verify cleanup before retrying, moving on, or reporting. Leave unrelated tabs and windows alone.

## 7. Loop settings

- End phase: whatever the maintainer's request names.
- **Worker models:** Use `openai/gpt-6-luna` for every subagent role, including review. If Luna is unavailable or rate-limited, use `openai/gpt-6.1-terra`. Verify exact IDs in the model catalog and pass the selected ID explicitly; never inherit the orchestrator's model. If neither is available, report the blocker. Sol or any other model requires explicit maintainer approval.
- Tests live in `crates/**/tests/`, `app/tests/`, `tests/fixtures/`, and `tests/helpers/`. Inline `#[cfg(test)]` code belongs to the Test Author; check that the Implementer left it unchanged.
- Review notes: `docs/review-notes/NNN-phase-<phase-id>.md`.
- Phase-end checks: both checks in section 5.

## 8. Commands

See [README.md](README.md) for prerequisites and desktop commands. Run from the repository root:

```powershell
cargo test --workspace --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo +1.90.0 check --workspace --all-targets --locked
```

## 9. Git permissions

- **Branches:** one per phase, from `main`, e.g. `phase-15-env-onboarding`. Preflight drafts may be carried onto the first branch.
- **Commit:** granted at phase end, under the maintainer's configured identity.
- **Merge:** granted, `git merge --ff-only` into `main`.
- **Push (temporary):** granted for `origin main` only, at phase end.
- Keep build output, logs, `.env` files, `.orchestrator/`, and machine-specific paths out of commits.

## 10. When to stop and ask

- a breaking public contract change or a critical architecture decision,
- an explicit approval gate in PLAN.md,
- an ambiguous task or conflicting acceptance criteria,
- a test that seems wrong, or a test or existing fixture that must be changed or removed,
- a new dependency, package install, or network access beyond model calls and the section 1 and 9 git commands,
- work beyond the task's scope,
- anything touching security (secrets, network exposure, terminating processes outside our own jobs),
- user data that would be deleted or migrated,
- two failed review or fix rounds,
- the same environment or tool failure twice,
- uncommitted changes you cannot account for, or a git state you cannot explain.

## 11. Definition of done

**Per task:** Red, Yellow, and Green gates in section 6 recorded; checkbox ticked only after Green.

**Per phase:** after all tasks and maintainer gates are complete, record the UI and real-stack checks and write the review note. Before committing, fast-forwarding into `main`, and pushing, the orchestrator replaces the finished phase section with a row in the **Completed phases** table in `PLAN.md` and links its review note. Changes to public contracts, existing fixtures, or other plan text require approval.
