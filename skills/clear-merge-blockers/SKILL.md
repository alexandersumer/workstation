---
name: clear-merge-blockers
description: Clear PR merge blockers by fixing failed checks, actionable review comments and tasks, conflicts, and branch update requirements. Follow through to provider-verified readiness or a concrete blocker. Use also to address PR review feedback.
---

## Verify the target

Use the named PR or the current branch's PR. Start with the named blocker if supplied. Read the PR identity, source and target, current source and applicable merge or queue SHAs, mergeability, checks, unresolved feedback, tasks, and holds. Open logs and diffs for the blocker you can act on.

For status-only requests, report the observed state without taking repair actions or waiting. A clear-blockers request authorizes isolated fixes, commits, repository-supported target updates, non-force pushes to the PR source, and permitted check reruns. Before editing, verify the exact source repository, branch, and head, and that the selected remote has one push URL for that repository and the push ref is the PR source. Reuse the matching task worktree or isolate from the verified head. Confirm any local commits ahead belong to this task, check for concurrent work, and preserve the user's checkout.

Replying to and resolving a thread you fixed or declined with a reason is part of repair, as is authorized native task closure. Merging or queueing is in scope when the request or a parent task such as `drive-to-completion` asks for merge. Get separate authorization for other actions outside the repair: writing to a default branch, destructive Git operations or published rebases, approvals, or review dismissal.

## Act and refresh

Take the next actionable blocker, starting with the named item when supplied, then conflicts or target updates, failed merge-relevant checks, actionable comments and native tasks, and missing or pending gates. Use the smallest coherent batch. Continue independent work while a hold, human decision, or tooling gap blocks one action.

- **Conflict or target update.** Fetch the PR's exact remote target. Follow repository policy and use a merge when permitted. Get authorization before a published rebase or force-push. Preserve both sides' intent. Check for conflict markers, an empty `git ls-files -u`, and passing checks for the merged behavior before committing.
- **Failed check.** Capture the gate, run ID or URL, SHA, and diagnostic. Reproduce narrowly when feasible and fix the cause without bypassing checks. Use CI evidence if reproduction is impractical. If logs are inaccessible, recover the exact credential, try an equivalent provider view or local reproduction, and retain the red state if the cause remains unknown. For evidenced infrastructure failures, wait or rerun once without changing code. When the same check also fails on the target branch, show that once. Then apply the smallest fix in this PR, or, when the owner's fix is already in flight, track it and update the branch once it lands. Do not re-investigate it on each pass.
- **Review feedback.** Validate unresolved human and bot feedback against the current code and requirements. Fix real defects and meaningful test gaps, group related fixes, and ask only about material ambiguity. Decline unsupported or out-of-scope suggestions with a one-line reason. Close native tasks whose fix is on the published head when repository rules and task ownership permit it. Keep manual holds with their named actor. Release dependency holds only at the stated milestone and with the named authority. Use the shared factory guide to keep unresolved tasks due.
- **Pending or missing gate.** Confirm its SHA and required status. Rerun a missing, skipped, or canceled gate once for an unchanged state when permitted. Work independent items first. When nothing else is actionable, hand the wait to a host monitor or verified continuation that will wake on the result; otherwise watch pending gates inside the turn at a cadence suited to the provider. A gate running well past its usual duration is stalled: report its name, SHA, and elapsed time.
- **External blocker.** Ask the responsible owner once through an authorized route, with the exact action and link. If outreach needs permission, give the concrete request and recipient. Use `write-review-request` for approval requests. Do not re-ask while the blocker is unchanged.

Use the narrowest check that proves the fix. Reuse current evidence only when it covers the same revision and behavior and the relevant inputs are unchanged. Commit only intended changes and push with `git push <selected-remote> HEAD:<review-source-branch>`. If the PR scope changed, update the title and body with `branch-description`, preserving active holds.

After a push, refresh the current head and its gates. After other actions or waits, refresh the affected provider signals. Recheck unresolved comments and tasks on new activity, after waiting for CI or review, and before declaring the PR clear, even on an unchanged head. Take the next action from fresh evidence. Retry only to test a specific hypothesis or recover from an evidenced transient failure.

## Prove the result

Current merge-relevant red takes priority over pending or missing signals. Reconcile conflicting provider results by revision, gate key, run ID, and completion time. Treat red as current until evidence shows it is stale, unrelated, or superseded by a later green run of the same gate. For Bitbucket, read both PR `_statuses` and branch/SHA pipeline runs. Use `twg bb prs get <id> --statuses -o json --output-file <pr.json>` for a JSON payload.

CI green requires a complete provider snapshot of the latest source and applicable alternate SHAs and all merge-relevant gates, plus non-required checks when the user asks for all pipelines. Every applicable gate must have current terminal success or provider evidence that it is superseded or does not apply. Merge readiness also requires current evidence for mergeability and target updates, actionable feedback addressed and required tasks satisfied, approvals, draft or changes-requested state, holds, and applicable policy or permission gates.

Run the bundled CI classifier from the skill directory, `python3 <skill-directory>/scripts/ci_green_gate.py <snapshot.json>`. A raw provider payload can prove red. To prove green, use these fields:

- `head_sha` (or Bitbucket `source.commit.hash`) and every applicable alternate revision in `merge_sha`, `synthetic_sha`, or `merge_queue_sha`. Set `relevant_shas_complete: true` only after identifying and declaring the full set.
- `checks`, `pipelines`, `statuses`, `gates`, or Bitbucket `_statuses` with gate name, state or conclusion, revision when available, and required status when known. Set `provider_snapshot_complete: true` only after enumerating the applicable gates.
- `scoped_to_head: true` only for a query scoped to the current head whose entries lack SHAs.

If the helper cannot run after checking its path, apply the same current-SHA, completeness, and terminal-state checks directly to fresh provider evidence. Use separate provider evidence for approvals, tasks, policy, and mergeability. If required gate coverage cannot be verified, report the evidence gap and keep working on any independent blockers.

Finish at verified readiness, after merging when merge is in scope, or when every remaining blocker waits on a sent ask, a handed-off gate, or an evidenced stalled gate. For an active goal, finish it only when the requested outcome is verified and follow the host's rules for blocked goals. Report in a few lines: the checked SHA, CI and merge readiness, what you fixed, and the remaining blocker with its owner.
