# Working on this repository

Publish completed changes directly to `origin/main` by default. No remote task branches or PRs. Respect requests for local-only work.

1. Run `./task start PATH` once per task. Reuse that detached checkout for follow-ups. Keep the primary checkout and other sessions' worktrees free of task edits.
2. Stage only task files. Run `./task finish -m 'subject'` there, or `./task finish` for committed work. Keep every hook enabled. The command integrates concurrent changes, publishes, syncs the primary checkout and watches GitHub checks.
3. Resolve conflicts in the task checkout, preserving both changes. Stop if intent is unclear. Commit the resolution and rerun `./task finish`. Exit 3 means the change landed but sync was blocked. Leave local work intact and report it.
4. Fix task-related CI failures through the same workflow. Remove the task worktree after verification.
