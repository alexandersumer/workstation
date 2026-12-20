#!/usr/bin/env python3
"""Compare project bindings with local desktop metadata. Confirm live delivery in the host."""

import argparse
from collections import defaultdict
from contextlib import closing
import hashlib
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


LANES = {"factory-" + lane for lane in (
    "inbox", "resume", "intake", "merge", "browser", "rollout", "robustness", "review", "cleanup"
)}


def schedules(workspace, claude, codex, watches=None):
    lanes = defaultdict(list)
    unknown = []

    def record(host, name, enabled, schedule, **fields):
        lane = re.sub(r"[ _]+", "-", name.strip().lower())
        if lane == "factory-merge-bitbucket":
            lane = "factory-merge"
        if watches is not None and host == "claude" and not lane.startswith("factory-"):
            if name not in watches and enabled is False:
                return
            lane = name
        elif fields.get("watch"):
            lane = fields.pop("watch")
        elif not lane.startswith("factory-"):
            return
        state = "enabled" if enabled is True else "paused" if enabled is False else "unknown"
        lanes[lane].append(dict(host=host, state=state, schedule=schedule, **fields))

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
            db.row_factory = sqlite3.Row
            for row in db.execute("""SELECT id,name,status,cwds,rrule,kind,target_type,execution_environment,model,
                                     prompt,reasoning_effort FROM automations"""):
                name = row["name"]
                watch = next((key for key, spec in (watches or {}).items()
                              if row["id"] == spec.get("id") or name == spec.get("name")), None)
                if not watch and not re.match(r"factory[- _]", name.strip(), re.I):
                    continue
                roots = json.loads(row["cwds"] or "[]")
                if not isinstance(roots, list):
                    unknown.append("codex")
                    continue
                # Desktop stores ["~"] for projectless jobs. The prompt must bind their workspace.
                if row["target_type"] == "projectless":
                    roots = []
                if roots and all(str(Path(path).expanduser().resolve()) != workspace for path in roots):
                    continue
                if len(roots) > 1 or (not roots and workspace not in row["prompt"]):
                    unknown.append("codex")
                record("codex", name, {"ACTIVE": True, "PAUSED": False}.get(row["status"]), row["rrule"],
                       watch=watch, title=name, id=row["id"], kind=row["kind"], environment=row["execution_environment"],
                       model=row["model"], effort=row["reasoning_effort"],
                       prompt_sha256=hashlib.sha256(row["prompt"].encode()).hexdigest())
    except (sqlite3.Error, ValueError, AttributeError, TypeError):
        unknown.append("codex")
    return dict(lanes), sorted(set(unknown))


def report(projects, workspace, claude, codex, watches=None):
    drivers = {row["project"]: destination(row["owner"], claude, codex) for row in projects["projects"]}
    lanes, unknown = schedules(workspace, claude, codex, watches)
    duplicates = sorted(name for name, rows in lanes.items() if sum(r["state"] == "enabled" for r in rows) > 1)
    inline_sources = {key: destination(spec["source_session"], claude, codex)
                      for key, spec in (watches or {}).items() if spec.get("source_session")}
    return dict(drivers=drivers, lanes=lanes, duplicate_lanes=duplicates, unknown_catalogs=unknown,
                inline_sources=inline_sources,
                unbound=projects["unbound"], unbound_gates=projects["unbound_gates"], issues=projects["issues"],
                scope="Local metadata for named factory lanes only. Verify live sessions and scheduler delivery before cutover.")


def verify(result, projects, manifest, ledger, codex):
    """Compare against an independently captured cutover manifest and a real scheduled pass."""
    errors = []
    expected = manifest["projects"]
    actual = {p["project"]: p["owner"] for p in projects["projects"]}
    if not expected or len(set(expected.values())) != len(expected):
        errors.append("empty or shared driver identity")
    for slug in sorted(actual.keys() | expected.keys()):
        owner = actual.get(slug, "")
        if (owner != expected.get(slug) or not owner.startswith("chat:local/")
                or result["drivers"].get(slug) != "present"):
            errors.append(f"{slug}: missing, changed or unavailable Codex driver")
    for key, state in result["inline_sources"].items():
        if state != "archived":
            errors.append(f"{key}: Claude session timer retirement unconfirmed")
    for field in ("unknown_catalogs", "duplicate_lanes", "unbound", "unbound_gates", "issues"):
        if result[field]:
            errors.append(field)
    for slug, keys in manifest.get("keys", {}).items():
        attached = {r[0] for r in ledger.execute("SELECT key FROM work WHERE project=?", (slug,))}
        for key in sorted(set(keys) - attached):
            errors.append(f"{slug}: missing criterion {key}")

    lanes = manifest["lanes"]
    if set(lanes) != LANES:
        errors.append("manifest must include exactly the nine factory lanes")
    watches = manifest.get("watches", {})
    if LANES.intersection(watches):
        errors.append("watch conflicts with lane")
    for lane in sorted(LANES | watches.keys() | result["lanes"].keys()):
        rows = result["lanes"].get(lane, [])
        old = [r for r in rows if r["host"] == "claude"]
        new = [r for r in rows if r["host"] == "codex"]
        if any(r["state"] != "paused" for r in old):
            errors.append(f"{lane}: Claude enabled or unknown")
        if lane not in LANES and lane not in watches:
            if new:
                errors.append(f"{lane}: unexpected Codex schedule")
            continue
        spec = lanes.get(lane, watches.get(lane, {}))
        if lane in watches and spec.get("retired"):
            proof = Path(spec["proof"]).read_bytes()
            if new or lane.encode() not in proof or hashlib.sha256(proof).hexdigest() != spec.get("proof_sha256"):
                errors.append(f"{lane}: invalid retirement proof or remaining schedule")
            continue
        if len(old) > 1 or (lane in LANES and not old):
            errors.append(f"{lane}: missing or ambiguous Claude schedule")
        if len(new) != 1:
            errors.append(f"{lane}: missing or ambiguous Codex schedule")
            continue
        state = "PAUSED" if lane == "factory-review" else "ACTIVE"
        expected_row = dict(state="enabled" if state == "ACTIVE" else "paused", kind="cron",
                            environment="local", id=spec.get("id"), schedule=spec.get("rrule"),
                            model=spec.get("model"), prompt_sha256=spec.get("prompt_sha256"))
        if "name" in spec:
            expected_row["title"] = spec["name"]
        if "effort" in spec:
            expected_row["effort"] = spec["effort"]
        if spec.get("status") != state:
            errors.append(f"{lane}: incorrect manifest status")
        for field, value in expected_row.items():
            if not value or new[0].get(field) != value:
                errors.append(f"{lane}: incorrect {field}")

    since = manifest["since"]
    if type(since) is not int or since <= 0:
        raise ValueError("since must be a positive Unix timestamp")
    proof = None
    with read_only(codex / "sqlite/codex.db") as db:
        for thread, created in db.execute("""SELECT thread_id,created_at FROM automation_runs
                WHERE automation_id=? AND created_at>=? AND thread_id IS NOT NULL
                AND upper(status) NOT IN ('FAILED','ERROR','CANCELED','CANCELLED') ORDER BY created_at DESC""",
                (lanes.get("factory-inbox", {}).get("id"), since * 1000)):
            run = ledger.execute("""SELECT id,ended FROM runs WHERE lane='inbox' AND outcome='complete'
                AND started>=? AND started BETWEEN ? AND ? AND ended>=started
                AND detail LIKE 'last_ts=%' AND instr(' '||detail||' ', ' host=codex ')>0
                AND instr(' '||detail||' ', ' thread='||?||' ')>0
                ORDER BY started LIMIT 1""", (since, created // 1000, created // 1000 + 600, thread)).fetchone()
            if run:
                proof = dict(thread=thread, run=run[0], ended=run[1])
                break
    return dict(structural_errors=errors, structure_ok=not errors, live_inbox=proof,
                verified=not errors and proof is not None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", required=True, type=Path)
    parser.add_argument("--manifest", type=Path)
    parser.add_argument("--verify-codex", action="store_true")
    args = parser.parse_args()
    if args.verify_codex != bool(args.manifest):
        parser.error("--verify-codex requires --manifest and vice versa")
    workspace = str(args.workspace.resolve(strict=True))
    with read_only(Path(workspace) / ".artifacts/software-factory/state.sqlite3") as db:
        if not db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='projects'").fetchone():
            parser.error("initialize project bindings with workctl before comparing hosts")
    projects = json.loads(subprocess.check_output(
        ["workctl", "--json", "factory", "--workspace", workspace, "projects"], timeout=30))
    home = Path.home()
    manifest = json.loads(args.manifest.read_text()) if args.verify_codex else {}
    result = report(projects, workspace, home / "Library/Application Support/Claude/claude-code-sessions",
                    home / ".codex", manifest.get("watches", {}) if args.verify_codex else None)
    if args.verify_codex:
        try:
            with read_only(Path(workspace) / ".artifacts/software-factory/state.sqlite3") as ledger:
                result.update(verify(result, projects, manifest, ledger, home / ".codex"))
        except (sqlite3.Error, ValueError, KeyError, OSError, TypeError, AttributeError) as exc:
            result.update(verified=False, error=str(exc))
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0 if result.get("verified", True) else 1


if __name__ == "__main__":
    raise SystemExit(main())
