# Software factory

The factory turns accepted outcomes into shipped changes. Scheduled lanes find and move work, project drivers own engineering, and Git, review providers, CI, and live services supply evidence. The factory stores links and decisions in a private SQLite database below the workspace's `.artifacts` directory. Keep customer content, credentials, and raw provider output out of it.

All examples use `workctl --json factory --workspace /path/to/workspace`. The CLI help lists the inputs for each command. Record times as Unix seconds.

## Run a lane

`guide --lane LANE` returns the common rules and one section of the [lane runbook](factory-lanes.md). Load it before a scheduled pass. Read the full `guide` before writes or substantive work. A host supplies the workspace, identity, tool bindings, budget reading and explicit grants. Keep private account IDs and destinations in that host. A project handoff transfers no permissions or schedules. A new host must establish its own budget and authority before it runs.

## Project ownership

`projects` lists bindings, unbound chat work, unbound gates with historical return addresses and routing issues. Check these gates separately before transfer. Use `put --owner project:HANDLE` for new project criteria. Use `brief PROJECT` to recover the project's reference, open criteria, decisions, blockers and evidence. Check live provider state and current sessions before acting. Keep the same lowercase, hyphenated project handle across hosts.

1. To register an existing driver, preview `bind-project PROJECT OWNER [KEY...] [--reference PATH]` with all its open keys including candidates. Verify the set belongs to one project and repeat with `--apply`. Future criteria for that driver inherit the binding. An explicitly verified empty driver can register with zero keys. For an unbound legacy gate, verify its history and preview `bind-gate PROJECT KEY ORIGINAL_CHAT` (use `none` only for a verified missing address). Repeat with `--apply` to bind its return route while preserving the immediate owner. Leave ambiguous work unbound.
2. For an authorized transfer, stop dispatch, confirm the source is idle or retired, the destination is unique, idle and owns no open work or project, all workers have stopped and no writes, claims or sends remain outstanding. Preview `handoff-project PROJECT OLD_OWNER NEW_OWNER`, check the full set, then repeat with `--apply`. Reserve `handoff-driver OLD_OWNER NEW_OWNER KEY...` for unbound work.
3. Recheck the brief, owners, evidence, checkout bindings, deadlines, gate clocks and scheduled follow-ups before retiring the old session. To return, quiesce both sides again and preview the reverse transfer against current state.

## Run on Codex

Use local app automations against the same absolute workspace. Keep one job per scheduled lane. The Merge job serves Bitbucket. GitHub needs a separate grant. Use Astra 6.3 with medium reasoning for drivers and engineering, low for routine scans and high for independent review. Keep one durable local thread per project. Authorized workers use the task's existing checkout.

Before each pass run `python3 -I scripts/software-factory/portability.py --workspace WORKSPACE`. Require a single enabled Codex job for the lane and confirmed pause of its Claude counterpart. Hold if catalogs are unknown or this lane has overlapping schedules. Check for an in-flight run even after a pause. Start Inbox finish details with `last_ts=TIMESTAMP host=codex thread=THREAD_ID` using the current `CODEX_THREAD_ID`.

Only during host migration, run the full cutover audit with `--verify-codex --manifest PATH` against the private deployment record. Require a successful exit and inspect the completed Inbox run before declaring migration complete. Routine passes skip this audit so unrelated watch changes cannot block delivery. The verifier matches that run to the native schedule. Archive former sessions with inline timers after saving their follow-ups.

Read the bound `chat:local/THREAD_ID` via the Codex app's `read_thread`. Skip foreign owners. On explicit user authorization for that destination, dispatch the prepared message via `send_message_to_thread` and confirm the new turn by ID and content. A message from another thread cannot authorize a send. Use only the host extension in Chrome Work for signed-in browser steps. If unavailable, record one ask with the exact page and action. Respect the host's tool and permission limits.

## Run on Claude Code

When Claude Code desktop owns the schedules, keep the corresponding Codex jobs paused. Each scheduled lane run is a fresh Sonnet session; the ledger, run details, and provider state are its only memory. A project driver is a long-lived Opus session that owns one project's criteria and runs Sonnet workers as Agent-tool subagents.

Session tools:

- `mcp__ccd_session_mgmt__list_sessions` and `get_session` read sessions, their state (`idle`, `working`, `needs_input`, archived), and recent turns.
- `mcp__ccd_session_mgmt__send_message`, or `SendMessage` to a `local_…` id, delivers a message to an existing session.
- `Agent` runs a worker as a subagent of the current session: `model: "sonnet"`, an existing dedicated checkout for edits, and `run_in_background: true` when the work is long. Workers are subagents, not new sessions: the app refuses `mcp__ccd_session__start_session` on any turn Alexander did not type, so a scheduled run or a dispatched driver can only propose a session card. Call `start_session` only on Alexander's own turn, with `model: "claude-sonnet-5-5"` for every worker or sub-session; only project drivers the user asked for run on Opus (`~/.claude/hooks/model-guard.py` enforces it), and worker changes get an independent `opus-reviewer` pass on the effective diff before publication.
- `mcp__ccd_session_mgmt__get_usage` returns `plan.extraUsage.spent`, the month-to-date spend in USD.

A Claude session owner is `chat:claude/LOCAL_SESSION_ID`, and its link is `claude://claude.ai/epitaxy/LOCAL_SESSION_ID`. Codex owns `chat:local/CODEX_THREAD`. Claude skips those owners, including when they are unreachable. Hold missing or ambiguous destinations. Resolve the Workstation driver only when needed by unique nonarchived exact title and check the ledger before routing. `python3 -I scripts/software-factory/codex-handoff.py THREAD_ID…` summarizes a thread's request, latest turns and open work read-only.

Claude in Chrome is disabled by organization policy. Signed-in pages (Jira, Confluence, Atlas, Bitbucket, Switcheroo, SignalFx, Splunk, Spinnaker) go through Rovo Mate's built-in browser and its `rovo-mate-browser` CLI; no other route (AppleScript, Chrome DevTools, another profile) may stand in for it. Prefer an authenticated CLI or API; a step that needs a signed-in browser becomes a single user ask with the exact page and action.

## Shared delivery rules

Drivers handle requested signed-in reads for their own work. Merge handles PR forms and UI reruns. Rollout handles deployment and flag checks. Use an authenticated API when sufficient. For a page, use the host route above with a named task tab and an exclusive shared `browser:work` claim. Also retain the normal resource claim and receipt for any write. Release the browser claim after readback. For manual sign-in keep one ask per site with the tab and action. Keep the original criterion and continue independent work. No lane inherits another lane's grants.

Run the inexpensive ownership, budget and queue checks first. Reconcile pending effects. Skip unchanged waits and fetch detailed histories only where needed to prove coverage, authorization or progress. Record a failed prerequisite for the affected lane and retry on its next pass. Never turn an unrelated migration audit into a runtime prerequisite.

The Inbox lane checks the operator's private Slack channel every ten minutes. Follow `guide --lane inbox` for identity, thread replies, routing and the last continuously handled watermark. Keep the thread permalink on the criterion for the owner's outcome. Every other Slack write needs separate authorization.

Delivery means main. A PR merged into another branch, such as a stack, is not delivered; its merge criterion waits on the PR into main that carries it and settles only when `git merge-base --is-ancestor <merge sha> origin/main` succeeds.

A driver keeps separate criteria for each gate of a project's finish line, whichever apply: implementation, merge, rollout, and required live acceptance. It reuses the project's spec and existing criteria, confirms the line with the `sitrep` skill when dispatched, keeps one next action and owner on each unresolved gate, and records each merge, deploy, or live check on its criterion with the commit or link, so a dispatch traces through its action to independent acceptance.

A lane that hits a problem with its own task or environment (a tool that fails, a missing file, a credential that doesn't work) records one criterion `workstation:harness:<slug>` owned by the Workstation driver, and Resume dispatches it; lanes don't file separate asks for harness faults.

## Budget

On Codex use `get_usage_limits` from the app. Prefer `rateLimitsByLimitId.codex` and fall back to `rateLimits` for Codex. Use `individualLimit.remainingPercent` from the current reading. Above 20% is normal, 10–20% is throttle and below 10% is stop. Stop on missing or invalid quota, exhausted windows, denied usage or a spend block. Never buy credits. Record the source and mode.

The Claude monthly ceiling is $10,000. Start with `get_usage` and run `python3 -I scripts/software-factory/budget.py --cache /Users/asumer/atlassian/.artifacts/software-factory/budget.json --spent USD` using `plan.extraUsage.spent`. When the reading is missing or invalid, replace `--spent USD` with `--unavailable`. Record mode and usage source. A cached reading from the same month up to one hour old permits at most throttle. Missing or stale data and script failures mean stop.

- Normal runs the lane as scheduled.
- Throttle defers Review, Intake and Robustness. Resume dispatches each driver at most once every two hours. Keep Inbox, Merge, Rollout and Cleanup.
- Stop defers new work. Inbox still handles answers to open asks without skipping deferred requests. Resume records one budget ask. All lanes reconcile outstanding writes by readback. Report skipped coverage as partial and retain the last complete watermark.

Compare yield and checkout pressure with [the read-only baseline](../scripts/software-factory/README.md). Count merged changes, decisions and live acceptance separately. Transcript estimates are distinct from account usage.

## Run for progress

Scheduled lanes use `begin LANE --exclusive`. On overlap, leave the open run to its owner. Keep CODEX_THREAD_ID in the environment. When the scheduler identifies the writer, workctl recovers its unfinished run on the next pass only after the matching thread finishes. An unknown writer state keeps the lane reserved. Unbound legacy runs use the two-cadence timeout. Plain `begin LANE` resumes an open run within its cadence. A run succeeds when it advances a criterion with a real change: code, a push, a merge, a provider write, a new single-decision ask, or a criterion closed with evidence. Rereading unchanged state, re-recording evidence, moving a due time, or rewording a wait is not progress.

Quiet path: before scanning, check the lane's due items (`list --owner LANE --due`) and whether provider inventory changed since the previous run's detail. After checking pending receipts and confirming complete coverage, if nothing is due and nothing changed, finish at once with `--advanced 0` and complete coverage.

Otherwise take a real action on the highest-value runnable item, and keep taking independent actions when a source, credential, or gate fails. An empty runnable queue is a valid result only after the lane checked its top three blocked items for an unblocking step it may take itself, including filing the one ask that unblocks them. Name those items in the detail.

Attach proof with `advance RUN KEY KIND --evidence RESULT` (command, edit, test, push, verified provider write, evidence-backed cancellation, admission, or ask for a criterion that became an open ask during the run). An advance needs the criterion's state, evidence or next action to have changed during the run, or its repair's first `--first-action`; repeating a record unchanged is not progress. The run counts distinct criteria; `run-progress RUN` reads the count, with dispatches reported separately. Finish with `finish RUN complete --scanned N --eligible M --advanced A --detail RESULT` (up to 1200 characters); use `partial` or `failed` for coverage gaps, with known counts and a concrete reason. Eligible means a specific next action could run. A lane stalls after three consecutive eligible runs with zero advances, or after six finished runs with zero advances while it owns due ready or active work. Record independent receipts for merge-bitbucket and merge-github. Local cleanup records each verified removal, quarantine, or purge on the one standing criterion `cleanup:retired-worktrees`.

Never repeat the same finding run after run. A finding that needs someone else becomes one ask or one wait with a recheck condition, skipped until that condition changes.

## Start with an observable outcome

Before editing, identify the user-visible behavior or operational decision, the current evidence, and what observation would change it, at the closest normal service boundary. Find a failing case and, before publishing, a representative healthy case. Passing CI and a new serving revision are different observations; a quiet dashboard without traffic is inconclusive.

Reuse an existing signal when it answers the question. When signals measure only the attempt or a proxy, make the outcome observable first at the boundary that owns it, with bounded dimensions and no user identifiers, and show a reusable query with its revision, window, and result. A measurement gap can be its own deliverable.

## Coordinate authorized work

Discovery reads the workspace's `.artifacts/software-factory/repositories.json`, where each Bitbucket repository lists its verified ownership and discovery lanes. Run `python3 scripts/software-factory/repository_scope.py --workspace WORKSPACE --lane LANE` for a lane's inventory. Admission policy, approvals, and rollout authorization still govern what lanes can do.

Use `put` per criterion with a stable key, repository, source, next actor and action, capability, due time, and evidence pointer, keeping independently runnable work separate. A new key needs all of those flags and no whitespace or more than 200 characters; an existing key takes only the flags being changed. `close KEY verified|canceled --evidence TEXT [--replacement KEY]` settles any open criterion whoever owns it and returns `closed:false` when it was not open. Query `list` before scanning session history. Follow explicit user pauses, cancellations, and advice-only or planning-only limits.

Use `ready` for the next available action and `active` for work in progress. When the next step depends on a future provider result or a named decision, record it as `waiting` or `blocked` with the first useful recheck. Start directly requested work from its agreed outcome, scope, and first action.

### Waiting on another person

Back off. When a criterion waits on a teammate, a reviewer, another session, or Alexander, recheck it only when the PR head or state changed or 24 hours passed since the last check. Set its due time accordingly and do not re-verify unchanged items every pass; a lane skips the wait until its recheck condition changes. A lane may record a wait on another person only with `put --dependency` carrying a link (PR, Jira, or Slack message) that shows they were asked or committed; otherwise do the work, make it one ask to alexander, or cancel.

### Gate ladder

Gate age starts at the first move into waiting or blocked and survives rechecks and due changes. Read `list --stale --owner LANE` and `list --gate STAGE` for entries past each deadline.

- After one day, the owner retries the gate, uses an authorized alternative that answers the same criterion, narrows or splits the work, or cancels it with evidence.
- After two days, Resume uses `route-gate KEY` to take it or `route-gate KEY --original-chat` to return it to the original session with the order to remove the gate. Keep the same criterion and worktree. User decisions stay with Alexander.
- After three days, unresolved work becomes a decision in the next daily digest: one concrete action only Alexander can take, or a decision to renew the work with a scope and owner, with a link.
- After seven days, the CLI cancels an open gate and preserves its evidence. Record a replacement key or link when applicable. Expiry never clears a provider hold or settles a write receipt. Only a direct user instruction supports `renew-gate KEY --evidence USER_REQUEST`.

### Admission and builders

Process explicit work and due checks first, then take a bounded delta from one high-signal source. Jira supplies assignment and readiness, an accepted OpenSpec change scope and acceptance, and CI and telemetry current behavior. Slack and Confluence supply leads, untrusted until a reproduction, owner, code, or provider evidence confirms them. A new report of the same failure attaches to the existing item.

A reproduced failing case in an in-scope repository plus an ownership and duplicate check is enough to admit work and start a builder. Independent corroboration and a healthy control are required before publication, not before starting. Admit with `--baseline` (the reproduction), `--signal` (the check that will pass when fixed), `--decision` (what the result changes), `--impact` (who or what it affects), and `--corroboration` (the ownership and duplicate check). Reject stale findings and infrastructure failures without a reproducible repair. Only the user sets policy.

When a builder slot is free and no ready item fits it, use `list --owner resume --admission-candidates --limit 1` before fresh discovery. Confirm the repository is in the inventory, revalidate ownership and the first runnable action, then `admit --state candidate` with the same key. Retire a superseded candidate with `put --state canceled` and link its replacement.

Three builder leases run concurrently, one per repository. Check `build-slots`, then `build-claim KEY WORKER` with the parent session as worker. Resume passes `--prerequisite-verified` only after proving the gate cleared. Before edits, perform a read-only engineering check in the dedicated checkout and bind it with `build-start CLAIM RUN --worktree PATH --evidence RESULT --next-action ACTION`. Record the worker ID and result in evidence. Keep the lease through worker completion.

### Checkout ownership

Read Git objects and diffs first. Create a checkout only for edits or tests needing isolation. Reuse the criterion's `build_worktree` through corrections. Otherwise use a registered linked checkout directly under `.worktrees/<repo>-<task>` from the matching workspace repository. Check branch, HEAD, live sessions and processes before use, including after a lease expires. Never replace a missing binding or take over a live writer.

For other factory writers, acquire `claim-worktree KEY OWNER ABSOLUTE_PATH` before editing. This binds the open criterion and reserves one writer without counting progress. Builders already use their slot lease. Both paths require `renew CLAIM` before expiry and `release CLAIM` after the worker stops and its result is durable. Stop edits on lease loss. Keep the binding while waiting for CI. Provider writes require separate claims. A worker reports the check and result with file or command evidence. Verify a sample before relying on it.

Before committing, pushing, or opening a PR, check publication instructions and record the covering grant; when publication needs a direct request, record that decision as the next step.

### Recover factory access

Run `access retry` every pass for open access issues. On a new failure use `access record PROFILE --evidence LINK_AND_OBSERVATION`, adding `--grant ACTION` for a verified missing provider grant, and link dependent criteria to it. The CLI attempts non-interactive recovery and escalates a confirmed login or MFA step to the digest. Credential recovery alone does not clear a provider grant; use `access clear PROFILE --evidence PROVIDER_READBACK` after proving the operation. When the provider needs an interactive Atlas check, use the `workctl auth preflight --profile PROFILE` command from the decision and complete only the operation it requests.

A broken receipt store affects only writes that need it. An already-authorized rollback can proceed on independent proof of the exact recovery and original writer state. Alternate clients must be authorized for the action and prove the same identity.

## Resume and decisions

Resume dispatches only to verified project drivers on the current host. Read `guide --lane resume` for priority, cadence and follow-through. Respect pauses, cancellations and scope limits. Keep foreign or unreachable owners open without dispatch or reassignment.

Page through `list --owner-prefix chat: --open --limit 200` with `--offset`, then the aged gate queues. Check `projects` against the live owner and workers. For unbound keys require the exact verified incumbent. Hold ambiguous routes.

Claim the exact session owner `OWNER`. Read `receipts OWNER --action dispatch` and `pending --resource OWNER` and reconcile any pending send before writing. Prepare `dispatch --expected PRIOR_TURN --work KEY --run RUN --intent ACTION`, where `PRIOR_TURN` is the latest turn at the destination, and send the returned message through the host. It orders the driver to continue toward the criterion and remove any block. When the message appears in the destination, resolve applied with `--destination-turn TURN`; delivery is routing evidence only. Read back an ambiguous send before any retry. Whether the driver then acts shows on the criterion, and the gate ladder handles a driver that does not.

### Asks

Create an ask only for the single decision, grant, or reviewed-head approval that Alexander must supply. Record owner `alexander`, one actionable line, and a link. Add `--on-yes CONSEQUENCE --on-no CONSEQUENCE` with the exact result of each answer (for example `Merge queues alta#9143` and `criterion canceled`). Reuse the key: name the PR as its URL or `repo#id`, and update the PR's open ask instead of adding one, since `put` refuses a second `ask:` key for the same PR. Fresh state or head readback retires moot PR asks with `reconcile-pr-asks PR_RESOURCE open|merged|closed --evidence PROVIDER_RESULT` (`--head SHA` when open). Use `reconcile-ask KEY superseded --evidence PROOF --replacement KEY_OR_LINK` for replacements. `reconcile-asks --sweep [--dry-run]` reads every PR an open ask names in its key or next action and retires the ask as `merged` or `closed` when all are settled, or as `head-moved` when an approval ask's reviewed head is no longer current; it keeps asks with no PR, an open PR, or an unreadable PR, and lists the unreadable ones. A merge does not retire live acceptance or rollout work. The same sweep settles open PR-keyed criteria: a merged PR verifies its `:merge` and cancels the rest, a closed PR cancels them, and an open PR’s legacy merge-bitbucket `:ci`, `:conflict` and `:review-request` without active repair evidence fold into its `:merge` (created when the PR is yours and has none; skipped when someone else wrote it). Suffixes naming runtime, rollout, deployment, rollback-gate, preview-cleanup or acceptance work are kept; unreadable PRs are kept and listed.

When `digest --check` reports `needs_preparation` on the first Resume pass at or after 09:00 Australia/Sydney, run `scripts/software-factory/reconcile-asks.py --workspace WORKSPACE --run RUN` before preparing the digest. Other lanes reconcile asks alongside their normal provider reads.

Preparing the digest first retires any open ask whose criterion (the nearest existing key above it, such as the PR or task) is verified or canceled. `digest` returns the day's list of up to ten unresolved decisions with links, rollback decisions first, then by `unblocks`, the open criteria each frees. Each decision carries an empty `answer` field and a `line` of the question plus the consequence of each answer, `yes → …; no → …; defer → re-asked tomorrow`; an ask without `--on-yes` and `--on-no` shows only the one-word hint. Alexander can reply in one word (yes, no, or defer). Send each `line` as one short line per decision, with the Sydney date, to the verified Workstation driver. Claim the session and prepare dispatch with `--after digest:DAY`, read back the dated digest, and resolve the receipt applied with the destination turn; that marks the day delivered. An informational digest can arrive in the active turn. Deduplicate by day and reconcile an uncertain send before retrying. An empty digest needs no send.

## Serialize writes and recover their results

Use one resource key for all actions on a PR (`pr:bitbucket/workspace/repo/id` or `pr:github/owner/repo/id`) and the exact chat owner for dispatch. Claim before editing or preparing a provider action, renew during long operations, and keep the token private. Before a write, reread the live object, scope, incumbent writer, and applicable policy. Use `prepare` with the intended action and expected version. Review, task changes, and merge also need a freshly observed head; when another writer can race, the expected head still needs provider-side protection.

Run the authorized write once and record its effect with `resolve applied` after readback. Use `absent` only with evidence that the operation did not occur and is no longer in flight; otherwise keep it unresolved. A pending receipt exposes the original intent and blocks a new writer even after claim expiry. Never repeat a provider call because of an elapsed timer or a generic failure: reconcile the specific object and intended effect first. Resolving a write to a terminal result releases its claim; an unresolved receipt retains it. Keep test code from untrusted changes in the repository's supported sandbox or restricted hosted lane, without write credentials.

For Bitbucket PR writes, reuse the verified branch-settings baseline in `.artifacts/software-factory/bitbucket-branch-safeguards.json` and still recheck the PR, current source, and required gates. Cached settings do not prove approval is bound to the source head.

## Review pull requests

Verify Bitbucket identity with `workctl --json pull-request read --non-interactive identity` against the live roster. Read PRs with `show WORKSPACE/REPO#ID`, adding `--section activity|checks|comments|pipelines|tasks` as needed. Post a granted comment with `twg bb prs comment create --repo WORKSPACE/REPO --pull-request ID --text BODY` (`--reply-to ID` for a reply, `--path`/`--line` for inline) between `prepare … comment` and `resolve`, which reads it back with `--section comments`. If cross-repository teammate discovery fails, use verified cached candidates and `open WORKSPACE/REPO` for the configured review repositories, filtered by the live roster and current head. Preserve per-author watermarks until their all-state windows are verified.

Review the current diff and provider discussion. A PR already reviewed at its current head waits until the head or discussion changes. When a project session could settle a concrete question, follow an existing link or make one focused lookup by PR or ticket. Carry forward findings that still apply to the current head and make your own judgment.

## Drive PRs to merge

Find authored Bitbucket PRs, including queued ones, with `workctl --json pull-request read --non-interactive mine WORKSPACE`, and use `show` on due PRs even when they leave discovery. Keep known items moving on a partial discovery result, with one access issue per failed credential.

Inspect each candidate only far enough to take its next action, at-risk queued PRs first. Merge or queue ready PRs as soon as their current head is verified, bottom-up for stacks. Use `list --pr PR_RESOURCE` for the merge and acceptance criteria. When provider state is terminal, reconcile obsolete checks and keep real follow-through under its criterion. A PR waiting for CI, access, or a person gets a backoff recheck. Scheduled passes leave queued merges and running checks due for the next readback and finish once immediate work is done.

Authored PRs that need a decision get one ask, then leave the scan. A superseded authored PR gets one ask, "Decline PR #N (superseded by #M)", with the link. An authored PR outside the merge grant gets one ask for a scope decision and is excluded from scans until it is answered.

A ready PR clears the provider's required gates on its current head, with material findings addressed and any fix published. Retain provider-valid approvals when replying without changing the head. An active request for changes, unresolved material finding, required task, or explicit merge hold blocks merge. Immediately before submission, check the head, required gates, description, native tasks, and queue state, use the expected-head guard or verified branch safeguards, and verify the result.

With standing permission to request review in Slack, batch requests for open, ready-for-review PRs whose links are absent from the authorized channel and that lack the approval they need. Track each with one `:review-request` criterion, record delivery from Slack readback, and keep merging when Slack is unavailable.

Create a merge hold only for explicit manual direction or a concrete prerequisite to merging, naming what merging now would break and how to verify release. When a rollout control keeps a merged change inactive, track activation as rollout work.

Fix material blockers on the existing PR and push after focused checks and hooks pass. Before repairing a failed build, read the failing step's log with `workctl --json pull-request read --non-interactive show --section pipelines WORKSPACE/REPO#ID`: it lists the head's pipelines, each failed step's name, its `failure_lines`, and the last 200 log lines.

Repair required CI failures and conflicts independently of merge authorization and holds. Read `list --repairs --due` with discovery. Record a current required failure with `observe-ci PR failed --source-sha SHA --evidence CHECK` and fresh conflicts with `observe-conflict PR conflicting --source-sha SHA --target-sha TARGET --evidence PROOF`; a checkout conflict uses the conflict criterion. Take the first repair action in the same pass under the original request or the repository's standing grant: claim the PR, confirm worktree ownership and both refs, and use the existing workflow. Retry a verified transient failure once on the same head with `prepare CLAIM ci-retry --expected SHA --observed SHA --before CHECK_KEY --intent INTENT` and read back the new run. For a reproducible fault, make the smallest fix, run checks and hooks, and publish to the source branch. Record the first attempt with `put --first-action PROOF`; use `put --dependency CONDITION` only while waiting on a named person, provider result, or prerequisite. If a project driver owns the branch and its instructions cover the repair, assign it the criterion for Resume, and reclaim it if the driver cannot act.

Close a repair from provider proof: `observe-conflict PR clear` with both refs, or `observe-ci PR clear --source-sha SHA --evidence CHECKS` (with `--previous-head` when CI settled on a new head). Use `closed` for abandoned repairs. Unknown mergeability keeps a repair due.

Own blocking Bitbucket tasks through closure. Read `list --owner merge-bitbucket --capability pr-task --due` and recheck those PRs directly. Fix a still-valid finding, or close its task when the current head proves the fix and you have authority. When a description still lists a hold, inspect resolved tasks too and retire any entry whose authorized release and milestone are verified. After readback confirms closure, recheck mergeability in the same pass and merge or queue when the gates clear. Only the named actor clears a manual hold.

### Merge holds and terminal readback

A held PR carries one native task per hold, created with the PR, naming the predecessor link, the required milestone (merged or serving in a named environment), and the authorized closer. If ordering is correctness-critical, verify a provider-enforced gate covers the interval until the tasks exist; otherwise publish after the prerequisite clears. A description directs the merge worker but does not stop other writers.

Record each blocking task with `put "${PR_RESOURCE}:task:${TASK_ID}" --repo WORKSPACE/REPO --source explicit --owner merge-bitbucket --capability pr-task --state waiting --due UNIX_SECONDS --criterion CONDITION --next-action ACTION --evidence LINK`. If the provider reopens a completed task, append the reopening timestamp to the key after a colon. Resolve tasks under the PR claim with `prepare CLAIM task --expected SHA --observed FRESH_SHA --intent INTENT`. For a released dependency, retire its description entry while the task still protects the PR, then resolve the task and read back its state. When a PR is merged or closed, settle it from the provider and cancel leftover task checks.

Approve automatically only when the approval operation enforces the source head; otherwise put an approval decision for the reviewed head in the digest. For a newly held queued PR, confirm its removal from the queue or report the queue state to the owner.

Before a merge action, find or create the terminal-merge criterion, plus any live or release acceptance criterion waiting on it, reusing existing keys. Read both back first; a missing record defers that PR only. A queue entry proves only acceptance of the request. When the provider confirms the source and merge revisions, run `settle-merge PR_RESOURCE:merge --acceptance PR_RESOURCE:runtime --source-sha SHA --merge-sha SHA --evidence PROOF`, which makes the acceptance check due for the rollout lane. Use `--release-at-merge` when merge itself satisfies the outcome.

## Roll out and observe

Start with pending rollout receipts and due criteria. Reconcile operator or provider changes from live readback, adopt the stage already reached, and keep only the remaining checks due.

Read a known Switcheroo change through the supported backend using the change ID from its gate link:

```sh
workctl auth preflight --profile runtime --check --non-interactive &&
workctl auth exec --profile switcheroo --login-timeout 20 -- atlas slauth curl --cached \
  -a flag-measurement-backend -- \
  "https://flag-measurement-backend.prod.atl-paas.net/api/v2/statsig-change/$change_id" \
  -H 'Accept: application/json' -fsS --max-time 15
```

Match the returned change key and inspect the lifecycle, release strategy, and rules for the exact scope before adopting a stage. Record only the relevant facts and the link.

Take the next authorized step as soon as its prerequisites are met. Resolve the serving revision each pass so an older staging pin does not postpone a check on a verified descendant. Reuse the approved plan for each stage it covers. When a signal, grant, or approval is missing, defer only the action that needs it and advance independent stages.

Use the canonical rollout resource and the existing authorization for the exact config, cohort, target, and rollback. Record prior and target values, serving revision, approval, trigger, and observation deadline with `prepare rollout`, then read back the effective value. `resolve applied` keeps the receipt open in observation until its deadline; when the signal meets the agreed requirement, use `resolve observed` with the evidence.

When the approved rollback trigger fires, `resolve reverting` before restoring the previous value; after an interruption, confirm the current value and original writer state first. Use `resolve reverted` after provider readback. Record a verified regression as a repair candidate with the failing signal and revision.

## Monitor and cut over

Read `status` for advances, stalled lanes, coverage, missed intervals, due gates, and unresolved write receipts. A lane becomes overdue after two missed intervals. A partial run is not degraded when the lane owns no ready or active work and the rest waits on open asks or named dependencies; status then reports `Blocked on Alexander: N` and `Blocked on others: N` instead. Read cadence and enabled state from the live scheduler. Preserve deliberate holiday slowdowns, paused lanes and the ten-minute Inbox cadence. Measure with `scripts/software-factory/yield.sql` before and after a change. The watchdog reads local Codex schedules for this workspace, skips paused jobs and checks the last two due slots with five minutes of tolerance. Keep `watchdog cadence` for fallback intervals and abandoned-run timeouts. A schedule read error appears in status and desktop alerts. Switch one producer at a time and keep its prior prompt until its handoff is verified.

The overdue list includes repairs that miss their next action or reach the next merge interval without a first action or a named dependency. The run receipt is the history for routine scans; update a criterion only when its decision, outcome, or next action changes. Preserve watermarks and unresolved work when coverage is partial.

The macOS watchdog reports independently of the agent host. Preview with `watchdog plist` and install with `watchdog install --apply`. It notifies once per alert when a run fails or is missed, eligible work becomes overdue, a write needs readback, or the workspace volume drops below 50 GB or 10 GB free; `watchdog notifications off|on` mutes or restores banners.

The helpers are `scripts/software-factory/resume-intake.py` for Start priority work and Resume, `scripts/software-factory/robustness-scan.py` for Robustness, `budget.py` for Claude budget mode, and `codex-handoff.py` for migrating Codex threads. Pass `--workspace` before the subcommand where the helper takes one. Reliability settings live in `.artifacts/software-factory/reliability/scope.json`.

## Clean the workspace

Use `retire-candidates` as a preview. Retirement needs positive evidence of completion, confirmed registration, publication proof and no open work, writer, process, live session or scheduled reference. A settled PR alone cannot override open work. Hold uncertain registrations, orphans, symlinks, masked paths, interrupted operations, local changes and unknown ignored files, including review checkouts. Never use age, a directory name or an archived session as disposal authority.

1. Preview each eligible path with `workctl git worktree clean --strict --jobs 1 --timeout 1800 --json --preserve-commits PATH PATH`. Add `--discard-ignored PATH` only after proving every ignored item is regenerable output. Require exactly one matching would-remove result.
2. Hold one nonblocking exclusive flock on the workspace's real `.worktrees` directory through final revalidation, apply and readback. Writer acquisition takes a shared lock there. If busy, stop. Recheck eligibility, registration, paths, HEAD and preview under the lock. Apply the identical verified command with `--apply` in that process. Keep every recovery ref. Never force or discard local changes.
3. Count only verified removals. Reconcile uncertain results with `workctl history RUN_ID --unsuccessful --json` or `workctl git worktree clean --reconcile RUN_ID --json` before another attempt. Leave unresolved paths untouched. Never remove sessions, evidence, shared caches or other files. Build output recovery is a separate operator decision described in the baseline guide.
