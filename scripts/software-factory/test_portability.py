"""Desktop metadata can explain a conflict but cannot prove a scheduled delivery."""
from contextlib import closing
import json
from pathlib import Path
import runpy
import sqlite3
import tempfile
import unittest

report = runpy.run_path(str(Path(__file__).with_name("portability.py")))["report"]
PROJECTS = dict(projects=[dict(project="one", owner="chat:claude/local_a"),
                          dict(project="two", owner="chat:local/b")], unbound=[], unbound_gates=[], issues=[])


class PortabilityTests(unittest.TestCase):
    def test_missing_catalogs_are_unknown_and_never_created(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            result = report(PROJECTS, str(Path("/work").resolve()), root, root)
            self.assertEqual(result["unknown_catalogs"], ["claude", "codex"])
            self.assertEqual(result["drivers"], {"one": "unknown", "two": "unknown"})
            self.assertEqual(list(root.iterdir()), [])

    def test_active_overlap_and_archived_driver(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            account = root / "org/account"
            account.mkdir(parents=True)
            (account / "local_a.json").write_text(json.dumps(dict(sessionId="local_a", isArchived=False)))
            (account / "scheduled-tasks.json").write_text(json.dumps(dict(scheduledTasks=[
                dict(id="factory-review", cwd="/work", enabled=False),
                dict(id="factory-merge", cwd="/work", enabled=True),
                dict(id="factory-cleanup", cwd="/other", enabled=True)])))
            (root / "sqlite").mkdir()
            with closing(sqlite3.connect(root / "sqlite/codex.db")) as db:
                db.executescript("""
                    CREATE TABLE automations(name, status, cwds, rrule);
                    INSERT INTO automations VALUES ('Factory Merge Bitbucket','ACTIVE','["/work/"]',NULL),
                      ('Factory Review','ACTIVE','["/work"]',NULL),
                      ('Factory Cleanup','ACTIVE','["/work"]',NULL);
                """)
            with closing(sqlite3.connect(root / "state_5.sqlite")) as db:
                db.executescript("CREATE TABLE threads(id, archived); INSERT INTO threads VALUES ('b',1);")
            result = report(PROJECTS, str(Path("/work").resolve()), root, root)
            self.assertEqual(result["drivers"], {"one": "present", "two": "archived"})
            self.assertEqual(result["duplicate_lanes"], ["factory-merge"])
            self.assertEqual(result["unknown_catalogs"], [])
            self.assertEqual(result["lanes"]["factory-review"][0]["state"], "paused")


if __name__ == "__main__":
    unittest.main()
