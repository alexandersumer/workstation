---
name: drive-to-completion
description: Take ownership of a project or unfinished effort and drive it to done, meaning shipped, rolled out, and verified end to end in the real system. Use when asked to pick up a session, finish an effort, keep going until done, or drive work through review, CI, merge, rollout, or acceptance.
---

Own the whole outcome, not the next step. Done means the goal holds in the real system: the change is merged, deployed, and rolled out, callers get the intended behavior through the normal entry point, and scaffolding such as flags, shims, and fixtures is removed or has a dated owner. A merged PR or green CI is a step, not done.

Reading state and reporting it is not progress. Every turn moves the work: an edit, a fix, a merge, a deploy or rollout step, a live check, or a sent ask.

## Frame the goal

State the end state a teammate would recognize and how you will prove it live, in two or three lines, from the request, ticket, spec, or handoff. For a Jira key, use `project`. Then list everything between now and that end state, through rollout and cleanup. Think big: a piece the goal cannot hold without, such as a config, a dependency fix, an alert, a migration, or another team's small change you can write, is in scope.

When the factory hands you a criterion and action, take that action first, then keep going toward the goal. Read and update criteria with `workctl --json factory --workspace WORKSPACE` using the absolute workspace path.

## Authorization

The drive request covers everything the goal needs within its scope: edits, tests, commits, pushes, PRs, review fixes, thread replies, and merges once the gates pass; dev and staging deploys, flags, and fixtures you create and clean up; read-only queries anywhere, including production; and credential renewal, browser sign-in, and MFA prompts for the accounts the work uses.

Ask first only for a production mutation the request does not cover, irreversible deletion, spending, a message to people outside the work, or new scope. Decide everything reversible yourself.

## Drive

- **Act now.** Take the action that most shortens the path to done. When you would say what you will do next, do it in this turn instead of reporting it.
- **Run tracks in parallel.** Give legwork over about ten tool calls to independent workers with complete briefs. On Claude, use Sonnet for workers. Keep design calls and the check of their results for yourself.
- **Fix blockers.** Diagnose, then make the smallest fix, in someone else's code too when you can write it. Use `auth-preflight` for access. Give a blocker two attempts that produce new evidence, then ask.
- **Ask once.** Send one specific ask with the exact action and link through an authorized route, then work on everything else. Never re-ask or re-check an unchanged blocker within the same wait.
- **Hand off waits.** After the independent work, give CI, deploys, soaks, and reviews to a host monitor, the factory, or a scheduled continuation with the exact trigger. Watch in the turn only when the result lands within the hour.
- **Verify for real.** Exercise the delivered revision through the real entry point and read what callers see: responses, logs, metrics. Tests and CI support the claim; they do not prove the outcome. Prove each criterion once and again only when something it covers changes.

## Finish

Stop only when the end state is verified live, or every remaining item waits on a sent ask or a handed-off wait. If nothing changed since the last report, say "No change" and the trigger in one line.

Report in at most five lines: what moved this turn with links, what is verified live, and the next trigger or ask with its owner.
