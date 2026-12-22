//! Retire asks and criteria whose pull requests settled, from fresh provider readback.

use super::progress::{self, AskDisposition};
use super::{is_git_hash, name, now, settle_merge, MergeProof, Result};
use regex::Regex;
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const READ_TIMEOUT: Duration = Duration::from_secs(30);
const READERS: usize = 4;
const OPEN: &str = "state IN ('ready','active','waiting','blocked')";
/// A merge does not retire live rollout work: a criterion whose suffix names one of these outlives its PR.
const LIVE_WORK: [&str; 6] = [
    "runtime",
    "rollout",
    "deployment",
    "rollback-gate",
    "preview-cleanup",
    "acceptance",
];
/// The merge lane tracks these through `pull-request read blockers` and the PR's `:merge` criterion.
const MERGE_LANE_OWNER: &str = "merge-bitbucket";
const MERGE_LANE_SUBCRITERIA: [&str; 3] = ["ci", "conflict", "review-request"];

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Pr {
    github: bool,
    repo: String,
    id: u64,
}

impl Pr {
    fn url(&self) -> String {
        if self.github {
            format!("https://github.com/{}/pull/{}", self.repo, self.id)
        } else {
            format!(
                "https://bitbucket.org/{}/pull-requests/{}",
                self.repo, self.id
            )
        }
    }
}

enum State {
    Open {
        head: Option<String>,
        author: Option<String>,
    },
    /// The source and merge revisions, when the provider reports both.
    Merged(Option<(String, String)>),
    Closed,
}

type Reads = BTreeMap<Pr, std::result::Result<State, String>>;

struct Ask {
    key: String,
    prs: BTreeSet<Pr>,
    /// The PR and head an approval ask was written for.
    reviewed: Option<(Pr, String)>,
}

fn parse_key(key: &str) -> Option<(Pr, &str)> {
    let rest = key.strip_prefix("pr:")?;
    let (resource, suffix) = rest.split_once(':').unwrap_or((rest, ""));
    let parts: Vec<_> = resource.split('/').collect();
    let [provider, owner, repo, id] = parts.as_slice() else {
        return None;
    };
    let github = match *provider {
        "github" => true,
        "bitbucket" => false,
        _ => return None,
    };
    let id = id.parse().ok().filter(|id| *id > 0)?;
    Some((
        Pr {
            github,
            repo: format!("{owner}/{repo}"),
            id,
        },
        suffix,
    ))
}

fn urls(text: &str, found: &mut BTreeSet<Pr>) {
    let pattern = Regex::new(
        r"https://(?:bitbucket\.org/([\w.-]+/[\w.-]+)/pull-requests|github\.com/([\w.-]+/[\w.-]+)/pull)/(\d+)",
    )
    .expect("valid pattern");
    for capture in pattern.captures_iter(text) {
        let Some(id) = capture[3].parse().ok().filter(|id| *id > 0) else {
            continue;
        };
        found.insert(Pr {
            github: capture.get(2).is_some(),
            repo: capture
                .get(1)
                .or(capture.get(2))
                .expect("repository")
                .as_str()
                .to_owned(),
            id,
        });
    }
}

/// Bitbucket `workspace/repo#id` or `repo#id` references in an ask key; a bare repository takes the ask's workspace.
fn key_refs(key: &str, repo: &str, found: &mut BTreeSet<Pr>) {
    if LIVE_WORK.iter().any(|word| key.contains(word)) {
        return;
    }
    let pattern = Regex::new(r"(?:([\w.-]+)/)?([A-Za-z][\w.-]*)#(\d+)").expect("valid pattern");
    let workspace = repo.split_once('/').map(|(workspace, _)| workspace);
    for capture in pattern.captures_iter(key) {
        let Some(id) = capture[3].parse().ok().filter(|id| *id > 0) else {
            continue;
        };
        let Some(workspace) = capture.get(1).map(|m| m.as_str()).or(workspace) else {
            continue;
        };
        found.insert(Pr {
            github: false,
            repo: format!("{workspace}/{}", &capture[2]),
            id,
        });
    }
}

/// The pull requests a user-owned item names in its key or next action.
pub(super) fn named_prs(key: &str, repo: &str, next_action: &str) -> BTreeSet<String> {
    collect(key, repo, next_action)
        .map(|ask| ask.prs.iter().map(Pr::url).collect())
        .unwrap_or_default()
}

/// The pull requests an ask names; `None` when it refers to none, or is a rollout on one.
fn collect(key: &str, repo: &str, next_action: &str) -> Option<Ask> {
    let mut prs = BTreeSet::new();
    key_refs(key, repo, &mut prs);
    let mut reviewed = None;
    if let Some((pr, suffix)) = parse_key(key) {
        // Deployment and runtime asks outlive their PR, so a PR key alone does not tie them to it.
        if !progress::ends_with_pr(suffix) {
            return None;
        }
        if let Some(sha) = suffix
            .strip_prefix("approval:")
            .or_else(|| suffix.strip_prefix("withdraw-approval:"))
            .filter(|sha| is_git_hash(sha))
        {
            reviewed = Some((pr.clone(), sha.to_owned()));
        }
        prs.insert(pr);
    }
    // Evidence links are context, not the thing the ask waits on.
    urls(next_action, &mut prs);
    (!prs.is_empty()).then(|| Ask {
        key: key.to_owned(),
        prs,
        reviewed,
    })
}

fn run_reader(mut command: Command) -> Result<Value> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdout = child.stdout.take().ok_or("no reader output")?;
    let output = std::thread::spawn(move || {
        let mut text = String::new();
        stdout.read_to_string(&mut text).map(|_| text)
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > READ_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("provider read timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = output.join().map_err(|_| "reader output lost")??;
    if !status.success() {
        return Err(format!("provider read exited with {status}").into());
    }
    Ok(serde_json::from_str(&text)?)
}

/// Bitbucket reads go through `workctl pull-request read`; tests substitute the reader binary.
fn workctl_reader(read: &[&str], pr: Option<&Pr>) -> Result<Command> {
    let reader = match std::env::var_os("WORKCTL_FACTORY_PR_READER") {
        Some(reader) => reader.into(),
        None => std::env::current_exe()?,
    };
    let mut command = Command::new(reader);
    command
        .args(["--json", "pull-request", "read", "--non-interactive"])
        .args(read);
    if let Some(pr) = pr {
        command.arg(format!("{}#{}", pr.repo, pr.id));
    }
    Ok(command)
}

/// The authenticated user's provider identity, as it appears in a pull request's author.
fn identity(github: bool) -> Result<String> {
    let (item, field) = if github {
        let mut command = Command::new("gh");
        command.args(["api", "user"]);
        (run_reader(command)?, "login")
    } else {
        (run_reader(workctl_reader(&["identity"], None)?)?, "uuid")
    };
    Ok(item[field]
        .as_str()
        .ok_or("provider returned no identity")?
        .to_owned())
}

fn read(pr: &Pr) -> Result<State> {
    let text = |item: &Value, pointer: &str| {
        item.pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let (item, head, merge, author) = if pr.github {
        let mut command = Command::new("gh");
        command
            .args(["pr", "view", &pr.id.to_string(), "--repo", &pr.repo])
            .args(["--json", "state,headRefOid,mergeCommit,author"]);
        let item = run_reader(command)?;
        let head = text(&item, "/headRefOid");
        let merge = text(&item, "/mergeCommit/oid");
        let author = text(&item, "/author/login");
        (item, head, merge, author)
    } else {
        let item = run_reader(workctl_reader(&["show"], Some(pr))?)?;
        let head = text(&item, "/source/commit/hash");
        let merge = text(&item, "/merge_commit/hash");
        let author = text(&item, "/author/uuid");
        (item, head, merge, author)
    };
    match item["state"]
        .as_str()
        .map(str::to_ascii_uppercase)
        .as_deref()
    {
        Some("OPEN") => Ok(State::Open { head, author }),
        Some("MERGED") => Ok(State::Merged(head.zip(merge))),
        Some("DECLINED" | "SUPERSEDED" | "CLOSED") => Ok(State::Closed),
        _ => Err("unrecognized provider state".into()),
    }
}

fn read_all(prs: &BTreeSet<Pr>) -> Reads {
    let queue: Vec<_> = prs.iter().collect();
    let next = AtomicUsize::new(0);
    let results = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..READERS.min(queue.len()) {
            scope.spawn(|| loop {
                let Some(pr) = queue.get(next.fetch_add(1, Ordering::SeqCst)) else {
                    break;
                };
                let state = read(pr).map_err(|error| error.to_string());
                results.lock().unwrap().insert((*pr).clone(), state);
            });
        }
    });
    results.into_inner().unwrap()
}

enum Verdict {
    Retire(AskDisposition, String),
    Keep,
    Unreadable(String),
}

fn judge(ask: &Ask, reads: &Reads) -> Verdict {
    if let Some((pr, expected)) = &ask.reviewed {
        if let Some(Ok(State::Open {
            head: Some(head), ..
        })) = reads.get(pr)
        {
            let (expected, head) = (expected.to_ascii_lowercase(), head.to_ascii_lowercase());
            if !expected.starts_with(&head) && !head.starts_with(&expected) {
                return Verdict::Retire(
                    AskDisposition::HeadMoved,
                    format!(
                        "{} is open at {head}, not the reviewed {expected}",
                        pr.url()
                    ),
                );
            }
        }
    }
    let mut settled = Vec::new();
    let mut all_merged = true;
    let mut open = false;
    for pr in &ask.prs {
        match &reads[pr] {
            Err(error) => return Verdict::Unreadable(format!("{}: {error}", pr.url())),
            Ok(State::Open { .. }) => open = true,
            Ok(State::Merged(_)) => settled.push(format!("{} merged", pr.url())),
            Ok(State::Closed) => {
                all_merged = false;
                settled.push(format!("{} closed", pr.url()));
            }
        }
    }
    if open {
        return Verdict::Keep;
    }
    let reason = if all_merged {
        AskDisposition::Merged
    } else {
        AskDisposition::Closed
    };
    Verdict::Retire(reason, settled.join("; "))
}

struct Criterion {
    repair: bool,
    key: String,
    owner: String,
    pr: Pr,
    suffix: String,
}

impl Criterion {
    fn live(&self) -> bool {
        LIVE_WORK.iter().any(|word| self.suffix.contains(word))
    }

    fn merge_lane_subcriterion(&self) -> bool {
        !self.repair
            && self.owner == MERGE_LANE_OWNER
            && MERGE_LANE_SUBCRITERIA.contains(&self.suffix.as_str())
    }

    /// The criterion that tracks this PR's terminal merge.
    fn merge_key(&self) -> String {
        let resource = &self.key[..self.key.len() - self.suffix.len()];
        format!("{resource}merge")
    }
}

enum Outcome {
    Verify(String, Option<(String, String)>),
    Cancel(&'static str, String),
    Supersede { evidence: String, create: bool },
    Keep,
    Unreadable(String),
}

fn judge_criterion(
    criterion: &Criterion,
    reads: &Reads,
    merges: &mut BTreeSet<String>,
    identities: &mut BTreeMap<bool, std::result::Result<String, String>>,
) -> Outcome {
    if criterion.live() {
        return Outcome::Keep;
    }
    let url = criterion.pr.url();
    match &reads[&criterion.pr] {
        Err(error) => Outcome::Unreadable(format!("{url}: {error}")),
        Ok(State::Merged(revisions)) if criterion.suffix == "merge" => {
            Outcome::Verify(format!("{url} merged"), revisions.clone())
        }
        Ok(State::Merged(_)) => Outcome::Cancel("merged", format!("{url} merged")),
        Ok(State::Closed) => Outcome::Cancel("closed", format!("{url} closed")),
        Ok(State::Open { author, .. }) if criterion.merge_lane_subcriterion() => {
            let replacement = criterion.merge_key();
            if merges.contains(&replacement) {
                return Outcome::Supersede {
                    evidence: format!("{url} is open and {replacement} tracks its merge"),
                    create: false,
                };
            }
            let me = identities.entry(criterion.pr.github).or_insert_with(|| {
                identity(criterion.pr.github).map_err(|error| error.to_string())
            });
            let (Some(author), Ok(me)) = (author, &*me) else {
                return Outcome::Unreadable(format!("{url}: author or identity unreadable"));
            };
            if author != me {
                return Outcome::Supersede {
                    evidence: format!(
                        "{url} is open and authored by {author}, not the authenticated user {me}"
                    ),
                    create: false,
                };
            }
            merges.insert(replacement.clone());
            Outcome::Supersede {
                evidence: format!(
                    "{url} is open and authored by the authenticated user; {replacement} created to track its merge"
                ),
                create: true,
            }
        }
        Ok(State::Open { .. }) => Outcome::Keep,
    }
}

fn cancel(
    tx: &rusqlite::Transaction<'_>,
    key: &str,
    reason: &str,
    evidence: &str,
    replacement: Option<&str>,
    now: i64,
) -> Result<bool> {
    let changed = tx.execute(
        &format!(
            "UPDATE work SET state='canceled',updated=?2,evidence=?3,replacement=coalesce(?4,replacement),
             repair_dependency=NULL WHERE key=?1 AND {OPEN}"
        ),
        rusqlite::params![key, now, format!("{reason}: {evidence}"), replacement],
    )?;
    Ok(changed == 1)
}

/// The open PR-keyed criteria that are not asks, and the PRs' existing `:merge` criteria.
fn load_criteria(
    conn: &Connection,
    asks: &BTreeSet<String>,
) -> Result<(Vec<Criterion>, BTreeSet<String>)> {
    let mut query = conn.prepare(&format!(
        "SELECT key,owner,repair_detected_at IS NOT NULL AND repair_verified_at IS NULL FROM work
         WHERE key LIKE 'pr:%' AND {OPEN} ORDER BY key"
    ))?;
    let rows = query
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let criteria = rows
        .into_iter()
        .filter(|(key, _, _)| !asks.contains(key))
        .filter_map(|(key, owner, repair)| {
            let (pr, suffix) = parse_key(&key)?;
            let suffix = suffix.to_owned();
            Some(Criterion {
                key,
                owner,
                repair,
                pr,
                suffix,
            })
        })
        .collect();
    let mut query =
        conn.prepare("SELECT key FROM work WHERE key LIKE 'pr:%:merge' AND state<>'canceled'")?;
    let merges = query
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok((criteria, merges))
}

/// Settle every open PR-keyed criterion whose PR no longer needs it, and fold the merge lane's
/// per-PR sub-criteria into the PR's `:merge` criterion.
fn settle_criteria(
    conn: &mut Connection,
    criteria: &[Criterion],
    mut merges: BTreeSet<String>,
    reads: &Reads,
    dry_run: bool,
) -> Result<Value> {
    let mut identities = BTreeMap::new();
    let plans: Vec<_> = criteria
        .iter()
        .map(|criterion| {
            (
                criterion,
                judge_criterion(criterion, reads, &mut merges, &mut identities),
            )
        })
        .collect();
    let tx = (!dry_run)
        .then(|| conn.transaction_with_behavior(TransactionBehavior::Immediate))
        .transpose()?;
    let timestamp = now();
    let (mut settled, mut superseded, mut unreadable) = (Vec::new(), Vec::new(), Vec::new());
    let mut kept = 0;
    for (criterion, outcome) in plans {
        let key = &criterion.key;
        match outcome {
            Outcome::Keep => kept += 1,
            Outcome::Unreadable(error) => {
                kept += 1;
                unreadable.push(json!({"key":key,"error":error}));
            }
            Outcome::Verify(evidence, revisions) => {
                if let Some(tx) = &tx {
                    let proof = revisions.map(|(source_sha, merge_sha)| MergeProof {
                        merge_check: key.clone(),
                        acceptance: None,
                        release_at_merge: true,
                        source_sha,
                        merge_sha,
                        evidence: evidence.clone(),
                    });
                    // Without both revisions, or if the proof is refused, the provider state still settles it.
                    if proof.map_or(true, |proof| settle_merge(tx, proof, timestamp).is_err()) {
                        let verified = tx.execute(
                            &format!("UPDATE work SET state='verified',evidence=?2,updated=?3 WHERE key=?1 AND {OPEN}"),
                            rusqlite::params![key, format!("Merged: {evidence}"), timestamp],
                        )?;
                        if verified != 1 {
                            kept += 1;
                            continue;
                        }
                    }
                }
                settled.push(
                    json!({"key":key,"outcome":"verified","reason":"merged","evidence":evidence}),
                );
            }
            Outcome::Cancel(reason, evidence) => {
                if let Some(tx) = &tx {
                    if !cancel(tx, key, reason, &evidence, None, timestamp)? {
                        kept += 1;
                        continue;
                    }
                }
                settled.push(
                    json!({"key":key,"outcome":"canceled","reason":reason,"evidence":evidence}),
                );
            }
            Outcome::Supersede { evidence, create } => {
                let replacement = criterion.merge_key();
                if let Some(tx) = &tx {
                    // A repair may have opened during the provider read.
                    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM work WHERE key=?1 AND owner=?2 AND repair_detected_at IS NULL)", rusqlite::params![key,MERGE_LANE_OWNER], |row| row.get::<_,bool>(0))? {
                        kept += 1;
                        continue;
                    }
                    if create {
                        let repo = &criterion.pr.repo;
                        let name = repo.rsplit('/').next().unwrap_or(repo);
                        tx.execute(
                            "INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,updated)
                             VALUES(?1,?2,'explicit',?3,?4,?5,?4,?6,'active',?7,0,?6)
                             ON CONFLICT(key) DO UPDATE SET criterion=excluded.criterion,owner=excluded.owner,
                             next_action=excluded.next_action,capability=excluded.capability,due=excluded.due,
                             state=excluded.state,evidence=excluded.evidence,updated=excluded.updated",
                            rusqlite::params![
                                replacement,
                                repo,
                                format!("{name}#{} merges to main", criterion.pr.id),
                                MERGE_LANE_OWNER,
                                "Verify the terminal merge from the provider's pull request state",
                                timestamp,
                                evidence,
                            ],
                        )?;
                    }
                    if !cancel(
                        tx,
                        key,
                        "superseded",
                        &evidence,
                        Some(&replacement),
                        timestamp,
                    )? {
                        kept += 1;
                        continue;
                    }
                }
                superseded.push(json!({"key":key,"replacement":replacement,"created":create,"evidence":evidence}));
            }
        }
    }
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(json!({
        "settled": settled.len(),
        "superseded": superseded.len(),
        "kept": kept,
        "settled_items": settled,
        "superseded_items": superseded,
        "unreadable": unreadable,
    }))
}

pub(super) fn run(conn: &mut Connection, dry_run: bool) -> Result<Value> {
    // Provider reads can be slow; never hold the ledger write lock for them.
    let rows = {
        let mut query = conn.prepare(&format!(
            "SELECT key,repo,next_action FROM work WHERE owner='alexander' AND {OPEN} ORDER BY key"
        ))?;
        let rows = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut kept = rows.len();
    let asks: Vec<Ask> = rows
        .iter()
        .filter_map(|(key, repo, next_action)| collect(key, repo, next_action))
        .collect();
    let ask_keys: BTreeSet<String> = asks.iter().map(|ask| ask.key.clone()).collect();
    let (criteria, merges) = load_criteria(conn, &ask_keys)?;
    let prs: BTreeSet<Pr> = asks
        .iter()
        .flat_map(|ask| ask.prs.clone())
        .chain(
            criteria
                .iter()
                .filter(|criterion| !criterion.live())
                .map(|criterion| criterion.pr.clone()),
        )
        .collect();
    let reads = read_all(&prs);
    let (retired, unreadable) = {
        let tx = if dry_run {
            None
        } else {
            Some(conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
        };
        let mut retired = Vec::new();
        let mut unreadable = Vec::new();
        for ask in &asks {
            match judge(ask, &reads) {
                Verdict::Keep => {}
                Verdict::Unreadable(error) => unreadable.push(json!({"key":ask.key,"error":error})),
                Verdict::Retire(reason, evidence) => {
                    if let Some(tx) = &tx {
                        let result =
                            progress::reconcile_ask(tx, &ask.key, reason, &evidence, None, now())?;
                        if result["canceled"] != true {
                            continue;
                        }
                    }
                    kept -= 1;
                    retired.push(json!({
                        "key": ask.key,
                        "reason": name(reason),
                        "evidence": evidence,
                    }));
                }
            }
        }
        if let Some(tx) = tx {
            tx.commit()?;
        }
        (retired, unreadable)
    };
    let criteria = settle_criteria(conn, &criteria, merges, &reads, dry_run)?;
    Ok(json!({
        "dry_run": dry_run,
        "retired": retired,
        "kept": kept,
        "unreadable": unreadable,
        "criteria": criteria,
    }))
}
