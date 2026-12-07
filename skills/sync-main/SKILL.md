---
name: sync-main
description: Merge the latest origin default branch into the current branch. Use when the user asks to sync, update, or catch up a branch with main.
---

Fetch the latest default branch from `origin` and merge that remote-tracking branch into the current branch. Proceed when a sync is requested or required by an authorized parent task. Follow the repository's checkout and integration rules.

Preserve local edits and follow the repository's worktree policy. Use the matching task worktree or prepare the integration in isolation when needed. When syncing the default branch itself is authorized, fast-forward it only. Ask only if completing the update would require moving or overwriting unrelated work.

Determine the remote default ref from `origin`, not from the local default branch. Keep the resolved value as a full remote-tracking ref such as `origin/main`:
- Prefer `origin/HEAD`, refreshing it with `git remote set-head origin --auto` when it is missing or stale.
- Fall back to common remote branches such as `origin/main` or `origin/master` only if `origin/HEAD` cannot be resolved.
- Do not merge local `main`, local `master`, or any other local default branch.

Run `git fetch origin` before merging so the resolved ref reflects the remote.

For a feature branch use `git merge --no-commit <remote-default-ref>` and inspect status. For the authorized default-branch update use `git merge --ff-only <remote-default-ref>`. A fast-forward may complete immediately because `--no-commit` cannot pause it; otherwise keep `MERGE_HEAD` active until integration checks and fixes are complete.

Resolve any conflicts inline with `resolve-conflict`, preserving this branch's intent while incorporating `<remote-default-ref>`.

Run the build or the checks covering the conflicted and integration-sensitive files. Fix and stage merge-caused failures, or report the blocker. When `MERGE_HEAD` exists, complete the merge commit only after conflict markers and unmerged index entries are gone and known merge-caused failures are fixed.

Final:
- Synced: `<branch>` with `<remote-default-ref>`
- Merge: `<fast-forward|merge commit|conflicts resolved>`
- Checks: `<command>` -> `<result>`, or `not run — <reason>`
