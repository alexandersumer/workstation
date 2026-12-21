"""Desktop metadata can explain a conflict but cannot prove a scheduled delivery."""
from contextlib import closing
import hashlib
import json
from pathlib import Path
import runpy
import sqlite3
import tempfile
import unittest

module = runpy.run_path(str(Path(__file__).with_name("portability.py")))
report = module["report"]
AUTOMATIONS = """CREATE TABLE automations(name, status, cwds, rrule, id, kind, execution_environment,
                 model, prompt, reasoning_effort,target_type);"""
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
                db.executescript(AUTOMATIONS + """
                    INSERT INTO automations(name,status,cwds,rrule,prompt) VALUES ('Factory Merge Bitbucket','ACTIVE','["/work/"]',NULL,'prompt'),
                      ('Factory Review','ACTIVE','["/work"]',NULL,'prompt'),
                      ('Factory Cleanup','ACTIVE','["/work"]',NULL,'prompt');
                """)
            with closing(sqlite3.connect(root / "state_5.sqlite")) as db:
                db.executescript("CREATE TABLE threads(id, archived); INSERT INTO threads VALUES ('b',1);")
            result = report(PROJECTS, str(Path("/work").resolve()), root, root)
            self.assertEqual(result["drivers"], {"one": "present", "two": "archived"})
            self.assertEqual(result["duplicate_lanes"], ["factory-merge"])
            self.assertEqual(result["unknown_catalogs"], [])
            self.assertEqual(result["lanes"]["factory-review"][0]["state"], "paused")


    def test_codex_requires_complete_structure_and_scheduled_delivery(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            account = root / "org/account"
            account.mkdir(parents=True)
            catalog = account / "scheduled-tasks.json"
            lanes = module["LANES"]
            tasks = [dict(id=name, cwd=str(root), enabled=False) for name in lanes]
            catalog.write_text(json.dumps(dict(scheduledTasks=tasks)))
            (root / "sqlite").mkdir()
            with closing(sqlite3.connect(root / "state_5.sqlite")) as db:
                db.executescript("CREATE TABLE threads(id, archived); INSERT INTO threads VALUES ('x',0);")
            projects = dict(projects=[dict(project="sample", owner="chat:local/x")],
                            unbound=[], unbound_gates=[], issues=[])
            manifest = dict(since=100, projects={"sample": "chat:local/x"}, keys={"sample": ["one"]}, lanes={})
            with closing(sqlite3.connect(root / "sqlite/codex.db")) as jobs, closing(sqlite3.connect(":memory:")) as ledger:
                ledger.executescript("""
                    CREATE TABLE work(project,key);
                    INSERT INTO work VALUES ('sample','one');
                    CREATE TABLE runs(id,lane,outcome,started,ended,detail);
                    INSERT INTO runs VALUES (1,'inbox','complete',120,130,'last_ts=15 host=claude');
                """)
                jobs.executescript(AUTOMATIONS + "CREATE TABLE automation_runs(automation_id, thread_id, created_at, status);")
                for name in lanes:
                    status = "PAUSED" if name == "factory-review" else "ACTIVE"
                    manifest["lanes"][name] = dict(id=name, rrule="daily", status=status, model="test",
                                                   prompt_sha256=hashlib.sha256(str(root).encode()).hexdigest())
                    jobs.execute("""INSERT INTO automations VALUES (?,?,'["~"]','daily',?,
                                 'cron','local','test',?,'low','projectless')""",
                                 (name, status, name, str(root)))
                jobs.commit()

                def check():
                    result = report(projects, str(root), root, root, manifest.get("watches", {}))
                    return module["verify"](result, projects, manifest, ledger, root)

                self.assertTrue(check()["structure_ok"])
                self.assertFalse(check()["verified"])
                jobs.execute("INSERT INTO automation_runs VALUES ('factory-inbox','run',110000,'FAILED')")
                jobs.commit()
                self.assertIsNone(check()["live_inbox"])
                ledger.execute("UPDATE runs SET detail='last_ts=15 host=codex thread=run'")
                self.assertIsNone(check()["live_inbox"])
                jobs.execute("UPDATE automation_runs SET status='UNREAD'")
                jobs.commit()
                ledger.execute("UPDATE runs SET detail='last_ts=15 host=codex thread=other'")
                self.assertIsNone(check()["live_inbox"])
                ledger.execute("UPDATE runs SET detail='last_ts=15 host=codex thread=run'")
                self.assertTrue(check()["verified"])
                jobs.execute("UPDATE automations SET name='factory-browser' WHERE name='factory-resume'")
                jobs.commit()
                self.assertIn("factory-browser: unexpected Codex schedule", check()["structural_errors"])
                jobs.execute("UPDATE automations SET name='factory-resume' WHERE name='factory-browser'")
                jobs.commit()
                proof = root / "proof"
                proof.write_text("watch-one completed")
                manifest["watches"] = {"watch-one": dict(retired=True, proof=str(proof),
                    proof_sha256=hashlib.sha256(proof.read_bytes()).hexdigest())}
                self.assertTrue(check()["verified"])
                proof.write_text("changed")
                tasks.append(dict(id="other", cwd=str(root), enabled=True))
                tasks[0]["enabled"] = True
                catalog.write_text(json.dumps(dict(scheduledTasks=tasks)))
                jobs.execute("UPDATE automations SET prompt='changed' WHERE name='factory-resume'")
                jobs.execute("DELETE FROM automations WHERE name='factory-intake'")
                jobs.commit()
                projects["unbound_gates"].append({"key": "gate"})
                ledger.execute("DELETE FROM work")
                errors = check()["structural_errors"]
                self.assertIn("other: Claude enabled or unknown", errors)
                self.assertIn("watch-one: invalid retirement proof or remaining schedule", errors)
                self.assertIn("unbound_gates", errors)
                self.assertIn("sample: missing criterion one", errors)
                self.assertIn("factory-resume: incorrect prompt_sha256", errors)
                self.assertIn("factory-intake: missing or ambiguous Codex schedule", errors)
                self.assertIn(tasks[0]["id"] + ": Claude enabled or unknown", errors)


if __name__ == "__main__":
    unittest.main()
