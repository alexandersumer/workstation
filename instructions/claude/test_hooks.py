"""Exercise the Claude hooks with synthetic PreToolUse events."""
import json
from pathlib import Path
import subprocess
import sys
import unittest


def denied(script, tool, **args):
    event = {"tool_name": tool, "tool_input": args}
    output = subprocess.check_output(
        [sys.executable, Path(__file__).parent / "hooks" / script],
        input=json.dumps(event), text=True, timeout=5,
    )
    return bool(output) and json.loads(output)["hookSpecificOutput"]["permissionDecision"] == "deny"


class GuardTests(unittest.TestCase):
    def test_worker_routing(self):
        hook = "model-guard.py"
        self.assertTrue(denied(hook, "Agent", model="opus"))
        self.assertTrue(denied(hook, "Agent", subagent_type="fork", model="sonnet"))
        self.assertFalse(denied(hook, "Agent", model="sonnet"))
        self.assertFalse(denied(hook, "Agent", subagent_type="opus-reviewer"))
        tool = "mcp__ccd_session__start_session"
        self.assertTrue(denied(hook, tool, title="Project driver", initiation="own_initiative"))
        self.assertFalse(denied(hook, tool, title="Project driver", initiation="user_asked"))

    def test_slack_destinations(self):
        for target in ("D123", "W123", "U123", ""):
            self.assertTrue(denied("block-slack-dm.py", "slack_send_message", channel_id=target))
        self.assertFalse(denied("block-slack-dm.py", "slack_schedule_message", channel_id="C123"))


if __name__ == "__main__":
    unittest.main()
