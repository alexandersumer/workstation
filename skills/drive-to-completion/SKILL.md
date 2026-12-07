---
name: drive-to-completion
description: Take ownership of unfinished engineering work and keep working until the outcome is delivered and verified. Use when asked to pick up a session, finish an effort, keep going until done, or drive remaining work through review, CI, merge, or acceptance.
---

Start with the requested outcome and observable acceptance criteria. Reuse the existing plan or task list. For a Jira key, use `project` to resolve the repo, spec, worktree, and active ownership. Check a handoff claim against its source only when the next action depends on it.

When the Resume heartbeat supplies a factory criterion and action, confirm scope and take that action first. Read and update the existing criterion with `workctl --json factory --workspace WORKSPACE` using the absolute workspace path. To recover a handoff without a key, use `list --owner chat:HOST/ID --due` or filter by the complete provider repository slug.

## Advance and verify

1. **Take the highest-impact authorized action.** Carry existing authorization through the repository workflow: edit, test, publish, address feedback, and verify. Merge when it is in scope and the gates pass. Use authorized dev or staging targets. Get authorization for production changes, irreversible work, or scope beyond the request; make reversible decisions yourself.
2. **Recover from a failure.** Start from recorded attempts. Diagnose, then try an authorized alternative or a retry that can produce new evidence; use `auth-preflight` for the exact credential. Fix in-scope failures. Show a pre-existing failure against the baseline and name its owner. Never bypass checks or fake results. After two attempts on one blocker produce no new evidence, make the concrete owner request when authorized, or name the request and recipient, and move on to independent work.
3. **Keep gates moving without sitting on them.** Work independent items first. When a host monitor or verified continuation covers a check, queue, deploy, or review, hand the wait to it with the exact trigger. Otherwise watch inside the turn at a cadence suited to the gate. For time-gated checks, record the earliest eligible time and how the work resumes.
4. **Prove the outcome at its boundary.** Use the normal entry point and observe what callers see. For a reported bug, show the check failing on the baseline when that costs one command. Verify hosted checks on the delivered commit. For live acceptance, record the environment, deployed revision, and observed behavior. Local, hosted, and deployed evidence prove different claims.
5. **Repeat.** Update the plan, runbook, or criterion when a result changes the next action. A subtask or published increment is progress. Continue while any criterion has an action you can take.

Finish when each criterion has current proof, a verified continuation, or a named external dependency with its owner. Mark an active goal complete only when its outcome is achieved. Report what advanced, the decisive evidence, and any remaining dependency, owner, and next action.
