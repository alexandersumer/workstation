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
                CREATE TABLE work(key, state, updated INTEGER, owner, build_worktree);
                INSERT INTO work VALUES
                    ('pr:main:merge','verified',strftime('%s','now'),'merge','old'),
                    ('ask:merge','verified',strftime('%s','now'),'alexander',NULL),
                    ('build','active',strftime('%s','now'),'resume','current'),
                    ('pr:old:merge','verified',0,'merge',NULL);
            """)
            db.close()
            report, bound = baseline["ledger"](path)
            self.assertEqual(bound, {"current"})
            self.assertEqual(report["work_72h"]["verified"], 2)
            self.assertEqual(report["work_72h"]["verified_merge_records"], 1)
            self.assertEqual(report["work_72h"]["verified_asks"], 1)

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
