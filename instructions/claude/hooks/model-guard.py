#!/usr/bin/env python3
"""Only drivers the user asked for run on Opus; everything an agent starts runs on Sonnet.

Sessions: Opus (no cheap model, or a fork, which always inherits) needs the user's
words ("user_asked" or an "offer" card) and, for user_asked, a title ending in "driver".
Agent-proposed ("own_initiative") sessions always run on Sonnet.
Subagents: Sonnet or Haiku, except the opus-reviewer agent. Workflow agents default to
Sonnet through CLAUDE_CODE_SUBAGENT_MODEL in settings.
"""
import json
import sys

CHEAP = ("sonnet", "haiku")
REVIEWER = "opus-reviewer"


def deny(reason):
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
    sys.exit(0)


event = json.load(sys.stdin)
tool = event.get("tool_name", "")
args = event.get("tool_input") or {}
model = str(args.get("model") or "").lower()
cheap = any(name in model for name in CHEAP)

if tool == "mcp__ccd_session__start_session":
    # The user picks a card's start ("offer" asks before anything runs); the brief that
    # follows carries no title, so it is checked when the proposal is made.
    if args.get("proposal_id") or args.get("initiation") == "offer":
        sys.exit(0)
    fork = args.get("context") == "fork"
    if cheap and not fork:
        sys.exit(0)
    driver = str(args.get("title") or "").strip().lower().endswith("driver")
    if driver and args.get("initiation") == "user_asked":
        sys.exit(0)
    deny('Only drivers the user asked for in words run on Opus. Start a "fresh" session '
         'with model "claude-sonnet-5-5"; a fork always inherits Opus.')

if tool == "Agent":
    if args.get("subagent_type") == REVIEWER:
        sys.exit(0)
    if args.get("subagent_type") == "fork":
        deny('Forks run on the parent\'s Opus. Start a fresh agent with model "sonnet" '
             'and a complete brief instead.')
    if not cheap:
        deny('Subagents run on Sonnet. Pass model "sonnet" (or "haiku" for simple reads); '
             f'for an Opus review use subagent_type "{REVIEWER}".')
