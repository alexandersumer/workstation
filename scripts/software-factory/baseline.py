#!/usr/bin/env python3
"""Report factory yield, checkout pressure and optionally a separately dated cost audit."""

import argparse
from contextlib import closing
from datetime import datetime, timezone
import json
from pathlib import Path
import sqlite3
import subprocess


def ledger(path):
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        db.row_factory = sqlite3.Row
        db.execute("BEGIN")
        queries = []
        sql = ""
        for line in Path(__file__).with_name("yield.sql").read_text().splitlines(True):
            sql += line
            if sqlite3.complete_statement(sql):
                queries.append([dict(row) for row in db.execute(sql)])
                sql = ""
        lanes, work, asks = queries
        bound = {row[0] for row in db.execute("""
            SELECT build_worktree FROM work WHERE build_worktree IS NOT NULL
            AND state IN ('candidate','ready','active','waiting','blocked')
        """)}
        return {"lanes_72h": lanes, "work_72h": work[0], "asks_now": asks[0]}, bound


def checkouts(inventory, bound, storage):
    if inventory["schema_version"] != 1:
        raise ValueError("unknown worktree inventory schema")
    rows = inventory["results"]
    report = {key: len(inventory[key]) for key in ("orphans", "broken", "failed", "primary_checkouts")}
    states = [row.get("state") or {} for row in rows]
    report.update(
        registered=len(rows),
        open_build_matches=sum(row["path"] in bound for row in rows),
        local_changes=sum(state.get("local_changes") is True for state in states),
        incomplete=sum(not state.get("complete") for state in states),
    )
    for name in ("target", "node_modules"):
        paths = [Path(row["path"]) / name for row in rows]
        report[name] = sorted(str(p.parent) for p in paths if not p.is_symlink() and p.is_dir())
    if storage:
        measured = [row for row in rows if (row.get("storage") or {}).get("complete")]
        measured.sort(key=lambda row: row["storage"]["allocated_bytes"], reverse=True)
        report["allocation"] = {
            "unmeasured": len(rows) - len(measured),
            "measured_bytes": sum(row["storage"]["allocated_bytes"] for row in measured),
            "largest_bytes_by_checkout": {row["path"]: row["storage"]["allocated_bytes"] for row in measured[:10]},
        }
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", required=True, type=Path)
    parser.add_argument("--storage", action="store_true", help="measure registered checkout allocation (slow)")
    parser.add_argument("--cost", type=Path, help="explicit Claude transcript audit results.json, not an invoice")
    args = parser.parse_args()
    root = args.workspace.resolve()
    command = ["workctl", "git", "worktree", "inventory", "--json", str(root / ".worktrees")]
    if args.storage:
        command.append("--storage")
    inventory = json.loads(subprocess.check_output(command, timeout=1800))
    report, bound = ledger(root / ".artifacts/software-factory/state.sqlite3")
    report["as_of"] = datetime.now(timezone.utc).isoformat()
    report["checkouts"] = checkouts(inventory, bound, args.storage)
    if args.cost:
        audit = json.loads(args.cost.read_text())
        report["list_price_usd"] = {
            "requested_window": audit["window"],
            "observed_days": sorted(audit["per_day"]["by_model"]),
            "estimate": round(audit["total_cost"], 2),
            "by_role": {k: round(v, 2) for k, v in audit["class_totals"].items()},
        }
    print(json.dumps(report, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
