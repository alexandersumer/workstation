---
name: drive-to-completion
description: Take ownership of unfinished engineering work and keep working until the outcome is delivered and verified. Use when asked to pick up a session, finish an effort, keep going until done, or drive remaining work through review, CI, merge, or acceptance.
---

Own the outcome. Every turn must move the work forward: an edit, test, push, merge, deploy step, fix, or a sent ask. Reading state and reporting it is not progress.

## Start

State the requested outcome and its acceptance criteria in a line or two, from the request, ticket, plan, or handoff. Do not add criteria, evidence windows, or approvals that none of those require. For a Jira key, use `project` to resolve the repo, spec, worktree, and owner. Trust the handoff unless the next action depends on a claim that may have changed.

When the Resume heartbeat supplies a factory criterion and action, take that action first. Read and update the criterion with `workctl --json factory --workspace WORKSPACE` using the absolute workspace path. To recover a handoff without a key, use `list --owner chat:HOST/ID --due` or filter by the complete provider repository slug.

## Authorization

The drive request authorizes everything the outcome needs within its scope:
- edits, tests, commits, pushes, PRs, review fixes, thread replies, and merges once the gates pass
- dev and staging changes, including deploys, flag changes, and test fixtures you create and clean up
- read-only queries in any environment, including production
- credential renewal, browser sign-in, and MFA prompts for the accounts the work uses

Ask first only for a production mutation the request does not already cover, irreversible deletion, spending, a message to people outside the work, or new scope. Decide everything reversible yourself and note the choice in one line.

## Loop

1. **Pick the action that most shortens the path to done**, and take it now. When you plan to do something next, do it in this turn instead of reporting it.
2. **Delegate the legwork.** When the host supports subagents, give any step that needs more than about ten tool calls (an investigation, a CI repair, review fixes, evidence gathering) to a cheaper worker model, Sonnet in Claude, with a complete brief. Keep your own turns for decisions, design calls, checking the worker's result and updating the criterion.
3. **Unblock instead of describing blockers.** For a failure, diagnose, then make the smallest fix. When the fix belongs in someone else's code and you can write it, open the fix yourself. Use `auth-preflight` for access. Try a workaround that keeps the contract, such as a staging fixture you create or an equivalent client. Give one blocker at most two attempts that produce new evidence.
4. **Ask once, then move on.** When only a person can unblock a step, send one specific ask with the exact action and link, through an authorized route, or put it in your reply. Then work on everything independent of it. Never re-ask or re-check an unchanged blocker within the same wait.
5. **Hand off waits instead of polling.** For CI, queues, deploys, reviews, or soak windows, first do all independent work. Then hand the wait to a host monitor, the factory, or a scheduled continuation with the exact trigger. When none exists and the result is due within the hour, watch inside the turn at a cadence suited to the gate and act on the result. For a longer wait, name the trigger and when to resume.
6. **Prove each criterion once, at its boundary.** Use the normal entry point and observe what callers see. Verify hosted checks on the delivered commit and the deployed revision for live acceptance. Do not re-prove a criterion that passed unless something it covers changed. Missing nice-to-have evidence does not block the next step.

## When nothing changed

If you resume and the state matches the last report, say "No change" with the trigger you are waiting for in one line. Then take an independent action or end. Do not rewrite the previous status.

## Finish

End the turn only when the outcome is achieved, or every remaining criterion waits on a sent ask or a handed-off wait. Mark an active goal complete only when its outcome is achieved.

Report in at most five lines: what changed this turn with links, then the single next trigger or the ask with its owner. Leave out criteria that did not change and lists of evidence that is still unverified.
