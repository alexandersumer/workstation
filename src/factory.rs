//! Local work and side-effect receipts shared by the scheduled factory lanes.

mod access;
mod cleanup;
mod ownership;
mod progress;
mod projects;
mod schedule;
mod sweep;
pub(crate) mod watchdog;

use clap::{Args, Subcommand, ValueEnum};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::fs::{self, DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const GUIDE: &str = include_str!("../docs/software-factory.md");

#[derive(Debug, Args)]
pub(crate) struct Options {
    #[arg(long)]
    workspace: PathBuf,
    #[command(subcommand)]
    command: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Read the shared factory worker instructions.
    Guide {
        /// Show only the shared rules and this lane's operating instructions.
        #[arg(long)]
        lane: Option<Lane>,
    },
    /// List current project bindings, uncovered chat work and routing issues.
    Projects,
    /// Recover a project from its ledger and references, without dispatching work.
    Brief { project: String },
    /// Register all open work of one verified driver. Preview unless --apply.
    BindProject {
        project: String,
        owner: String,
        keys: Vec<String>,
        #[arg(long)]
        reference: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Attach a legacy return route without taking a gate from a person or lane.
    BindGate {
        project: String,
        key: String,
        original_chat: String,
        #[arg(long)]
        apply: bool,
    },
    /// Switch a project's driver atomically, leaving external gates in place.
    HandoffProject {
        project: String,
        from: String,
        to: String,
        #[arg(long)]
        apply: bool,
    },
    /// Open a run receipt before inspecting a scheduled queue.
    Begin {
        lane: Lane,
        /// Refuse overlap until the open run finishes or reaches the abandonment threshold.
        #[arg(long)]
        exclusive: bool,
    },
    /// Record the actual coverage and outcome of a queue scan.
    Finish {
        run: i64,
        outcome: Coverage,
        #[arg(long)]
        advanced: u32,
        #[arg(long)]
        scanned: Option<u32>,
        #[arg(long)]
        eligible: Option<u32>,
        #[arg(long)]
        detail: Option<String>,
    },
    /// Count recorded advances before closing a run.
    RunProgress { run: i64 },
    /// Attach a substantive action to an open run and criterion.
    Advance {
        run: i64,
        key: String,
        kind: progress::AdvanceKind,
        #[arg(long)]
        evidence: String,
    },
    /// Renew an open gate on the user's explicit instruction.
    RenewGate {
        key: String,
        #[arg(long)]
        evidence: String,
    },
    /// Take a gate after two days or return it to its originating chat.
    RouteGate {
        key: String,
        #[arg(long)]
        original_chat: bool,
    },
    /// Close a moot user ask from fresh provider or superseding evidence.
    ReconcileAsk {
        key: String,
        reason: progress::AskDisposition,
        #[arg(long)]
        evidence: String,
        #[arg(long)]
        replacement: Option<String>,
    },
    /// Retire asks invalidated by a current pull request readback.
    ReconcilePrAsks {
        resource: String,
        state: progress::PullRequestState,
        #[arg(long, required_if_eq("state", "open"))]
        head: Option<String>,
        #[arg(long)]
        evidence: String,
        #[arg(long)]
        run: Option<i64>,
    },
    /// Retire asks whose pull requests are all merged or closed, or whose reviewed head moved.
    ReconcileAsks {
        /// Read every open ask's pull requests from the provider.
        #[arg(long, required = true)]
        sweep: bool,
        /// Report what would retire without changing the ledger.
        #[arg(long)]
        dry_run: bool,
    },
    /// Reserve a repository-scoped builder slot for a single work item.
    BuildClaim {
        key: String,
        worker: String,
        #[arg(long)]
        prerequisite_verified: bool,
    },
    /// Bind a leased item to a task worktree and record its first engineering action.
    BuildStart(progress::BuildStart),
    /// Inspect the shared builder slots.
    BuildSlots,
    /// Prepare or read back the Sydney daily decision digest.
    Digest {
        #[arg(long, conflicts_with = "delivered")]
        check: bool,
        #[arg(long, requires = "evidence")]
        delivered: Option<String>,
        #[arg(long, requires = "delivered")]
        evidence: Option<String>,
    },
    /// Track and recover a shared credential or provider grant.
    Access {
        #[command(subcommand)]
        command: access::Action,
    },
    /// Inspect coverage, missed schedules, progress, and overdue work.
    Status,
    /// Record or update an observable acceptance criterion; an existing key needs only the changed flags.
    Put(Work),
    /// Close any open criterion as verified or canceled, whoever owns it.
    Close {
        key: String,
        outcome: Outcome,
        #[arg(long)]
        evidence: String,
        /// Replacement criterion key or link, for canceled work.
        #[arg(long)]
        replacement: Option<String>,
    },
    /// Reconcile conflict repair from a fresh provider observation.
    ObserveConflict(ConflictObservation),
    /// Reconcile required CI repair from checks scoped to the live source head.
    ObserveCi(CiObservation),
    /// Attach a provider-confirmed merge to acceptance and close its merge check.
    SettleMerge(MergeProof),
    /// Read work records in priority and due order.
    List {
        #[arg(long)]
        repo: Option<String>,
        /// Match criteria for one canonical pull request resource.
        #[arg(long)]
        pr: Option<String>,
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        owner_prefix: Option<String>,
        #[arg(long)]
        capability: Option<String>,
        #[arg(long)]
        state: Option<State>,
        #[arg(long)]
        due: bool,
        #[arg(long)]
        open: bool,
        #[arg(long)]
        conflicts: bool,
        /// List PR repairs and their progress.
        #[arg(long)]
        repairs: bool,
        /// List due candidates from enabled sources with an open repository slot.
        #[arg(long)]
        admission_candidates: bool,
        /// List open work that is a day past due and unchanged for a day.
        #[arg(long)]
        stale: bool,
        /// List gates ready for owner action, Resume, or a user decision.
        #[arg(long)]
        gate: Option<progress::GateStage>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// Configure which input sources may admit work for one repository.
    Policy {
        repo: String,
        mode: Mode,
        #[arg(long, value_delimiter = ',')]
        sources: Vec<Source>,
    },
    /// Record a candidate and admit it only under the repository's standing policy.
    Admit(Work),
    /// Bind a dedicated checkout to open work and lease it to the current owner.
    ClaimWorktree {
        key: String,
        owner: String,
        worktree: PathBuf,
    },
    /// Preview or atomically transfer selected open criteria to a replacement driver.
    HandoffDriver {
        from: String,
        to: String,
        #[arg(required = true)]
        keys: Vec<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Acquire one renewable claim on a PR, chat, or rollout target.
    Claim {
        resource: String,
        worker: String,
        #[arg(long, default_value_t = 1800, value_parser = clap::value_parser!(u32).range(1..=3600))]
        seconds: u32,
    },
    /// Release a claim with no unresolved action.
    Release { claim: String },
    /// Renew a claim held by this worker.
    Renew {
        claim: String,
        #[arg(long, default_value_t = 1800, value_parser = clap::value_parser!(u32).range(1..=3600))]
        seconds: u32,
    },
    /// Persist the exact intent before making a provider write.
    Prepare {
        claim: String,
        action: Effect,
        #[arg(long)]
        expected: String,
        /// Source commit freshly read immediately before a review, task change, or merge.
        #[arg(long)]
        observed: Option<String>,
        #[arg(long)]
        intent: String,
        #[arg(long)]
        before: Option<String>,
        #[arg(long)]
        after: Option<String>,
        /// Existing work assigned to the destination chat.
        #[arg(long, conflicts_with_all = ["before", "after"])]
        work: Option<String>,
        /// Attribute the dispatch to this open run once its first action is recorded.
        #[arg(long, requires = "work")]
        run: Option<i64>,
        #[arg(long)]
        approval: Option<String>,
        #[arg(long)]
        deadline: Option<i64>,
    },
    /// Read unresolved write receipts, including expired claims.
    Pending {
        #[arg(long)]
        resource: Option<String>,
    },
    /// Read recent write receipts for one resource, including resolved writes.
    Receipts {
        resource: String,
        #[arg(long)]
        action: Option<Effect>,
        #[arg(long, default_value_t = 15)]
        limit: u32,
    },
    /// Record a fresh provider readback and resolve an intent.
    Resolve {
        receipt: i64,
        result: Resolution,
        #[arg(long)]
        evidence: String,
        /// Destination turn showing the applied chat send.
        #[arg(long)]
        destination_turn: Option<String>,
    },
    /// List workspace worktrees with positive retirement evidence; age is not evidence.
    RetireCandidates,
    /// Inspect or install the independent macOS watchdog.
    Watchdog {
        #[command(subcommand)]
        command: watchdog::Action,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Lane {
    Resume,
    Review,
    MergeBitbucket,
    MergeGithub,
    Rollout,
    Cleanup,
    Intake,
    Robustness,
    Inbox,
}

const MERGE_CADENCE: i64 = 600;
/// Open work this far past due and unchanged for as long needs a new move, not another wait.
const STALE_AFTER: i64 = 86_400;
/// Work waiting on the user, whichever name a worker recorded.
const USER_OWNER: &str = "alexander";

fn user_aliases() -> Vec<String> {
    let mut aliases = vec!["Alexander".to_owned()];
    if let Some(home) = std::env::var_os("HOME") {
        if let Ok(text) = fs::read_to_string(Path::new(&home).join(".config/workctl/owner-aliases"))
        {
            aliases.extend(
                text.lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            );
        }
    }
    aliases
}

fn canonical_owner(owner: String) -> String {
    if user_aliases().contains(&owner) {
        USER_OWNER.into()
    } else {
        owner
    }
}
const LANES: [(Lane, i64); 9] = [
    (Lane::Resume, 1800),
    (Lane::Review, 1800),
    (Lane::MergeBitbucket, MERGE_CADENCE),
    (Lane::MergeGithub, MERGE_CADENCE),
    (Lane::Rollout, 1800),
    (Lane::Cleanup, 2 * 3600),
    (Lane::Intake, 3600),
    (Lane::Robustness, 900),
    (Lane::Inbox, 1800),
];

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Coverage {
    Complete,
    Partial,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum State {
    Candidate,
    Ready,
    Active,
    Waiting,
    Blocked,
    Verified,
    Canceled,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Outcome {
    Verified,
    Canceled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum Source {
    Explicit,
    Jira,
    Ci,
    Regression,
    OpenSpec,
    Slack,
    Confluence,
}

impl Source {
    fn actionable(self) -> bool {
        matches!(
            self,
            Self::Jira | Self::Ci | Self::Regression | Self::OpenSpec
        )
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Mode {
    Observe,
    Enabled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum Effect {
    Dispatch,
    Push,
    CiRetry,
    Comment,
    Task,
    Review,
    Merge,
    Rollout,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Resolution {
    Applied,
    Absent,
    Unknown,
    Observed,
    Reverting,
    Reverted,
    Superseded,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ConflictState {
    Conflicting,
    Clear,
    Closed,
}

#[derive(Debug, Args)]
struct ConflictObservation {
    resource: String,
    status: ConflictState,
    #[arg(long)]
    source_sha: String,
    #[arg(long)]
    target_sha: String,
    #[arg(long)]
    evidence: String,
}

#[derive(Debug, Args)]
struct CiObservation {
    resource: String,
    status: CiState,
    #[arg(long)]
    source_sha: String,
    /// Previously recorded failed head, required to settle on a different head.
    #[arg(long)]
    previous_head: Option<String>,
    #[arg(long)]
    evidence: String,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CiState {
    Failed,
    Clear,
    Closed,
}

#[derive(Debug, Args)]
struct MergeProof {
    merge_check: String,
    /// The existing acceptance check for this pull request.
    #[arg(long, required_unless_present = "release_at_merge")]
    acceptance: Option<String>,
    /// This pull request reaches its acceptance boundary at merge.
    #[arg(long, conflicts_with = "acceptance")]
    release_at_merge: bool,
    #[arg(long)]
    source_sha: String,
    #[arg(long)]
    merge_sha: String,
    #[arg(long)]
    evidence: String,
}

#[derive(Debug, Default, Args)]
struct Work {
    key: String,
    #[arg(long)]
    repo: Option<String>,
    #[arg(long)]
    source: Option<Source>,
    #[arg(long)]
    criterion: Option<String>,
    #[arg(long)]
    owner: Option<String>,
    #[arg(long)]
    next_action: Option<String>,
    #[arg(long)]
    capability: Option<String>,
    /// Next check in Unix seconds.
    #[arg(long)]
    due: Option<i64>,
    #[arg(long)]
    state: Option<State>,
    #[arg(long)]
    evidence: Option<String>,
    /// Reference measurement or a concrete reproduction of the baseline.
    #[arg(long)]
    baseline: Option<String>,
    /// Reusable observable, including scope and measurement window.
    #[arg(long)]
    signal: Option<String>,
    /// Expected behavior and evidence that would stop or reverse the change.
    #[arg(long)]
    decision: Option<String>,
    /// User impact or operational decision justified by this work.
    #[arg(long)]
    impact: Option<String>,
    /// Independent ownership, reproduction, or live evidence confirming the source.
    #[arg(long)]
    corroboration: Option<String>,
    /// Evidence of the first substantive repair action already taken.
    #[arg(long)]
    first_action: Option<String>,
    /// Current external dependency and who or what clears it.
    #[arg(long)]
    dependency: Option<String>,
    /// Replacement criterion key or link for canceled work.
    #[arg(long)]
    replacement: Option<String>,
    /// What a yes answer does, for an ask in the digest. Requires --on-no.
    #[arg(long, requires = "on_no")]
    on_yes: Option<String>,
    /// What a no answer does, for an ask in the digest. Requires --on-yes.
    #[arg(long, requires = "on_yes")]
    on_no: Option<String>,
}

fn name(value: impl ValueEnum) -> String {
    value
        .to_possible_value()
        .expect("non-skipped enum")
        .get_name()
        .into()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn required(value: &str, limit: usize) -> Result<()> {
    if value.trim().is_empty() || value.len() > limit || value.chars().any(char::is_control) {
        return Err("empty, oversized, or invalid record field".into());
    }
    Ok(())
}

fn directory(path: &Path, private: bool) -> Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || private && metadata.mode() & 0o077 != 0
        || metadata.mode() & 0o022 != 0
    {
        return Err(format!("unsafe factory state directory {}", path.display()).into());
    }
    Ok(())
}

fn open(workspace: &Path, timestamp: i64) -> Result<Connection> {
    let artifacts = workspace.canonicalize()?.join(".artifacts");
    directory(&artifacts, false)?;
    let state = artifacts.join("software-factory");
    directory(&state, true)?;
    let db = state.join("state.sqlite3");
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&db)
    {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(&db)?;
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
        || metadata.nlink() != 1
    {
        return Err("factory database must be a private regular file".into());
    }
    let mut conn = Connection::open(db)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
    if conn.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? != 8 {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version = tx.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))?;
        match version {
            0 => {
                tx.execute_batch(include_str!("factory/schema.sql"))?;
                tx.execute("INSERT INTO installed VALUES (?1)", [timestamp])?;
            }
            1..=7 => {}
            8 => {
                tx.commit()?;
                return Ok(conn);
            }
            version => return Err(format!("unsupported factory database version {version}").into()),
        }
        if version < 2 {
            tx.execute_batch(include_str!("factory/repair.sql"))?;
        }
        if version < 4 {
            for alias in user_aliases() {
                tx.execute(
                    "UPDATE work SET owner=?1 WHERE owner=?2",
                    [USER_OWNER, &alias],
                )?;
            }
            tx.execute_batch(include_str!("factory/progress.sql"))?;
        }
        if version < 5 {
            tx.execute_batch(include_str!("factory/asks.sql"))?;
        }
        if version < 6 {
            tx.execute_batch("ALTER TABLE work ADD COLUMN consequence TEXT")?;
        }
        tx.execute_batch(include_str!("factory/progress-trigger.sql"))?;
        tx.execute_batch(include_str!("factory/projects.sql"))?;
        tx.pragma_update(None, "user_version", 8)?;
        tx.commit()?;
    }
    Ok(conn)
}

pub(crate) fn run(options: Options, json_output: bool) -> u8 {
    if let Action::Guide { lane } = options.command {
        let guide = match lane {
            None => GUIDE.to_owned(),
            Some(lane) => {
                let book = include_str!("../docs/factory-lanes.md");
                let mut sections = book.split("\n## ");
                let shared = sections.next().unwrap_or_default();
                let Some(section) =
                    sections.find(|s| s.lines().next() == Some(name(lane).as_str()))
                else {
                    eprintln!("missing lane policy");
                    return 1;
                };
                format!("{shared}\n## {section}")
            }
        };
        if json_output {
            return crate::presentation::json(&json!({"guide":guide}));
        }
        print!("{guide}");
        return 0;
    }
    match execute(options) {
        Ok(value) if json_output => crate::presentation::json(&value),
        Ok(value) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&value).expect("valid JSON")
            );
            0
        }
        Err(error) => {
            let detail = crate::presentation::safe_text(&error.to_string());
            if json_output {
                crate::presentation::json(&json!({"schema_version":1,"error":detail}));
            } else {
                eprintln!("workctl factory: {detail}");
            }
            1
        }
    }
}

fn execute(options: Options) -> Result<Value> {
    let timestamp = now();
    if let Action::Watchdog { command } = options.command {
        return watchdog::run(&options.workspace, command, timestamp);
    }
    let mut conn = open(&options.workspace, timestamp)?;
    if let Action::Access { command } = options.command {
        return access::run(&mut conn, command);
    }
    if let Action::RetireCandidates = options.command {
        // Provider lookups can be slow; never hold the ledger write lock for them.
        return cleanup::retire_candidates(&conn, &options.workspace);
    }
    if let Action::ReconcileAsks { dry_run, .. } = options.command {
        return sweep::run(&mut conn, dry_run);
    }
    let _checkout_lock = matches!(
        options.command,
        Action::ClaimWorktree { .. } | Action::BuildStart(_)
    )
    .then(|| ownership::checkout_lock(&options.workspace))
    .transpose()?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // The write lock may take long enough for a claim or deadline to expire.
    let value = apply(&tx, options.command, now(), &options.workspace)?;
    tx.commit()?;
    Ok(value)
}

fn apply(tx: &Transaction<'_>, command: Action, now: i64, workspace: &Path) -> Result<Value> {
    match command {
        Action::Projects => projects::list(tx),
        Action::Brief { project } => projects::brief(tx, &project),
        Action::BindProject {
            project,
            owner,
            keys,
            reference,
            apply,
        } => projects::bind(tx, &project, &owner, &keys, reference.as_deref(), apply),
        Action::BindGate {
            project,
            key,
            original_chat,
            apply,
        } => projects::bind_gate(tx, &project, &key, &original_chat, apply, now),
        Action::HandoffProject {
            project,
            from,
            to,
            apply,
        } => projects::handoff(tx, &project, &from, &to, apply, now),
        Action::Begin { lane, exclusive } => {
            let merge = matches!(lane, Lane::MergeBitbucket | Lane::MergeGithub);
            let default_cadence = LANES
                .iter()
                .find(|(known, _)| name(*known) == name(lane))
                .map_or(3600, |(_, cadence)| *cadence);
            let lane = name(lane);
            let cadence = watchdog::cadence(tx, &lane, default_cadence)?;
            sweep_orphans(tx, now, workspace)?;
            let open: Option<(i64, i64, bool)> = tx
                .query_row(
                    "SELECT id,started,detail IS NOT NULL FROM runs WHERE lane=?1 AND ended IS NULL ORDER BY id DESC LIMIT 1",
                    [&lane],
                    |r| Ok((r.get(0)?, r.get(1)?,r.get(2)?)),
                )
                .optional()?;
            let reused = open.filter(|(_, started, _)| now - started < cadence);
            if let Some((id, started, _)) = open.filter(|(_, _, scheduled)| exclusive || *scheduled)
            {
                return Err(format!(
                    "lane busy: run {id} started {}s ago and is still open; let it finish",
                    now - started
                )
                .into());
            }
            let id = if let Some((id, _, _)) = reused {
                id
            } else {
                let owner = std::env::var("CODEX_THREAD_ID")
                    .ok()
                    .filter(|thread| {
                        exclusive && schedule::thread_matches(thread, &lane, workspace, false)
                    })
                    .map(|thread| format!("{SCHEDULED_OWNER}{thread}"));
                tx.execute(
                    "INSERT INTO runs(lane,started,change_cursor,detail) VALUES (?1,?2,(SELECT coalesce(max(id),0) FROM work_changes),?3)",
                    params![lane, now,owner],
                )?;
                let id = tx.last_insert_rowid();
                tx.execute(
                    "UPDATE runs SET ended=started,outcome='failed',
                     detail='abandoned: superseded by run '||?3
                     WHERE lane=?1 AND ended IS NULL AND id<>?2",
                    params![lane, id, id.to_string()],
                )?;
                tx.execute(
                    &format!(
                        "INSERT INTO run_open_asks(run,key) SELECT ?1,key FROM work WHERE {}",
                        progress::OPEN_ASK
                    ),
                    [id],
                )?;
                id
            };
            let expired = progress::expire_gates(tx, now, Some(id))?;
            let mut run = json!({"run":id,"lane":lane,"expired":expired});
            if reused.is_some() {
                run["reused"] = json!(true);
            }
            if merge {
                let policy = GUIDE
                    .split_once("\n## Drive PRs to merge\n\n")
                    .and_then(|(_, section)| section.split_once("\n### "))
                    .map(|(policy, _)| policy.trim())
                    .filter(|policy| !policy.is_empty())
                    .ok_or("the factory guide is missing its merge policy")?;
                run["merge_policy"] = json!(policy);
            }
            Ok(run)
        }
        Action::Finish {
            run,
            outcome,
            advanced,
            scanned,
            eligible,
            detail,
        } => {
            if matches!(outcome, Coverage::Complete) {
                if scanned
                    .zip(eligible)
                    .is_none_or(|(seen, ready)| ready > seen)
                {
                    return Err("a complete scan requires scanned and eligible counts".into());
                }
            } else {
                required(detail.as_deref().unwrap_or(""), 1200)?;
            }
            if let Some(detail) = &detail {
                required(detail, 1200)?;
            }
            let recorded: u32 =
                tx.query_row("SELECT count(*) FROM advances WHERE run=?1", [run], |row| {
                    row.get(0)
                })?;
            if advanced != recorded {
                return Err(
                    format!("--advanced must match {recorded} recorded distinct criteria").into(),
                );
            }
            let outcome = name(outcome);
            if tx.execute(
                "UPDATE runs SET ended=?2,outcome=?3,scanned=?4,eligible=?5,detail=?6,advanced=?7 WHERE id=?1 AND ended IS NULL",
                params![run, now, outcome, scanned, eligible, detail, advanced],
            )? != 1 {
                return Err("run missing or already finished".into());
            }
            // Keep a bounded history and preserve both the last success and active runs.
            tx.execute("DELETE FROM runs WHERE ended IS NOT NULL AND ended < ?1 AND
                 id NOT IN (SELECT max(id) FROM runs WHERE ended IS NOT NULL GROUP BY lane,outcome)",
                [now - 30 * 86400])?;
            sweep_orphans(tx, now, workspace)?;
            tx.execute(
                "DELETE FROM claims WHERE expires<=?1 AND NOT EXISTS
                 (SELECT 1 FROM receipts WHERE token=claims.token
                  AND result IN ('pending','unknown','observing','reverting'))",
                [now],
            )?;
            Ok(json!({"run":run,"outcome":outcome,"advanced":advanced}))
        }
        Action::RunProgress { run } => progress::count(tx, run),
        Action::Advance {
            run,
            key,
            kind,
            evidence,
        } => progress::advance(tx, run, &key, kind, &evidence, now),
        Action::RenewGate { key, evidence } => progress::renew_gate(tx, &key, &evidence, now),
        Action::RouteGate { key, original_chat } => {
            progress::route_gate(tx, &key, original_chat, now)
        }
        Action::ReconcileAsk {
            key,
            reason,
            evidence,
            replacement,
        } => progress::reconcile_ask(tx, &key, reason, &evidence, replacement.as_deref(), now),
        Action::ReconcilePrAsks {
            resource,
            state,
            head,
            evidence,
            run,
        } => {
            progress::reconcile_pr_asks(tx, &resource, state, head.as_deref(), &evidence, run, now)
        }
        Action::BuildClaim {
            key,
            worker,
            prerequisite_verified,
        } => progress::build_claim(tx, &key, &worker, prerequisite_verified, now),
        Action::BuildStart(start) => progress::build_start(tx, workspace, start, now),
        Action::BuildSlots => progress::build_slots(tx, now),
        Action::Digest {
            check,
            delivered,
            evidence,
        } => progress::digest(tx, check, delivered.zip(evidence), now),
        Action::Status => status(tx, now, workspace),
        Action::Put(work) => put(tx, work, false, now),
        Action::Close {
            key,
            outcome,
            evidence,
            replacement,
        } => close(tx, key, outcome, evidence, replacement, now),
        Action::ObserveConflict(observation) => observe_conflict(tx, observation, now),
        Action::ObserveCi(observation) => observe_ci(tx, observation, now),
        Action::SettleMerge(proof) => settle_merge(tx, proof, now),
        Action::Admit(work) => put(tx, work, true, now),
        Action::List {
            repo,
            pr,
            owner,
            owner_prefix,
            capability,
            state,
            due,
            open,
            conflicts,
            repairs,
            admission_candidates,
            stale,
            gate,
            limit,
            offset,
        } => {
            progress::expire_gates(tx, now, None)?;
            let owner = owner.map(canonical_owner);
            let pr_scope = pr
                .map(|resource| {
                    pr_resource(&resource).map(|(repo, _)| (format!("{resource}:"), repo))
                })
                .transpose()?;
            let (pr_prefix, pr_repo) = pr_scope.unzip();
            let mut query = tx.prepare(
                "SELECT key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,
                 baseline,signal,decision,impact,corroboration,
                 repair_detected_at,repair_started_at,repair_start_evidence,repair_verified_at,repair_dependency,gate_since,renewed_at,original_chat,replacement,gate_stage,build_worktree,build_started_at,build_first_action FROM factory_queue AS work
                 WHERE (?1 IS NULL OR repo=?1) AND (?2 IS NULL OR state=?2)
                 AND (NOT ?5 OR ?13 OR ((due<=?6 OR gate_stage IS NOT NULL) AND state IN ('ready','active','waiting','blocked')))
                 AND (NOT ?7 OR key GLOB 'pr:*:conflict')
                 AND (NOT ?14 OR repair_detected_at IS NOT NULL OR key GLOB 'pr:*:conflict')
                 AND (NOT ?15 OR (state IN ('ready','active','waiting','blocked') AND ((due<=?6-?16 AND max(updated,coalesce(renewed_at,0))<=?6-?16) OR gate_stage IS NOT NULL)))
                 AND (?17 IS NULL OR gate_stage=?17)
                 AND (NOT ?18 OR state IN ('ready','active','waiting','blocked'))
                 AND (?8 IS NULL OR owner=?8)
                 AND (?9 IS NULL OR capability=?9)
                 AND (?10 IS NULL OR substr(owner,1,length(?10))=?10)
                 AND (?11 IS NULL OR (substr(key,1,length(?11))=?11 AND repo=?12))
                 AND (NOT ?13 OR (
                     state='candidate' AND due<=?6
                     AND EXISTS (SELECT 1 FROM policy p, json_each(p.sources) s
                         WHERE p.repo=work.repo AND p.mode='enabled' AND s.value=work.source)
                     AND NOT EXISTS (SELECT 1 FROM work queued WHERE queued.repo=work.repo
                         AND queued.admitted=1 AND queued.state IN ('ready','active'))
                 ))
                 ORDER BY CASE WHEN (?5 OR ?18) AND state IN ('waiting','blocked') THEN 1 ELSE 0 END,
                          CASE WHEN gate_stage IS NOT NULL THEN 0 ELSE 1 END,
                          CASE source WHEN 'explicit' THEN 0 ELSE 1 END,due,key
                 LIMIT ?3 OFFSET ?4",
            )?;
            let items = query.query_map(params![repo, state.map(name), limit.clamp(1, 200), offset,due,now,conflicts,owner,capability,owner_prefix,pr_prefix,pr_repo,admission_candidates,repairs,stale,STALE_AFTER,gate.map(name),open], |r| {
                Ok(json!({"key":r.get::<_,String>(0)?,"repo":r.get::<_,String>(1)?,
                    "source":r.get::<_,String>(2)?,"criterion":r.get::<_,String>(3)?,
                    "owner":r.get::<_,String>(4)?,"next_action":r.get::<_,String>(5)?,
                    "capability":r.get::<_,String>(6)?,"due":r.get::<_,i64>(7)?,
                    "state":r.get::<_,String>(8)?,"evidence":r.get::<_,String>(9)?,
                    "admitted":r.get::<_,bool>(10)?,"baseline":r.get::<_,Option<String>>(11)?,
                    "signal":r.get::<_,Option<String>>(12)?,"decision":r.get::<_,Option<String>>(13)?,
                    "impact":r.get::<_,Option<String>>(14)?,"corroboration":r.get::<_,Option<String>>(15)?,
                    "repair_detected_at":r.get::<_,Option<i64>>(16)?,"repair_started_at":r.get::<_,Option<i64>>(17)?,
                    "repair_start_evidence":r.get::<_,Option<String>>(18)?,"repair_verified_at":r.get::<_,Option<i64>>(19)?,
                    "repair_dependency":r.get::<_,Option<String>>(20)?,
                    "gate_since":r.get::<_,Option<i64>>(21)?,"renewed_at":r.get::<_,Option<i64>>(22)?,
                    "original_chat":r.get::<_,Option<String>>(23)?,"replacement":r.get::<_,Option<String>>(24)?,
                    "gate_stage":r.get::<_,Option<String>>(25)?,
                    "build_worktree":r.get::<_,Option<String>>(26)?,"build_started_at":r.get::<_,Option<i64>>(27)?,
                    "build_first_action":r.get::<_,Option<String>>(28)?}))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!({"items":items}))
        }
        Action::Policy {
            repo,
            mode,
            sources,
        } => {
            required(&repo, 160)?;
            let valid = sources.iter().all(|s| s.actionable());
            if !valid || matches!(mode, Mode::Enabled) && sources.is_empty() {
                return Err("intake policy needs eligible sources; Slack and Confluence supply context only".into());
            }
            let mode = name(mode);
            let sources = sources.into_iter().map(name).collect::<Vec<_>>();
            tx.execute(
                "INSERT INTO policy VALUES (?1,?2,?3)
                 ON CONFLICT(repo) DO UPDATE SET mode=excluded.mode,sources=excluded.sources",
                params![repo, mode, serde_json::to_string(&sources)?],
            )?;
            Ok(json!({"repo":repo,"mode":mode,"sources":sources}))
        }
        Action::ClaimWorktree {
            key,
            owner,
            worktree,
        } => ownership::acquire(tx, workspace, &key, &owner, &worktree, now),
        Action::HandoffDriver {
            from,
            to,
            keys,
            apply,
        } => {
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE owner IN (?1,?2))",
                [&from, &to],
                |r| r.get::<_, bool>(0),
            )? {
                return Err("registered driver: use handoff-project".into());
            }
            ownership::handoff(tx, &from, &to, &keys, apply, now)
        }
        Action::Claim {
            resource,
            worker,
            seconds,
        } => {
            if resource.starts_with("worktree:") {
                return Err("use claim-worktree".into());
            }
            if resource.starts_with("factory:builder:") || resource == "factory:resume:builder" {
                return Err("reserve builder capacity through build-claim".into());
            }
            claim(tx, resource, worker, seconds, now)
        }
        Action::Release { claim } => {
            if tx.execute("DELETE FROM claims WHERE token=?1 AND NOT EXISTS
                (SELECT 1 FROM receipts WHERE token=?1 AND result IN ('pending','unknown','observing','reverting'))", [&claim])? != 1 {
                let settled = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM receipts WHERE token=?1)
                     AND NOT EXISTS(SELECT 1 FROM receipts WHERE token=?1
                         AND result IN ('pending','unknown','observing','reverting'))",
                    [&claim],
                    |row| row.get::<_, bool>(0),
                )?;
                if !settled {
                    return Err("claim missing or has an unresolved write".into());
                }
            }
            Ok(json!({"released":true}))
        }
        Action::Renew { claim, seconds } => {
            let expires = now + i64::from(seconds);
            if tx.execute(
                "UPDATE claims SET expires=?3 WHERE token=?1 AND expires>?2",
                params![claim, now, expires],
            )? != 1
            {
                return Err("claim missing or expired".into());
            }
            Ok(json!({"claim":claim,"expires":expires}))
        }
        Action::Prepare {
            claim,
            action,
            expected,
            observed,
            intent,
            before,
            after,
            work,
            run,
            approval,
            deadline,
        } => {
            required(&expected, 500)?;
            required(&intent, 1000)?;
            if matches!(
                action,
                Effect::Review | Effect::Task | Effect::Merge | Effect::CiRetry
            ) && observed.as_deref() != Some(&expected)
            {
                return Err("provider head differs from the reviewed head or was not read".into());
            }
            for field in [&before, &after, &approval].into_iter().flatten() {
                required(field, 1000)?;
            }
            let rollout = action == Effect::Rollout;
            let valid_deadline = deadline.is_some_and(|d| d > now);
            if rollout
                && (before.is_none() || after.is_none() || approval.is_none() || !valid_deadline)
            {
                return Err("a rollout action needs prior and target values, approval, and an observation deadline".into());
            }
            let resource = tx
                .query_row(
                    "SELECT resource FROM claims WHERE token=?1 AND expires>?2",
                    params![claim, now],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .ok_or("claim missing or expired")?;
            if resource.starts_with("factory:builder:") || resource.starts_with("worktree:") {
                return Err(
                    "provider writes need a separate claim on the provider resource".into(),
                );
            }
            if action == Effect::Task && !resource.starts_with("pr:bitbucket/") {
                return Err("a native task action needs a Bitbucket PR claim".into());
            }
            if action == Effect::CiRetry {
                pr_resource(&resource)?;
                if !is_git_hash(&expected) {
                    return Err("a CI retry needs the observed PR source commit hash".into());
                }
                let check = before
                    .as_deref()
                    .ok_or("a CI retry needs --before with the required check key")?;
                let attempted: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM receipts WHERE resource=?1 AND action='ci-retry'
                     AND prior=?2 AND result<>'absent'
                     AND (substr(lower(expected),1,length(?3))=lower(?3)
                       OR substr(lower(?3),1,length(expected))=lower(expected)))",
                    params![resource, check, expected],
                    |row| row.get(0),
                )?;
                if attempted {
                    return Err(
                        "this required check already has a retry receipt for the observed head"
                            .into(),
                    );
                }
            }
            if rollout && !resource.starts_with("switcheroo:alta-service/stg-east/") {
                return Err("operational write outside the scheduled ALTA staging scope".into());
            }
            if action == Effect::Dispatch && resource.starts_with("chat:") {
                if let Some(day) = after
                    .as_deref()
                    .and_then(|target| target.strip_prefix("digest:"))
                {
                    let pending: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM digests WHERE day=?1 AND delivered IS NULL)",
                        [day],
                        |row| row.get(0),
                    )?;
                    if !pending {
                        return Err(
                            "prepare a pending digest for this day before sending it".into()
                        );
                    }
                }
            }
            let handoff = if let Some(key) = &work {
                required(key, 240)?;
                if key.starts_with("digest:") {
                    return Err("digest targets are reserved for informational sends".into());
                }
                let assignment_error =
                    "dispatch work must be open and assigned to the claimed chat";
                if action != Effect::Dispatch || !resource.starts_with("chat:") {
                    return Err(assignment_error.into());
                }
                let (repo, criterion, evidence, repair, project): (String, String, String, bool, Option<String>) = tx
                    .query_row(
                        "SELECT repo,criterion,evidence,repair_detected_at IS NOT NULL,project FROM work WHERE key=?1 AND owner=?2
                         AND state IN ('ready','active','waiting','blocked')",
                        params![key, resource],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?,row.get(4)?)),
                    )
                    .optional()?
                    .ok_or(assignment_error)?;
                let recovery = project.map(|p| format!("For recovery, read the current project brief with workctl --json factory --workspace {:?} brief {p}.\n", workspace)).unwrap_or_default();
                Some(format!(
                    "Use my $drive-to-completion skill to continue the existing task.\n\n\
                     {recovery}Factory criterion: {key}\nRepository: {repo}\nOutcome to verify: {criterion}\n\
                     Action for this turn: {intent}\nRecorded evidence: {evidence}\n\n\
                     An unfinished acceptance criterion of this chat’s own task is in scope. Respect my latest explicit pause, cancellation, or advice-only or planning-only limit. Recheck the evidence and take the action in the existing worktree. \
                     Keep going through live verification while any authorized step remains. Handle requested signed-in reads directly under the factory guide. Before stopping, record evidence for each unfinished outcome and hand off each real wait with its owner, trigger and next check. Reuse existing monitors.\n\n\
                     If the recorded gate still holds, take the next step that removes it in this turn: retry it, use an authorized alternative that answers the same criterion, narrow or split the scope, or cancel work that no longer matters. \
                     Reassign to me (owner alexander) only the single decision or grant that nothing else can supply, worded as one action with its link. Re-recording the same wait is not progress.\n\n\
                     For a full local integration environment or local timing benchmark, use the project's existing authorized hosted workflow and keep the original acceptance criteria. \
                     If the check specifically requires this Mac, leave it due and continue independent work unless I explicitly requested the local run.{}",
                    if repair {
                        "\n\nKeep this repair due until you take a substantive action and record its evidence with put --first-action, or record the current external dependency with put --dependency. Record clear only from fresh provider proof."
                    } else {
                        ""
                    }
                ))
            } else {
                None
            };
            if let Some(run) = run {
                progress::require_open_run(tx, run)?;
            }
            tx.execute("INSERT INTO receipts(resource,token,action,expected,intent,prior,target,approval,deadline,prepared,result,factory_run,work_cursor)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'pending',?11,(SELECT coalesce(max(id),0) FROM work_changes))",
                params![resource,claim,name(action),expected,intent,before,work.or(after),approval,deadline,now,run])?;
            let receipt = tx.last_insert_rowid();
            let mut prepared = json!({"receipt":receipt,"resource":resource});
            if let Some(message) = handoff {
                prepared["message"] = json!(message);
            }
            Ok(prepared)
        }
        Action::Pending { resource } => receipts(tx, resource.as_deref(), None, false, 200),
        Action::Receipts {
            resource,
            action,
            limit,
        } => {
            required(&resource, 300)?;
            receipts(tx, Some(&resource), action, true, limit.clamp(1, 200))
        }
        Action::Resolve {
            receipt,
            result,
            evidence,
            destination_turn,
        } => {
            required(&evidence, 1000)?;
            let result = name(result);
            let (resource, action, previous, expected, prior, target) = tx.query_row(
                "SELECT resource,action,result,expected,prior,target FROM receipts WHERE id=?1",
                [receipt],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                },
            )?;
            let chat_dispatch = action == "dispatch" && resource.starts_with("chat:");
            let digest_day = if chat_dispatch {
                target
                    .as_deref()
                    .and_then(|key| key.strip_prefix("digest:"))
            } else {
                None
            };
            if let Some(day) = digest_day {
                let valid: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM digests WHERE day=?1)
                        AND NOT EXISTS(SELECT 1 FROM work WHERE key=?2)",
                    params![day, target],
                    |row| row.get(0),
                )?;
                if !valid {
                    return Err("receipt does not name a prepared daily digest".into());
                }
            }
            if let Some(turn) = &destination_turn {
                required(turn, 500)?;
                if !chat_dispatch
                    || result != "applied"
                    || turn == &expected && digest_day.is_none()
                    || previous == "applied" && prior.as_ref() != Some(turn)
                {
                    return Err("destination turn must confirm the applied chat dispatch".into());
                }
            } else if chat_dispatch
                && target.is_some()
                && previous != "applied"
                && result == "applied"
            {
                return Err("record the destination turn for this work dispatch".into());
            }
            let result = if action == "rollout" && result == "applied" {
                "observing"
            } else {
                &result
            };
            if previous != result {
                let valid = match previous.as_str() {
                    "pending" | "unknown" => matches!(
                        result,
                        "applied" | "absent" | "unknown" | "observing" | "superseded"
                    ),
                    "observing" => matches!(result, "observed" | "reverting" | "superseded"),
                    "reverting" => matches!(result, "reverted" | "superseded"),
                    _ => false,
                };
                if !valid
                    || action != "rollout"
                        && matches!(
                            result,
                            "observing" | "observed" | "reverting" | "reverted" | "superseded"
                        )
                {
                    return Err("receipt cannot transition to the requested outcome".into());
                }
                tx.execute(
                    "UPDATE receipts SET result=?2,resolved=?3,evidence=?4,prior=coalesce(?5,prior) WHERE id=?1",
                    params![receipt, result, now, evidence, destination_turn],
                )?;
                if let Some(day) = digest_day.filter(|_| result == "applied") {
                    tx.execute(
                        "UPDATE digests SET delivered=?2,evidence=?3 WHERE day=?1 AND delivered IS NULL",
                        params![day, now, evidence],
                    )?;
                }
                if !matches!(result, "unknown" | "observing" | "reverting") {
                    tx.execute(
                        "DELETE FROM claims WHERE token=(SELECT token FROM receipts WHERE id=?1)",
                        [receipt],
                    )?;
                }
            }
            Ok(json!({"receipt":receipt,"result":result,"changed":previous != result}))
        }
        Action::Guide { .. }
        | Action::Watchdog { .. }
        | Action::Access { .. }
        | Action::ReconcileAsks { .. }
        | Action::RetireCandidates => {
            unreachable!("handled outside the transaction")
        }
    }
}

fn put(tx: &Transaction<'_>, mut work: Work, admit: bool, now: i64) -> Result<Value> {
    // An existing key keeps its stored fields except the flags given; admit and new keys need every flag.
    let stored = if admit {
        None
    } else {
        tx.query_row(
            "SELECT repo,source,state,owner,criterion,next_action,capability,due,evidence,repair_dependency
             FROM work WHERE key=?1",
            [&work.key],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            },
        )
        .optional()?
    };
    fn stored_enum<T: ValueEnum>(value: &str) -> Result<T> {
        T::from_str(value, false).map_err(|_| format!("stored record has unknown {value}").into())
    }
    let missing: Vec<&str> = [
        ("--repo", work.repo.is_none()),
        ("--source", work.source.is_none()),
        ("--criterion", work.criterion.is_none()),
        ("--owner", work.owner.is_none()),
        ("--next-action", work.next_action.is_none()),
        ("--capability", work.capability.is_none()),
        ("--due", work.due.is_none()),
        ("--state", work.state.is_none()),
        ("--evidence", work.evidence.is_none()),
    ]
    .into_iter()
    .filter_map(|(flag, absent)| absent.then_some(flag))
    .collect();
    if stored.is_none() && !missing.is_empty() {
        return Err(format!(
            "the following required arguments were not provided: {}",
            missing.join(" ")
        )
        .into());
    }
    let (repo, source_kind, criterion, owner, next_action, capability, due, requested, evidence);
    let mut stored_dependency = None;
    if let Some(row) = stored {
        repo = work.repo.take().unwrap_or(row.0);
        source_kind = match work.source {
            Some(source) => source,
            None => stored_enum(&row.1)?,
        };
        requested = match work.state {
            Some(state) => state,
            None => stored_enum(&row.2)?,
        };
        owner = work.owner.take().unwrap_or(row.3);
        criterion = work.criterion.take().unwrap_or(row.4);
        next_action = work.next_action.take().unwrap_or(row.5);
        capability = work.capability.take().unwrap_or(row.6);
        due = work.due.unwrap_or(row.7);
        evidence = work.evidence.take().unwrap_or(row.8);
        stored_dependency = row.9;
    } else {
        repo = work.repo.take().unwrap_or_default();
        source_kind = work.source.unwrap_or(Source::Explicit);
        requested = work.state.unwrap_or(State::Candidate);
        owner = work.owner.take().unwrap_or_default();
        criterion = work.criterion.take().unwrap_or_default();
        next_action = work.next_action.take().unwrap_or_default();
        capability = work.capability.take().unwrap_or_default();
        due = work.due.unwrap_or_default();
        evidence = work.evidence.take().unwrap_or_default();
    }
    let owner = canonical_owner(owner);
    let owner = match owner.strip_prefix("project:") {
        Some(project) => projects::owner(tx, project)?,
        None => owner,
    };
    for field in [&work.key, &repo, &owner, &capability] {
        required(field, 240)?;
    }
    for field in [&criterion, &next_action, &evidence] {
        required(field, 1200)?;
    }
    for field in [
        &work.baseline,
        &work.signal,
        &work.decision,
        &work.impact,
        &work.corroboration,
        &work.first_action,
        &work.dependency,
        &work.replacement,
    ]
    .into_iter()
    .flatten()
    {
        required(field, 1200)?;
    }
    if work.replacement.is_some() && requested != State::Canceled {
        return Err("a replacement belongs on canceled work".into());
    }
    if due < 0 {
        return Err("due must be Unix seconds".into());
    }
    let source = name(source_kind);
    let existing = tx
        .query_row(
            "SELECT repo,source,state,admitted,repair_detected_at IS NOT NULL FROM work WHERE key=?1",
            [&work.key],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            },
        )
        .optional()?;
    let repair = existing.as_ref().is_some_and(|row| row.4);
    if existing.is_none() && (work.key.len() > 200 || work.key.contains(char::is_whitespace)) {
        return Err("a new key must be at most 200 characters with no whitespace".into());
    }
    // zsh expands `$pr:approval` with the `:a` path modifier, leaking the working directory into the key.
    if existing.is_none() && (work.key.starts_with('/') || work.key.contains("/Users/")) {
        return Err("a new key must not contain a local path; in zsh write ${var}:suffix".into());
    }
    // One free-form ask per pull request: a new `ask:` key for a PR that already has one splits the user's queue.
    if existing.is_none()
        && work.key.starts_with("ask:")
        && owner == USER_OWNER
        && matches!(
            requested,
            State::Ready | State::Active | State::Waiting | State::Blocked
        )
    {
        let named = sweep::named_prs(&work.key, &repo, &next_action);
        if !named.is_empty() {
            let mut open = tx.prepare(
                "SELECT key,repo,next_action FROM work WHERE owner=?1 AND key LIKE 'ask:%'
                 AND state IN ('ready','active','waiting','blocked') ORDER BY key",
            )?;
            let rows = open.query_map([USER_OWNER], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (key, stored_repo, stored_action) = row?;
                if let Some(pr) = sweep::named_prs(&key, &stored_repo, &stored_action)
                    .intersection(&named)
                    .next()
                {
                    return Err(format!(
                        "{pr} already has the open ask {key}; update that key instead of adding another"
                    )
                    .into());
                }
            }
        }
    }
    // A wait keeps its stored dependency until the work leaves waiting or blocked.
    let kept_dependency = work.dependency.clone().or_else(|| {
        stored_dependency.filter(|_| matches!(requested, State::Waiting | State::Blocked))
    });
    let lane_wait = matches!(requested, State::Waiting | State::Blocked)
        && owner != USER_OWNER
        && !owner.starts_with("chat:");
    if (work.first_action.is_some() || (work.dependency.is_some() && !lane_wait)) && !repair {
        return Err("repair progress requires an observed PR repair".into());
    }
    if work.dependency.is_some() && !matches!(requested, State::Waiting | State::Blocked) {
        return Err("a dependency requires waiting or blocked repair state".into());
    }
    // A malformed legacy record can still be retired.
    if capability == "pr-task" && (requested != State::Canceled || existing.is_none()) {
        validate_task_key(&work.key, &repo)?;
    }
    if lane_wait && !repair {
        let linked = kept_dependency.as_deref().is_some_and(|text| {
            text.split_whitespace()
                .any(|word| word.starts_with("https://") || word.starts_with("http://"))
        });
        if !linked {
            return Err("a wait on another person needs --dependency with a link showing they were asked or committed (PR comment, Jira comment, or Slack message); otherwise do it yourself, make it one ask to alexander, or cancel".into());
        }
    }
    if let Some((stored_repo, original_source, original_state, _, repair)) = &existing {
        if stored_repo != &repo || original_source != &source {
            return Err("criterion key already belongs to another repository or source".into());
        }
        if *repair && matches!(requested, State::Verified | State::Canceled) {
            return Err("PR repairs must be settled with observe-ci or observe-conflict".into());
        }
        if !admit
            && matches!(original_state.as_str(), "verified" | "canceled")
            && name(requested) != *original_state
        {
            return Err("completed work needs a new criterion key for new work".into());
        }
    }
    let mut admitted = existing.as_ref().is_some_and(|row| row.3);
    let mut state = name(requested);
    let mut decision = "recorded";
    if admit {
        if source_kind == Source::Explicit || requested != State::Candidate {
            return Err("admit requires an external candidate".into());
        }
        // A bare name such as `alta` never matches a policy row, so it would read as observe-only.
        if !repo.split_once('/').is_some_and(|(workspace, name)| {
            !workspace.is_empty() && !name.is_empty() && !name.contains('/')
        }) {
            return Err("admit needs the provider repository as WORKSPACE/REPO".into());
        }
        if let Some((_, _, state, admitted, _)) = &existing {
            if state != "candidate" {
                return Ok(
                    json!({"key":work.key,"state":state,"admitted":admitted,"decision":"existing"}),
                );
            }
        }
        let policy = tx
            .query_row(
                "SELECT sources FROM policy WHERE repo=?1 AND mode='enabled'",
                [&repo],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        let allowed = policy
            .map(|s| serde_json::from_str::<Vec<String>>(&s))
            .transpose()?
            .is_some_and(|sources| sources.contains(&source));
        let measurable =
            work.baseline.is_some() && work.signal.is_some() && work.decision.is_some();
        let worth_doing = work.impact.is_some() && work.corroboration.is_some();
        let occupied: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM work WHERE repo=?1 AND admitted=1
             AND state IN ('ready','active'))",
            [&repo],
            |r| r.get(0),
        )?;
        decision = if !allowed {
            "observe"
        } else if !measurable {
            "needs-measurement"
        } else if !worth_doing {
            "needs-corroboration"
        } else if occupied {
            "at-capacity"
        } else {
            "admitted"
        };
        if decision == "admitted" {
            admitted = true;
            state = "ready".into();
        }
    } else if source_kind != Source::Explicit && !admitted && requested != State::Candidate {
        let retiring_candidate = requested == State::Canceled
            && existing.as_ref().is_some_and(|(_, _, state, _, _)| {
                matches!(state.as_str(), "candidate" | "canceled")
            });
        if !retiring_candidate {
            return Err(
                "external work must be admitted under policy before it can be advanced".into(),
            );
        }
    }
    let consequence = work
        .on_yes
        .as_deref()
        .zip(work.on_no.as_deref())
        .map(|(yes, no)| {
            format!(
                "yes → {}; no → {}; defer → re-asked tomorrow",
                yes.trim(),
                no.trim()
            )
        });
    tx.execute("INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,updated,baseline,signal,decision,impact,corroboration,
        repair_started_at,repair_start_evidence,repair_dependency,replacement,consequence)
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)
        ON CONFLICT(key) DO UPDATE SET criterion=excluded.criterion,owner=excluded.owner,
        next_action=excluded.next_action,capability=excluded.capability,due=excluded.due,state=excluded.state,
        evidence=excluded.evidence,admitted=excluded.admitted,updated=excluded.updated,
        baseline=coalesce(excluded.baseline,work.baseline),
        signal=CASE WHEN work.repair_detected_at IS NOT NULL THEN work.signal ELSE coalesce(excluded.signal,work.signal) END,
        decision=coalesce(excluded.decision,work.decision),impact=coalesce(excluded.impact,work.impact),
        corroboration=coalesce(excluded.corroboration,work.corroboration),
        repair_started_at=coalesce(work.repair_started_at,excluded.repair_started_at),
        repair_start_evidence=coalesce(work.repair_start_evidence,excluded.repair_start_evidence),
        repair_dependency=excluded.repair_dependency,replacement=coalesce(excluded.replacement,work.replacement),
        consequence=coalesce(excluded.consequence,work.consequence)",
        params![work.key,repo,source,criterion,owner,next_action,
            capability,due,state,evidence,admitted,now,work.baseline,work.signal,work.decision,work.impact,work.corroboration,
            work.first_action.as_ref().map(|_| now),work.first_action,kept_dependency,work.replacement,consequence])?;
    Ok(json!({"key":work.key,"state":state,"admitted":admitted,"decision":decision}))
}

/// Closes through `put`, so verified and canceled keep every check a direct write has.
fn close(
    tx: &Transaction<'_>,
    key: String,
    outcome: Outcome,
    evidence: String,
    replacement: Option<String>,
    now: i64,
) -> Result<Value> {
    let state = tx
        .query_row("SELECT state FROM work WHERE key=?1", [&key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?;
    if !matches!(
        state.as_deref(),
        Some("candidate" | "ready" | "active" | "waiting" | "blocked")
    ) {
        return Ok(json!({"key":key,"state":state,"closed":false}));
    }
    let closed = Work {
        key: key.clone(),
        state: Some(match outcome {
            Outcome::Verified => State::Verified,
            Outcome::Canceled => State::Canceled,
        }),
        evidence: Some(evidence),
        replacement,
        ..Work::default()
    };
    let result = put(tx, closed, false, now)?;
    Ok(json!({"key":key,"state":result["state"],"closed":true}))
}

fn pr_resource(resource: &str) -> Result<(String, &'static str)> {
    let parts: Vec<_> = resource.split('/').collect();
    let [provider, owner, repository, id] = parts.as_slice() else {
        return Err("use pr:bitbucket/WORKSPACE/REPO/ID or pr:github/OWNER/REPO/ID".into());
    };
    let lane = match *provider {
        "pr:bitbucket" => "merge-bitbucket",
        "pr:github" => "merge-github",
        _ => return Err("a supported PR provider is required".into()),
    };
    let valid_slug = |slug: &str| {
        !slug.is_empty()
            && slug
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    };
    if !valid_slug(owner)
        || !valid_slug(repository)
        || id.starts_with('0')
        || !id.bytes().all(|byte| byte.is_ascii_digit())
        || !id.parse::<u64>().is_ok_and(|n| n > 0)
    {
        return Err("a repository and canonical positive PR number are required".into());
    }
    required(resource, 230)?;
    Ok((format!("{owner}/{repository}"), lane))
}

fn validate_task_key(key: &str, repository: &str) -> Result<()> {
    const INVALID: &str =
        "use pr:bitbucket/WORKSPACE/REPO/PR_ID:task:TASK_ID for the matching repository";
    let (resource, task) = key.split_once(":task:").ok_or(INVALID)?;
    let (repo, lane) = pr_resource(resource)?;
    let task_id = task.split(':').next().unwrap_or_default();
    if lane != "merge-bitbucket"
        || repo != repository
        || !task_id
            .parse::<u64>()
            .is_ok_and(|id| id > 0 && id.to_string() == task_id)
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn is_git_hash(sha: &str) -> bool {
    (12..=64).contains(&sha.len()) && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn observe_conflict(
    tx: &Transaction<'_>,
    observation: ConflictObservation,
    now: i64,
) -> Result<Value> {
    let revisions = [&observation.source_sha, &observation.target_sha];
    if !revisions.iter().all(|sha| is_git_hash(sha)) {
        return Err("source and target revisions must be Git commit hashes".into());
    }
    let signal = format!(
        "{}/{}",
        revisions[0].to_ascii_lowercase(),
        revisions[1].to_ascii_lowercase()
    );
    let state = match observation.status {
        ConflictState::Conflicting => State::Ready,
        ConflictState::Clear => State::Verified,
        ConflictState::Closed => State::Canceled,
    };
    record_repair(
        tx,
        &observation.resource,
        RepairKind::Conflict,
        state,
        &signal,
        &observation.evidence,
        now,
    )
}

fn observe_ci(tx: &Transaction<'_>, observation: CiObservation, now: i64) -> Result<Value> {
    if !is_git_hash(&observation.source_sha) {
        return Err("source revision must be a Git commit hash".into());
    }
    let state = match observation.status {
        CiState::Failed => State::Ready,
        CiState::Clear => State::Verified,
        CiState::Closed => State::Canceled,
    };
    let head = observation.source_sha.to_ascii_lowercase();
    if state != State::Ready {
        let current: Option<String> = tx
            .query_row(
                "SELECT signal FROM work WHERE key=?1 AND state IN ('ready','active','waiting','blocked')",
                [format!("{}:ci", observation.resource)],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let expected = observation.previous_head.as_deref().unwrap_or(&head);
        if current.is_some_and(|head| !head.eq_ignore_ascii_case(expected)) {
            return Err(
                "CI repair has a different recorded head; reread the repair and provider".into(),
            );
        }
    }
    record_repair(
        tx,
        &observation.resource,
        RepairKind::Ci,
        state,
        &head,
        &observation.evidence,
        now,
    )
}

enum RepairKind {
    Conflict,
    Ci,
}

fn record_repair(
    tx: &Transaction<'_>,
    resource: &str,
    kind: RepairKind,
    state: State,
    signal: &str,
    evidence: &str,
    now: i64,
) -> Result<Value> {
    let (repo, lane) = pr_resource(resource)?;
    required(evidence, 1000)?;
    let (suffix, criterion, next_action, capability, label) = match kind {
        RepairKind::Conflict => (
            "conflict", "Provider confirms the PR branch conflict is clear",
            "Claim the PR, recheck both refs, merge the destination into the source, and verify provider mergeability",
            "Git branch repair and provider readback", "Source/target",
        ),
        RepairKind::Ci => (
            "ci", "Required CI passes on the current PR source head",
            "Identify the failed required check on the live head and take the first authorized repair action",
            "Required CI repair and provider readback", "Source",
        ),
    };
    let key = format!("{resource}:{suffix}");
    let previous = tx
        .query_row(
            "SELECT state,signal,due,repair_detected_at IS NOT NULL AND repair_verified_at IS NULL FROM work WHERE key=?1",
            [&key],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            },
        )
        .optional()?;
    let evidence = format!("{label} {signal}. {evidence}");
    if state == State::Ready {
        if let Some((prior_state, Some(prior), due, _)) = &previous {
            if prior == signal && !matches!(prior_state.as_str(), "verified" | "canceled") {
                tx.execute(
                    "UPDATE work SET repair_detected_at=?2 WHERE key=?1 AND repair_detected_at IS NULL",
                    params![key, now],
                )?;
                return Ok(json!({"key":key,"state":prior_state,"due":due}));
            }
        }
        tx.execute(
            "INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,updated,signal,repair_detected_at)
             VALUES (?1,?2,'explicit',?3,?4,?5,?6,?7,'ready',?8,0,?7,?9,?7)
             ON CONFLICT(key) DO UPDATE SET
                owner=CASE WHEN work.state IN ('verified','canceled') THEN excluded.owner ELSE work.owner END,
                next_action=excluded.next_action,capability=excluded.capability,
                due=excluded.due,state=excluded.state,evidence=excluded.evidence,updated=excluded.updated,
                signal=excluded.signal,repair_dependency=NULL,repair_verified_at=NULL,
                repair_detected_at=CASE WHEN work.state IN ('verified','canceled') THEN excluded.repair_detected_at
                    ELSE coalesce(work.repair_detected_at,excluded.repair_detected_at) END,
                repair_started_at=CASE WHEN work.state IN ('verified','canceled') THEN NULL ELSE work.repair_started_at END,
                repair_start_evidence=CASE WHEN work.state IN ('verified','canceled') THEN NULL ELSE work.repair_start_evidence END",
            params![key, repo, criterion, lane, next_action, capability, now, evidence, signal],
        )?;
        return Ok(json!({"key":key,"state":"ready","due":now}));
    }
    let Some((prior_state, _, _, missing_verification)) = previous else {
        return Ok(json!({"key":key,"state":null,"due":null}));
    };
    let restore_verification =
        prior_state == "verified" && state == State::Verified && missing_verification;
    if !restore_verification && matches!(prior_state.as_str(), "verified" | "canceled") {
        return Ok(json!({"key":key,"state":prior_state,"due":null}));
    }
    tx.execute(
        "UPDATE work SET state=?2,evidence=?3,signal=?4,updated=?5,repair_dependency=NULL,
         repair_verified_at=?6 WHERE key=?1",
        params![
            key,
            name(state),
            evidence,
            signal,
            now,
            (state == State::Verified).then_some(now)
        ],
    )?;
    Ok(json!({"key":key,"state":name(state),"due":null}))
}

fn settle_merge(tx: &Transaction<'_>, proof: MergeProof, now: i64) -> Result<Value> {
    let resource = proof
        .merge_check
        .strip_suffix(":merge")
        .ok_or("merge settlement requires the PR's terminal merge criterion")?;
    let (expected_repo, _) = pr_resource(resource)?;
    if let Some(acceptance) = &proof.acceptance {
        let criterion = acceptance
            .strip_prefix(resource)
            .and_then(|value| value.strip_prefix(':'));
        if !criterion.is_some_and(|value| !matches!(value, "" | "merge" | "conflict")) {
            return Err("merge and acceptance criteria must belong to the same pull request and serve separate outcomes".into());
        }
    }
    for revision in [&proof.source_sha, &proof.merge_sha] {
        if !matches!(revision.len(), 12..=64)
            || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("source and merge revisions must be Git commit hashes".into());
        }
    }
    required(&proof.evidence, 1000)?;
    let prefix = format!(
        "Merged {} from source {}.",
        proof.merge_sha.to_ascii_lowercase(),
        proof.source_sha.to_ascii_lowercase()
    );
    let (repo, merge_state, previous): (String, String, String) = tx
        .query_row(
            "SELECT repo,state,evidence FROM work WHERE key=?1",
            [&proof.merge_check],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or("record the terminal merge check before settling it")?;
    if repo != expected_repo {
        return Err("merge criterion repository does not match its PR key".into());
    }
    if merge_state == "canceled" || merge_state == "verified" && !previous.starts_with(&prefix) {
        return Err("merge check is canceled or already verified with different evidence".into());
    }
    if let Some(acceptance) = &proof.acceptance {
        let prior: String = tx
            .query_row(
                "SELECT evidence FROM work WHERE key=?1 AND repo=?2 AND state<>'canceled'",
                params![acceptance, repo],
                |row| row.get(0),
            )
            .optional()?
            .ok_or("record the acceptance check for this PR before settling the merge")?;
        if !prior.starts_with(&prefix) {
            let evidence = format!("{prefix} {prior}");
            required(&evidence, 1200)?;
            tx.execute(
                "UPDATE work SET evidence=?2,updated=?3,
                 due=CASE WHEN state='waiting' THEN min(due,?3) ELSE due END WHERE key=?1",
                params![acceptance, evidence, now],
            )?;
        }
    }
    if merge_state != "verified" {
        let evidence = format!("{prefix} {}", proof.evidence);
        tx.execute(
            "UPDATE work SET state='verified',evidence=?2,updated=?3 WHERE key=?1",
            params![proof.merge_check, evidence, now],
        )?;
    }
    Ok(json!({
        "merge_check": proof.merge_check,
        "acceptance": proof.acceptance,
        "merge_sha": proof.merge_sha,
        "state": "verified"
    }))
}

fn claim(
    tx: &Transaction<'_>,
    resource: String,
    worker: String,
    seconds: u32,
    now: i64,
) -> Result<Value> {
    required(&resource, 300)?;
    required(&worker, 200)?;
    let pending = tx.query_row("SELECT id FROM receipts WHERE resource=?1 AND result IN ('pending','unknown','observing','reverting')",
        [&resource], |r| r.get::<_, i64>(0)).optional()?;
    if let Some(id) = pending {
        return Err(format!("reconcile receipt {id} before claiming {resource}").into());
    }
    let expires = now + i64::from(seconds);
    let token = tx.query_row("SELECT lower(hex(randomblob(24)))", [], |r| {
        r.get::<_, String>(0)
    })?;
    if tx.execute("INSERT INTO claims VALUES(?1,?2,?3,?4) ON CONFLICT(resource) DO UPDATE
        SET worker=excluded.worker,token=excluded.token,expires=excluded.expires WHERE claims.expires<=?5",
        params![resource,worker,token,expires,now])? != 1 {
        return Err("resource already claimed".into());
    }
    Ok(json!({"resource":resource,"claim":token,"expires":expires}))
}

fn receipts(
    tx: &Transaction<'_>,
    resource: Option<&str>,
    action: Option<Effect>,
    include_resolved: bool,
    limit: u32,
) -> Result<Value> {
    let mut query = tx.prepare("SELECT id,resource,action,expected,intent,prior,target,approval,deadline,prepared,result,evidence,first_action_at,first_action,factory_run
        FROM receipts WHERE (?1 IS NULL OR resource=?1) AND (?2 IS NULL OR action=?2)
        AND (?3 OR result IN ('pending','unknown','observing','reverting'))
        ORDER BY CASE WHEN ?3 THEN -id ELSE id END LIMIT ?4")?;
    let receipts = query
        .query_map(
            params![resource, action.map(name), include_resolved, limit],
            |r| {
                Ok(
                    json!({"id":r.get::<_,i64>(0)?,"resource":r.get::<_,String>(1)?,
            "action":r.get::<_,String>(2)?,"expected":r.get::<_,String>(3)?,
            "intent":r.get::<_,String>(4)?,"prior":r.get::<_,Option<String>>(5)?,
            "target":r.get::<_,Option<String>>(6)?,"approval":r.get::<_,Option<String>>(7)?,
            "deadline":r.get::<_,Option<i64>>(8)?,"prepared":r.get::<_,i64>(9)?,
            "result":r.get::<_,String>(10)?,"evidence":r.get::<_,Option<String>>(11)?,
            "first_action_at":r.get::<_,Option<i64>>(12)?,"first_action":r.get::<_,Option<String>>(13)?,"factory_run":r.get::<_,Option<i64>>(14)?}),
                )
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"receipts":receipts}))
}

// Open scheduled runs identify the writer until finish replaces detail with the scan result.
// Never take a known writer's lane on elapsed time alone. Pending receipts outlive recovery.
const SCHEDULED_OWNER: &str = "host=codex thread=";

fn sweep_orphans(tx: &Transaction<'_>, now: i64, workspace: &Path) -> Result<()> {
    let mut query = tx.prepare("SELECT id,lane,started,detail FROM runs WHERE ended IS NULL")?;
    let open = query
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, lane, started, detail) in open {
        let reason = if let Some(thread) = detail
            .as_deref()
            .and_then(|s| s.strip_prefix(SCHEDULED_OWNER))
        {
            if !schedule::thread_matches(thread, &lane, workspace, true) {
                continue;
            }
            format!("abandoned: scheduler finished without a receipt host=codex thread={thread}")
        } else {
            let Some((_, default)) = LANES.iter().find(|(known, _)| name(*known) == lane) else {
                continue;
            };
            if now - started < 2 * watchdog::cadence(tx, &lane, *default)? {
                continue;
            }
            "abandoned: open longer than twice the lane cadence".to_string()
        };
        tx.execute("UPDATE runs SET ended=started,outcome='failed',detail=?2 WHERE id=?1 AND ended IS NULL",params![id,reason])?;
    }
    Ok(())
}

const ALERT_KEYS: usize = 10;

/// An alert that names its affected items, capped, with the full count.
fn alert(message: &str, items: &[String], total: i64) -> String {
    let shown = items.len().min(ALERT_KEYS);
    let more = total - shown as i64;
    let tail = if more > 0 {
        format!(" (+{more} more, {total} total)")
    } else {
        String::new()
    };
    format!("{message}: {}{tail}", items[..shown].join(", "))
}

/// A partial run is lane health only when the lane owns no runnable work and the rest waits on people.
fn blocked_on_people(tx: &Transaction<'_>, lane: &str) -> Result<bool> {
    Ok(tx.query_row(
        &format!(
            "SELECT NOT EXISTS (SELECT 1 FROM work WHERE owner=?1 AND state IN ('ready','active'))
                AND (EXISTS (SELECT 1 FROM work WHERE {}) OR EXISTS (SELECT 1 FROM work
                     WHERE owner=?1 AND state IN ('waiting','blocked') AND repair_dependency IS NOT NULL))",
            progress::OPEN_ASK
        ),
        [lane],
        |row| row.get(0),
    )?)
}

fn status(tx: &Transaction<'_>, now: i64, workspace: &Path) -> Result<Value> {
    sweep_orphans(tx, now, workspace)?;
    let expired = progress::expire_gates(tx, now, None)?;
    let installed = tx.query_row("SELECT at FROM installed", [], |r| r.get::<_, i64>(0))?;
    let schedules = schedule::schedules(workspace, now);
    let mut lanes = Vec::with_capacity(LANES.len());
    let mut alerts = Vec::new();
    for (lane, default_cadence) in LANES {
        let optional = matches!(lane, Lane::Intake | Lane::Robustness | Lane::Inbox);
        // GitHub merges run only when a granted repository has a PR, so silence is not a miss.
        let on_demand = matches!(lane, Lane::MergeGithub);
        let lane = name(lane);
        let cadence = watchdog::cadence(tx, &lane, default_cadence)?;
        let (started, ended, latest, detail, scanned, eligible, advanced) = tx
            .query_row(
                "SELECT started,ended,outcome,detail,scanned,eligible,advanced FROM runs WHERE lane=?1
             ORDER BY ended IS NOT NULL DESC,id DESC LIMIT 1",
                [&lane],
                |r| {
                    Ok((
                        r.get::<_, Option<i64>>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<u32>>(4)?,
                        r.get::<_, Option<u32>>(5)?,
                        r.get::<_, Option<u32>>(6)?,
                    ))
                },
            )
            .optional()?
            .unwrap_or_default();
        let (first_started, last_complete, last_finished): (Option<i64>, Option<i64>, Option<i64>) =
            tx.query_row(
                "SELECT min(started), max(CASE WHEN outcome='complete' THEN ended END), max(ended)
             FROM runs WHERE lane=?1",
                [&lane],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        let schedule = schedules.as_ref().ok().and_then(|jobs| jobs.get(&lane));
        if matches!(schedule, Some(schedule::Schedule::Paused)) {
            continue;
        }
        let first_expected = if optional && schedule.is_none() {
            let Some(first_started) = first_started else {
                continue;
            };
            first_started
        } else {
            installed
        };
        let stalled = progress::stalled(tx, &lane, now)?;
        let missed = match schedule {
            Some(schedule::Schedule::Unknown) => false,
            Some(schedule::Schedule::ExpectSince(since)) => {
                *since > 0 && started.unwrap_or(0) < *since
            }
            _ => now - last_finished.unwrap_or(first_expected) >= 2 * cadence,
        };
        let state = if matches!(schedule, Some(schedule::Schedule::Unknown)) {
            "unknown-schedule"
        } else if stalled {
            "stalled"
        } else if !on_demand && missed {
            "overdue"
        } else if advanced.is_some_and(|count| count > 0) {
            "advancing"
        } else if advanced == Some(0) && eligible.is_some_and(|count| count > 0) {
            "no-progress"
        } else {
            match latest.as_deref() {
                Some("complete") => "healthy",
                Some("partial") if blocked_on_people(tx, &lane)? => "healthy",
                Some(_) => "degraded",
                None if started.is_some() => "running",
                None => "starting",
            }
        };
        if matches!(
            state,
            "overdue" | "degraded" | "stalled" | "unknown-schedule"
        ) {
            alerts.push(format!("{lane}: {state}"));
        }
        let expected_since = match schedule {
            Some(schedule::Schedule::ExpectSince(since)) => Some(*since),
            _ => None,
        };
        lanes.push(json!({"expected_since":expected_since,"lane":lane,"state":state,"cadence_seconds":cadence,
            "started":started,"ended":ended,"coverage":latest,
            "last_complete":last_complete,"last_finished":last_finished,
            "scanned":scanned,"eligible":eligible,"advanced":advanced,"detail":detail}));
    }
    let mut overdue = tx.prepare(
        "SELECT key,owner,next_action,due,repair_detected_at,repair_started_at FROM work
         WHERE (state IN ('ready','active') AND due<=?1)
            OR (state IN ('ready','active','waiting','blocked')
                AND repair_dependency IS NULL
                AND (repair_detected_at IS NOT NULL OR key GLOB 'pr:*:conflict')
                AND (due<=?1 OR (repair_started_at IS NULL AND repair_detected_at<=?2)))
         ORDER BY due,key LIMIT 50",
    )?;
    let items = overdue.query_map([now, now - MERGE_CADENCE], |r| Ok(json!({"key":r.get::<_,String>(0)?,
        "owner":r.get::<_,String>(1)?,"next_action":r.get::<_,String>(2)?,"due":r.get::<_,i64>(3)?,
        "repair_detected_at":r.get::<_,Option<i64>>(4)?,"repair_started_at":r.get::<_,Option<i64>>(5)?})))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !items.is_empty() {
        alerts.push("Eligible factory work is overdue".into());
    }
    let stale_since = now - STALE_AFTER;
    let mut by_owner = tx.prepare(
        "SELECT CASE WHEN owner GLOB 'chat:*' THEN 'chat' ELSE owner END o, count(*) FROM factory_queue
         WHERE state IN ('ready','active','waiting','blocked') AND ((due<=?1 AND max(updated,coalesce(renewed_at,0))<=?1) OR gate_stage IS NOT NULL)
         GROUP BY o ORDER BY count(*) DESC, o",
    )?;
    let stale_owners = by_owner
        .query_map([stale_since], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let stale_total: i64 = stale_owners.iter().map(|(_, n)| n).sum();
    let stale_keys = tx
        .prepare(
            "SELECT key FROM factory_queue
             WHERE state IN ('ready','active','waiting','blocked') AND ((due<=?1 AND max(updated,coalesce(renewed_at,0))<=?1) OR gate_stage IS NOT NULL)
             ORDER BY due,key LIMIT ?2",
        )?
        .query_map(params![stale_since, ALERT_KEYS], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if stale_total > 0 {
        alerts.push(alert(
            "Open factory work is stale",
            &stale_keys,
            stale_total,
        ));
    }
    let stale = json!({"count":stale_total,"after_seconds":STALE_AFTER,"keys":stale_keys,
        "by_owner":stale_owners.into_iter().map(|(o, n)| json!({"owner":o,"count":n})).collect::<Vec<_>>()});
    let mut unsettled = tx.prepare("SELECT id,resource,deadline FROM receipts WHERE result IN ('pending','unknown','observing','reverting')
         AND (deadline<=?1 OR (result<>'observing' AND prepared<=?2)) ORDER BY id LIMIT 50")?;
    let receipts = unsettled.query_map(params![now, now - 3600], |r| Ok(json!({
        "id":r.get::<_,i64>(0)?,"resource":r.get::<_,String>(1)?,"deadline":r.get::<_,Option<i64>>(2)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if !receipts.is_empty() {
        let ids: Vec<String> = receipts
            .iter()
            .take(ALERT_KEYS)
            .map(|receipt| format!("receipt {}", receipt["id"]))
            .collect();
        alerts.push(alert(
            "Factory writes need readback",
            &ids,
            receipts.len() as i64,
        ));
    }
    let gates = progress::gate_summary(tx)?;
    let open_asks: u32 = tx.query_row(
        &format!("SELECT count(*) FROM work WHERE {}", progress::OPEN_ASK),
        [],
        |row| row.get(0),
    )?;
    if open_asks > 0 {
        alerts.push(format!("Blocked on Alexander: {open_asks}"));
    }
    let others: u32 = tx.query_row(
        "SELECT count(*) FROM work WHERE owner<>'alexander' AND state IN ('waiting','blocked')
         AND repair_dependency IS NOT NULL",
        [],
        |row| row.get(0),
    )?;
    if others > 0 {
        alerts.push(format!("Blocked on others: {others}"));
    }
    Ok(
        json!({"schema_version":1,"gates":gates,"open_asks":open_asks,"expired":expired,"schedule_error":schedules.err().map(|e| e.to_string()),"lanes":lanes,"overdue":items,"stale":stale,"unsettled":receipts,"alerts":alerts}),
    )
}
