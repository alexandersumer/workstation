#!/usr/bin/env python3
"""Regression cases for the scheduler entry points with read-only provider fixtures."""

import json
import runpy
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent
RESUME = runpy.run_path(str(ROOT / "resume-intake.py"))
ROBUSTNESS = runpy.run_path(str(ROOT / "robustness-scan.py"))
BUDGET = runpy.run_path(str(ROOT / "budget.py"))
NOW = 1796092812
MINUTE = 60_000


def local(day, hour=12):
    return int(time.mktime((2026, 6, day, hour, 0, 0, 0, 0, -1)))


class BudgetTests(unittest.TestCase):
    def mode(self, spent, now):
        return BUDGET["assess"](spent, 10_000, now)["mode"]

    def test_spend_on_pace_runs_normally_and_reports_the_month_position(self):
        result = BUDGET["assess"](5_000, 10_000, local(16))
        self.assertEqual(result["mode"], "normal")
        self.assertEqual(result["remaining"], 5_000)
        self.assertLess(result["projected"], 10_000)

    def test_spend_ahead_of_pace_throttles(self):
        self.assertEqual(self.mode(4_000, local(10)), "throttle")

    def test_early_month_spend_does_not_throttle_on_a_short_sample(self):
        self.assertEqual(self.mode(900, local(2)), "normal")
        self.assertEqual(self.mode(900, local(3)), "throttle")

    def test_nearly_spent_budget_stops_at_any_point_in_the_month(self):
        self.assertEqual(self.mode(9_500, local(1, 1)), "stop")
        self.assertEqual(self.mode(9_499, local(30, 23)), "normal")

    def test_missing_usage_never_extends_the_last_observation_or_clears_a_stop(self):
        observed = BUDGET["observed"]
        with tempfile.TemporaryDirectory() as temp:
            cache = Path(temp) / "budget.json"
            now = local(16)
            self.assertEqual(observed(None, 10000, now, cache)["mode"], "stop")
            self.assertEqual(observed(1000, 10000, now, cache)["mode"], "normal")
            self.assertEqual(observed(None, 10000, now + 3600, cache)["mode"], "throttle")
            self.assertEqual(observed(None, 10000, now + 3601, cache)["mode"], "stop")
            observed(9600, 10000, now + 4000, cache)
            self.assertEqual(observed(1000, 10000, now + 4001, cache)["mode"], "stop")
            self.assertEqual(observed(None, 10000, now + 4002, cache)["spent"], 9600)

    def test_untrusted_or_prior_month_usage_cannot_authorize_work(self):
        observed = BUDGET["observed"]
        with tempfile.TemporaryDirectory() as temp:
            cache = Path(temp) / "budget.json"
            now = local(1, 0)
            for contents in ("{", "null", '{"at": 0, "spent": 0}',
                             json.dumps({"at": now + 1, "spent": 0}),
                             json.dumps({"at": now, "spent": float("nan")})):
                cache.write_text(contents)
                self.assertEqual(observed(None, 10000, now, cache)["mode"], "stop")
            observed(9900, 10000, now - 1, cache)
            self.assertEqual(observed(None, 10000, now, cache)["usage"], "unavailable")
            self.assertEqual(observed(0, 10000, now, cache)["mode"], "normal")

    def test_cli_prints_one_json_object(self):
        output = subprocess.run(
            [sys.executable, "-I", str(ROOT / "budget.py"), "--spent", "12.5", "--now", str(local(16))],
            capture_output=True, text=True, check=True).stdout
        self.assertEqual(set(json.loads(output)), {"mode", "spent", "budget", "pace", "projected", "remaining"})


class ResumeTests(unittest.TestCase):
    def test_directly_authorized_work_does_not_wait_for_intake_scoring(self):
        queue = RESUME["queue"]
        record = {
            "state": "ready", "key": "direct-fix", "repo": "w/r", "due": NOW, "owner": "resume",
            "source": "explicit", "criterion": "The reported regression is fixed",
            "next_action": "Reproduce the failure", "evidence": "User request",
        }
        unmeasured = {**record, "key": "discovered", "source": "jira", "admitted": True}

        def factory(_workspace, *args):
            if args[0] == "build-slots":
                return {"free": 2, "slots": [{"repo": "w/other"}]}
            return {"items": [record, unmeasured] if args[4] == "ready" else []}

        with patch.dict(queue.__globals__, factory=factory), patch.object(RESUME["time"], "time", return_value=NOW):
            result = queue("/fixture", "start")
        self.assertEqual(result["runnable"], [record])
        self.assertEqual(result["needs_readiness"], [unmeasured])

    def test_due_gate_visible_while_builder_has_active_work(self):
        queue = RESUME["queue"]
        reserve = RESUME["reserve"]
        checks = {
            "state": "waiting", "key": "approval", "due": NOW - 60, "owner": "resume",
            "source": "explicit", "baseline": "unapproved", "signal": "approval",
            "decision": "resume", "impact": "delivery",
        }
        build = {**checks, "state": "active", "key": "build", "due": NOW + 3600}
        calls = []

        def factory(workspace, command, *args):
            calls.append(command)
            if command == "build-claim":
                self.assertEqual(args, ("approval", "factory-resume", "--prerequisite-verified"))
                raise RESUME["IntakeError"]("repository already has active builder work")
            if command == "list":
                self.assertEqual(args[:3], ("--owner", "resume", "--state"))
                return {"items": [item for item in (checks, build) if item["state"] == args[3]]}
            self.fail(f"unexpected factory write: {command}")

        with patch.dict(queue.__globals__, factory=factory), patch.object(RESUME["time"], "time", return_value=NOW):
            result = queue("/fixture", "resume")
            self.assertEqual(result["active"], ["build"])
            self.assertEqual(result["runnable"], [])
            self.assertEqual([item["key"] for item in result["recheck"]], ["approval"])
            with self.assertRaisesRegex(RESUME["IntakeError"], "repository already has active builder work"):
                reserve("/fixture", "resume", "approval", True)
        self.assertEqual(calls[-1], "build-claim")
        self.assertNotIn("put", calls)

    def test_incomplete_outcome_metadata_does_not_hide_a_due_gate(self):
        queue = RESUME["queue"]
        gate = {"state": "blocked", "key": "access", "due": NOW, "owner": "resume", "source": "explicit"}

        def factory(workspace, command, *args):
            self.assertEqual(command, "list")
            self.assertEqual(args[:3], ("--owner", "resume", "--state"))
            return {"items": [gate] if args[3] == "blocked" else []}

        with patch.dict(queue.__globals__, factory=factory), patch.object(RESUME["time"], "time", return_value=NOW):
            self.assertEqual(queue("/fixture", "resume")["recheck"], [gate])


class RobustnessAuthTests(unittest.TestCase):
    def test_a_lapsed_token_is_refreshed_once_and_the_query_retried(self):
        provider_json = ROBUSTNESS["provider_json"]
        calls = []
        outcomes = iter([(77, '{"error": {"code": "AUTH_INVALID"}}'), (0, "{}"), (0, '{"items": []}'),
                         (77, '{"error": {"code": "AUTH_INVALID"}}')])

        def run_twg(args, _timeout):
            calls.append(args[:2])
            code, stdout = next(outcomes)
            return subprocess.CompletedProcess(args, code, stdout, "")

        with patch.dict(provider_json.__globals__, run_twg=run_twg, refreshed=False):
            self.assertEqual(provider_json(["opsgenie", "alert"]), {"items": []})
            with self.assertRaisesRegex(ROBUSTNESS["IncompleteScan"], "AUTH_INVALID"):
                provider_json(["opsgenie", "alert"])
        self.assertEqual(calls, [["opsgenie", "alert"], ["auth", "refresh"], ["opsgenie", "alert"],
                                 ["opsgenie", "alert"]])


class RobustnessTests(unittest.TestCase):
    def setUp(self):
        self.scan = ROBUSTNESS["scan"]
        self.now = NOW * 1000
        self.alert = {
            "id": "older-p1", "group": "one-signal", "priority": "P1", "status": "acked",
            "created": self.now - 49 * 60 * MINUTE, "last": self.now - 49 * 60 * MINUTE,
            "count": 1,
        }
        self.state = {}

    def test_due_work_filters_owner_before_pagination(self):
        due_work = ROBUSTNESS["due_work"]
        item = {"owner": "robustness", "key": "alert", "state": "ready", "due": NOW}

        def factory(workspace, command, *args):
            self.assertEqual(command, "list")
            self.assertEqual(args[:3], ("--owner", "robustness", "--due"))
            return {"items": [item]}

        with patch.dict(due_work.__globals__, factory=factory):
            result = due_work("/fixture")
        self.assertTrue(result["coverage"]["complete"])
        self.assertEqual(result["items"], [item])

    def observe(self, opened, *, complete=True, recent=None):
        scope = {"main_repos": ["test"], "soak_repo": "test", "soak_pattern": "soak", "routes": {"test": []}}
        def settled_builds(scope, repo, pattern):
            return {"complete": True, "scanned": 1, "builds": [
                {"completed_ms": self.now - MINUTE, "result": "SUCCESS"},
            ]}

        def recent_alerts(scope, route, last_checkpoint, now):
            return recent or {}, [{"complete": True}], now

        def query(scope, route, *args):
            return opened, {"complete": complete}

        with patch.dict(self.scan.__globals__, settled_builds=settled_builds, recent_alerts=recent_alerts, query=query):
            return self.scan(self.state, self.now, scope)

    def test_busy_lane_never_scans_or_advances_a_checkpoint(self):
        start = ROBUSTNESS["scan_with_receipt"]
        def busy(workspace, *args):
            self.assertEqual(args, ("begin", "robustness", "--exclusive"))
            raise ROBUSTNESS["IncompleteScan"]("lane busy")
        with tempfile.TemporaryDirectory() as temp, patch.dict(start.__globals__, factory=busy):
            checkpoint = Path(temp) / "checkpoint.json"
            with self.assertRaisesRegex(ROBUSTNESS["IncompleteScan"], "lane busy"):
                start({}, NOW, Path(temp), checkpoint)
            self.assertFalse(checkpoint.exists())

    def test_scope_requires_verified_responder_ids(self):
        scope = {
            "site": "ops",
            "soak_repo": "test", "soak_pattern": "soak",
            "routes": {"Platform": ["team-0000000000"]},
        }
        with tempfile.TemporaryDirectory() as workspace:
            inventory = Path(workspace) / ".artifacts/software-factory/repositories.json"
            inventory.parent.mkdir(parents=True)
            inventory.write_text(json.dumps({
                "bitbucket_workspace": "acme",
                "repositories": {"test": ["reliability"], "agent-memory": ["intake", "review"]},
            }))
            path = Path(workspace) / "scope.json"
            path.write_text(json.dumps(scope))
            self.assertEqual(ROBUSTNESS["read_scope"](path, workspace), {
                **scope, "bitbucket_workspace": "acme", "main_repos": ["test"],
            })
            subprocess_result = subprocess.check_output([
                sys.executable, ROOT / "repository_scope.py", "--workspace", workspace, "--lane", "intake",
            ])
            self.assertEqual(json.loads(subprocess_result), {
                "bitbucket_workspace": "acme", "repositories": ["agent-memory"],
            })
            scope["routes"]["Platform"] = []
            path.write_text(json.dumps(scope))
            with self.assertRaisesRegex(ROBUSTNESS["IncompleteScan"], "routes"):
                ROBUSTNESS["read_scope"](path, workspace)

    def test_a_scan_a_day_or_a_missed_run_after_the_last_one_leaves_no_catch_up(self):
        now = NOW * 1000
        recent_alerts = ROBUSTNESS["recent_alerts"]
        reply = lambda *args: ([], {"source": "alerts", "complete": True, "scanned": 0})
        for gap in (240, 24 * 60 + 10, 48 * 60 + 10):
            with self.subTest(gap=gap), patch.dict(recent_alerts.__globals__, query=reply):
                _, coverage, checkpoint = recent_alerts({}, "route", now - gap * MINUTE, now)
                self.assertTrue(all(result["complete"] for result in coverage), coverage)
                self.assertEqual(checkpoint, now)

    def test_acknowledged_p1_stays_due_after_48_hours(self):
        result = self.observe({self.alert["id"]: self.alert})
        self.assertEqual(result["outcome"], "complete")
        self.assertEqual([item["alert_id"] for item in result["candidates"]], [self.alert["id"]])

    def test_keeps_recheck_on_partial_read_and_retires_on_complete_read(self):
        opened = {self.alert["id"]: self.alert}
        self.observe(opened)
        self.state["pending"][self.alert["group"]]["due"] = self.now + 30 * MINUTE
        self.assertEqual(self.observe(opened)["due_groups"], 0)
        result = self.observe({}, complete=False)
        self.assertEqual(result["outcome"], "partial")
        self.assertEqual(result["due_groups"], 0)
        self.assertIn(self.alert["group"], self.state["pending"])
        self.now += 31 * MINUTE
        self.assertEqual(self.observe({}, complete=False)["due_groups"], 1)
        self.assertEqual(self.observe({})["due_groups"], 0)
        self.assertEqual(self.state["pending"], {})

    def test_closed_alert_cannot_hide_an_unresolved_urgent_alert_in_same_group(self):
        ongoing = {**self.alert, "priority": "P2"}
        closed = {**self.alert, "id": "closed-p1", "status": "closed", "last": self.now - MINUTE}
        result = self.observe({ongoing["id"]: ongoing}, recent={closed["id"]: closed})
        self.assertEqual([item["alert_id"] for item in result["candidates"]], [ongoing["id"]])


if __name__ == "__main__":
    unittest.main()
