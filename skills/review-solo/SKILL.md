---
name: review-solo
description: Direct review without subagents of code changes, or of a design, plan, architecture proposal, existing module, API boundary, or data model. Use for ordinary, direct, inline, single-agent, or no-subagent review. Use review-deep when the user asks for deep, thorough, multi-agent, high-confidence, or heavyweight review.
---

# Review Solo

Review directly in this session without subagents. Hold the same bar as the deep reviews: every finding is validated against concrete code, behavior, or conventions.

For a remote PR, read the diff and source at its exact head through the provider or Git objects. Reuse a matching checkout. Create a dedicated review worktree only if verification needs one.

1. **Resolve the target.** When `$ARGUMENTS` or the conversation names a plan, spec, architecture doc, module, subsystem, or API rather than a change, review it as a **design target**. Otherwise review the effective diff: `git diff <base>` plus untracked files, where `<base>` is the merge base with the requested base or PR destination, a valid `origin/HEAD`, or the sole `origin/main` or `origin/master`. If no base is unambiguous, say so and use `HEAD`. For an explicit staged-only or commit-specific request, use that diff. If the diff is empty and no design target is named, stop with a one-line note. Scale depth to risk.

2. **Read conventions and real context.** Read every `CLAUDE.md`, `AGENTS.md`, or `REVIEW.md` in an ancestor directory of a scoped file. Read only enough surrounding code to understand the entry points, callers, state changes, contracts, tests, and failure paths you need to validate findings. For a design target, also read relevant `CONTEXT.md` and `docs/adr/**` so you do not invent names or re-litigate decisions.

3. **Collect candidates** with a concrete root cause and plausible impact or future change cost. For a diff, run five passes:
   - **Correctness**: logic errors, wrong returns, violated contracts, stale state, wrong ordering.
   - **Failure modes**: boundary inputs, races, swallowed errors, misleading errors, missing diagnostics, noisy logs, leaks, partial failures.
   - **Security**: injection, auth gaps, secrets in logs, unsafe deserialization, missing validation, trust-boundary mistakes.
   - **Conventions**: rules scoped to changed files that a linter does not catch; tests that add maintenance cost without catching a realistic regression.
   - **Design**: hard-to-reverse decisions the diff makes, such as persisted formats, contract ownership, module boundaries, state lifecycle, or reliance on another component's internals. Collect nothing when it makes none.

   For a design target, run four passes instead:
   - **Boundaries and ownership**: wrong seams, leaked decisions, misplaced responsibility, one change needing edits in many places.
   - **Domain and invariants**: collapsed concepts, invalid states, repeated policy, unclear data ownership.
   - **Evolution and operability**: migration and rollback risk, compatibility, concurrency and idempotency, observability and error model.
   - **Simplicity**: shallow wrappers, pass-through APIs, configuration sprawl, layers that fail the deletion test (removing them makes complexity vanish instead of spreading to callers).

4. **Validate every candidate yourself.** Confirm it with a triggering input, execution path, violated rule, or targeted command. For a design candidate, show the decision, what makes it costly to reverse, and a cheaper option available now. Drop anything you cannot demonstrate. Never keep a finding because it sounds plausible or sophisticated.

5. **Report.** Dedupe by root cause and rank Critical, High, Medium, Low. Give each issue one short paragraph: severity, `path:line` or artifact section, what is wrong, why it matters, and the minimal fix or design move. For a design target, say so when the cheapest good design is no change. If the surface is too large to validate, say `Review limited` and name what was not covered. With no findings, say so in one line and name the reviewed surface. A review-only request ends with the findings; continue already-authorized implementation in scope.

Never approve, never merge, never invent line numbers. Do not use subagents.
