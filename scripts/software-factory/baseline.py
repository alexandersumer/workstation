#!/usr/bin/env python3
"""Report factory yield, checkout pressure and optionally a separately dated cost audit."""

import argparse
from contextlib import closing
from datetime import datetime, timezone
import json
from pathlib import Path
import sqlite3
import subprocess


def scheduled(db, catalog, root):
    if not catalog.exists():
        return None
    db.execute("ATTACH DATABASE ? AS scheduler", (catalog.as_uri() + "?mode=ro",))
    return [dict(row) for row in db.execute("""
        WITH starts AS (
            SELECT CASE a.name WHEN 'Factory Merge' THEN 'merge-bitbucket'
                       ELSE lower(substr(a.name,9)) END AS lane,
                   r.thread_id, r.status, r.created_at/1000 AS start, r.updated_at/1000 AS finish,
                   lead(r.created_at/1000) OVER (PARTITION BY a.id ORDER BY r.created_at) AS next_start
            FROM scheduler.automation_runs r JOIN scheduler.automations a ON a.id=r.automation_id
            WHERE a.name LIKE 'Factory %' AND a.kind='cron'
              AND (EXISTS (SELECT 1 FROM json_each(a.cwds) WHERE value=?)
                   OR (a.target_type='projectless' AND instr(a.prompt||' ', '--workspace '||?||' ')>0))
              AND r.created_at >= unixepoch('now','-7 days')*1000
        )
        SELECT lane, count(*) AS finished, count(*) FILTER (WHERE NOT EXISTS (
            SELECT 1 FROM runs WHERE runs.lane=starts.lane
              AND started BETWEEN start AND min(finish,coalesce(next_start-1,finish))
              AND (instr(' '||detail||' ', ' thread='||thread_id||' ')>0
                   OR (instr(' '||detail||' ', ' host=codex ')>0 AND instr(detail,'thread=')=0))
        )) AS missing_receipt
        FROM starts WHERE status IN ('ARCHIVED','FAILED','PENDING_REVIEW','COMPLETED')
        GROUP BY lane ORDER BY lane
    """, (str(root), str(root)))]


def ledger(path, catalog=None):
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
        lanes, work, asks, dispatches, blockers = queries
        bound = {row[0] for row in db.execute("""
            SELECT build_worktree FROM work WHERE build_worktree IS NOT NULL
            AND state IN ('candidate','ready','active','waiting','blocked')
        """)}
        report = {"lanes_72h": lanes, "work_72h": work[0], "asks_now": asks[0],
                  "dispatches_7d_mature": dispatches[0], "blockers_now": blockers[0]}
        if catalog is not None:
            report["scheduled_7d"] = scheduled(db, catalog, path.parents[2])
        return report, bound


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
    parser.add_argument("--ledger-only", action="store_true", help="skip checkout inventory")
    parser.add_argument("--storage", action="store_true", help="measure registered checkout allocation (slow)")
    parser.add_argument("--cost", type=Path, help="explicit Claude transcript audit results.json, not an invoice")
    args = parser.parse_args()
    root = args.workspace.resolve()
    command = ["workctl", "git", "worktree", "inventory", "--json", str(root / ".worktrees")]
    if args.storage:
        command.append("--storage")
    report, bound = ledger(root / ".artifacts/software-factory/state.sqlite3", Path.home() / ".codex/sqlite/codex.db")
    report["as_of"] = datetime.now(timezone.utc).isoformat()
    if not args.ledger_only:
        inventory = json.loads(subprocess.check_output(command, timeout=1800))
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
