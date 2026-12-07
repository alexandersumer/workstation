---
name: strengthen-tests
description: Strengthen regression coverage by reviewing production behavior, validating test gaps, editing tests, and proving realistic bugs are caught. Supports diff-derived changes and explicitly scoped existing behavior.
---

# Strengthen Tests

Review and strengthen tests directly in this session, then make the improvements in the workspace. An improvement may add, strengthen, consolidate, or delete tests, and each must catch a named realistic bug better than before.

1. **Find the target.** If `$ARGUMENTS` names a behavior, contract, test, file, or subsystem, that is explicitly scoped existing behavior, even without a diff. Otherwise use the effective diff: `git diff <base>` plus untracked files, where `<base>` is the merge base with the requested base, a valid `origin/HEAD`, or the sole `origin/main` or `origin/master`. If no base is unambiguous, say so and use `HEAD`. If the diff is empty or only generated, formatting, or version bumps, stop with `no test changes justified` and one reason.

2. **Read production code first, then find the seam.** Name the observable behaviors, public entry points, and failure paths before editing. Read every `CLAUDE.md`, `AGENTS.md`, or `REVIEW.md` in an ancestor directory of a scoped file. When no nearby tests exist, find the harness from sibling modules and build config and add the first focused test; missing tests are not a reason to stop.

3. **Collect candidates** in four passes:
   - **Behavior coverage**: public behavior or contracts not exercised through a real entry point.
   - **Failure and edge cases**: empty and boundary inputs, wrong errors, missing awaits, stale caches, retries, auth bypass, schema drift.
   - **Assertion strength**: weak assertions, snapshots that hide the outcome, tests that pass with swapped arguments or the wrong branch.
   - **Maintainability**: over-mocking, implementation coupling, unrealistic fixtures, tests dominated by stronger public-path coverage.

4. **Keep only candidates that catch a named bug.** For an addition, name the bug, the gap, and the public path. For a deletion, name the retained test that catches the same bug through an equal or stronger path. Drop tests that only raise coverage, prove mocks, duplicate stronger tests, or pin wording and private details that are not a public contract.

5. **Implement every kept improvement** at the narrowest seam. Assert exact observable outcomes, not private fields or mock call order.

6. **Prove the new tests catch their bugs.** Use safe fail-then-pass proof for each new or materially strengthened test: break the production code with one small realistic change, run the test and confirm it fails for the expected reason, then restore. Tests that guard the same code can share one break. Never overwrite the user's uncommitted edits: note `git status` and the diff first, and if the file has user changes, break a temporary copy instead. Restore the exact pre-proof state and confirm the status and diff match. Skip the proof for deletions and pure consolidations. A clean pass alone is not proof; if the break is unsafe, say so and do not claim the test catches the bug.

7. **Report** one line per touched test:

   `<file>::<test> — catches <bug> via <public path> — fails on <break>, passes restored`
   `<file>::<test> — covers <behavior>; catch not proven — <reason>`
   `<file>::<test> — removed as <redundant|low-value>; covered by <test>`

   With no kept candidates, output `no test changes justified` and the reviewed surface in one sentence. If the surface is too large to review, say `Review limited` and name what was not covered.

Never weaken, skip, delete, or baseline a check to get green.

## Optional independent review

Only when the user asks for a broad coverage audit or independent reviewers: use the harness's native subagents as fresh-context reviewers, giving each only the scope, relevant code excerpts, harness details, and conventions. Treat their output as candidates and validate each yourself before editing. If a reviewer fails, say so and continue directly.
