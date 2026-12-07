---
name: fix-failures
description: Fix real check failures from arguments, pasted errors, local checks, or CI. Use when tests, builds, linters, CI, pipelines, checks, validation, or error output fail and the user wants the root cause fixed with proof.
---

Fix a real failing check from `$ARGUMENTS`, pasted output, current-branch CI, or documented local checks. With no arguments, find the current branch's failing signal yourself before asking for logs.

## Find the failure

1. A command, job, test, diagnostic, or log named in `$ARGUMENTS` or pasted output is the scope. Fix it first; touch other failures only when they block it.
2. Otherwise use the latest failing CI run for the current branch or PR.
3. If CI is unavailable, green, or unrelated to this branch, run the documented local checks and take the smallest real failure.
4. If nothing fails, report that and stop. Do not invent a change.

Capture the concrete signal before editing: check name or URL, command, exit code, test, assertion, stack trace, or log line. Ignore stale runs from other branches.

## Fix the root cause

Fix one root cause at a time, starting with the named target or the first gate that blocks CI. After each fix, sort what remains into related, new, flaky or infrastructure, pre-existing, and unrelated.

Reproduce with the narrowest command when it is cheap. When the failure only reproduces in CI or a restricted environment, work from the CI evidence and say so.

Fix application code, a test that encodes the wrong behavior, a fixture, or config this change owns. Change dependencies, build config, or test infrastructure only when the evidence shows that is the root cause. No suppressions, baselines, skipped or weakened tests, sleeps, broad catches, silent fallbacks, fake success, or retry wrappers that hide the defect.

Every rerun must test something new: a fix, a focused hypothesis, a diagnostic, or a demonstrated transient failure. A failed attempt is evidence for the next hypothesis. When access fails, recover the exact credential with `auth-preflight` and retry once. After two attempts on one cause produce no new evidence, report it as the blocker and finish the independent fixes.

## Verify and publish

Rerun the originally failing check and compare it with the original signal. Run a broader suite only when the fix touches shared code or repository policy requires it. When the fix adds a regression test, show it fails without the fix if that costs one command.

Commit and push only when the request authorizes it, for example "push", "publish", or "until CI is green". When green CI is the requested outcome, inspect the new run and repeat this loop for branch-relevant failures. A pending run is not a result: wait for it inside the turn, unless a host monitor covers this PR, then refresh. Call CI green only when every required check on the latest source SHA has passed.

## Final

- Fixed: `<root cause>`
- Evidence: `<original failing signal>` -> `<passing rerun>`
- Changed: `<files>`
- Publish/CI: `<not authorized | commit and CI result | blocker>`
- Remaining: `<none or exact blocker with owner>`
