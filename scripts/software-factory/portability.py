#!/usr/bin/env python3
"""Compare project bindings with local desktop metadata. Confirm live delivery in the host."""

import argparse
from collections import defaultdict
from contextlib import closing
import json
from pathlib import Path
import re
import sqlite3
import subprocess


def read_only(path):
    return closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True))


def destination(owner, claude, codex):
    try:
        if re.fullmatch(r"chat:claude/local_[a-zA-Z0-9_-]+", owner):
            ident = owner.split("/")[1]
            paths = list(claude.glob(f"*/*/{ident}.json"))
            if len(paths) != 1:
                return "unknown"
            session = json.loads(paths[0].read_text())
            if session.get("sessionId") != ident:
                return "unknown"
            archived = session.get("isArchived")
            if type(archived) is bool:
                return "archived" if archived else "present"
        elif owner.startswith("chat:local/"):
            with read_only(codex / "state_5.sqlite") as db:
                row = db.execute("SELECT archived FROM threads WHERE id=?", (owner.split("/", 1)[1],)).fetchone()
                if row and row[0] in (0, 1):
                    return "archived" if row[0] else "present"
    except (OSError, ValueError, AttributeError, sqlite3.Error):
        pass
    return "unknown"


def schedules(workspace, claude, codex):
    lanes = defaultdict(list)
    unknown = []

    def record(host, name, enabled, schedule):
        lane = re.sub(r"[ _]+", "-", name.strip().lower())
        if lane == "factory-merge-bitbucket":
            lane = "factory-merge"
        if lane.startswith("factory-"):
            state = "enabled" if enabled is True else "paused" if enabled is False else "unknown"
            lanes[lane].append(dict(host=host, state=state, schedule=schedule))

    try:
        catalogs = list(claude.glob("*/*/scheduled-tasks.json"))
        if not catalogs:
            unknown.append("claude")
        for catalog in catalogs:
            for task in json.loads(catalog.read_text())["scheduledTasks"]:
                if str(Path(task["cwd"]).resolve()) == workspace:
                    record("claude", task["id"], task.get("enabled"), task.get("cronExpression"))
    except (OSError, ValueError, AttributeError, TypeError, KeyError):
        unknown.append("claude")
    try:
        with read_only(codex / "sqlite/codex.db") as db:
            for name, status, cwds, rule in db.execute("SELECT name,status,cwds,rrule FROM automations"):
                if not re.match(r"factory[- _]", name.strip(), re.I):
                    continue
                roots = json.loads(cwds or "[]")
                if not isinstance(roots, list) or not roots:
                    unknown.append("codex")
                elif any(str(Path(path).resolve()) == workspace for path in roots):
                    record("codex", name, {"ACTIVE": True, "PAUSED": False}.get(status), rule)
    except (sqlite3.Error, ValueError, AttributeError, TypeError):
        unknown.append("codex")
    return dict(lanes), sorted(set(unknown))


def report(projects, workspace, claude, codex):
    drivers = {row["project"]: destination(row["owner"], claude, codex) for row in projects["projects"]}
    lanes, unknown = schedules(workspace, claude, codex)
    duplicates = sorted(name for name, rows in lanes.items() if sum(r["state"] == "enabled" for r in rows) > 1)
    return dict(drivers=drivers, lanes=lanes, duplicate_lanes=duplicates, unknown_catalogs=unknown,
                unbound=projects["unbound"], unbound_gates=projects["unbound_gates"], issues=projects["issues"],
                scope="Local metadata for named factory lanes only. Verify live sessions and scheduler delivery before cutover.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", required=True, type=Path)
    workspace = str(parser.parse_args().workspace.resolve(strict=True))
    with read_only(Path(workspace) / ".artifacts/software-factory/state.sqlite3") as db:
        if not db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='projects'").fetchone():
            parser.error("initialize project bindings with workctl before comparing hosts")
    projects = json.loads(subprocess.check_output(
        ["workctl", "--json", "factory", "--workspace", workspace, "projects"], timeout=30))
    home = Path.home()
    print(json.dumps(report(projects, workspace, home / "Library/Application Support/Claude/claude-code-sessions",
                            home / ".codex"), indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
