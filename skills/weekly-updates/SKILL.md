---
name: weekly-updates
description: Write this week's leadership updates from verified work, in last week's format, across every surface that carries them, including the Alta shiproom page, Atlas projects and Jira tickets. Use when asked for weekly updates, the shiproom update, Atlas updates, or leadership status.
---

Leadership reads these updates. Every surface must be true today, agree with the others, match last week's shape, and add nothing a reader cannot act on.

## Find the surfaces

- The Alta shiproom page: the ALTA space's Shiproom folder (7519659132), titled `Weekly Shiproom YYYY-MM-DD`. If this week's page does not exist, copy last week's there, publish it, and empty the "Accomplished this week" column in every table. Leave every other cell as it is. My parts are the rows whose DRI column names me, the service objective table with its trend column, and the summary paragraph above it.
- Atlas projects I own. Find them with `twg projects` and skip projects where I am only a contributor.
- Jira tickets that track my workstreams, when their status or dates changed this week.
- Any other page or channel the request names.
- Read last week's version of each surface. It is the style reference for everything you write there. Leave other people's parts for them.

## Gather evidence once for every surface

- The window runs from last week's update to today. Ask each owning driver session for a read-only sitrep of that window in the `sitrep` format, plus one evidence line, and ask it to reply to this session. Find drivers with `ListAgents` and `list_sessions`. If a reply does not arrive, read the driver's latest turns with `list_events`. A driver's report is a claim: check any number that changes what you write.
- List my merged PRs for the window with `twg work query --types pr --activity merged`, one day per call, since a call stops at 50 results. Map each workstream to a row and catch work no driver mentioned.
- Read my Slack messages for the window for the dates and commitments I gave others. They override older plans.
- For a workstream without a live driver, read its evidence directory under `.artifacts/`.
- Fill the scorecard with the route in memory `alta-shiproom-slo-scorecard-route`. When an objective moves by more than a few points, find the cause before writing it down, broken down by agent, session and day.
- Evidence ages while you write. Right before each surface, refresh anything still moving, such as gates, open reads and deploys, and let a later report replace an earlier one.

## Write

- Accomplished: where the work stands against its goal, then what this week added, verified live, in one or two plain sentences. State the scope exactly, such as "20% of production hosts" rather than "production". Count something only once it took effect: an approved change that was not saved is not done.
- Remaining: our steps to the goal, ending with the date it is met. What waits on another team goes under Risks with its owner. No placeholder actions such as "monitor" or "follow up".
- Risks and comments: only a date at risk or missed, what it waits on, who acts, and any scope moved out.
- Match last week's length, sentence style, links and mentions on each surface, not its claims: rewrite any cell whose facts moved. Lead with the outcome, as strong as the evidence allows and no stronger. Say each point once per surface. If the shiproom summary paragraph explains a point, the row does not repeat it.
- Leave out PR piles, hedging, "X, not Y" framing, notes on what did not change, renames presented as progress, retired product terms, and pronouns for people.
- Atlas: if this week's update already exists, edit it with `twg projects status-update update` and the update's full ARI; otherwise create one. The summary must fit in 280 characters. At risk or off track needs a risk entry. Move the target date when the evidence moves it.
- Jira: comment only with new facts, and transition a ticket only when its state really changed.

## Write safely and report

- Edit Confluence as HTML. Re-fetch the body and snapshot token right before each write, change only my parts, and keep annotated text verbatim. Read the page back and check each new sentence appears once.
- Before finishing, check that every surface states the same dates, numbers and status for the same workstream.
- Reply with what changed on each surface, and name in one line anything you could not confirm.
