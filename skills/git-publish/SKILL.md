---
name: git-publish
description: Commit, push, and open a ready-for-review PR for the current changes, then drive its CI and review comments to green. Use when asked to publish the current changes as a pull request; use git-publish-to-origin to push without one.
---

First check the repository's publishing instructions. For a direct-to-main repository, use `git-publish-to-origin` and stop before the PR workflow below. In workstation, run `./task finish` from the detached task worktree after committing. If the user explicitly requires a PR there, surface the conflict before publishing.

Commit current staged, unstaged, and relevant untracked changes, push to `origin`, then create or report a ready-for-review pull request to the resolved PR destination branch.

Invoking this skill authorizes the git writes publishing needs: stage intended changes, commit, create a branch when needed, push, and create the PR. Ask for permission only when the changes are incoherent, risky, or ambiguous.

Avoid provider-generated titles, branch-name summaries, wrong-repo PRs, and duplicate PRs.

Non-default branches are normal publish sources. Never end with "PR not created" because the branch is non-default or already existed; after pushing, run the PR flow for it.

## Workflow

1. Inspect the current branch, `HEAD`, status, and `git remote get-url --push --all origin`. `origin` needs exactly one push URL, since Git pushes to all of them; it also identifies the provider. If fetch and push URLs name different repositories, stop before PR creation and report it.
2. The destination is the branch `origin/HEAD` points to, else the sole existing `origin/main` or `origin/master`. Only when those are missing or ambiguous, run `git remote set-head origin --auto`; if that still finds no single branch, stop before PR creation and report it.
3. The effective changes are the branch diff (commits on `HEAD` not in the destination, including local commits on the default branch before a publish branch exists) plus the working-tree diff. If both are empty, stop.
4. Publish the coherent changes the user requested. When unrelated work is present, isolate the intended changes on a suitable branch or worktree and preserve the rest. Ask only when the intended scope cannot be determined.
5. Write the PR title and body with `branch-description` from the combined effective changes, and keep them only after its `check_pr_description.py` check passes. The commit subject is that title without repository `[tag]` prefixes. Put any active hold (see Merge holds) in the initial checked `**Merge hold:**` section. Freeze this title/body pair for every provider path below.
6. If HEAD is detached or on the destination/default branch, create a focused source branch at the current commit before committing, keeping existing commits and working-tree changes; pick an unused name without asking. Reuse a suitable existing branch or worktree when continuing its work. Never push directly to the destination branch.
7. Stage intended working-tree changes, excluding unrelated files, and commit with the chosen subject. If there is nothing to commit but a branch diff exists, skip the commit.
8. Push the source branch to `origin`, setting upstream if needed, then always create or report a ready-for-review PR to the resolved destination using the PR flow below.
9. After the PR exists, drive CI and review comments. If the host reports that it is monitoring this exact PR's CI and comments, hand off to it and finish. Otherwise run `clear-merge-blockers` on the PR until CI is green on the latest SHA and nothing actionable remains, or an exact blocker remains.

Before committing, run the repository-required checks and the targeted checks for the change. Before publishing worker-authored changes, including Sonnet work, get one independent read-only review of the effective diff. Use Claude's `opus-reviewer` or a fresh reviewer on the current host. Fix validated findings and review changed portions again. Reuse review evidence for unchanged work. If no independent reviewer is available, stop before publication and report the gap.

## Merge holds

Most PRs have no hold: open them ready to merge as soon as their gates clear. Add a hold only for explicit manual direction or a concrete prerequisite to merging. When one applies, include it in the create request, create one native task per hold naming the predecessor, the required milestone, and the authorized closer, and follow "Merge holds and terminal readback" in the shared factory guide. Preserve holds during description updates and never resolve them as routine review feedback.

## PR flow

Choose tools by the provider of the sole push URL: Bitbucket flows only for Bitbucket-compatible repositories, `gh` only for GitHub. If the provider is unsupported, repository identity is unsafe for review targeting, or tooling is unavailable, stop after the push and report the exact PR blocker instead of trying a wrong-provider command.

Never use Bitbucket MCP to create, list, inspect, or update pull requests during publish. Keep default reviewer assignment enabled and add individual reviewers only when requested. Leave reviewer fields unset on metadata-only updates.
Do not create a new PR with a missing body or one that fails the `branch-description` check.

### Provider-compatible managed PR path, when available

Use a harness-provided PR facility only when it supports the detected provider, exact repository and branch selection, duplicate detection, checked title/body metadata, and the reviewer assignments described below. Otherwise use the provider's CLI.

1. After pushing, inspect PR context for the root from `git rev-parse --show-toplevel`, passing the workspace root when supported. The reported git root, provider, source branch, and destination must match the repository being published.
2. Supply the frozen title and body plus the exact diff fingerprint returned by the inspection step.
3. Create or idempotently ensure the PR with explicit source and destination branches. Add any explicitly requested reviewers without replacing automatic Bitbucket assignments.
4. If the tool reports an existing matching PR, reuse it and continue with its checks and review activity.
5. If it reports stale or wrong-repo metadata, regenerate metadata for the shell-reported root and retry once. If the managed facility still fails, use the provider-native flow below. Read back the exact source and destination before attempting another create.

### Bitbucket PR flow

Use authenticated native `bb` for ordinary creation. When the user, repository instructions, or provider configuration identifies a native review group to attach, use a client with explicit group support or Bitbucket's creation form in Chrome Work. Preserve the form's prefilled groups and reviewers. Treat a separate group as verified only when it appears on the saved PR.

Pass the verified workspace and repository explicitly. Check for an existing PR for the exact source and destination before creating one:

```bash
twg bb prs query --workspace <workspace> --repo <repo> --source <branch> --dest <destination-branch> --state OPEN -n 5 -o json --output-summary none
```

A successful empty result proves absence. If `twg` cannot query it, use `bb pr list --workspace <workspace> --repository <repo> --state open --limit 50 --json` and match both branches. A list at its limit without a match leaves absence unproven. Reuse an existing matching PR.

When absent, use the checked title and description. Inspect installed `bb` help and prepare its credential with `auth-preflight` if needed. Pass the full body as one quoted argument:

```bash
bb pr create --workspace <workspace> --repository <repo> --head <source> --base <destination> --title "$pr_title" --body "$pr_body" --ready
```

`bb` attaches default reviewers in noninteractive mode. Use `--add-default-reviewers` when passing explicitly requested `--reviewer` flags. If `bb` is unavailable, use another authenticated client that supports the applicable assignments or use the Chrome Work form.

A successful create response with a PR ID is the result; use its URL. Read the PR back with `bb pr view <id> --workspace <workspace> --repository <repo> --json` only when you passed explicit reviewers or a review group, to confirm they were saved. If creation returns an uncertain result, query the same branches again and retry once only after a successful lookup proves absence.

### GitHub CLI fallback path

Use only when the push URL is a GitHub repository and `gh` is available. Resolve `<owner/repo>` from the verified push URL and pass it on every call.

1. Check once for an existing open PR:

   ```bash
   gh pr list --repo <owner/repo> --head <branch> --base <destination-branch> --state open --json url --limit 5
   ```

2. If none exists, write the frozen body with real newlines to a temporary file and create one without reviewer flags:

   ```bash
   gh pr create --repo <owner/repo> --title "<subject>" --body-file <description-file> --base <destination-branch> --head <branch>
   ```

3. If `gh` is unavailable, use an authorized GitHub client with equivalent source, destination, metadata, and duplicate checks. If creation fails, look up the exact source and destination. Reuse a matching PR. Retry only after a successful lookup confirms absence and the cause has been addressed. A failed lookup is not an empty result.

## Final response

Report:
- commit hash, or state that no new commit was needed
- subject / PR title
- branch
- push result
- PR result
- CI result: green, or the exact remaining blocker
- Comments: addressed, none actionable, or the exact remaining blocker
