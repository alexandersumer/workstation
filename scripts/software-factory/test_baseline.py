import runpy
import sqlite3
import tempfile
import unittest
from pathlib import Path


baseline = runpy.run_path(str(Path(__file__).with_name("baseline.py")))


class Baseline(unittest.TestCase):
    def test_read_only_and_separate_verified_merge_and_ask_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "ledger"
            with self.assertRaises(sqlite3.OperationalError):
                baseline["ledger"](path)
            self.assertFalse(path.exists())
            db = sqlite3.connect(path)
            db.executescript("""
                CREATE TABLE runs(lane, advanced, ended, started);
                CREATE TABLE receipts(id, action, result, target, prepared);
                CREATE TABLE work(key, state, updated INTEGER, owner, build_worktree, due, gate_since);
                INSERT INTO work(key,state,updated,owner,build_worktree) VALUES
                    ('pr:main:merge','verified',strftime('%s','now'),'merge','old'),
                    ('pr:main:runtime','verified',strftime('%s','now'),'rollout',NULL),
                    ('pr:main:rollout:stage','verified',strftime('%s','now'),'rollout',NULL),
                    ('ask:merge','verified',strftime('%s','now'),'alexander',NULL),
                    ('build','active',strftime('%s','now'),'resume','current'),
                    ('pr:old:merge','verified',0,'merge',NULL);
            """)
            db.close()
            report, bound = baseline["ledger"](path)
            self.assertEqual(bound, {"current"})
            self.assertEqual(report["work_72h"]["verified"], 4)
            self.assertEqual(report["work_72h"]["verified_runtime_records"], 1)
            self.assertEqual(report["work_72h"]["verified_rollout_records"], 1)
            self.assertEqual(report["work_72h"]["verified_merge_records"], 1)
            self.assertEqual(report["work_72h"]["verified_asks"], 1)

    def test_dispatch_outcomes_and_missing_scheduled_runs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / ".artifacts/software-factory/state.sqlite3"
            path.parent.mkdir(parents=True)
            db = sqlite3.connect(path)
            db.executescript("""
                CREATE TABLE runs(lane, advanced, ended, started, detail);
                INSERT INTO runs VALUES('inbox',0,unixepoch()-20,unixepoch()-50,'host=codex thread=second');
                CREATE TABLE work(key, state, updated, owner, build_worktree, due, gate_since);
                INSERT INTO work VALUES ('task','verified',unixepoch()-85000,'driver',NULL,0,NULL),
                                        ('audit:open','waiting',unixepoch(),'driver',NULL,0,NULL);
                CREATE TABLE receipts(id, action, result, target, prepared);
                INSERT INTO receipts VALUES(1,'dispatch','applied','task',unixepoch()-91000),
                    (2,'dispatch','applied','task',unixepoch()-90000),
                    (3,'dispatch','applied','task',unixepoch()-1000);
            """)
            db.close()
            catalog = root / "jobs"
            jobs = sqlite3.connect(catalog)
            jobs.executescript("""
                CREATE TABLE automations(id,name,kind,cwds,target_type,prompt);
                CREATE TABLE automation_runs(automation_id,thread_id,status,created_at,updated_at);
                INSERT INTO automation_runs VALUES(1,'first','ARCHIVED',(unixepoch()-700)*1000,unixepoch()*1000),
                    (1,'second','ARCHIVED',(unixepoch()-60)*1000,unixepoch()*1000),
                    (1,'third','IN_PROGRESS',unixepoch()*1000,unixepoch()*1000);
            """)
            jobs.execute("INSERT INTO automations VALUES(1,'Factory Inbox','cron','[]','projectless',?)",
                         ("--workspace " + str(root),))
            jobs.commit()
            jobs.close()
            report, _ = baseline["ledger"](path, catalog)
            self.assertEqual(report["scheduled_7d"], [{"lane": "inbox", "finished": 2, "missing_receipt": 1}])
            self.assertEqual(report["dispatches_7d_mature"], dict(dispatches=2, distinct_targets=1,
                             repeats_within_24h=1, verified_targets_24h=1, verified_excluding_admin_24h=1))
            self.assertEqual(report["blockers_now"]["open_findings"], 1)

    def test_partial_measurements_and_linked_output_are_not_counted_as_owned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "target").symlink_to(root)
            (root / "node_modules").mkdir()
            inventory = dict(schema_version=1, orphans=[], broken=[], failed=[], primary_checkouts=[],
                             results=[dict(path=directory, storage=dict(complete=False, allocated_bytes=999))])
            report = baseline["checkouts"](inventory, set(), True)
            self.assertEqual(report["target"], [])
            self.assertEqual(report["node_modules"], [directory])
            self.assertEqual(report["allocation"]["unmeasured"], 1)
            self.assertEqual(report["allocation"]["measured_bytes"], 0)


if __name__ == "__main__":
    unittest.main()
