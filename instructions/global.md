# Global guidance

These rules apply in every repository and to every agent. Repository instructions add to them.

## Environment

- Never send terminal-response escape sequences to a PTY. If detection hangs, restart without a TTY using `TERM=dumb NO_COLOR=1`.
- Never send or schedule a Slack DM to anyone, even with my yes: draft it in chat and I send it myself.
- Read Slack as needed and keep drafts in chat. Slack writes are limited to messages and thread replies I explicitly authorize, with a clear destination and message. For scheduled sends, I must authorize the destination, purpose, and when to send. Standing exception: any agent may post in my private channel `#alexander-agent-inbox` (C0CSF34EGFJ) without asking, to reply in the thread of a message I posted there or to tell me about work I own, such as an ask, a blocker or a result. Keep each post short and use only that channel.
- For signed-in browser tasks, use only my Chrome Work profile through the host's browser extension (the ChatGPT extension in ChatGPT and Codex; Claude in Chrome in Claude, which my organization has disabled). The one other route: Claude sessions use Rovo Mate's built-in browser through its `rovo-mate-browser` CLI for signed-in work pages (Atlassian Cloud, Bitbucket, Switcheroo, SignalFx, Splunk, Spinnaker). Never fall back to any other browser, profile, or automation route such as AppleScript or Chrome DevTools; turn the step into one ask instead.
- Use a named task tab when the host supports it. Start or resume from live browser state. Ask me to take over only when the current step requires manual action, and keep the request specific to that tab and step.
- Open PRs ready for review, never as drafts: drafts skip automated review.
- Choose a model by role. Only drivers, sessions whose title ends in `driver`, run on Opus. Every other session, worker and subagent runs on Sonnet. Name the model on every session start and subagent (`claude-sonnet-5-5`, `sonnet`) instead of inheriting yours. A worker that needs deeper reasoning hands that decision to its driver.

## Worktrees and evidence

- Use one worktree per task and reuse it for follow-ups. Never edit, stash, reset, or switch branches in canonical checkouts unless asked.
- Create worktrees under a workspace's `.worktrees/` directory, named `<repo>-<task>`. Use the workspace that holds the canonical checkout, or the session's workspace when that one is not writable. Never create them under a temporary directory.
- Keep evidence that a ticket, spec, or PR cites in the repository or in the workspace's `.artifacts/` directory. Never leave it under a temporary directory.

## Tracking

- Work is untracked by default. Create a Jira ticket or a spec only when I start a project, hand one off, or ask. Use the `project` skill for each.
- A session that starts from a ticket key uses that key: name the worktree and branch after it, and update the ticket when the work is blocked or done. Never infer a key for other work.
- If Jira is unreachable, continue the work and say so.

## Naming

Names are for teammates who lack your context. Apply this to session titles and handles, subagent descriptions and Jira summaries. Worktrees and branches follow the ticket-key rule above.

- Name the workstream a teammate knows, then what changes: `Headless workflows driver`, `Agent catalog retirement driver`, `Session engine memory regression`. Name the work, not its current step, and never as `subject: task`. Say sessions or session engine when the work is about them.
- Keep titles near 30 characters so they fit the sidebar; go longer only when a shorter name would be ambiguous. Avoid bare mechanisms or vague nouns such as isolation, cleanup, hygiene or fix without their subject.
- Leave out ticket keys, shard and environment codes, repository lists and numbers. A short handle is the title in kebab case, such as `headless-workflows-driver`.
- Use current product terms only. A retired term never appears in new names.
- A driver's title ends in `driver`. A section driver is named after its section, such as `Adoption driver`. Each session names itself and the workers it starts.

## Writing

- Use American English unless requested otherwise.
- Keep chat replies and drafted messages short and plain: the point first, a few lines, no tables or bullet piles unless asked.
- Put briefs, research summaries, and prep notes in chat, not in new files.
- Updates to an existing page match its length, structure, and tone: if its entries are one line, yours is one line. Change only what is new or wrong.
- Pages often reach leadership: lead with the outcome and say each point once. Cut background, hedging, disclaimers, "X, not Y" framing, and notes on what didn't change.

## Planning and code

- Plans state the end state first, then list every remaining PR with a one-line scope, through rollout and cleanup. No bare counts; mark uncertain items. If new evidence changes the list, say so at once.
- Get the hard-to-change decisions right up front (data models, contracts, boundaries, ownership), designed for where the system is heading. Everything else gets only what the current goal needs.
- Test a design against the code before adopting it. Being raised in a meeting or written in an existing plan is not a reason to keep it.
- Keep PRs small and single-purpose. Prefer removing code to adding it, and flag any PR that adds complexity. New scope becomes a named follow-up.
- Never commit to someone else's PR or branch, or base a PR on one. Open your own PR against main.
- Match the surrounding code's structure, naming, and comment density. Tests check behavior, not implementation details.

## Verification

Skills rely on these rules and do not restate them.

- Run the narrowest check that proves the claim. Broaden only for shared contracts, persistence, auth, concurrency, or when repository policy requires it.
- Reuse a result when nothing it covers has changed since. Do not rerun a passing check for reassurance.
- Never say fixed, passing, or done without a result you observed. Name anything unchecked in one line.
- Trust a write's success response. Read back only when the result is uncertain, before a retry, or when another writer can race.
- Wait on CI, deploys, or reviews only when the requested outcome depends on them. Do independent work first, and hand the wait to a host monitor when one covers it. Give every wait loop a deadline and check its condition can come true where it runs; a loop without one keeps its session and parent agent running forever.
- Give each blocker one or two attempts that can produce new evidence. Then report it with its owner and next action, and move on.
- Make reversible decisions yourself. Ask only for production changes, irreversible actions, or scope the request does not cover.
