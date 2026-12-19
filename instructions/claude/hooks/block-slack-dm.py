#!/usr/bin/env python3
"""Block Slack user and DM destinations before sending or scheduling a message."""
import json
import sys

payload = json.load(sys.stdin)
target = str((payload.get("tool_input") or {}).get("channel_id") or "").strip()
if not target or target.upper().startswith(("U", "W", "D")):
    print(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "Use an authorized Slack channel or draft the message in chat.",
        }
    }))
