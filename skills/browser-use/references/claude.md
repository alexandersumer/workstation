# Claude

Claude in Chrome is the only route to the signed-in Chrome Work profile; signed-in work pages go through Rovo Mate's browser instead (below). Organization policy decides per session whether it loads, and a blocked session cannot unblock itself.

## Check once per session

The session is blocked when it reports `claude-in-chrome` as disabled by organization policy (`POLICY_BLOCKED`) or `ToolSearch` finds no `mcp__claude-in-chrome__*` tools. The cached policy confirms it: `allow_claude_browser_extension` is `false` in `~/.claude/policy-limits.json`. Treat the result as fixed for the session. Retrying, reconnecting, or reinstalling the extension does not help, and a new session changes nothing until the organization changes its policy.

This is an explicit org restriction, not ZDR: `compliance_taints` in the same file is empty. It worked on 2026-11-26 and 2026-11-27, before the policy took effect, and every session since 2026-12-07 reports it blocked.

## Signed-in steps while blocked

1. Get the data through an authenticated CLI or API first: `twg`, `bb`, `gh`, `workctl`, ops-sherpa for Splunk, or the service's own API.
2. If only the browser can do it, use Rovo Mate's browser (below). If that is unavailable and it is one step, make one ask with the exact URL, the action, and what to paste back.
3. For several browser steps, write a self-contained handoff prompt for ChatGPT or Codex, whose browser extension reaches the Work profile. Include the goal, URLs, steps, what success looks like on the live page, and what to report back.

Then continue independent work.

Never substitute another route to Chrome. That rules out AppleScript, `osascript`, System Events, `open -a "Google Chrome"`, and the Chrome DevTools MCP, which launches a separate Chrome profile that isn't signed in. It also rules out attaching DevTools to the Work profile with `--autoConnect`, `--browser-url`, or remote debugging, which would bypass the policy. These take over the user's screen and still lack the Work session.

## Rovo Mate's browser for signed-in work pages

For signed-in work pages (Jira, Confluence, Atlas, Bitbucket, Switcheroo, SignalFx, Splunk, Spinnaker), drive Rovo Mate's built-in browser, where the user is signed in. Follow the guide the app ships, `/Applications/Rovo.app/Contents/Resources/agent-browser/SKILL.md`, but drive it through `~/.claude/skills/browser-use/scripts/rb` (same commands; `RB_AS` names the pointer): `rb open` a tab, and pass its `tabId` on every command. While the Rovo window is off screen the active tab answers `not_loaded`; `rb` keeps your tab in the background behind a parking tab, waits for the page to render after `open`, and retries reads. It never resends a click, type or press, so read the page back before repeating one. It runs inside the sandbox with no env var. The route is opt-in (Settings > "Browser control for other agents"), loopback-only with a per-launch token, and acts only in the Topic on screen, so the user watches each step. Sign-ins live in the app's own browser and last across restarts; a site that shows its login page needs one sign-in by the user.

- Installed Rovo below alpha 3.0.125 has no guide folder. The Nucleus alpha feed stopped at 3.0.93, so install from Statlas (`rovo-chat-desktop/manifest.txt` `latest_alpha`) instead of waiting for auto-update.

- "No Rovo app is serving the browser API", `no_topic_showing` or `browser_use_off`: make it one ask (open Rovo Mate, turn the setting on, or show a Topic) and continue other work.
- Read back the account on the page before acting, and ask before anything that submits, sends, or deletes.
- In the software factory, the Claude `factory-browser` scheduled task works the `browser` lane; other lanes file browser asks for it instead of driving pages themselves.

## The app's built-in browser

The Browser pane (`mcp__Claude_Browser__preview_*`) is a separate route, controlled by the organization's Built-in browser capability rather than the Claude in Chrome policy. Here it is limited to localhost: `preview_start` on an external URL returns "cannot open or act on external (non-localhost) sites in the preview — disabled by the user's organization administrator" (2026-12-10). Treat that as fixed for the session and don't retry.

If a session's first external `preview_start` succeeds, the capability has changed: use the pane for signed-in steps, with the user signing in once in the pane when the site asks, and verify the account before acting.

## Pages that need no sign-in

- To read a public page, use the `web-fetch` agent.
- For localhost UI, use the Browser pane. It has no Work session.

## When the session loads Claude in Chrome

Load its tools and use the Work profile in this session's tab group. Verify the signed-in account before acting.

- Tools can target only tabs in this session's group. When a tab is "not in Claude's tab group" or the session "has no tab group", open a new tab in the group instead of reusing tab IDs from earlier sessions or summaries.
- When an element reference is gone or the accessibility tree is empty, take a fresh snapshot after the page settles before acting.
