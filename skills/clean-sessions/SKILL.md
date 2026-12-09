---
name: clean-sessions
description: Delete finished Claude desktop sessions in as few approval cards as possible. Use when asked to clean up, prune, or delete done sessions.
---

Deletion needs the user's approval card and is unavailable in scheduled runs, so run this only in a turn the user typed. Sessions are kept or deleted, never archived.

1. List every session with `list_sessions` (limit 500) and the scheduled tasks with `list_scheduled_tasks`.
2. Delete without reading the transcript: a scheduled-task run, meaning its title equals a task's title exactly, with `live: false`. The factory ledger holds its result. Match whole titles: `Factory decisions` is a driver, not the `Factory` lanes.
3. Delete a non-lane session only when its last report says its work is done and nothing remains in flight: no open PR, watcher, pending live check, or next step it owns. Read the last few events with `list_events`. Keep section and project drivers, pinned sessions, and any session with live side sessions.
4. Delete leaves before their parents, 25 per `delete_session` call, with a one-line reason.
5. Report counts deleted and each kept session that looked finished, with what it is still waiting on.
