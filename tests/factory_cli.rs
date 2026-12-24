//! Factory recovery and coverage through the public workctl entry point.
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Factory(tempfile::TempDir);

impl Factory {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".config/workctl");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("owner-aliases"),
            "Alexandra Example\naexample\n",
        )
        .unwrap();
        Self(root)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn invoke(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_workctl"))
            .env("HOME", self.path())
            .args(["--json", "factory", "--workspace"])
            .arg(self.path())
            .args(args)
            .output()
            .unwrap()
    }

    /// Lane waits need a dependency link; fixtures that are not about that rule get one.
    fn run(&self, args: &[&str]) -> Value {
        let after = |flag: &str| {
            args.iter()
                .position(|arg| *arg == flag)
                .and_then(|index| args.get(index + 1))
                .copied()
        };
        let mut args = args.to_vec();
        if args.first() == Some(&"put")
            && matches!(after("--state"), Some("waiting" | "blocked"))
            && after("--dependency").is_none()
            && after("--owner").is_some_and(|owner| {
                !owner.starts_with("chat:")
                    && !["alexander", "aexample", "Alexandra Example"].contains(&owner)
            })
        {
            args.extend(["--dependency", "https://example.test/asked"]);
        }
        let args = args.as_slice();
        let output = self.invoke(args);
        assert!(
            output.status.success(),
            "{args:?}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn fail(&self, args: &[&str], message: &str) {
        let output = self.invoke(args);
        assert!(!output.status.success(), "{args:?} should fail");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            result["error"].as_str().unwrap().contains(message),
            "{result}"
        );
    }

    fn start(&self, lane: &str) -> String {
        self.run(&["begin", lane])["run"].to_string()
    }

    fn claim(&self, resource: &str) -> String {
        self.run(&["claim", resource, "worker-a"])["claim"]
            .as_str()
            .unwrap()
            .into()
    }

    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(
            self.path()
                .join(".artifacts/software-factory/state.sqlite3"),
        )
        .unwrap()
    }
}

fn lane<'a>(report: &'a Value, key: &str) -> &'a Value {
    report["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["lane"] == key)
        .unwrap()
}

fn backdate_run(factory: &Factory, run: &str, seconds: i64) {
    factory
        .db()
        .execute(
            "UPDATE runs SET started=started-?2 WHERE id=?1",
            rusqlite::params![run.parse::<i64>().unwrap(), seconds],
        )
        .unwrap();
}

fn run_row(factory: &Factory, run: &str) -> (Option<String>, Option<String>) {
    factory
        .db()
        .query_row(
            "SELECT outcome,detail FROM runs WHERE id=?1",
            [run.parse::<i64>().unwrap()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

#[test]
fn a_dead_scheduled_writer_releases_its_lane_without_stealing_live_work() {
    let factory = Factory::new();
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".codex/sqlite");
    std::fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("codex.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE automations(id,name,kind,cwds,target_type,prompt);
        CREATE TABLE automation_runs(automation_id,thread_id,status);
        INSERT INTO automation_runs VALUES(1,'first','IN_PROGRESS'),(1,'second','IN_PROGRESS');",
    )
    .unwrap();
    db.execute(
        "INSERT INTO automations VALUES(1,'Factory Merge','cron',json_array(?1),'project','')",
        [factory.path().canonicalize().unwrap().to_str().unwrap()],
    )
    .unwrap();
    let start = |id: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_workctl"))
            .env("HOME", home.path())
            .env("CODEX_THREAD_ID", id)
            .args(["--json", "factory", "--workspace"])
            .arg(factory.path())
            .args(["begin", "merge-bitbucket", "--exclusive"])
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let first = start("first")["run"].as_i64().unwrap().to_string();
    assert_eq!(
        run_row(&factory, &first).1.as_deref(),
        Some("host=codex thread=first")
    );
    assert!(start("second")["error"]
        .as_str()
        .unwrap()
        .contains("lane busy"));
    backdate_run(&factory, &first, 86400);
    assert!(start("second")["error"]
        .as_str()
        .unwrap()
        .contains("lane busy"));
    db.execute(
        "UPDATE automation_runs SET status='ARCHIVED' WHERE thread_id='first'",
        [],
    )
    .unwrap();
    assert!(start("second")["run"].as_i64().unwrap() > first.parse().unwrap());
    assert_eq!(run_row(&factory, &first).0.as_deref(), Some("failed"));
}

#[test]
fn a_second_begin_reuses_the_open_run_within_one_cadence() {
    let factory = Factory::new();
    let first = factory.run(&["begin", "review"]);
    let second = factory.run(&["begin", "review"]);
    assert_eq!(second["run"], first["run"]);
    assert_eq!(second["reused"], true);
    assert!(first.get("reused").is_none());
    let other = factory.run(&["begin", "resume"]);
    assert_ne!(other["run"], first["run"]);
    factory.fail(&["begin", "review", "--exclusive"], "lane busy");
    let exclusive = factory.run(&["begin", "rollout", "--exclusive"]);
    assert!(exclusive.get("reused").is_none());
}

#[test]
fn begin_supersedes_a_run_older_than_one_cadence() {
    let factory = Factory::new();
    let old = factory.start("review");
    backdate_run(&factory, &old, 2_400);
    factory.fail(&["begin", "review", "--exclusive"], "lane busy");
    let fresh = factory.run(&["begin", "review"]);
    assert_ne!(fresh["run"].to_string(), old);
    assert!(fresh.get("reused").is_none());
    let (outcome, detail) = run_row(&factory, &old);
    assert_eq!(outcome.as_deref(), Some("failed"));
    assert_eq!(
        detail.unwrap(),
        format!("abandoned: superseded by run {}", fresh["run"])
    );
}

#[test]
fn status_closes_runs_open_longer_than_twice_the_cadence() {
    let factory = Factory::new();
    let orphan = factory.start("review");
    let live = factory.start("resume");
    backdate_run(&factory, &orphan, 3_700);
    factory.run(&["status"]);
    assert_eq!(run_row(&factory, &orphan).0.as_deref(), Some("failed"));
    assert_eq!(run_row(&factory, &live).0, None);
}

#[test]
fn finishing_another_lane_respects_the_configured_abandonment_window() {
    let factory = Factory::new();
    factory.run(&["watchdog", "cadence", "robustness", "14400"]);
    let live = factory.start("robustness");
    let other = factory.start("review");
    backdate_run(&factory, &live, 7 * 3600);
    factory.run(&[
        "finish",
        &other,
        "complete",
        "--advanced",
        "0",
        "--scanned",
        "0",
        "--eligible",
        "0",
    ]);
    assert_eq!(run_row(&factory, &live).0, None);
    factory.fail(&["begin", "robustness", "--exclusive"], "lane busy");
    backdate_run(&factory, &live, 3600);
    factory.run(&["begin", "robustness", "--exclusive"]);
    assert_eq!(run_row(&factory, &live).0.as_deref(), Some("failed"));
}

#[test]
fn starting_a_merge_run_delivers_current_policy_to_its_worker() {
    let factory = Factory::new();
    for lane in ["merge-bitbucket", "merge-github"] {
        let run = factory.run(&["begin", lane]);
        assert_eq!(run["lane"], lane);
        let policy = run["merge_policy"]
            .as_str()
            .expect("merge policy at run start");
        assert!(
            policy.contains("Merge or queue ready PRs as soon as their current head is verified")
        );
        assert!(policy.contains("Retain provider-valid approvals"));
        assert!(policy.contains("explicit merge hold"));
        assert!(policy.contains("a concrete prerequisite to merging"));
        assert!(policy.contains("inspect resolved tasks too"));
        assert!(policy.contains("leave queued merges and running checks due"));
        assert!(policy.contains("list --owner merge-bitbucket --capability pr-task --due"));
        assert!(policy.contains("recheck mergeability in the same pass"));
        assert!(policy.contains("Only the named actor clears a manual hold"));
    }
    assert!(factory.run(&["begin", "resume"])["merge_policy"].is_null());
}

#[test]
fn rejecting_invalid_task_keys_keeps_unreachable_work_out_of_the_queue() {
    let factory = Factory::new();
    let mut record = [
        "put",
        "pr:bitbucket/workspace/repository/12ask:34",
        "--repo",
        "workspace/repository",
        "--source",
        "explicit",
        "--owner",
        "merge-bitbucket",
        "--capability",
        "pr-task",
        "--state",
        "waiting",
        "--due",
        "1",
        "--criterion",
        "Predecessor is merged",
        "--next-action",
        "Read the predecessor state",
        "--evidence",
        "Provider task 34",
    ];
    factory.fail(&record, "PR_ID:task:TASK_ID");
    record[1] = "pr:bitbucket/workspace/elsewhere/12:task:34";
    factory.fail(&record, "matching repository");
    record[1] = "pr:bitbucket/workspace/repository/12:task:0";
    factory.fail(&record, "PR_ID:task:TASK_ID");
    assert!(factory.run(&["list", "--capability", "pr-task"])["items"]
        .as_array()
        .unwrap()
        .is_empty());
    record[1] = "pr:bitbucket/workspace/repository/12:task:34:2026-12-02T00:00:00Z";
    assert_eq!(factory.run(&record)["key"], record[1]);
    let legacy = "pr:bitbucket/workspace/repository/12ask:34";
    factory
        .db()
        .execute(
            "UPDATE work SET key=?1 WHERE key=?2",
            rusqlite::params![legacy, record[1]],
        )
        .unwrap();
    record[1] = legacy;
    record[11] = "canceled";
    assert_eq!(factory.run(&record)["state"], "canceled");
}

#[test]
fn a_completed_pr_task_stays_due_until_provider_readback() {
    let factory = Factory::new();
    let pr = "pr:bitbucket/workspace/repository/12";
    let task = format!("{pr}:task:34");
    let merge = format!("{pr}:merge");
    let record_task = |key, capability, state, evidence| {
        factory.run(&[
            "put",
            key,
            "--repo",
            "workspace/repository",
            "--source",
            "explicit",
            "--owner",
            "merge-bitbucket",
            "--capability",
            capability,
            "--state",
            state,
            "--due",
            "1",
            "--criterion",
            "Published head passes the task's check",
            "--next-action",
            "Resolve task 34 after proof",
            "--evidence",
            evidence,
        ])
    };
    record_task(&task, "pr-task", "waiting", "Provider task 34");
    record_task(&merge, "merge", "waiting", "Provider PR 12");
    let due = || {
        factory.run(&[
            "list",
            "--owner",
            "merge-bitbucket",
            "--capability",
            "pr-task",
            "--due",
        ])
    };
    assert_eq!(due()["items"].as_array().unwrap().len(), 1);
    assert_eq!(due()["items"][0]["key"], task);

    let claim = factory.claim(pr);
    let prepare = |claim, observed| {
        [
            "prepare",
            claim,
            "task",
            "--expected",
            "verified-head",
            "--observed",
            observed,
            "--intent",
            "Resolve native task 34 after verifying the check",
        ]
    };
    factory.fail(&prepare(&claim, "new-head"), "provider head differs");
    let github = factory.claim("pr:github/owner/repository/12");
    factory.fail(
        &prepare(&github, "verified-head"),
        "needs a Bitbucket PR claim",
    );
    let receipt = factory.run(&prepare(&claim, "verified-head"))["receipt"].to_string();
    factory.fail(&["claim", pr, "next-worker"], "reconcile receipt");
    assert_eq!(due()["items"][0]["key"], task);

    let proof = "Provider task 34 is RESOLVED";
    factory.run(&["resolve", &receipt, "applied", "--evidence", proof]);
    record_task(&task, "pr-task", "verified", proof);
    assert!(due()["items"].as_array().unwrap().is_empty());
    assert_eq!(
        factory.run(&["list", "--owner", "merge-bitbucket", "--due"])["items"][0]["key"],
        merge
    );
}

#[test]
fn watchdog_marks_lanes_overdue_after_two_scheduled_intervals() {
    for (key, cadence) in [
        ("merge-bitbucket", 10 * 60),
        ("review", 30 * 60),
        ("cleanup", 2 * 60 * 60),
    ] {
        let factory = Factory::new();
        let run = factory.start(key);
        factory.run(&[
            "finish",
            &run,
            "complete",
            "--advanced",
            "0",
            "--scanned",
            "0",
            "--eligible",
            "0",
        ]);
        let db = factory.db();
        for (elapsed, expected) in [(2 * cadence - 60, "healthy"), (2 * cadence, "overdue")] {
            db.execute(
                "UPDATE runs SET started=unixepoch()-?1,ended=unixepoch()-?1 WHERE id=?2",
                rusqlite::params![elapsed, run],
            )
            .unwrap();
            let report = factory.run(&["watchdog", "tick"]);
            assert_eq!(lane(&report, key)["cadence_seconds"], cadence, "{key}");
            assert_eq!(lane(&report, key)["state"], expected, "{key}");
        }
    }
}

#[test]
fn an_idle_github_merge_lane_is_never_overdue() {
    let factory = Factory::new();
    let run = factory.start("merge-github");
    factory.run(&[
        "finish",
        &run,
        "complete",
        "--advanced",
        "0",
        "--scanned",
        "0",
        "--eligible",
        "0",
    ]);
    factory
        .db()
        .execute(
            "UPDATE runs SET started=unixepoch()-86400,ended=unixepoch()-86400 WHERE id=?1",
            [&run],
        )
        .unwrap();
    let report = factory.run(&["watchdog", "tick"]);
    assert_eq!(lane(&report, "merge-github")["state"], "healthy");
}

#[test]
fn required_ci_repair_stays_visible_until_work_starts_and_provider_checks_pass() {
    let factory = Factory::new();
    let pr = "pr:bitbucket/workspace/repository/12";
    let key = format!("{pr}:ci");
    let from = "aa0123456789";
    let to = "bb0123456789";
    let observe = |state, head| {
        factory.run(&[
            "observe-ci",
            pr,
            state,
            "--source-sha",
            head,
            "--evidence",
            "Required PR build checked at the live source head",
        ])
    };
    let items = || factory.run(&["list", "--pr", pr, "--repairs"])["items"][0].clone();
    let put = |state, owner, extra: &[&str]| {
        let mut args = vec![
            "put",
            &key,
            "--repo",
            "workspace/repository",
            "--source",
            "explicit",
            "--criterion",
            "Required builds pass",
            "--owner",
            owner,
            "--next-action",
            "Recheck the failed required build",
            "--capability",
            "Required CI repair",
            "--due",
            "0",
            "--state",
            state,
            "--evidence",
            "Failed required Bitbucket build 123",
        ];
        args.extend(extra);
        factory.run(&args)
    };

    assert!(observe("clear", from)["state"].is_null());
    assert_eq!(observe("failed", from)["state"], "ready");
    let detected = items()["repair_detected_at"].clone();
    assert!(detected.is_number());
    let chat = "chat:local/unavailable-repair-owner";
    put("waiting", chat, &["--signal", "The next hosted build"]);
    assert_eq!(items()["signal"], from);
    assert_eq!(observe("failed", from)["state"], "waiting");
    assert_eq!(factory.run(&["status"])["overdue"][0]["key"], key);
    assert_eq!(factory.run(&["status"])["overdue"][0]["owner"], chat);
    assert!(items()["repair_started_at"].is_null());
    factory
        .db()
        .execute(
            "UPDATE work SET repair_detected_at=1,due=9999999999 WHERE key=?1",
            [&key],
        )
        .unwrap();
    assert_eq!(factory.run(&["status"])["overdue"][0]["key"], key);
    let detected = items()["repair_detected_at"].clone();

    put(
        "blocked",
        "merge-bitbucket",
        &[
            "--dependency",
            "Alex must authorize this source branch push",
        ],
    );
    assert_eq!(factory.run(&["status"])["overdue"], json!([]));
    let retry_args = |claim: &str, head: &str| {
        [
            "prepare",
            claim,
            "ci-retry",
            "--expected",
            head,
            "--observed",
            head,
            "--before",
            "pullrequests:main",
            "--intent",
            "Retry timed-out runner 123",
        ]
        .map(str::to_owned)
    };
    let retry = retry_args(&factory.claim(pr), from);
    let receipt = factory.run(&retry.iter().map(String::as_str).collect::<Vec<_>>());
    factory.run(&[
        "resolve",
        &receipt["receipt"].to_string(),
        "applied",
        "--evidence",
        "Hosted build 124 started",
    ]);
    let retry = retry_args(&factory.claim(pr), "aa0123456789bbbb");
    factory.fail(
        &retry.iter().map(String::as_str).collect::<Vec<_>>(),
        "already has a retry receipt",
    );
    put(
        "active",
        "merge-bitbucket",
        &[
            "--first-action",
            "Started retry 124 for confirmed runner loss",
        ],
    );
    // Repeating the record is not progress; a repair's first recorded action is.
    let run = factory.run(&["begin", "merge-bitbucket"])["run"].to_string();
    let advance = [
        "advance",
        &run,
        &key,
        "provider-write",
        "--evidence",
        "Retry 124",
    ];
    let first = "Started retry 124 for confirmed runner loss";
    put("active", "merge-bitbucket", &["--first-action", first]);
    factory.fail(&advance, "qualifying");
    factory
        .db()
        .execute(
            "UPDATE work SET repair_started_at=NULL WHERE key=?1",
            [&key],
        )
        .unwrap();
    put("active", "merge-bitbucket", &["--first-action", first]);
    assert_eq!(factory.run(&advance)["advanced"], 1);
    put(
        "waiting",
        "merge-bitbucket",
        &["--dependency", "Bitbucket pipeline 124 is running"],
    );
    assert!(items()["repair_started_at"].is_number());
    assert_eq!(
        items()["repair_start_evidence"],
        "Started retry 124 for confirmed runner loss"
    );
    assert_eq!(observe("failed", to)["state"], "ready");
    assert_eq!(items()["repair_detected_at"], detected);
    assert!(items()["repair_dependency"].is_null());
    factory.fail(
        &[
            "observe-ci",
            pr,
            "clear",
            "--source-sha",
            from,
            "--evidence",
            "A response from the previously observed revision",
        ],
        "different recorded head",
    );
    assert_eq!(
        factory.run(&[
            "observe-ci",
            pr,
            "clear",
            "--source-sha",
            "cc0123456789",
            "--previous-head",
            to,
            "--evidence",
            "All required builds passed on the fixed PR head",
        ])["state"],
        "verified"
    );
    assert!(items()["repair_verified_at"].is_number());
    assert_eq!(
        factory.run(&["list", "--repairs", "--due"])["items"],
        json!([])
    );
    assert_eq!(observe("failed", to)["state"], "ready");
    assert!(items()["repair_started_at"].is_null());
    assert!(items()["repair_verified_at"].is_null());
}

#[test]
fn only_provider_observation_settles_a_repair() {
    let factory = Factory::new();
    let pr = "pr:bitbucket/workspace/repository/12";
    let key = format!("{pr}:ci");
    let observe = |state| {
        factory.run(&[
            "observe-ci",
            pr,
            state,
            "--source-sha",
            "aa0123456789",
            "--evidence",
            "Required Bitbucket build checked at the current head",
        ])
    };
    observe("failed");
    for state in ["verified", "canceled"] {
        factory.fail(
            &[
                "put",
                &key,
                "--repo",
                "workspace/repository",
                "--source",
                "explicit",
                "--criterion",
                "Required builds pass",
                "--owner",
                "merge-bitbucket",
                "--next-action",
                "None",
                "--capability",
                "Required CI repair",
                "--due",
                "0",
                "--state",
                state,
                "--evidence",
                "Chat marked the repair complete",
            ],
            "must be settled with observe-ci or observe-conflict",
        );
    }
    factory
        .db()
        .execute(
            "UPDATE work SET state='verified',signal='old chat metadata' WHERE key=?1",
            [&key],
        )
        .unwrap();
    assert_eq!(observe("clear")["state"], "verified");
    let item = &factory.run(&["list", "--pr", pr, "--repairs"])["items"][0];
    assert_eq!(item["signal"], "aa0123456789");
    assert!(item["repair_verified_at"].is_number());
}

#[test]
fn an_existing_conflict_survives_the_repair_progress_upgrade() {
    use std::fs::{DirBuilder, OpenOptions};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let factory = Factory::new();
    let dir = factory.path().join(".artifacts/software-factory");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .unwrap();
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(dir.join("state.sqlite3"))
        .unwrap();
    let db = factory.db();
    db.execute_batch(include_str!("../src/factory/schema.sql"))
        .unwrap();
    db.execute_batch("PRAGMA user_version=1;
        INSERT INTO installed VALUES (1);
        INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,updated,signal)
        VALUES('pr:bitbucket/workspace/repository/12:conflict','workspace/repository','explicit','Fix conflict',
          'merge-bitbucket','Recover Git access','Git repair',0,'blocked','SSH failure',0,unixepoch()-3600,'aa0123456789/bb0123456789');"
    ).unwrap();
    drop(db);

    let overdue = factory.run(&["status"]);
    assert_eq!(overdue["overdue"][0]["next_action"], "Recover Git access");
    assert_eq!(
        factory.run(&[
            "observe-conflict",
            "pr:bitbucket/workspace/repository/12",
            "conflicting",
            "--source-sha",
            "aa0123456789",
            "--target-sha",
            "bb0123456789",
            "--evidence",
            "Current provider conflict",
        ])["state"],
        "blocked"
    );
    let item = &factory.run(&["list", "--repairs"])["items"][0];
    assert_eq!(item["evidence"], "SSH failure");
    assert!(item["repair_detected_at"].is_number());
}

#[test]
fn a_destination_change_reopens_conflict_repair_without_releasing_the_merge_hold() {
    let factory = Factory::new();
    let pr = "pr:bitbucket/workspace/repository/12";
    let merge = format!("{pr}:merge");
    let conflict = format!("{pr}:conflict");
    let src = "aa0123456789";
    let dst = "bb0123456789";
    let observe = |status, source, target| {
        factory.run(&[
            "observe-conflict",
            pr,
            status,
            "--source-sha",
            source,
            "--target-sha",
            target,
            "--evidence",
            "Fresh provider mergeability on the observed source and target",
        ])
    };
    let put = |key, state, owner, action, evidence| {
        factory.run(&[
            "put",
            key,
            "--repo",
            "workspace/repository",
            "--source",
            "explicit",
            "--criterion",
            "Verify terminal outcome",
            "--owner",
            owner,
            "--next-action",
            action,
            "--capability",
            "provider readback",
            "--due",
            "0",
            "--state",
            state,
            "--evidence",
            evidence,
        ])
    };

    put(
        &merge,
        "waiting",
        "human",
        "Merge manually",
        "Unresolved provider hold",
    );
    assert_eq!(observe("clear", src, dst)["state"], Value::Null);
    assert_eq!(
        observe("conflicting", src, "cc0123456789")["state"],
        "ready"
    );
    let due = factory.run(&["list", "--conflicts", "--due"]);
    assert_eq!(due["items"][0]["key"], conflict);
    assert_eq!(due["items"][0]["owner"], "merge-bitbucket");
    assert_eq!(due["items"].as_array().unwrap().len(), 1);

    put(
        &conflict,
        "blocked",
        "merge-bitbucket",
        "Recheck Git access",
        "SSH failed",
    );
    assert_eq!(
        observe("conflicting", src, "cc0123456789")["state"],
        "blocked"
    );
    assert_eq!(
        factory.run(&["list", "--conflicts", "--due"])["items"][0]["evidence"],
        "SSH failed"
    );
    assert_eq!(
        observe("clear", "dd0123456789", "cc0123456789")["state"],
        "verified"
    );
    assert!(factory.run(&["list", "--conflicts", "--due"])["items"]
        .as_array()
        .unwrap()
        .is_empty());

    assert_eq!(
        observe("conflicting", "dd0123456789", "ee0123456789")["state"],
        "ready"
    );
    let items = factory.run(&["list"]);
    let hold = items["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["key"] == merge)
        .unwrap();
    assert_eq!(hold["state"], "waiting");
    assert_eq!(hold["owner"], "human");
    assert_eq!(hold["next_action"], "Merge manually");
    assert_eq!(hold["evidence"], "Unresolved provider hold");
}

#[test]
fn optional_lanes_join_the_watchdog_when_they_start() {
    for (key, cadence) in [("intake", 60 * 60), ("robustness", 900), ("inbox", 1800)] {
        let factory = Factory::new();
        let initial = factory.run(&["status"]);
        assert!(initial["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["lane"] != key));

        let db = factory.db();
        db.execute("UPDATE installed SET at=unixepoch()-86400", [])
            .unwrap();
        let first = factory.start(key);
        let report = factory.run(&["watchdog", "tick"]);
        assert_eq!(lane(&report, key)["state"], "running");
        assert_eq!(lane(&report, key)["cadence_seconds"], cadence);

        db.execute(
            "UPDATE runs SET started=unixepoch()-?1 WHERE id=?2",
            rusqlite::params![2 * cadence, first],
        )
        .unwrap();
        let retry = factory.start(key);
        let report = factory.run(&["watchdog", "tick"]);
        assert_eq!(lane(&report, key)["state"], "overdue");
        assert!(report["alerts"]
            .as_array()
            .unwrap()
            .contains(&Value::from(format!("{key}: overdue"))));

        factory.run(&[
            "finish",
            &retry,
            "complete",
            "--advanced",
            "0",
            "--scanned",
            "0",
            "--eligible",
            "0",
        ]);
        let report = factory.run(&["watchdog", "tick"]);
        assert_eq!(lane(&report, key)["state"], "healthy");
        assert_eq!(lane(&report, key)["coverage"], "complete");
    }
}

#[test]
fn ongoing_partial_coverage_and_a_missed_schedule_have_distinct_health() {
    let factory = Factory::new();
    let run = factory.start("review");
    factory.run(&[
        "finish",
        &run,
        "partial",
        "--advanced",
        "0",
        "--scanned",
        "12",
        "--detail",
        "Repository ownership unresolved",
    ]);
    factory
        .db()
        .execute("UPDATE installed SET at=unixepoch()-7200", [])
        .unwrap();

    let active = factory.run(&["watchdog", "tick"]);
    let review = lane(&active, "review");
    assert_eq!(review["state"], "degraded");
    assert_eq!(review["coverage"], "partial");
    assert!(review["last_complete"].is_null());
    assert_eq!(review["last_finished"], review["ended"]);

    factory
        .db()
        .execute(
            "UPDATE runs SET started=unixepoch()-3600,ended=unixepoch()-3600 WHERE lane='review'",
            [],
        )
        .unwrap();
    let unresolved = factory.start("review");
    factory
        .db()
        .execute(
            "UPDATE runs SET started=unixepoch()-25000 WHERE id=?1",
            [&unresolved],
        )
        .unwrap();
    let independent = factory.start("merge-github");
    factory.run(&[
        "finish",
        &independent,
        "complete",
        "--advanced",
        "0",
        "--scanned",
        "1",
        "--eligible",
        "0",
    ]);

    let stale = factory.run(&["watchdog", "tick"]);
    assert_eq!(lane(&stale, "review")["state"], "overdue");
    assert_eq!(lane(&stale, "merge-github")["state"], "healthy");
}

#[test]
fn a_failed_queue_does_not_hide_an_independent_healthy_empty_queue() {
    let factory = Factory::new();
    let bb = factory.start("merge-bitbucket");
    let gh = factory.start("merge-github");
    factory.fail(
        &["finish", &gh, "complete", "--advanced", "0"],
        "scanned and eligible",
    );
    factory.run(&[
        "finish",
        &bb,
        "failed",
        "--advanced",
        "0",
        "--detail",
        "Bitbucket HTTP 401",
    ]);
    factory.run(&[
        "finish",
        &gh,
        "complete",
        "--advanced",
        "0",
        "--scanned",
        "0",
        "--eligible",
        "0",
    ]);
    // A retry being in flight must not hide the last failed scan.
    factory.start("merge-bitbucket");
    factory
        .db()
        .execute("UPDATE installed SET at=unixepoch()-4000", [])
        .unwrap();
    let report = factory.run(&["watchdog", "tick"]);
    assert_eq!(lane(&report, "merge-bitbucket")["coverage"], "failed");
    assert_eq!(lane(&report, "merge-github")["state"], "healthy");
    assert_eq!(lane(&report, "review")["state"], "overdue");
    let retry = factory.start("merge-bitbucket");
    factory.run(&[
        "finish",
        &retry,
        "complete",
        "--advanced",
        "0",
        "--scanned",
        "3",
        "--eligible",
        "1",
    ]);
    assert_eq!(
        lane(&factory.run(&["status"]), "merge-bitbucket")["state"],
        "no-progress"
    );
}

#[test]
fn competing_writes_and_a_lost_response_reconcile_before_retry() {
    let factory = Factory::new();
    let resource = "pr:bitbucket/atlassian/alta/123";
    let success_count = std::thread::scope(|scope| {
        let first = scope.spawn(|| factory.invoke(&["claim", resource, "worker-a"]));
        let second = scope.spawn(|| factory.invoke(&["claim", resource, "worker-b"]));
        [first.join().unwrap(), second.join().unwrap()]
            .into_iter()
            .filter(|output| output.status.success())
            .map(|output| serde_json::from_slice::<Value>(&output.stdout).unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(success_count.len(), 1);
    let token = success_count[0]["claim"].as_str().unwrap();
    factory.fail(
        &[
            "prepare",
            token,
            "merge",
            "--expected",
            "head-a",
            "--observed",
            "head-b",
            "--intent",
            "Merge a head that changed after review",
        ],
        "provider head differs",
    );
    let receipt = factory.run(&[
        "prepare",
        token,
        "merge",
        "--expected",
        "head-a",
        "--observed",
        "head-a",
        "--intent",
        "Merge the reviewed head",
    ])["receipt"]
        .to_string();
    let idle_claim = factory.claim("chat:local/expired");
    // A provider-side effect happened, then the worker lost its response and expired.
    let provider = factory.path().join("provider-merge");
    std::fs::write(&provider, "MERGED head-a").unwrap();
    factory
        .db()
        .execute("UPDATE claims SET expires=0", [])
        .unwrap();
    let run = factory.start("merge-bitbucket");
    factory.run(&[
        "finish",
        &run,
        "complete",
        "--advanced",
        "0",
        "--scanned",
        "1",
        "--eligible",
        "0",
    ]);
    factory.fail(&["release", &idle_claim], "claim missing");
    assert_eq!(
        factory
            .db()
            .query_row(
                "SELECT count(*) FROM claims WHERE token=?1",
                [token],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    factory.fail(&["claim", resource, "recovery"], "reconcile receipt");
    let pending = factory.run(&["pending", "--resource", resource]);
    assert_eq!(pending["receipts"][0]["expected"], "head-a");
    let confirmed = std::fs::read_to_string(provider).unwrap();
    factory.run(&["resolve", &receipt, "applied", "--evidence", &confirmed]);
    factory.run(&["resolve", &receipt, "applied", "--evidence", &confirmed]);
    factory.fail(
        &["resolve", &receipt, "absent", "--evidence", "other"],
        "cannot transition",
    );
    assert!(factory.run(&["pending"])["receipts"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn settling_merge_preserves_the_acceptance_handoff_across_retries() {
    let factory = Factory::new();
    let merge = "pr:bitbucket/workspace/repository/12:merge";
    let runtime = "pr:bitbucket/workspace/repository/12:runtime";
    let put = |key, state, owner, action, evidence| {
        factory.run(&[
            "put",
            key,
            "--repo",
            "workspace/repository",
            "--source",
            "explicit",
            "--criterion",
            "Verify terminal outcome",
            "--owner",
            owner,
            "--next-action",
            action,
            "--capability",
            "provider readback",
            "--due",
            "0",
            "--state",
            state,
            "--evidence",
            evidence,
        ])
    };
    let source_sha = "aa01234567890123456789012345678901234567bb";
    let merge_sha = "bb01234567890123456789012345678901234567aa";
    let settle = [
        "settle-merge",
        merge,
        "--acceptance",
        runtime,
        "--source-sha",
        source_sha,
        "--merge-sha",
        merge_sha,
        "--evidence",
        "provider confirmed both revisions",
    ];

    put(
        merge,
        "waiting",
        "merge-bitbucket",
        "Read terminal merge",
        "PR 12",
    );
    factory.fail(&settle, "record the acceptance check");
    let waiting = factory.run(&["list", "--due"]);
    assert_eq!(waiting["items"][0]["state"], "waiting");

    let other_runtime = "pr:bitbucket/workspace/repository/13:runtime";
    put(
        other_runtime,
        "active",
        "rollout",
        "Verify PR 13",
        "PR 13 evidence",
    );
    let mut wrong_pr = settle;
    wrong_pr[3] = other_runtime;
    factory.fail(&wrong_pr, "must belong to the same pull request");
    let after_mismatch = factory.run(&["list", "--due"]);
    assert_eq!(after_mismatch["items"][0]["key"], other_runtime);
    assert!(after_mismatch["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["key"] == merge && row["state"] == "waiting" && row["evidence"] == "PR 12"));
    assert!(after_mismatch["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["key"] == other_runtime && row["evidence"] == "PR 13 evidence"));
    let one_pr = factory.run(&["list", "--pr", "pr:bitbucket/workspace/repository/12"]);
    assert_eq!(one_pr["items"].as_array().unwrap().len(), 1);
    assert_eq!(one_pr["items"][0]["key"], merge);
    put(
        other_runtime,
        "canceled",
        "rollout",
        "No further action",
        "Fixture complete",
    );

    put(
        runtime,
        "active",
        "rollout",
        "Verify the serving revision",
        "Existing rollout evidence",
    );
    let resource = "pr:bitbucket/workspace/repository/12";
    let claim = factory.claim(resource);
    let receipt = factory.run(&[
        "prepare",
        &claim,
        "merge",
        "--expected",
        source_sha,
        "--observed",
        source_sha,
        "--intent",
        "Submit the recorded PR to the merge queue",
    ])["receipt"]
        .to_string();
    factory.run(&[
        "resolve",
        &receipt,
        "applied",
        "--evidence",
        "Provider confirmed queued",
    ]);
    assert_eq!(
        factory.run(&["list", "--due"])["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let readback = factory.run(&settle);
    assert_eq!(readback["state"], "verified");
    assert_eq!(factory.run(&settle), readback);

    let current = factory.run(&["list"]);
    let items = current["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let merge_check = items.iter().find(|item| item["key"] == merge).unwrap();
    let acceptance = items.iter().find(|item| item["key"] == runtime).unwrap();
    assert_eq!(merge_check["state"], "verified");
    assert_eq!(acceptance["state"], "active");
    assert_eq!(acceptance["owner"], "rollout");
    assert_eq!(acceptance["next_action"], "Verify the serving revision");
    let evidence = acceptance["evidence"].as_str().unwrap();
    assert!(evidence.ends_with("Existing rollout evidence"));
    assert_eq!(evidence.matches(merge_sha).count(), 1);

    let mut mismatched = settle;
    mismatched[7] = "abcdef123456789012345678901234567890abcd";
    factory.fail(&mismatched, "already verified with different evidence");

    let docs_only = "pr:bitbucket/workspace/repository/13:merge";
    put(
        docs_only,
        "waiting",
        "merge-bitbucket",
        "Read terminal merge",
        "PR 13",
    );
    let doc_proof = [
        "settle-merge",
        docs_only,
        "--release-at-merge",
        "--source-sha",
        source_sha,
        "--merge-sha",
        merge_sha,
        "--evidence",
        "provider confirmed the documentation merge",
    ];
    assert_eq!(factory.run(&doc_proof)["state"], "verified");
    assert!(factory.run(&doc_proof)["acceptance"].is_null());

    let queued_merge = "pr:bitbucket/workspace/repository/14:merge";
    let rollout_check = "pr:bitbucket/workspace/repository/14:runtime";
    put(
        queued_merge,
        "waiting",
        "merge-bitbucket",
        "Read merge",
        "PR 14",
    );
    put(
        rollout_check,
        "waiting",
        "rollout",
        "Verify release",
        "Await PR 14",
    );
    let future_due = i64::MAX;
    factory
        .db()
        .execute(
            "UPDATE work SET due=?2 WHERE key=?1",
            rusqlite::params![rollout_check, future_due],
        )
        .unwrap();
    let warm_handoff = [
        "settle-merge",
        queued_merge,
        "--acceptance",
        rollout_check,
        "--source-sha",
        source_sha,
        "--merge-sha",
        merge_sha,
        "--evidence",
        "Provider readback of PR 14",
    ];
    factory.run(&warm_handoff);
    let due_checks = [
        "list",
        "--pr",
        "pr:bitbucket/workspace/repository/14",
        "--due",
    ];
    assert_eq!(factory.run(&due_checks)["items"][0]["key"], rollout_check);
    factory
        .db()
        .execute(
            "UPDATE work SET due=?2 WHERE key=?1",
            rusqlite::params![rollout_check, future_due],
        )
        .unwrap();
    factory.run(&warm_handoff);
    assert_eq!(factory.run(&due_checks)["items"], serde_json::json!([]));
}

#[test]
fn dispatch_receipt_links_the_assigned_work_and_both_turns() {
    let factory = Factory::new();
    let chat = "chat:local/project";
    let key = "project:publish";
    factory.run(&[
        "put",
        key,
        "--repo",
        "workspace/repository",
        "--source",
        "explicit",
        "--criterion",
        "Publish the verified change",
        "--owner",
        chat,
        "--next-action",
        "Push the tested commit",
        "--capability",
        "Git",
        "--due",
        "0",
        "--state",
        "active",
        "--evidence",
        "Targeted tests passed",
    ]);
    let run = factory.start("resume");
    let claim = factory.claim(chat);
    let mut prepare = [
        "prepare",
        &claim,
        "dispatch",
        "--expected",
        "previous-turn",
        "--work",
        "other-work",
        "--intent",
        "Resume the exact next action",
        "--run",
        &run,
    ];
    factory.fail(&prepare, "assigned to the claimed chat");
    prepare[6] = key;
    let handoff = factory.run(&prepare);
    let message = handoff["message"]
        .as_str()
        .expect("scoped dispatch message");
    assert!(message.contains("$drive-to-completion"));
    assert!(message.contains("Factory criterion: project:publish"));
    assert!(message.contains("Repository: workspace/repository"));
    assert!(message.contains("Outcome to verify: Publish the verified change"));
    assert!(message.contains("Action for this turn: Resume the exact next action"));
    assert!(message.contains("Recorded evidence: Targeted tests passed"));
    let receipt = handoff["receipt"].to_string();
    factory.fail(&["release", &claim], "has an unresolved write");
    let args = [
        "resolve",
        &receipt,
        "applied",
        "--evidence",
        "New turn visible",
    ];
    factory.fail(&args, "record the destination turn");
    let mut confirmed = args.to_vec();
    confirmed.extend(["--destination-turn", "delivery-turn"]);
    assert_eq!(factory.run(&confirmed)["result"], "applied");
    assert_eq!(factory.run(&confirmed)["changed"], false);
    let next_claim = factory.claim(chat);
    assert_eq!(factory.run(&["release", &claim])["released"], true);
    assert_eq!(factory.run(&["release", &next_claim])["released"], true);
    factory.fail(&["release", "unknown-claim"], "claim missing");
    let last = confirmed.len() - 1;
    confirmed[last] = "different-turn";
    factory.fail(&confirmed, "destination turn must confirm");

    assert!(factory.run(&["pending", "--resource", chat])["receipts"]
        .as_array()
        .unwrap()
        .is_empty());
    let history = factory.run(&["receipts", chat, "--action", "dispatch"]);
    let dispatch = &history["receipts"][0];
    assert_eq!(dispatch["expected"], "previous-turn");
    assert_eq!(dispatch["prior"], "delivery-turn");
    assert_eq!(dispatch["target"], key);
    let counts = factory.run(&["run-progress", &run]);
    assert_eq!(counts["advanced"], 0);
    assert_eq!(counts["dispatched"], 1);
    factory.run(&[
        "finish",
        &run,
        "complete",
        "--scanned",
        "1",
        "--eligible",
        "1",
        "--advanced",
        "0",
    ]);
    assert_eq!(lane(&factory.run(&["status"]), "resume")["advanced"], 0);
    let due = factory.run(&["list", "--owner-prefix", "chat:", "--due"]);
    assert_eq!(due["items"][0]["key"], key);
    assert_eq!(due["items"][0]["state"], "active");
    let other = factory.run(&["list", "--owner-prefix", "resume", "--due"]);
    assert!(other["items"].as_array().unwrap().is_empty());
}

#[test]
fn prepare_rechecks_claim_expiry_after_waiting_for_the_write_lock() {
    let factory = Factory::new();
    let resource = "chat:host/1";
    let claim = factory.run(&["claim", resource, "worker-a", "--seconds", "2"]);
    let token = claim["claim"].as_str().unwrap();
    let expires = Duration::from_secs(claim["expires"].as_u64().unwrap());
    let mut db = factory.db();
    let lock = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();

    std::thread::scope(|scope| {
        let prepare = scope.spawn(|| {
            factory.invoke(&[
                "prepare",
                token,
                "dispatch",
                "--expected",
                "turn-a",
                "--intent",
                "Resume the project chat",
            ])
        });
        let remaining = expires.saturating_sub(UNIX_EPOCH.elapsed().unwrap());
        std::thread::sleep(remaining);
        lock.commit().unwrap();
        let output = prepare.join().unwrap();
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(!output.status.success(), "{result}");
        assert_eq!(result["error"], "claim missing or expired");
    });
    assert_eq!(factory.run(&["pending"])["receipts"], serde_json::json!([]));
}

#[test]
fn rollout_stays_recoverable_after_write_readback_until_observation_or_restore() {
    let factory = Factory::new();
    let deadline = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 60)
        .to_string();
    let prod = factory.claim("switcheroo:alta-service/prod-east/flag/cohort");
    let prepare = |token| {
        [
            "prepare",
            token,
            "rollout",
            "--expected",
            "rev-1",
            "--intent",
            "Restore on synthetic failure",
            "--before",
            "disabled",
            "--after",
            "enabled",
            "--approval",
            "approved-1",
            "--deadline",
            &deadline,
        ]
    };
    factory.fail(&prepare(&prod), "outside the scheduled ALTA staging scope");
    let resource = "switcheroo:alta-service/stg-east/flag/qa-tenant";
    let token = factory.claim(resource);
    let id = factory.run(&prepare(&token))["receipt"].clone();
    let receipt = id.to_string();
    let db = factory.db();
    db.execute("UPDATE receipts SET prepared=unixepoch()-7200", [])
        .unwrap();
    assert_eq!(factory.run(&["status"])["unsettled"][0]["id"], id);

    factory.run(&[
        "resolve",
        &receipt,
        "applied",
        "--evidence",
        "revision rev-1 reads enabled",
    ]);
    assert_eq!(factory.run(&["status"])["unsettled"], serde_json::json!([]));
    db.execute("UPDATE receipts SET deadline=unixepoch()", [])
        .unwrap();
    assert_eq!(factory.run(&["status"])["unsettled"][0]["id"], id);

    factory
        .db()
        .execute("UPDATE claims SET expires=0", [])
        .unwrap();
    factory.fail(&["claim", resource, "another-stage"], "reconcile receipt");
    let pending = factory.run(&["pending", "--resource", resource]);
    assert_eq!(pending["receipts"][0]["result"], "observing");
    assert_eq!(pending["receipts"][0]["prior"], "disabled");
    factory.fail(
        &["resolve", &receipt, "reverted", "--evidence", "readback"],
        "cannot transition",
    );
    factory.run(&[
        "resolve",
        &receipt,
        "reverting",
        "--evidence",
        "rollback signal exceeded",
    ]);
    factory.run(&[
        "resolve",
        &receipt,
        "reverted",
        "--evidence",
        "verified disabled",
    ]);
    factory.claim(resource);
}

#[test]
fn unattended_intake_requires_policy_measurement_and_capacity() {
    let factory = Factory::new();
    let candidate = |key| {
        vec![
            "admit",
            key,
            "--repo",
            "atlassian/alta",
            "--source",
            "ci",
            "--criterion",
            "CI rejects the bad behavior",
            "--owner",
            "resume",
            "--next-action",
            "Reproduce the regression",
            "--capability",
            "bitbucket",
            "--due",
            "0",
            "--state",
            "candidate",
            "--evidence",
            "build 123 reproduced on the repository default branch",
        ]
    };
    let measurement = [
        "--baseline",
        "normal and failing calls reproduced on main",
        "--signal",
        "failure result at the public entry point by result class",
        "--decision",
        "bad behavior fails before the fix and succeeds after it",
    ];
    assert_eq!(factory.run(&candidate("ci:one"))["decision"], "observe");
    let saved_candidates = || {
        factory.run(&[
            "list",
            "--owner",
            "resume",
            "--due",
            "--admission-candidates",
        ])
    };
    assert_eq!(saved_candidates()["items"], json!([]));
    factory.fail(
        &[
            "policy",
            "atlassian/alta",
            "enabled",
            "--sources",
            "slack,confluence",
        ],
        "supply context only",
    );
    factory.run(&["policy", "atlassian/alta", "enabled", "--sources", "ci"]);
    let mut bare_repo = candidate("ci:bare");
    bare_repo[3] = "alta";
    factory.fail(&bare_repo, "WORKSPACE/REPO");
    assert_eq!(
        factory.run(&candidate("ci:one"))["decision"],
        "needs-measurement"
    );
    let uncorroborated = [candidate("ci:one"), measurement.to_vec()].concat();
    assert_eq!(
        factory.run(&uncorroborated)["decision"],
        "needs-corroboration"
    );
    let justification = [
        "--impact",
        "A regression blocks normal changes from merging",
        "--corroboration",
        "Same failure verified on the provider default branch",
    ];
    let first = [uncorroborated, justification.to_vec()].concat();
    assert_eq!(factory.run(&first)["decision"], "admitted");
    assert_eq!(factory.run(&first)["decision"], "existing");
    let second = [
        candidate("ci:two"),
        measurement.to_vec(),
        justification.to_vec(),
    ]
    .concat();
    assert_eq!(factory.run(&second)["decision"], "at-capacity");
    let mut waiting = candidate("ci:one");
    waiting[0] = "put";
    waiting[17] = "waiting";
    assert_eq!(factory.run(&waiting)["state"], "waiting");
    assert_eq!(factory.run(&second)["decision"], "admitted");
    assert_eq!(factory.run(&first)["state"], "waiting");

    let third = [
        candidate("ci:three"),
        measurement.to_vec(),
        justification.to_vec(),
    ]
    .concat();
    assert_eq!(factory.run(&third)["decision"], "at-capacity");
    assert_eq!(saved_candidates()["items"], json!([]));
    let mut other_repo = candidate("ci:ams");
    other_repo[0] = "put";
    other_repo[3] = "atlassian/agent-memory-service";
    factory.run(&other_repo);
    factory.run(&[
        "policy",
        "atlassian/agent-memory-service",
        "enabled",
        "--sources",
        "ci",
    ]);
    assert_eq!(saved_candidates()["items"][0]["key"], "ci:ams");
    factory.run(&[
        "policy",
        "atlassian/agent-memory-service",
        "observe",
        "--sources",
        "ci",
    ]);

    let mut blocked = candidate("ci:two");
    blocked[0] = "put";
    blocked[17] = "blocked";
    assert_eq!(factory.run(&blocked)["state"], "blocked");
    let mut future = candidate("ci:future");
    future[0] = "put";
    future[15] = "4102444800";
    factory.run(&future);
    let mut other_source = candidate("jira:one");
    other_source[5] = "jira";
    assert_eq!(factory.run(&other_source)["decision"], "observe");
    let available = saved_candidates();
    assert_eq!(available["items"].as_array().unwrap().len(), 1);
    assert_eq!(available["items"][0]["key"], "ci:three");
    assert_eq!(available["items"][0]["baseline"], measurement[1]);

    let mut stale = candidate("ci:three");
    stale[0] = "put";
    stale[17] = "canceled";
    assert_eq!(factory.run(&stale)["state"], "canceled");
    assert_eq!(factory.run(&third)["state"], "canceled");
    assert_eq!(saved_candidates()["items"], json!([]));
}

#[test]
fn watchdog_configuration_is_scoped_to_the_given_workspace() {
    let factory = Factory::new();
    let definition = factory.run(&["watchdog", "plist"]);
    let plist = definition["plist"].as_str().unwrap();
    assert!(plist.contains(factory.path().canonicalize().unwrap().to_str().unwrap()));
    assert!(plist.contains("StartInterval"));
    assert!(plist.contains("<string>--notify</string>"));
    assert!(!factory.path().join(".artifacts").exists());
}

#[test]
fn a_wait_left_unchanged_for_a_day_surfaces_as_stale_work_for_one_user_owner() {
    let factory = Factory::new();
    let put = |key: &str, owner: &str, state: &str| {
        factory.run(&[
            "put",
            key,
            "--repo",
            "workspace/repository",
            "--source",
            "explicit",
            "--owner",
            owner,
            "--capability",
            "build",
            "--state",
            state,
            "--due",
            "1",
            "--criterion",
            "Outcome observed",
            "--next-action",
            "Run the check",
            "--evidence",
            "Link",
        ])
    };
    put("parked", "Alexandra Example", "blocked");
    put("gated", "chat:local/1", "waiting");
    put("fresh", "aexample", "waiting");
    put("done", "chat:local/1", "verified");
    factory
        .db()
        .execute(
            "UPDATE work SET updated=unixepoch()-90000 WHERE key<>'fresh'",
            [],
        )
        .unwrap();

    let stale = factory.run(&["list", "--stale"])["items"].clone();
    let keys: Vec<_> = stale
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["key"].clone())
        .collect();
    assert_eq!(keys, [json!("gated"), json!("parked")]);
    let mine = factory.run(&["list", "--owner", "aexample"])["items"].clone();
    assert_eq!(mine.as_array().unwrap().len(), 2);

    let report = factory.run(&["status"]);
    assert_eq!(report["stale"]["count"], 2);
    assert_eq!(
        report["stale"]["by_owner"],
        json!([{"owner":"alexander","count":1},{"owner":"chat","count":1}])
    );
    assert!(report["alerts"]
        .as_array()
        .unwrap()
        .contains(&json!("Open factory work is stale: gated, parked")));
}

#[test]
fn upgrading_the_ledger_merges_the_user_owner_spellings() {
    let factory = Factory::new();
    use std::fs::OpenOptions;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = factory.path().join(".artifacts/software-factory");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)
        .unwrap();
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(dir.join("state.sqlite3"))
        .unwrap();
    let db = factory.db();
    db.execute_batch(include_str!("../src/factory/schema.sql"))
        .unwrap();
    db.execute_batch(include_str!("../src/factory/repair.sql"))
        .unwrap();
    db.execute("INSERT INTO installed VALUES (unixepoch())", [])
        .unwrap();
    db.execute(
        "INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,updated)
         VALUES('legacy','w/r','explicit','c','Alexandra Example','n','build',1,'waiting','e',0,unixepoch())",
        [],
    )
    .unwrap();
    db.pragma_update(None, "user_version", 2).unwrap();
    drop(db);
    let items = factory.run(&["list", "--owner", "alexander"])["items"].clone();
    assert_eq!(items[0]["key"], "legacy");
}

fn record_work(
    factory: &Factory,
    key: &str,
    repo: &str,
    owner: &str,
    state: &str,
    evidence: &str,
    due: &str,
) {
    factory.run(&[
        "put",
        key,
        "--repo",
        repo,
        "--owner",
        owner,
        "--state",
        state,
        "--source",
        "explicit",
        "--criterion",
        "Verify the outcome",
        "--next-action",
        "Run the targeted fixture",
        "--capability",
        "build",
        "--evidence",
        evidence,
        "--due",
        due,
    ]);
}

#[test]
fn a_new_single_decision_ask_counts_once_and_an_existing_ask_does_not() {
    let factory = Factory::new();
    record_work(
        &factory,
        "kept",
        "w/r",
        "alexander",
        "blocked",
        "Scope ask",
        "1",
    );
    record_work(&factory, "moved", "w/r", "review", "ready", "Working", "1");
    let run = factory.start("merge-github");
    record_work(
        &factory,
        "created",
        "w/r",
        "alexander",
        "blocked",
        "Scope ask",
        "2",
    );
    record_work(
        &factory,
        "moved",
        "w/r",
        "alexander",
        "blocked",
        "Needs a decision",
        "2",
    );
    record_work(
        &factory,
        "kept",
        "w/r",
        "alexander",
        "blocked",
        "Reworded ask",
        "3",
    );
    let ask =
        |key: &str| ["advance", &run, key, "ask", "--evidence", "Ask recorded"].map(String::from);
    let call = |key: &str| {
        let args = ask(key);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        factory.run(&refs)
    };
    assert_eq!(call("created")["advanced"], 1);
    assert_eq!(call("created")["advanced"], 1);
    assert_eq!(call("moved")["advanced"], 2);
    let args = ask("kept");
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    factory.fail(&refs, "qualifying");
    assert_eq!(factory.run(&["run-progress", &run])["advanced"], 2);
}

#[test]
fn a_lane_wait_on_another_person_needs_a_link_showing_they_were_asked() {
    let factory = Factory::new();
    let put = |key: &str, owner: &str, extra: &[&str]| {
        let mut args = vec![
            "put",
            key,
            "--repo",
            "w/r",
            "--owner",
            owner,
            "--state",
            "waiting",
            "--source",
            "explicit",
            "--criterion",
            "Verify the outcome",
            "--next-action",
            "Recheck the PR head",
            "--capability",
            "build",
            "--evidence",
            "Waiting",
            "--due",
            "1",
        ];
        args.extend_from_slice(extra);
        args.iter().map(|s| s.to_string()).collect::<Vec<_>>()
    };
    let invoke = |args: Vec<String>| {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        factory.invoke(&refs)
    };
    let rejected = invoke(put("lane", "review", &[]));
    assert!(!rejected.status.success());
    let error = String::from_utf8_lossy(&rejected.stdout).to_string();
    assert!(
        error.contains("do it yourself") && error.contains("one ask to alexander"),
        "{error}"
    );
    let noted = invoke(put(
        "lane",
        "review",
        &["--dependency", "Jordan will read the logs"],
    ));
    assert!(!noted.status.success(), "text without a link is not proof");
    let linked = invoke(put(
        "lane",
        "review",
        &[
            "--dependency",
            "Asked in https://example.test/pr/1#comment-2",
        ],
    ));
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stdout)
    );
    assert!(invoke(put("ask", "alexander", &[])).status.success());
    assert!(invoke(put("chat", "chat:claude/1", &[])).status.success());
}

#[test]
fn three_eligible_zero_advance_runs_stall_and_a_proven_action_clears_the_alert() {
    let factory = Factory::new();
    record_work(
        &factory,
        "work",
        "w/r",
        "review",
        "ready",
        "Last fixture",
        "1",
    );
    for expected in ["no-progress", "no-progress", "stalled"] {
        let run = factory.start("review");
        record_work(
            &factory,
            "work",
            "w/r",
            "review",
            "ready",
            "Last fixture",
            "2",
        );
        factory.fail(
            &["advance", &run, "work", "test", "--evidence", "Rechecked"],
            "qualifying",
        );
        factory.fail(
            &[
                "finish",
                &run,
                "complete",
                "--scanned",
                "1",
                "--eligible",
                "1",
                "--advanced",
                "1",
            ],
            "must match 0",
        );
        factory.run(&[
            "finish",
            &run,
            "complete",
            "--scanned",
            "1",
            "--eligible",
            "1",
            "--advanced",
            "0",
            "--detail",
            "Fixture could not run",
        ]);
        assert_eq!(lane(&factory.run(&["status"]), "review")["state"], expected);
    }
    let status = factory.run(&["status"]);
    assert!(status["alerts"]
        .as_array()
        .unwrap()
        .contains(&json!("review: stalled")));
    let run = factory.start("review");
    record_work(
        &factory,
        "work",
        "w/r",
        "review",
        "verified",
        "Targeted fixture passed",
        "2",
    );
    let advance = [
        "advance",
        &run,
        "work",
        "test",
        "--evidence",
        "Fixture completed at revision 123",
    ];
    assert_eq!(factory.run(&advance)["advanced"], 1);
    assert_eq!(factory.run(&advance)["advanced"], 1);
    factory.run(&[
        "finish",
        &run,
        "partial",
        "--scanned",
        "1",
        "--eligible",
        "1",
        "--advanced",
        "1",
        "--detail",
        "Fixture passed, secondary source unavailable",
    ]);
    assert_eq!(
        lane(&factory.run(&["status"]), "review")["state"],
        "advancing"
    );
}

#[test]
fn reporting_an_empty_queue_while_owned_due_work_waits_stalls_the_lane() {
    let factory = Factory::new();
    record_work(
        &factory,
        "work",
        "w/r",
        "review",
        "ready",
        "Last fixture",
        "1",
    );
    for expected in [
        "healthy", "healthy", "healthy", "healthy", "healthy", "stalled",
    ] {
        let run = factory.start("review");
        factory.run(&[
            "finish",
            &run,
            "complete",
            "--scanned",
            "0",
            "--eligible",
            "0",
            "--advanced",
            "0",
            "--detail",
            "Runnable queue is empty",
        ]);
        assert_eq!(lane(&factory.run(&["status"]), "review")["state"], expected);
    }
    record_work(
        &factory,
        "work",
        "w/r",
        "review",
        "waiting",
        "Teammate asked",
        "1",
    );
    assert_eq!(
        lane(&factory.run(&["status"]), "review")["state"],
        "healthy"
    );
}

#[test]
fn changing_a_wait_or_routing_it_preserves_the_gate_ladder_and_expiry() {
    let factory = Factory::new();
    let key = "gate";
    record_work(
        &factory,
        key,
        "w/r",
        "chat:local/project",
        "waiting",
        "Wait for test",
        "9999999999",
    );
    factory
        .db()
        .execute(
            "UPDATE work SET gate_since=unixepoch()-86401 WHERE key=?1",
            [key],
        )
        .unwrap();
    record_work(
        &factory,
        key,
        "w/r",
        "review",
        "blocked",
        "Same wait restated",
        "9999999998",
    );
    assert_eq!(
        factory.run(&["list", "--due", "--stale", "--gate", "owner"])["items"][0]["key"],
        key
    );
    factory.fail(&["route-gate", key], "not ready");
    factory
        .db()
        .execute(
            "UPDATE work SET gate_since=unixepoch()-172801 WHERE key=?1",
            [key],
        )
        .unwrap();
    assert_eq!(
        factory.run(&["route-gate", key, "--original-chat"])["owner"],
        "chat:local/project"
    );
    assert_eq!(factory.run(&["route-gate", key])["owner"], "resume");
    factory
        .db()
        .execute(
            "UPDATE work SET gate_since=unixepoch()-259201 WHERE key=?1",
            [key],
        )
        .unwrap();
    assert_eq!(factory.run(&["status"])["gates"]["decision"], 1);
    factory.run(&["renew-gate", key, "--evidence", "User renewed test scope"]);
    assert_eq!(
        factory.run(&["list", "--gate", "decision"])["items"],
        json!([])
    );
    factory.db().execute("UPDATE work SET gate_since=unixepoch()-604801,renewed_at=unixepoch()-604801 WHERE key=?1", [key]).unwrap();
    assert_eq!(factory.run(&["status"])["expired"], 1);
    let item = &factory.run(&["list", "--state", "canceled"])["items"][0];
    assert!(item["evidence"]
        .as_str()
        .unwrap()
        .contains("Same wait restated"));
    assert!(item["evidence"].as_str().unwrap().contains("expired"));
    assert_eq!(factory.run(&["status"])["expired"], 0);
}

#[test]
fn driver_handoff_is_atomic_preserves_wait_and_rejects_pending_delivery() {
    let factory = Factory::new();
    let old = "chat:claude/local_before";
    let new = "chat:claude/local_after";
    record_work(
        &factory,
        "example",
        "w/repo",
        old,
        "waiting",
        "Pending acceptance",
        "124",
    );
    factory.fail(
        &["handoff-driver", old, new, "example", "example"],
        "duplicate criterion",
    );
    let before = factory.run(&["list", "--owner", old])["items"][0].clone();
    assert_eq!(
        factory.run(&["handoff-driver", old, new, "example"])["applied"],
        false
    );
    factory.fail(
        &["handoff-driver", old, new, "example", "missing", "--apply"],
        "expected an open criterion",
    );
    let token = factory.claim(old);
    factory.run(&[
        "prepare",
        &token,
        "dispatch",
        "--expected",
        "idle",
        "--intent",
        "send work",
    ]);
    factory
        .db()
        .execute("UPDATE claims SET expires=0", [])
        .unwrap();
    factory.fail(
        &["handoff-driver", old, new, "example", "--apply"],
        "unresolved writes",
    );
    factory.run(&["resolve", "1", "absent", "--evidence", "checked target"]);
    factory.run(&["handoff-driver", old, new, "example", "--apply"]);
    let after = factory.run(&["list", "--owner", new])["items"][0].clone();
    assert_eq!(after["owner"], new);
    assert_eq!(after["original_chat"], new);
    for field in [
        "key",
        "state",
        "gate_since",
        "updated",
        "due",
        "evidence",
        "next_action",
    ] {
        assert_eq!(before[field], after[field], "{field}");
    }
    factory.fail(
        &["handoff-driver", old, new, "example", "--apply"],
        "expected an open criterion",
    );
}

#[test]
fn build_leases_are_repository_scoped_and_only_a_worktree_action_starts_work() {
    let factory = Factory::new();
    for (key, repo) in [
        ("one", "w/one"),
        ("other", "w/one"),
        ("two", "w/two"),
        ("three", "w/three"),
        ("four", "w/four"),
    ] {
        record_work(
            &factory,
            key,
            repo,
            "resume",
            "ready",
            "Authorized fix",
            "0",
        );
    }
    let one = factory.run(&["build-claim", "one", "intake"]);
    factory.fail(
        &["build-claim", "other", "resume"],
        "no free builder slot for this repository",
    );
    factory.run(&["build-claim", "two", "intake"]);
    factory.run(&["build-claim", "three", "intake"]);
    factory.fail(&["build-claim", "four", "intake"], "no free builder slot");
    assert_eq!(factory.run(&["build-slots"])["free"], 0);
    assert_eq!(
        factory.run(&["list", "--state", "active"])["items"],
        json!([])
    );

    let tree = factory.path().join(".worktrees/w-one");
    let primary = factory.path().join("one");
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(factory.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "--quiet", primary.to_str().unwrap()]);
    git(&[
        "-C",
        primary.to_str().unwrap(),
        "-c",
        "user.email=fixture@example.test",
        "-c",
        "user.name=Fixture",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "fixture",
    ]);
    std::fs::create_dir(tree.parent().unwrap()).unwrap();
    git(&[
        "-C",
        primary.to_str().unwrap(),
        "worktree",
        "add",
        "--quiet",
        "--detach",
        tree.to_str().unwrap(),
    ]);
    let owner = "chat:claude/local_first";
    let to = "chat:claude/local_next";
    for key in ["design", "second"] {
        record_work(&factory, key, "w/one", owner, "active", "Design", "0");
    }
    let path = tree.to_str().unwrap();
    let acquire = ["claim-worktree", "design", owner, path];
    let cleanup = std::fs::File::open(tree.parent().unwrap()).unwrap();
    cleanup.try_lock().unwrap();
    factory.fail(&acquire, "cannot reserve checkout during cleanup");
    drop(cleanup);
    let lease = factory.run(&acquire);
    factory.fail(&acquire, "already claimed");
    factory.fail(
        &["claim-worktree", "second", owner, path],
        "conflicting worktree",
    );
    factory.fail(
        &["handoff-driver", owner, to, "design", "--apply"],
        "reconcile active claims",
    );
    factory.run(&["release", lease["claim"].as_str().unwrap()]);
    factory.fail(
        &["claim-worktree", "second", owner, path],
        "conflicting worktree",
    );
    let lease = factory.run(&acquire);
    factory.run(&["release", lease["claim"].as_str().unwrap()]);
    factory.run(&[
        "close",
        "design",
        "verified",
        "--evidence",
        "Design accepted",
    ]);
    let run = factory.start("intake");
    let token = one["claim"].as_str().unwrap();
    assert_eq!(
        factory.run(&[
            "build-start",
            token,
            &run,
            "--worktree",
            tree.to_str().unwrap(),
            "--evidence",
            "Targeted fixture reproduced the failure",
            "--next-action",
            "Add regression test"
        ])["advanced"],
        1
    );
    assert!(
        factory.run(&["list", "--state", "active"])["items"][0]["build_started_at"].is_number()
    );
    factory.run(&["release", token]);
    assert_eq!(factory.run(&["build-slots"])["free"], 1);
    factory.fail(
        &["build-claim", "other", "resume"],
        "repository already has active",
    );
    assert_eq!(
        factory.run(&["build-claim", "four", "intake"])["slot"],
        one["slot"]
    );
}

#[test]
fn build_claim_accepts_a_parent_session_with_a_subagent_id() {
    let factory = Factory::new();
    record_work(
        &factory,
        "one",
        "w/one",
        "resume",
        "ready",
        "Authorized fix",
        "0",
    );
    let worker = "chat:claude/local_parent/subagent/af6199106dc21057b";
    let claim = factory.run(&["build-claim", "one", worker]);
    assert_eq!(claim["slot"], 1);
    assert_eq!(factory.run(&["build-slots"])["free"], 2);
    factory.run(&["release", claim["claim"].as_str().unwrap()]);
}

#[test]
fn observed_pr_head_and_terminal_state_only_cancel_obsolete_asks() {
    let factory = Factory::new();
    let pr = "pr:bitbucket/w/r/1";
    let head = "0123456789abcdef0123456789abcdef01234567";
    let approval = format!("{pr}:approval:{head}");
    let finding = format!("{pr}:review-blocker:finding");
    let acceptance = format!("{pr}:runtime");
    for key in [&approval, &finding, &acceptance] {
        record_work(
            &factory,
            key,
            "w/r",
            "alexander",
            "waiting",
            "Current operator ask",
            "0",
        );
    }
    let run = factory.start("resume");
    let reconcile = |state, source| {
        factory.run(&[
            "reconcile-pr-asks",
            pr,
            state,
            "--head",
            source,
            "--evidence",
            "Fresh Bitbucket readback",
            "--run",
            &run,
        ])
    };
    assert_eq!(reconcile("open", head)["canceled"], json!([]));
    assert_eq!(
        reconcile("open", "aa0123456789")["canceled"],
        json!([approval])
    );
    assert_eq!(
        reconcile("merged", "aa0123456789")["canceled"],
        json!([finding])
    );
    assert_eq!(reconcile("merged", "aa0123456789")["advanced"], 2);
    assert_eq!(
        factory.run(&["list", "--owner", "alexander", "--open"])["items"][0]["key"],
        acceptance
    );
}

#[test]
fn setting_an_hourly_robustness_cadence_prevents_a_false_overdue_alert() {
    let factory = Factory::new();
    let run = factory.start("robustness");
    factory.run(&[
        "finish",
        &run,
        "complete",
        "--advanced",
        "0",
        "--scanned",
        "0",
        "--eligible",
        "0",
    ]);
    factory
        .db()
        .execute(
            "UPDATE runs SET started=unixepoch()-2400,ended=unixepoch()-2400",
            [],
        )
        .unwrap();
    assert_eq!(
        lane(&factory.run(&["status"]), "robustness")["state"],
        "overdue"
    );
    assert_eq!(
        factory.run(&["watchdog", "cadence", "robustness", "3600"])["cadence_seconds"],
        3600
    );
    let status = factory.run(&["watchdog", "tick"]);
    assert_eq!(lane(&status, "robustness")["state"], "healthy");
    assert_eq!(lane(&status, "resume")["cadence_seconds"], 1800);
    assert_eq!(
        Factory::new().run(&["watchdog", "cadence", "robustness"])["cadence_seconds"],
        900
    );
}

#[test]
fn digest_readback_in_the_active_turn_marks_the_day_delivered() {
    let factory = Factory::new();
    let chat = "chat:local/operator";
    let claim = factory.claim(chat);
    let day = "2026-12-08";
    let target = "digest:2026-12-08";
    let prepare = [
        "prepare",
        &claim,
        "dispatch",
        "--expected",
        "active-turn",
        "--after",
        target,
        "--intent",
        "Deliver the dated digest",
    ];
    factory.fail(&prepare, "prepare a pending digest");
    factory.db().execute(
        "INSERT INTO digests(day,payload) VALUES (?1,?2)",
        [day, r#"[{"action":"Confirm the authorized setting","link":"https://example.test/setting"}]"#],
    ).unwrap();
    let receipt = factory.run(&prepare)["receipt"].to_string();
    let resolve = [
        "resolve",
        &receipt,
        "applied",
        "--destination-turn",
        "active-turn",
        "--evidence",
        "The exact dated digest is visible in the active destination turn",
    ];
    assert_eq!(factory.run(&resolve)["result"], "applied");
    assert_eq!(factory.run(&resolve)["changed"], false);
    assert_eq!(
        factory.run(&[
            "digest",
            "--delivered",
            day,
            "--evidence",
            "Delivery readback"
        ])["recorded"],
        false
    );
    let next_claim = factory.claim(chat);
    let mut repeated = prepare;
    repeated[1] = &next_claim;
    factory.fail(&repeated, "prepare a pending digest");
}

#[test]
fn status_alerts_name_the_affected_items_capped_with_a_count() {
    let factory = Factory::new();
    for n in 0..12 {
        record_work(
            &factory,
            &format!("stale-{n:02}"),
            "w/r",
            "chat:local/1",
            "waiting",
            "Link",
            "1",
        );
    }
    factory
        .db()
        .execute("UPDATE work SET updated=unixepoch()-90000", [])
        .unwrap();
    let alerts = factory.run(&["status"])["alerts"].clone();
    let stale = alerts
        .as_array()
        .unwrap()
        .iter()
        .find_map(|a| {
            a.as_str()
                .filter(|a| a.starts_with("Open factory work is stale"))
        })
        .unwrap()
        .to_owned();
    assert!(
        stale.contains("stale-00") && stale.contains("stale-09"),
        "{stale}"
    );
    assert!(!stale.contains("stale-10"), "{stale}");
    assert!(stale.ends_with("(+2 more, 12 total)"), "{stale}");

    factory
        .db()
        .execute(
            "INSERT INTO receipts(resource,token,action,expected,intent,prepared,deadline,result)
             VALUES ('pr:github/o/r/1','t','merge','e','i',1,1,'pending')",
            [],
        )
        .unwrap();
    let alerts = factory.run(&["status"])["alerts"].clone();
    assert!(alerts
        .as_array()
        .unwrap()
        .contains(&json!("Factory writes need readback: receipt 1")));
}

#[test]
fn digest_ranks_by_unblocked_work_and_retires_asks_of_any_kind_with_a_settled_criterion() {
    let factory = Factory::new();
    let link = "https://example.test/ask";
    for (key, owner, state) in [
        (
            "pr:github/o/r/1:approval:aaaaaaaaaaaa",
            "alexander",
            "waiting",
        ),
        (
            "pr:github/o/r/2:approval:bbbbbbbbbbbb",
            "alexander",
            "waiting",
        ),
        ("pr:github/o/r/2:runtime", "chat:local/1", "active"),
        ("pr:github/o/r/2:deploy", "chat:local/1", "active"),
        ("task-7", "chat:local/1", "verified"),
        ("task-7:decision", "alexander", "waiting"),
    ] {
        record_work(&factory, key, "o/r", owner, state, link, "1");
    }
    let digest = factory.run(&["digest"]);
    if digest["due"] == false && digest.get("decisions").is_none() {
        return; // Before 09:00 in Sydney no digest is prepared.
    }
    let decisions = digest["decisions"].as_array().unwrap();
    let keys: Vec<_> = decisions
        .iter()
        .map(|d| d["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        [
            "pr:github/o/r/2:approval:bbbbbbbbbbbb",
            "pr:github/o/r/1:approval:aaaaaaaaaaaa"
        ]
    );
    assert_eq!(decisions[0]["unblocks"], 2);
    assert_eq!(decisions[1]["unblocks"], 0);
    assert!(decisions[0]["answer"].is_null());
    assert_eq!(digest["retired"], json!(["task-7:decision"]));
}

#[test]
fn a_partial_resume_run_blocked_on_people_is_healthy_and_alerts_the_blockers() {
    let factory = Factory::new();
    record_work(
        &factory,
        "task-9:ask",
        "o/r",
        "alexander",
        "waiting",
        "Link",
        "1",
    );
    record_work(&factory, "task-9", "o/r", "resume", "waiting", "Link", "1");
    let run = factory.start("resume");
    factory.run(&[
        "finish",
        &run,
        "partial",
        "--advanced",
        "0",
        "--detail",
        "Waiting on Alexander",
    ]);
    let status = factory.run(&["status"]);
    assert_eq!(lane(&status, "resume")["state"], "healthy");
    assert_eq!(
        status["alerts"],
        json!(["Blocked on Alexander: 1", "Blocked on others: 1"])
    );

    record_work(&factory, "task-10", "o/r", "resume", "ready", "Link", "1");
    let status = factory.run(&["status"]);
    assert_eq!(lane(&status, "resume")["state"], "degraded");
}

#[test]
fn digest_decisions_show_each_answer_and_its_consequence_on_one_line() {
    let factory = Factory::new();
    for (key, extra) in [
        (
            "task-1:ask",
            vec![
                "--on-yes",
                "Merge queues alta#9143",
                "--on-no",
                "criterion canceled",
            ],
        ),
        ("task-2:ask", vec![]),
    ] {
        let mut args = vec![
            "put",
            key,
            "--repo",
            "o/r",
            "--owner",
            "alexander",
            "--state",
            "waiting",
            "--source",
            "explicit",
            "--criterion",
            "Decide",
            "--next-action",
            "Merge alta#9143?",
            "--capability",
            "build",
            "--evidence",
            "https://example.test/ask",
            "--due",
            "1",
        ];
        args.extend(extra);
        factory.run(&args);
    }
    let digest = factory.run(&["digest"]);
    if digest["due"] == false && digest.get("decisions").is_none() {
        return; // Before 09:00 in Sydney no digest is prepared.
    }
    let decisions = digest["decisions"].as_array().unwrap();
    let find = |key: &str| decisions.iter().find(|d| d["key"] == key).unwrap();
    let hint = "yes → Merge queues alta#9143; no → criterion canceled; defer → re-asked tomorrow";
    assert_eq!(find("task-1:ask")["answer_hint"], hint);
    assert_eq!(
        find("task-1:ask")["line"],
        format!("Merge alta#9143? {hint}")
    );
    assert_eq!(
        find("task-2:ask")["answer_hint"],
        "one word: yes, no, or defer"
    );
}

#[test]
fn worktrees_retire_on_positive_evidence_not_age() {
    let factory = Factory::new();
    let root = factory.path().canonicalize().unwrap().join(".worktrees");
    let primary = factory.path().join("repo");
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    let repo = primary.to_str().unwrap();
    git(&["init", "-q", repo]);
    git(&["-C", repo, "commit", "-q", "--allow-empty", "-m", "base"]);
    let make = |name: &str| {
        let dir = root.join(name);
        git(&[
            "-C",
            repo,
            "worktree",
            "add",
            "-q",
            "--detach",
            dir.to_str().unwrap(),
        ]);
        dir.to_str().unwrap().to_owned()
    };
    let merged = make("merged");
    let open = make("open");
    let verified = make("verified");
    let unknown = make("unknown");
    std::fs::write(Path::new(&unknown).join(".git"), "gitdir: elsewhere\n").unwrap();
    for (key, state) in [
        ("pr:github/o/r/1:task:a", "active"),
        ("pr:github/o/r/1:merge", "verified"),
        ("pr:github/o/r/2:task:a", "active"),
        ("plain", "verified"),
    ] {
        record_work(&factory, key, "o/r", "chat:local/1", state, "Link", "1");
    }
    for (key, path) in [
        ("pr:github/o/r/1:task:a", &merged),
        ("pr:github/o/r/2:task:a", &open),
        ("plain", &verified),
    ] {
        factory
            .db()
            .execute(
                "UPDATE work SET build_worktree=?2 WHERE key=?1",
                [key, path],
            )
            .unwrap();
    }
    let report = factory.run(&["retire-candidates"]);
    let paths: Vec<_> = report["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, [verified.as_str()]);
    assert_eq!(report["kept"]["criterion still open"], 2);
    assert_eq!(
        report["kept"]["not a linked worktree under the workspace"],
        1
    );
}

#[test]
fn unbound_worktrees_retire_when_merged_and_stay_when_unsafe() {
    let factory = Factory::new();
    let base = factory.path().canonicalize().unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    };
    let origin = base.join("origin.git");
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(
        &base,
        &[
            "clone",
            "-q",
            "--bare",
            repo.to_str().unwrap(),
            origin.to_str().unwrap(),
        ],
    );
    git(
        &repo,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&repo, &["fetch", "-q", "origin"]);
    git(&repo, &["remote", "set-head", "origin", "main"]);
    let root = base.join(".worktrees");
    let add = |name: &str, extra: &[&str]| {
        let dir = root.join(name);
        let mut args = vec!["worktree", "add", "-q"];
        args.extend(extra);
        let dir_text = dir.to_str().unwrap();
        match extra {
            ["--detach"] => args.extend([dir_text, "main"]),
            _ => args.extend(["-b", name, dir_text, "origin/main"]),
        }
        git(&repo, &args);
        dir
    };
    let merged = add("merged", &[]);
    git(
        &merged,
        &["commit", "-q", "--allow-empty", "-m", "own work"],
    );
    git(&repo, &["push", "-q", "origin", "merged:main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    add("fresh", &[]);
    let dirty = add("dirty", &[]);
    std::fs::write(dirty.join("note"), "work").unwrap();
    let ahead = add("ahead", &[]);
    git(&ahead, &["commit", "-q", "--allow-empty", "-m", "more"]);
    add("detached", &["--detach"]);
    let review = add("repo-review-123", &["--detach"]);
    std::fs::write(review.join("notes"), "real work").unwrap();
    let pinned = add("pinned", &[]);
    git(
        &repo,
        &[
            "worktree",
            "lock",
            "--reason",
            "pinned",
            pinned.to_str().unwrap(),
        ],
    );
    let held = add("held", &[]);
    record_work(
        &factory,
        "task",
        "o/r",
        "chat:local/1",
        "active",
        "Link",
        "1",
    );
    factory
        .db()
        .execute(
            "UPDATE work SET build_worktree=?1 WHERE key='task'",
            [held.to_str().unwrap()],
        )
        .unwrap();
    let report = factory.run(&["retire-candidates"]);
    let paths: Vec<_> = report["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, [merged.to_str().unwrap()]);
    assert_eq!(report["kept"]["uncommitted changes"], 2);
    assert_eq!(report["kept"]["no pull-request lookup for this remote"], 1);
    assert_eq!(report["kept"]["criterion still open"], 1);
    assert_eq!(report["kept"]["detached HEAD"], 1);
    assert_eq!(report["kept"]["locked: pinned"], 1);
    assert_eq!(report["kept"]["no own commits"], 1);
}

#[test]
fn locked_and_dirty_worktrees_stay_even_when_bound_to_a_settled_criterion() {
    let factory = Factory::new();
    let base = factory.path().canonicalize().unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    };
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    let root = base.join(".worktrees");
    let bind = |name: &str, state: &str| {
        let dir = root.join(name);
        git(
            &repo,
            &["worktree", "add", "-q", "-b", name, dir.to_str().unwrap()],
        );
        record_work(&factory, name, "o/r", "chat:local/1", state, "Link", "1");
        factory
            .db()
            .execute(
                "UPDATE work SET build_worktree=?2 WHERE key=?1",
                [name, dir.to_str().unwrap()],
            )
            .unwrap();
        dir
    };
    let clean = bind("clean", "verified");
    let locked = bind("locked", "verified");
    git(
        &repo,
        &[
            "worktree",
            "lock",
            "--reason",
            "Active rollout",
            locked.to_str().unwrap(),
        ],
    );
    let tracked = bind("tracked", "canceled");
    std::fs::write(tracked.join("a"), "1").unwrap();
    git(&tracked, &["add", "a"]);
    git(&tracked, &["commit", "-q", "-m", "a"]);
    std::fs::write(tracked.join("a"), "2").unwrap();
    let untracked = bind("untracked", "verified");
    std::fs::write(untracked.join("note"), "work").unwrap();
    let report = factory.run(&["retire-candidates"]);
    let paths: Vec<_> = report["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, [clean.to_str().unwrap()]);
    assert_eq!(report["kept"]["locked: Active rollout"], 1);
    assert_eq!(report["kept"]["uncommitted changes"], 2);
}

/// Asks are swept against pull-request states served from files instead of a provider.
struct Sweep<'a> {
    factory: &'a Factory,
    provider: tempfile::TempDir,
}

impl<'a> Sweep<'a> {
    fn new(factory: &'a Factory) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let provider = tempfile::tempdir().unwrap();
        let reader = provider.path().join("reader");
        std::fs::write(
            &reader,
            "#!/bin/sh\nfor last; do :; done\ncat \"$SWEEP_STATES/$(echo \"$last\" | tr '/#' '__')\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&reader, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { factory, provider }
    }

    /// Serve `state` (and a source head) for a Bitbucket pull request `repo#id`.
    fn serve(&self, pull_request: &str, state: &str, head: &str) {
        std::fs::write(
            self.provider
                .path()
                .join(pull_request.replace(['/', '#'], "_")),
            json!({"state":state,"source":{"commit":{"hash":head}}}).to_string(),
        )
        .unwrap();
    }

    /// Record a waiting ask owned by the user, whose next action is `next_action`.
    fn ask(&self, key: &str, next_action: &str, evidence: &str) {
        record_work(
            self.factory,
            key,
            "o/r",
            "alexander",
            "waiting",
            "Seen",
            "1",
        );
        self.factory
            .db()
            .execute(
                "UPDATE work SET next_action=?2,evidence=?3 WHERE key=?1",
                [key, next_action, evidence],
            )
            .unwrap();
    }

    /// Serve a full provider record for a Bitbucket pull request `repo#id`.
    fn serve_record(&self, pull_request: &str, record: Value) {
        std::fs::write(
            self.provider
                .path()
                .join(pull_request.replace(['/', '#'], "_")),
            record.to_string(),
        )
        .unwrap();
    }

    /// Serve an open pull request written by `author`; `me` is the authenticated user.
    fn serve_open(&self, pull_request: &str, author: &str) {
        self.serve_record(
            pull_request,
            json!({"state":"OPEN","source":{"commit":{"hash":"4444444444444444"}},"author":{"uuid":author}}),
        );
    }

    fn authenticate(&self, uuid: &str) {
        std::fs::write(
            self.provider.path().join("identity"),
            json!({"uuid":uuid}).to_string(),
        )
        .unwrap();
    }

    /// Record an open criterion on a pull request of `ws/a`.
    fn criterion(&self, id: u32, suffix: &str, owner: &str) -> String {
        let key = format!("pr:bitbucket/ws/a/{id}:{suffix}");
        record_work(self.factory, &key, "ws/a", owner, "active", "Seen", "1");
        key
    }

    fn row(&self, key: &str) -> (String, String, Option<String>) {
        self.factory
            .db()
            .query_row(
                "SELECT state,evidence,replacement FROM work WHERE key=?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    fn run(&self, dry_run: bool) -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_workctl"));
        command
            .args(["--json", "factory", "--workspace"])
            .arg(self.factory.path())
            .args(["reconcile-asks", "--sweep"])
            .env(
                "WORKCTL_FACTORY_PR_READER",
                self.provider.path().join("reader"),
            )
            .env("SWEEP_STATES", self.provider.path());
        if dry_run {
            command.arg("--dry-run");
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn state(&self, key: &str) -> String {
        self.factory
            .db()
            .query_row("SELECT state FROM work WHERE key=?1", [key], |row| {
                row.get(0)
            })
            .unwrap()
    }
}

fn pr_url(repo: &str, id: u32) -> String {
    format!("https://bitbucket.org/{repo}/pull-requests/{id}")
}

#[test]
fn the_sweep_retires_an_ask_only_when_every_pull_request_it_names_is_settled() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve("ws/a#1", "MERGED", "1111111111111111");
    sweep.serve("ws/a#2", "DECLINED", "2222222222222222");
    sweep.serve("ws/a#3", "OPEN", "3333333333333333");
    sweep.ask(
        "ask:all-settled",
        &format!("Approve {} and {}", pr_url("ws/a", 1), pr_url("ws/a", 2)),
        "Seen",
    );
    sweep.ask(
        "ask:mixed",
        &format!("Approve {} and {}", pr_url("ws/a", 1), pr_url("ws/a", 3)),
        "Seen",
    );
    sweep.ask("ask:no-pull-request", "Grant SignalFx read access", "Seen");
    sweep.ask(
        "ask:link-is-context",
        "Name the owning team",
        &format!("Background {}", pr_url("ws/a", 1)),
    );

    let report = sweep.run(false);

    let retired = report["retired"].as_array().unwrap();
    assert_eq!(retired.len(), 1, "{report}");
    assert_eq!(retired[0]["key"], "ask:all-settled");
    assert_eq!(retired[0]["reason"], "closed");
    let evidence = retired[0]["evidence"].as_str().unwrap();
    assert!(
        evidence.contains("ws/a/pull-requests/1 merged"),
        "{evidence}"
    );
    assert!(
        evidence.contains("ws/a/pull-requests/2 closed"),
        "{evidence}"
    );
    assert_eq!(report["kept"], 3);
    assert_eq!(sweep.state("ask:all-settled"), "canceled");
    for kept in ["ask:mixed", "ask:no-pull-request", "ask:link-is-context"] {
        assert_eq!(sweep.state(kept), "waiting", "{kept}");
    }
}

#[test]
fn the_sweep_reads_short_references_in_keys_and_asks_in_every_open_state() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve("o/r#8", "DECLINED", "8888888888888888");
    sweep.serve("ws/a#9", "MERGED", "9999999999999999");
    sweep.ask("ask:hold:r#8", "Run the fixture check", "Seen");
    sweep.ask("ask:scope:ws/a#9", "Decide the scope", "Seen");
    sweep.ask("ask:rollout:r#8", "Read back the rollout", "Seen");
    factory
        .db()
        .execute(
            "UPDATE work SET state='ready' WHERE key='ask:scope:ws/a#9'",
            [],
        )
        .unwrap();

    sweep.run(false);

    assert_eq!(sweep.state("ask:hold:r#8"), "canceled");
    assert_eq!(sweep.state("ask:scope:ws/a#9"), "canceled");
    assert_eq!(sweep.state("ask:rollout:r#8"), "waiting");
}

#[test]
fn a_second_open_ask_for_the_same_pull_request_is_refused() {
    let factory = Factory::new();
    let put = |key: &str, next_action: &str| {
        vec![
            "put",
            key,
            "--repo",
            "ws/a",
            "--owner",
            "alexander",
            "--state",
            "waiting",
            "--source",
            "explicit",
            "--criterion",
            "Merge",
            "--next-action",
            next_action,
            "--capability",
            "decision",
            "--evidence",
            "Seen",
            "--due",
            "1",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>()
    };
    let run = |args: Vec<String>| factory.run(&args.iter().map(String::as_str).collect::<Vec<_>>());
    run(put("ask:hold:ws/a#4", "Close the hold task"));
    let duplicate = put(
        "ask:fixture",
        &format!("Run the fixture on {}", pr_url("ws/a", 4)),
    );
    factory.fail(
        &duplicate.iter().map(String::as_str).collect::<Vec<_>>(),
        "already has the open ask ask:hold:ws/a#4",
    );
    run(put(
        "ask:hold:ws/a#4",
        "Close the hold task, then request review",
    ));
    run(put("ask:other", &format!("Decide {}", pr_url("ws/a", 5))));
}

#[test]
fn a_merged_pull_request_retires_its_ask_as_merged() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve("ws/a#7", "MERGED", "7777777777777777");
    sweep.ask(
        "ask:revert",
        &format!("Approve {}", pr_url("ws/a", 7)),
        "Seen",
    );

    let report = sweep.run(false);

    assert_eq!(report["retired"][0]["reason"], "merged");
    assert_eq!(sweep.state("ask:revert"), "canceled");
}

#[test]
fn an_approval_ask_retires_when_the_head_moved_and_stays_while_it_matches() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    let reviewed = "a".repeat(40);
    sweep.serve("ws/a#5", "OPEN", &"b".repeat(40));
    sweep.serve("ws/a#6", "OPEN", &reviewed);
    for id in [5, 6] {
        sweep.ask(
            &format!("pr:bitbucket/ws/a/{id}:approval:{reviewed}"),
            &format!("Approve {}", pr_url("ws/a", id)),
            "Seen",
        );
    }

    let report = sweep.run(false);

    let retired = report["retired"].as_array().unwrap();
    assert_eq!(retired.len(), 1, "{report}");
    assert_eq!(retired[0]["reason"], "head-moved");
    assert_eq!(
        sweep.state(&format!("pr:bitbucket/ws/a/5:approval:{reviewed}")),
        "canceled"
    );
    assert_eq!(
        sweep.state(&format!("pr:bitbucket/ws/a/6:approval:{reviewed}")),
        "waiting"
    );
}

#[test]
fn a_failed_read_keeps_its_ask_and_does_not_stop_the_sweep() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve("ws/a#1", "MERGED", "1111111111111111");
    // No state is served for ws/a#9, so the reader fails.
    sweep.ask(
        "ask:unreadable",
        &format!("Approve {}", pr_url("ws/a", 9)),
        "Seen",
    );
    sweep.ask(
        "ask:readable-and-unreadable",
        &format!("Approve {} and {}", pr_url("ws/a", 1), pr_url("ws/a", 9)),
        "Seen",
    );
    sweep.ask(
        "ask:readable",
        &format!("Approve {}", pr_url("ws/a", 1)),
        "Seen",
    );

    let report = sweep.run(false);

    assert_eq!(report["retired"][0]["key"], "ask:readable");
    assert_eq!(report["retired"].as_array().unwrap().len(), 1);
    let keys: Vec<_> = report["unreadable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["ask:readable-and-unreadable", "ask:unreadable"]);
    assert_eq!(sweep.state("ask:unreadable"), "waiting");
    assert_eq!(sweep.state("ask:readable-and-unreadable"), "waiting");
}

#[test]
fn a_dry_run_reports_the_retirement_without_changing_the_ledger() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve("ws/a#1", "MERGED", "1111111111111111");
    sweep.ask(
        "ask:revert",
        &format!("Approve {}", pr_url("ws/a", 1)),
        "Seen",
    );

    let report = sweep.run(true);

    assert_eq!(report["dry_run"], true);
    assert_eq!(report["retired"][0]["key"], "ask:revert");
    assert_eq!(sweep.state("ask:revert"), "waiting");
}

const MERGE_LANE: &str = "merge-bitbucket";

#[test]
fn a_merged_pull_request_verifies_its_merge_and_cancels_the_rest_but_keeps_live_rollout_work() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve_record(
        "ws/a#1",
        json!({"state":"MERGED","source":{"commit":{"hash":"a".repeat(40)}},"merge_commit":{"hash":"b".repeat(40)}}),
    );
    let merge = sweep.criterion(1, "merge", MERGE_LANE);
    let ci = sweep.criterion(1, "ci", MERGE_LANE);
    let runtime = sweep.criterion(1, "runtime", "rollout");
    let cleanup = sweep.criterion(1, "preview-cleanup", "rollout");

    let report = sweep.run(false);

    let (state, evidence, _) = sweep.row(&merge);
    assert_eq!(state, "verified");
    assert!(
        evidence.starts_with(&format!(
            "Merged {} from source {}.",
            "b".repeat(40),
            "a".repeat(40)
        )),
        "{evidence}"
    );
    let (state, evidence, _) = sweep.row(&ci);
    assert_eq!(state, "canceled");
    assert!(
        evidence.starts_with("merged: ") && evidence.contains("ws/a/pull-requests/1 merged"),
        "{evidence}"
    );
    assert_eq!(sweep.state(&runtime), "active");
    assert_eq!(sweep.state(&cleanup), "active");
    assert_eq!(report["criteria"]["settled"], 2, "{report}");
    assert_eq!(report["criteria"]["superseded"], 0);
    assert_eq!(report["criteria"]["kept"], 2);
}

#[test]
fn a_closed_pull_request_cancels_every_criterion_that_is_not_live_rollout_work() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve("ws/a#2", "DECLINED", "2222222222222222");
    let merge = sweep.criterion(2, "merge", MERGE_LANE);
    let conflict = sweep.criterion(2, "conflict", MERGE_LANE);
    let rollout = sweep.criterion(2, "rollout:tenant-cell", "rollout");

    let report = sweep.run(false);

    for key in [&merge, &conflict] {
        let (state, evidence, _) = sweep.row(key);
        assert_eq!(state, "canceled", "{key}");
        assert!(evidence.starts_with("closed: "), "{evidence}");
    }
    assert_eq!(sweep.state(&rollout), "active");
    assert_eq!(report["criteria"]["settled"], 2);
}

#[test]
fn open_pr_does_not_supersede_observed_repairs() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.authenticate("{me}");
    sweep.serve_open("ws/a#3", "{me}");
    sweep.criterion(3, "merge", MERGE_LANE);
    for suffix in ["ci", "conflict"] {
        let key = sweep.criterion(3, suffix, MERGE_LANE);
        factory
            .db()
            .execute(
                "UPDATE work SET repair_detected_at=unixepoch() WHERE key=?1",
                [key],
            )
            .unwrap();
    }
    for dry in [true, false] {
        assert_eq!(sweep.run(dry)["criteria"]["superseded"], 0);
    }
    for suffix in ["ci", "conflict"] {
        assert_eq!(
            sweep.state(&format!("pr:bitbucket/ws/a/3:{suffix}")),
            "active"
        );
    }
}

#[test]
fn an_open_pull_request_of_the_user_folds_its_conflict_into_a_new_merge_criterion() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.authenticate("{me}");
    sweep.serve_open("ws/a#3", "{me}");
    let conflict = sweep.criterion(3, "conflict", MERGE_LANE);
    let ci = sweep.criterion(3, "ci", MERGE_LANE);
    let merge = "pr:bitbucket/ws/a/3:merge";

    let dry = sweep.run(true);
    assert_eq!(dry["criteria"]["superseded"], 2, "{dry}");
    assert_eq!(sweep.state(&conflict), "active");
    assert!(factory
        .db()
        .query_row("SELECT 1 FROM work WHERE key=?1", [merge], |_| Ok(()))
        .is_err());

    let report = sweep.run(false);

    assert_eq!(report["criteria"]["superseded"], 2, "{report}");
    for key in [&conflict, &ci] {
        let (state, evidence, replacement) = sweep.row(key);
        assert_eq!(state, "canceled");
        assert_eq!(replacement.as_deref(), Some(merge));
        assert!(evidence.starts_with("superseded: "), "{evidence}");
    }
    let created: (String, String, String, String, String, i64) = factory
        .db()
        .query_row(
            "SELECT owner,capability,source,criterion,state,due>0 FROM work WHERE key=?1",
            [merge],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        created,
        (
            MERGE_LANE.into(),
            MERGE_LANE.into(),
            "explicit".into(),
            "a#3 merges to main".into(),
            "active".into(),
            1
        )
    );
}

#[test]
fn an_open_pull_request_by_someone_else_supersedes_the_merge_lane_criterion() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.authenticate("{me}");
    sweep.serve_open("ws/a#4", "{someone}");
    let ci = sweep.criterion(4, "ci", MERGE_LANE);
    let review = sweep.criterion(4, "review-request", MERGE_LANE);
    let other = sweep.criterion(4, "browser-qa", "alexander");

    let report = sweep.run(false);

    for key in [&ci, &review] {
        let (state, evidence, replacement) = sweep.row(key);
        assert_eq!(state, "canceled");
        assert_eq!(replacement.as_deref(), Some("pr:bitbucket/ws/a/4:merge"));
        assert!(
            evidence.contains("{someone}") && evidence.contains("{me}"),
            "{evidence}"
        );
    }
    assert_eq!(sweep.state(&other), "active");
    assert!(factory
        .db()
        .query_row(
            "SELECT 1 FROM work WHERE key='pr:bitbucket/ws/a/4:merge'",
            [],
            |_| Ok(())
        )
        .is_err());
    assert_eq!(report["criteria"]["superseded"], 2);
}

#[test]
fn an_existing_merge_criterion_replaces_the_sub_criterion_without_asking_who_wrote_the_pull_request(
) {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    // No identity is served, so a lookup would fail.
    sweep.serve_open("ws/a#6", "{me}");
    let merge = sweep.criterion(6, "merge", MERGE_LANE);
    let ci = sweep.criterion(6, "ci", MERGE_LANE);

    let report = sweep.run(false);

    assert_eq!(sweep.state(&ci), "canceled");
    assert_eq!(sweep.state(&merge), "active");
    assert_eq!(report["criteria"]["superseded_items"][0]["created"], false);
}

#[test]
fn a_failed_read_keeps_the_criterion_and_reports_it() {
    let factory = Factory::new();
    let sweep = Sweep::new(&factory);
    sweep.serve("ws/a#1", "MERGED", "1111111111111111");
    // No state is served for ws/a#5, so the reader fails.
    let unread = sweep.criterion(5, "ci", MERGE_LANE);
    let read = sweep.criterion(1, "ci", MERGE_LANE);
    // An open PR whose author cannot be determined is kept the same way.
    sweep.serve_open("ws/a#7", "{me}");
    let unknown = sweep.criterion(7, "conflict", MERGE_LANE);

    let report = sweep.run(false);

    assert_eq!(sweep.state(&unread), "active");
    assert_eq!(sweep.state(&unknown), "active");
    assert_eq!(sweep.state(&read), "canceled");
    let keys: Vec<_> = report["criteria"]["unreadable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, [unread.as_str(), unknown.as_str()]);
    assert_eq!(report["criteria"]["kept"], 2);
}

fn stored(factory: &Factory, key: &str) -> (String, String, String, i64, String, Option<String>) {
    factory
        .db()
        .query_row(
            "SELECT owner,state,next_action,due,evidence,replacement FROM work WHERE key=?1",
            [key],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .unwrap()
}

#[test]
fn an_existing_key_takes_only_the_flags_being_changed() {
    let factory = Factory::new();
    record_work(
        &factory,
        "k",
        "w/r",
        "chat:claude/1",
        "active",
        "first",
        "100",
    );

    factory.run(&["put", "k", "--due", "200"]);
    let row = stored(&factory, "k");
    assert_eq!(
        (row.0.as_str(), row.1.as_str()),
        ("chat:claude/1", "active")
    );
    assert_eq!((row.2.as_str(), row.3), ("Run the targeted fixture", 200));
    assert_eq!(row.4, "first");

    // The merged record still meets every rule.
    factory.fail(
        &["put", "k", "--first-action", "started"],
        "repair progress requires an observed PR repair",
    );
    factory.fail(&["put", "k", "--repo", "w/other"], "another repository");
    factory.fail(
        &["put", "k", "--replacement", "z"],
        "belongs on canceled work",
    );

    // A wait keeps the link that justified it.
    factory.run(&[
        "put",
        "wait",
        "--repo",
        "w/r",
        "--owner",
        "review",
        "--state",
        "waiting",
        "--source",
        "explicit",
        "--criterion",
        "c",
        "--next-action",
        "a",
        "--capability",
        "build",
        "--evidence",
        "e",
        "--due",
        "1",
        "--dependency",
        "Asked in https://example.test/1",
    ]);
    factory.run(&["put", "wait", "--due", "5"]);
    factory.run(&["put", "wait", "--next-action", "Recheck"]);

    // A new key still needs every flag.
    factory.fail(
        &["put", "fresh", "--repo", "w/r"],
        "the following required arguments were not provided: --source --criterion --owner",
    );
}

#[test]
fn closing_settles_any_open_record_and_reports_whether_it_closed() {
    let factory = Factory::new();
    record_work(
        &factory,
        "mine",
        "w/r",
        "chat:claude/1",
        "waiting",
        "e",
        "1",
    );
    record_work(&factory, "theirs", "w/r", "alexander", "blocked", "e", "1");
    record_work(&factory, "gone", "w/r", "chat:claude/2", "ready", "e", "1");

    let closed = factory.run(&["close", "mine", "verified", "--evidence", "merged"]);
    assert_eq!(
        closed,
        json!({"key":"mine","state":"verified","closed":true})
    );
    assert_eq!(stored(&factory, "mine").4, "merged");

    let closed = factory.run(&[
        "close",
        "theirs",
        "canceled",
        "--evidence",
        "moot",
        "--replacement",
        "next",
    ]);
    assert_eq!(closed["closed"], true);
    let row = stored(&factory, "theirs");
    assert_eq!((row.0.as_str(), row.1.as_str()), ("alexander", "canceled"));
    assert_eq!(row.5.as_deref(), Some("next"));

    let again = factory.run(&["close", "mine", "canceled", "--evidence", "late"]);
    assert_eq!(
        again,
        json!({"key":"mine","state":"verified","closed":false})
    );
    assert_eq!(stored(&factory, "mine").4, "merged");
    let unknown = factory.run(&["close", "nothing", "verified", "--evidence", "x"]);
    assert_eq!(unknown["closed"], false);

    // Verified closes keep the checks put applies.
    factory.fail(
        &[
            "close",
            "gone",
            "verified",
            "--evidence",
            "x",
            "--replacement",
            "r",
        ],
        "belongs on canceled work",
    );
    assert_eq!(stored(&factory, "gone").1, "ready");
}

#[test]
fn a_new_key_with_whitespace_or_excess_length_is_refused() {
    let factory = Factory::new();
    let put = |key: &str| {
        factory.invoke(&[
            "put",
            key,
            "--repo",
            "w/r",
            "--owner",
            "review",
            "--state",
            "ready",
            "--source",
            "explicit",
            "--criterion",
            "c",
            "--next-action",
            "a",
            "--capability",
            "build",
            "--evidence",
            "e",
            "--due",
            "1",
        ])
    };
    let message = "a new key must be at most 200 characters with no whitespace";
    for key in [
        "pr:x 9375 await-ci:CI running; recheck",
        "non\u{a0}breaking",
        &"k".repeat(201),
    ] {
        let output = put(key);
        assert!(String::from_utf8_lossy(&output.stdout).contains(message));
    }
    assert!(put(&"k".repeat(200)).status.success());
    for key in [
        "pr:bitbucket/atlassian/alta//Users/example/atlassian/10042pproval:850ac7efb545",
        "/Users/example/atlassian/pr:bitbucket/atlassian/alta/10099pproval:fa20d2b4cae0",
    ] {
        let output = put(key);
        assert!(String::from_utf8_lossy(&output.stdout).contains("must not contain a local path"));
    }

    // A malformed key already in the ledger can still be updated and closed.
    factory.db().execute(
        "INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,updated)
         VALUES ('bad key','w/r','explicit','c','review','a','build',1,'ready','e',0,1)",
        [],
    ).unwrap();
    factory.run(&["put", "bad key", "--due", "9"]);
    factory.run(&["close", "bad key", "canceled", "--evidence", "malformed"]);
}

#[test]
fn open_list_ranks_runnable_work_before_waiting_and_blocked_work() {
    let factory = Factory::new();
    record_work(
        &factory,
        "a-blocked",
        "w/r",
        "chat:host/1",
        "blocked",
        "Asked",
        "0",
    );
    record_work(
        &factory,
        "b-waiting",
        "w/r",
        "chat:host/1",
        "waiting",
        "Asked",
        "0",
    );
    record_work(
        &factory,
        "c-ready",
        "w/r",
        "chat:host/2",
        "ready",
        "Fresh",
        "0",
    );
    let first = factory.run(&["list", "--owner-prefix", "chat:", "--open", "--limit", "1"]);
    assert_eq!(first["items"][0]["key"], "c-ready");
}

#[test]
fn project_recovery_preserves_gates_proposals_and_return_routes() {
    let f = Factory::new();
    let old = "chat:claude/local_before";
    let new = "chat:local/next";
    record_work(&f, "gate", "w/repo", old, "waiting", "proof", "124");
    record_work(&f, "idea", "w/repo", old, "ready", "proposal", "125");
    f.db()
        .execute("UPDATE work SET state='candidate' WHERE key='idea'", [])
        .unwrap();
    f.fail(&["bind-project", "sample", old, "gate"], "all current");
    assert_eq!(
        f.run(&["bind-project", "sample", old, "gate", "idea"])["applied"],
        false
    );
    assert_eq!(f.run(&["projects"])["unbound"].as_array().unwrap().len(), 2);
    f.run(&["bind-project", "sample", old, "gate", "idea", "--apply"]);
    f.fail(
        &["handoff-driver", old, new, "gate", "--apply"],
        "handoff-project",
    );
    record_work(
        &f,
        "route",
        "w/repo",
        "project:sample",
        "ready",
        "started",
        "126",
    );
    let db = f.db();
    db.execute("UPDATE work SET owner='alexander' WHERE key='route'", [])
        .unwrap();
    let before = f.run(&["brief", "sample"]);
    let change = || {
        db.query_row("SELECT max(id) FROM work_changes", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    let cursor = change();
    assert_eq!(
        f.run(&["handoff-project", "sample", old, new])["applied"],
        false
    );
    f.claim(old);
    f.fail(
        &["handoff-project", "sample", old, new, "--apply"],
        "active claims",
    );
    assert_eq!(f.run(&["brief", "sample"]), before);
    db.execute("UPDATE claims SET expires=0", []).unwrap();
    f.run(&["handoff-project", "sample", old, new, "--apply"]);
    f.fail(
        &["handoff-project", "sample", old, new, "--apply"],
        "driver changed",
    );
    assert!(db
        .execute("UPDATE work SET owner=?1 WHERE key='gate'", [old])
        .is_err());
    assert_eq!(
        db.query_row(
            "SELECT original_chat FROM work WHERE owner='alexander'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        new
    );
    let items = f.run(&["brief", "sample"])["items"].clone();
    assert_eq!(items[0]["owner"], new);
    assert_eq!(items[1]["owner"], "alexander");
    assert_eq!(items[2]["state"], "candidate");
    f.run(&["handoff-project", "sample", new, old, "--apply"]);
    assert_eq!(f.run(&["brief", "sample"]), before);
    assert_eq!(change(), cursor);
}

#[test]
fn lane_guides_load_only_the_requested_policy() {
    let f = Factory::new();
    for name in [
        "inbox",
        "resume",
        "intake",
        "robustness",
        "rollout",
        "review",
        "merge-bitbucket",
        "merge-github",
        "cleanup",
    ] {
        let result = f.run(&["guide", "--lane", name]);
        let guide = result["guide"].as_str().unwrap();
        assert_eq!(guide.matches("\n## ").count(), 1);
        assert!(guide.contains(&format!("\n## {name}\n")));
        if name == "merge-bitbucket" {
            assert!(guide.contains("Risk Mitigation"));
        }
        if name == "rollout" {
            assert!(guide.contains("execution URL"));
        }
    }
    assert!(!f.path().join(".artifacts").exists());
}

#[test]
fn legacy_gate_is_visible_until_routed_to_a_project() {
    let f = Factory::new();
    let driver = "chat:claude/local_current";
    record_work(&f, "seed", "w/repo", driver, "ready", "proof", "100");
    f.run(&["bind-project", "sample", driver, "seed", "--apply"]);
    record_work(
        &f,
        "legacy",
        "w/repo",
        "chat:local/former",
        "waiting",
        "pending",
        "100",
    );
    let db = f.db();
    db.execute("UPDATE work SET owner='resume' WHERE key='legacy';", [])
        .unwrap();
    db.execute(
        "UPDATE work SET gate_since=unixepoch()-180000 WHERE key='legacy'",
        [],
    )
    .unwrap();
    assert_eq!(f.run(&["projects"])["unbound_gates"][0]["key"], "legacy");
    db.execute("UPDATE work SET owner=?1 WHERE key='legacy'", [driver])
        .unwrap();
    assert_eq!(f.run(&["projects"])["unbound_gates"], json!([]));
    db.execute("UPDATE work SET owner='resume' WHERE key='legacy'", [])
        .unwrap();
    assert_eq!(
        f.run(&["route-gate", "legacy", "--original-chat"])["owner"],
        driver
    );
}

#[test]
fn binding_a_legacy_return_address_preserves_the_decision_owner_and_deadline() {
    let f = Factory::new();
    let driver = "chat:local/current";
    let old = "chat:claude/local_old";
    record_work(&f, "seed", "w/repo", driver, "ready", "proof", "100");
    f.run(&["bind-project", "sample", driver, "seed", "--apply"]);
    record_work(&f, "gate", "w/repo", old, "waiting", "pending", "124");
    let apply = ["bind-gate", "sample", "gate", old, "--apply"];
    f.fail(&apply, "unbound open gate");
    let db = f.db();
    db.execute("UPDATE work SET owner='alexander' WHERE key='gate'", [])
        .unwrap();
    f.fail(
        &["bind-gate", "sample", "gate", driver, "--apply"],
        "unbound open gate",
    );
    let before = f.run(&["list", "--owner", "alexander"])["items"][0].clone();
    assert_eq!(f.run(&apply[..4])["applied"], false);
    f.claim(old);
    f.fail(&apply, "active claims");
    db.execute("UPDATE claims SET expires=0", []).unwrap();
    assert_eq!(f.run(&apply)["to"], driver);
    f.fail(&apply, "unbound open gate");
    let after = f.run(&["list", "--owner", "alexander"])["items"][0].clone();
    assert_eq!(after["original_chat"], driver);
    for field in [
        "owner",
        "state",
        "due",
        "gate_since",
        "updated",
        "evidence",
        "next_action",
    ] {
        assert_eq!(after[field], before[field]);
    }
    assert_eq!(
        f.run(&["brief", "sample"])["items"][1]["owner"],
        "alexander"
    );
    assert_eq!(f.run(&["projects"])["unbound_gates"], json!([]));
}

#[test]
fn a_driver_without_direct_keys_can_recover_a_lane_gate_without_a_return_address() {
    let f = Factory::new();
    let driver = "chat:local/next";
    record_work(
        &f,
        "trial",
        "w/repo",
        "resume",
        "active",
        "in progress",
        "124",
    );
    f.run(&["bind-project", "trial", driver, "--apply"]);
    f.run(&["bind-gate", "trial", "trial", "none", "--apply"]);
    f.run(&[
        "handoff-project",
        "trial",
        driver,
        "chat:local/new",
        "--apply",
    ]);
    let item = &f.run(&["list", "--owner", "resume"])["items"][0];
    assert_eq!(item["original_chat"], "chat:local/new");
    assert_eq!(item["state"], "active");
}
