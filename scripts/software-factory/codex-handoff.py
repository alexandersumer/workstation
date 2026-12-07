#!/usr/bin/env python3
"""Summarize Codex threads and their open factory work for a Claude session taking them over."""

import argparse
from collections import deque
import json
from pathlib import Path
import re
import sqlite3

HOME = Path.home()
CODEX_STATE = HOME / ".codex/state_5.sqlite"
FACTORY_STATE = HOME / "atlassian/.artifacts/software-factory/state.sqlite3"
PASTED = re.compile(re.escape(str(HOME / ".codex/attachments")) + r"/[^\s\"'`)]+?/Pasted text\.txt")
SKILL_LINK = re.compile(r"\[\$[\w-]+\]\([^)]*\)")
ASSISTANT_LIMIT = 2_500
PASTED_LIMIT = 20_000
EVIDENCE_LIMIT = 400


def read_only(path):
    return sqlite3.connect(f"file:{path}?mode=ro", uri=True)


def text(parts):
    return "".join(part.get("text", "") for part in parts if isinstance(part, dict)).strip()


def inline_pasted(message):
    for path in dict.fromkeys(PASTED.findall(message)):
        try:
            pasted = Path(path).read_text(errors="replace")[:PASTED_LIMIT]
        except OSError:
            continue
        message += f"\n\n[{path}]\n{pasted}"
    return message


def transcript(rollout):
    first = latest = None
    assistant = deque(maxlen=3)
    with open(rollout, encoding="utf-8", errors="replace") as lines:
        for line in lines:
            # Most lines are tool traffic; skip them before paying for a parse.
            if '"UserMessage"' not in line and '"role":"assistant"' not in line:
                continue
            try:
                payload = json.loads(line).get("payload") or {}
            except ValueError:
                continue
            item = payload.get("item") or {}
            if payload.get("type") == "item_completed" and item.get("type") == "UserMessage":
                message = text(item.get("content") or [])
                if SKILL_LINK.sub("", message).strip():
                    first = first or message
                    latest = message
            elif payload.get("type") == "message" and payload.get("role") == "assistant":
                message = text(payload.get("content") or [])
                if message:
                    assistant.append(message[:ASSISTANT_LIMIT])
    return {"first_request": first and inline_pasted(first), "latest_user": latest and inline_pasted(latest),
            "last_assistant": list(assistant)}


def handoff(thread, codex, factory):
    row = codex.execute(
        "SELECT coalesce(nullif(name,''),title),cwd,rollout_path,updated_at FROM threads WHERE id=?",
        (thread,)).fetchone()
    if row is None:
        return {"thread": thread, "error": "unknown Codex thread"}
    title, cwd, rollout, updated = row
    result = {"thread": thread, "title": title[:200], "cwd": cwd, "updated_at": updated}
    try:
        result.update(transcript(rollout))
    except OSError as error:
        result["transcript_error"] = str(error)
    if factory is not None:
        result["open_work"] = [
            {"key": key, "state": state, "due": due, "next_action": action,
             "evidence": evidence[:EVIDENCE_LIMIT]}
            for key, state, due, action, evidence in factory.execute(
                "SELECT key,state,due,next_action,evidence FROM work WHERE owner=?"
                " AND state IN ('ready','active','waiting','blocked') ORDER BY due,key",
                (f"chat:local/{thread}",))
        ]
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("threads", nargs="+", metavar="THREAD_ID")
    parser.add_argument("--codex-state", default=CODEX_STATE, type=Path)
    parser.add_argument("--factory-state", default=FACTORY_STATE, type=Path)
    args = parser.parse_args()
    codex = read_only(args.codex_state)
    factory = read_only(args.factory_state) if args.factory_state.is_file() else None
    print(json.dumps([handoff(thread, codex, factory) for thread in args.threads],
                     ensure_ascii=False, separators=(",", ":")))


if __name__ == "__main__":
    main()
