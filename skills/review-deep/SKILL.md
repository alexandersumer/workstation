---
name: review-deep
description: Heavyweight review using fresh-context Reviewer candidate generation and direct validation by this agent, for code changes (PRs, diffs, branches, staged, unstaged, or untracked changes) or for a design, plan, architecture proposal, existing module, API boundary, or data model. Use when the user asks for deep, thorough, multi-agent, high-confidence, or heavyweight review. Use review-solo for ordinary direct single-agent review.
---

# Review Deep

Fresh-context Reviewers generate candidates because session history biases them toward the author's framing. Use the current harness's native managed subagent mechanism. If no native managed mechanism can provide separate fresh contexts and collect a terminal result from each, review directly and name the missing coverage. Reviewer output is candidate evidence, not authority. This agent owns validation and final judgment.

For a remote PR, read the diff and source at its exact head through the provider or Git objects. Reuse a matching checkout. Create a dedicated review worktree only if verification needs one.

1. **Resolve the target.** When `$ARGUMENTS` or the conversation names a plan, spec, architecture doc, module, subsystem, or API rather than a change, it is a **design target**. Otherwise use the effective diff: `git diff <base>` plus untracked files, where `<base>` is the merge base with the requested base or PR destination, a valid `origin/HEAD`, or the sole `origin/main` or `origin/master`. If no base is unambiguous, say so and use `HEAD`. For an explicit staged-only or commit-specific request, use that diff. If the diff is empty and no design target is named, stop with a one-line note. Scale depth to risk.

2. **Build the evidence packet yourself.** Read every `CLAUDE.md`, `AGENTS.md`, or `REVIEW.md` in an ancestor directory of a scoped file into `{CONVENTIONS}`, plus relevant `CONTEXT.md` and `docs/adr/**` for a design target. Put the pasted diff or artifact text, never just a path or summary, in `{TARGET}`. Put focused excerpts of surrounding unchanged code (entry points, callers, contracts, tests, failure paths) in `{CODE_CONTEXT}`. When the diff is self-contained, use a one-sentence reason; for a greenfield design, use `No existing implementation; review as a standalone design`.

3. **Run one fresh-context Reviewer per role through native managed subagents.** Create one separately prompted context per role. Give each Reviewer only its role prompt and the explicitly constructed evidence packet; do not pass inherited session context, prior Reviewer output, or conclusions from this session. Run roles concurrently when the harness safely supports it. Otherwise run them sequentially or in bounded waves as separate fresh contexts; limited concurrency changes latency, not the review contract. Collect every initial result before validating output or candidates. Do not use external agent CLIs, unmanaged processes, detached or scheduled execution, or recursive validation delegation. Each Reviewer gets this prompt verbatim:

   > You are reviewing {a code change | a software design} as **{ROLE}**. Target: {TARGET}. Relevant context: {CODE_CONTEXT}. Conventions: {CONVENTIONS}. One issue = one root cause. Ground every issue in code, artifact text, or a concrete failure or future change path. Skip nitpicks, style, generic best practices, and "consider also". For changed tests, a low-value test is an issue only when it adds maintenance cost without catching a realistic regression. Return exactly one of:
   >
   > CANDIDATES:
   > - severity: <Critical | High | Medium | Low>
   >   location: <file path and line, or artifact section>
   >   claim: <what is wrong>
   >   evidence: <specific code, behavior, rule, or change path>
   >   suggested_fix: <minimal fix or design move>
   >
   > NO_FINDINGS
   > Reviewed: <files/scope>
   > Reason: <one sentence>

   Code-change roles:
   - **Correctness**: logic errors, wrong returns, violated contracts.
   - **Failure modes**: boundary inputs, races, swallowed or misleading errors, missing diagnostics, noisy logs, leaks, regressions in adjacent code.
   - **Security**: injection, auth, secrets in logs, unsafe deserialization, missing validation.
   - **Conventions**: rules scoped to changed files that a linter does not catch.
   - **Design**: hard-to-reverse decisions the diff makes, such as persisted formats, contract ownership, module boundaries, state lifecycle, or reliance on another component's internals; `NO_FINDINGS` when it makes none.

   Design-target roles:
   - **Boundaries and ownership**: wrong seams, leaked decisions, misplaced responsibility, one change needing edits in many places.
   - **Domain and invariants**: collapsed concepts, invalid states, repeated policy, unclear data ownership.
   - **Evolution and operability**: migration and rollback risk, compatibility, concurrency and idempotency, observability and error model.
   - **Simplicity**: shallow wrappers, pass-through APIs, configuration sprawl, layers that fail the deletion test (removing them makes complexity vanish instead of spreading to callers).

4. **Check output shape.** A response is valid only if it contains `CANDIDATES:` or `NO_FINDINGS`. After collecting all initial results, retry only invalid roles once through the same mechanism with a smaller evidence packet and a new fresh context. Run multiple retries concurrently when safely supported; otherwise run them separately. Do not rerun valid roles. If any retried role is still invalid, validate the usable results and review the uncovered area directly. Never treat invalid output as no findings.

5. **Validate every candidate yourself.** Do not delegate validation. Confirm or refute each with a triggering input, execution path, violated rule, and realistic impact. For a design candidate, show the decision, what makes it costly to reverse, and a cheaper option available now. Drop anything you cannot demonstrate. Name a material candidate you cannot settle as an evidence gap.

6. **Report.** Dedupe by root cause and rank Critical, High, Medium, Low. Give each issue one short paragraph: severity, `path:line` or artifact section, what is wrong, why it matters, and the minimal fix or design move. List evidence gaps after findings. If any role failed, mark the review **Review inconclusive** and name it. Otherwise end with **Needs work** or **No material findings** and the reviewed surface. A review-only request ends with the findings; continue already-authorized implementation in scope.

Reviewers see only what you paste. Never approve, never merge, never invent line numbers.
