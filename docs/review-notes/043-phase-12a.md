# Phase 12A: Responsive UI polish

## What changed
12A.1–12A.3 refine shared buttons, project list behavior, and Add Project layout against the reference intent.
12A.4 tightens Project Detail geometry, responsive action layout, CPU precision, and log viewer sizing.
12A.5 polishes shell typography and validates compact/short-height layouts.
Copy audit retained the expected empty-state heading; typography and consistency improved without placeholders or fabricated proof.

## Why it is built this way
Responsive geometry and fixed action slots prevent clipping and shifting as labels or workspace size change. Compact layouts address constrained windows directly rather than relying on the normal workspace geometry. `figma-images` contains no PNG exports, so visual changes were validated with Qt Quick tests and available live UI inspection, not side-by-side pixel comparison.

## Tests by task: what they prove, and what they do NOT prove
12A.1 tests prove fixed-width button variants stay stable across labels; they do not prove sizing for future labels or every display scale.
12A.2 tests prove project removal state, metrics/actions, no-match behavior, and column sizing; they do not prove fidelity against unavailable reference exports.
12A.3 tests prove Add Project geometry and sidebar sizing at tested layouts; they do not prove pixel-perfect Figma fidelity.
12A.4 tests prove detail metrics, action containment, column bounds, and independent log-viewer sizing; they do not prove every native window/display configuration or pixel-perfect reference matching.
12A.5 tests prove Add Project and Detail geometry at tested compact/short-height and normal sizes; they do not prove every possible workspace size or pixel-perfect Figma fidelity.
De-slop audit scores (before → after): Copy clarity 8→8 (clear copy retained); Authenticity 9→9 (no fabricated claims); Readability 5→8 (small shell/detail text enlarged); Visual restraint 8→8 (no decorative filler added); Consistency/polish 5→9 (shared sizing and layout behavior improved). Total: 35→42.
Final CTest: 132/132 passed, no skips or warnings. MSVC x64 build passed.

## Red evidence by task
- 12A.1: 13 passed, 1 failed: `Button` lacked the fixedWidth variant.
- 12A.2: 9 passed, 6 failed: missing removal state, metrics, actions, no-match handling, and column sizing.
- 12A.3: 9 passed, 1 failed: Add Project visual gaps relative to reference.
- 12A.4: initial Red 13 passed, 4 failed (CPU precision, column bounds, dynamic action, second log viewer); follow-up Red 17/2 plus Logs 3/1; action-containment Red 18/1. Native Windows Red 19/1 exposed `instancePortLink_web-id` text exceeding its 74px content area; widening the Open slot to 92px and action group to 262px (three 2px gaps) resolved it. Earlier geometry tests exposed minimum-size table overflow and normal-workspace `logList` height -16; compact/short-height layout resolved both. Final native Windows Detail QML 20/20 and CTest Detail 20/20.
- 12A.5: Add Project Red 10/1 (sidebar 11px), then 11/11. Detail geometry Red 19/1 at minimum workspace (table overflow); later normal-workspace logList height was -16, fixed with compact/short-height layout. Final Detail 20/20.

## Reviewer findings and how each was resolved
Reviewers approved all tasks; final review approved the 92px Open slot and 262px action group with three 2px gaps, finding no defects. A native metric discrepancy was traced to the `instancePortLink_web-id` text exceeding its 74px content area and resolved by the width increase. Two earlier complete runs had opaque `qt_project_list_view_model` failures after about 27 seconds. An isolated run passed 5/5 on repeat; latest full CTest passed 132/132. The intermittent full-suite failure remains unexplained and unfixed.

## Manual check
- Inspected live empty Projects view at 760×520, 1100×720, and 1440×900; no clipping observed.
- Add Project 11/11; native Windows Detail QML 20/20; CTest Detail 20/20; latest full CTest 132/132.
- No side-by-side reference comparison was possible because `figma-images` has no PNG exports.

## Things to look at first
- `app/qml/ProjectDetail.qml` compact/short-height layout and action group.
- Shell and Add Project typography.
- Empty-state heading retained: `A good day to build something.`

## Open questions
Reference PNG exports are unavailable, so pixel-level comparison remains open. The generic empty-state heading was retained because the screen/reference test expects it; verify against the reference when its asset becomes available.
