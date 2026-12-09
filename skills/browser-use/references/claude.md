# Claude

Claude in Chrome is the only route to the signed-in Chrome Work profile, and it is disabled by organization policy. While its tools are reported as unavailable, there is no signed-in browser in Claude.

## Signed-in steps

1. Get the data through an authenticated CLI or API first: `twg`, `bb`, `gh`, `workctl`, ops-sherpa for Splunk, or the service's own API.
2. If only the browser can do it, make one ask with the exact URL, the action, and what to paste back. Then continue independent work.

Never substitute another route to Chrome. That rules out AppleScript, `osascript`, System Events, `open -a "Google Chrome"`, and the Chrome DevTools MCP, which launches a separate Chrome profile that isn't signed in. It also rules out attaching DevTools to the Work profile with `--autoConnect`, `--browser-url`, or remote debugging, which would bypass the policy. These take over the user's screen and still lack the Work session.

## Pages that need no sign-in

- To read a public page, use the `web-fetch` agent.
- For localhost UI and public pages that need interaction, use the app's Browser pane (`mcp__Claude_Browser__preview_*`). It has no Work session.

## When Claude in Chrome is enabled again

Load its tools and use the Work profile in a named task tab. Verify the signed-in account before acting.
