# Factory baseline

From the workstation checkout run `python3 -I scripts/software-factory/baseline.py --workspace "$WORKSPACE"` before and after a change. This reads the existing factory ledger and calls `workctl git worktree inventory`. Use `yield.sql` alone for frequent lane checks. The baseline is an on-demand inspection and can take minutes.

Use `--ledger-only` to skip checkout inventory. The seven-day dispatch window ends 24 hours ago. Verification uses the target’s current state and last update, so it measures association with a dispatch, not causation. The narrower count excludes ask, inbox, audit and workstation keys. Repeat sends can include legitimate retries. The scheduler comparison covers seven days of finished local Codex jobs, matching by thread or, for older receipts without a thread, by lane, host and run window. A missing scheduler database gives null coverage. Jobs that never started are visible to the watchdog only.

- The last 72 hours of lane runs and updated work include bookkeeping. Activity includes historical dispatches. Verified merge, runtime, rollout and ask records are separate subsets of verified work. These are ledger records, not attribution to a particular lane. Count accepted engineering outcomes separately from evidence for the project's finish line.
- Current checkout counts cover registered worktrees under the workspace’s `.worktrees`. Open build matches measure ledger coverage. A missing match never means abandoned. Check incomplete reads, failures, broken registrations and orphans before drawing conclusions.
- Add `--storage` for allocation estimates of fully measured checkouts. APFS sharing makes the sum an estimate, not expected free space. The `target` and `node_modules` lists identify directories for inspection only.
- Add `--cost PATH/TO/results.json` to include a Claude transcript cost audit. Compare its observed dates to the requested window. Partial days and missing sessions can distort costs. Use account usage for budget decisions.

## Reclaim Cargo output without retiring a checkout

Only in a trusted Rust checkout, verify the root, current HEAD, pending work and absence of running builds or other users. Confirm the literal root `target` is private, untracked, regenerable Cargo output. Hold if linked, shared, redirected by Cargo configuration, used for evidence, or ownership is uncertain. Check both the target and build directories.

```sh
git status --short
git ls-files -- target
cargo clean --dry-run --verbose --offline --locked --target-dir "$PWD/target"
```

Stop if any tracked path, unexpected output or shared directory is involved. After explicit approval for the exact deletion, recheck under exclusive use and repeat the same Cargo command without `--dry-run`. Compare Git status and filesystem free space before and after. Leave sources, dependency stores, registration and ledger state intact.
