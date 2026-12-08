//! Action accounting, gate deadlines, and shared builder reservations.

use super::{access, claim, is_git_hash, name, pr_resource, required, Result};
use clap::{Args, ValueEnum};
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(super) enum AdvanceKind {
    Command,
    Edit,
    Test,
    Push,
    ProviderWrite,
    Cancellation,
    Admission,
    Ask,
}

/// A criterion is an open ask when the user owns it and it is not closed.
pub(super) const OPEN_ASK: &str =
    "owner='alexander' AND state IN ('ready','active','waiting','blocked')";

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(super) enum AskDisposition {
    Merged,
    Closed,
    HeadMoved,
    Superseded,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(super) enum GateStage {
    Owner,
    Resume,
    Decision,
    Expire,
}

pub(super) fn require_open_run(tx: &Transaction<'_>, run: i64) -> Result<()> {
    let open: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM runs WHERE id=?1 AND ended IS NULL)",
        [run],
        |row| row.get(0),
    )?;
    if !open {
        return Err("run missing or already finished".into());
    }
    Ok(())
}

pub(super) fn advance(
    tx: &Transaction<'_>,
    run: i64,
    key: &str,
    kind: AdvanceKind,
    evidence: &str,
    now: i64,
) -> Result<Value> {
    required(evidence, 1200)?;
    require_open_run(tx, run)?;
    let changed = tx.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM work w JOIN work_changes c USING(key), runs r
             WHERE w.key=?1 AND r.id=?2 AND c.id>r.change_cursor
               AND (?3<>'cancellation' OR w.state='canceled')
               AND (?3<>'admission' OR (w.admitted=1 AND w.state IN ('ready','active')))
               AND (?3<>'ask' OR (w.key IN (SELECT key FROM work WHERE {OPEN_ASK})
                    AND NOT EXISTS(SELECT 1 FROM run_open_asks a WHERE a.run=r.id AND a.key=w.key))))"
        ),
        params![key, run, name(kind)],
        |row| row.get::<_, bool>(0),
    )?;
    if !changed {
        return Err(
            "criterion needs a qualifying state, evidence, or next-action change during this run"
                .into(),
        );
    }
    record(tx, run, key, &name(kind), evidence, now)?;
    count(tx, run)
}

fn record(
    tx: &Transaction<'_>,
    run: i64,
    key: &str,
    kind: &str,
    evidence: &str,
    now: i64,
) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO advances VALUES (?1,?2,?3,?4,?5)",
        params![run, key, kind, evidence, now],
    )?;
    Ok(())
}

pub(super) fn count(tx: &Transaction<'_>, run: i64) -> Result<Value> {
    let advanced: u32 =
        tx.query_row("SELECT count(*) FROM advances WHERE run=?1", [run], |row| {
            row.get(0)
        })?;
    Ok(json!({"run":run,"advanced":advanced}))
}

pub(super) fn dispatch_start(
    tx: &Transaction<'_>,
    receipt: i64,
    evidence: &str,
    now: i64,
) -> Result<Value> {
    required(evidence, 1200)?;
    let (key, run, existing): (String, Option<i64>, Option<String>) = tx
        .query_row(
            "SELECT target,factory_run,first_action FROM receipts
             WHERE id=?1 AND action='dispatch' AND resource GLOB 'chat:*'
               AND result='applied' AND target IS NOT NULL AND prior IS NOT NULL",
            [receipt],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or("first action requires an applied criterion dispatch with a destination turn")?;
    if let Some(existing) = existing {
        if existing != evidence {
            return Err("dispatch already has different first-action evidence".into());
        }
        return Ok(json!({"receipt":receipt,"recorded":false}));
    }
    let changed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_changes c JOIN receipts d ON c.key=d.target
         WHERE d.id=?1 AND (d.work_cursor IS NULL OR c.id>d.work_cursor))",
        [receipt],
        |row| row.get(0),
    )?;
    if !changed {
        return Err(
            "record the first action's change to the criterion before acknowledging the dispatch"
                .into(),
        );
    }
    let duplicate: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM receipts WHERE action='dispatch' AND target=?1 AND first_action=?2)",
        params![key, evidence],
        |row| row.get(0),
    )?;
    if duplicate {
        return Err("this criterion already used that first-action evidence".into());
    }
    tx.execute(
        "UPDATE receipts SET first_action_at=?2,first_action=?3 WHERE id=?1",
        params![receipt, now, evidence],
    )?;
    if let Some(run) = run {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE id=?1)",
            [run],
            |row| row.get(0),
        )?;
        if exists {
            record(tx, run, &key, "dispatch", evidence, now)?;
            tx.execute(
                "UPDATE runs SET advanced=(SELECT count(*) FROM advances WHERE run=?1)
                 WHERE id=?1 AND ended IS NOT NULL",
                [run],
            )?;
        }
    }
    Ok(json!({"receipt":receipt,"recorded":true}))
}

/// A lane stalls when it reports eligible work it cannot move, or when it keeps
/// reporting an empty queue while its own due work waits.
pub(super) fn stalled(tx: &Transaction<'_>, lane: &str, now: i64) -> Result<bool> {
    let count: u32 = tx.query_row(
        "SELECT count(*) FROM (SELECT advanced,eligible FROM runs
         WHERE lane=?1 AND ended IS NOT NULL ORDER BY id DESC LIMIT 3)
         WHERE eligible>0 AND advanced=0",
        [lane],
        |row| row.get(0),
    )?;
    if count == 3 {
        return Ok(true);
    }
    Ok(tx.query_row(
        "SELECT (SELECT count(*) FROM (SELECT advanced FROM runs
                 WHERE lane=?1 AND ended IS NOT NULL ORDER BY id DESC LIMIT 6)
                 WHERE advanced=0)=6
            AND EXISTS (SELECT 1 FROM work WHERE owner=?1 AND state IN ('ready','active') AND due<=?2)",
        params![lane, now],
        |row| row.get(0),
    )?)
}

pub(super) fn renew_gate(
    tx: &Transaction<'_>,
    key: &str,
    evidence: &str,
    now: i64,
) -> Result<Value> {
    required(evidence, 1000)?;
    let changed = tx.execute(
        "UPDATE work SET renewed_at=?2,renewal_evidence=?3
         WHERE key=?1 AND gate_since IS NOT NULL",
        params![key, now, evidence],
    )?;
    if changed != 1 {
        return Err("renewal requires an open gate".into());
    }
    Ok(json!({"key":key,"renewed_at":now}))
}

pub(super) fn reconcile_ask(
    tx: &Transaction<'_>,
    key: &str,
    reason: AskDisposition,
    evidence: &str,
    replacement: Option<&str>,
    now: i64,
) -> Result<Value> {
    required(evidence, 1200)?;
    if let Some(replacement) = replacement {
        required(replacement, 240)?;
    }
    let canceled = tx.execute(
        "UPDATE work SET state='canceled',updated=?2,evidence=?3,replacement=coalesce(?4,replacement)
         WHERE key=?1 AND owner='alexander' AND state IN ('ready','active','waiting','blocked')",
        params![key, now, format!("{}: {evidence}", name(reason)), replacement],
    )?;
    Ok(json!({"key":key,"canceled":canceled == 1}))
}

pub(super) fn expire_gates(tx: &Transaction<'_>, now: i64, run: Option<i64>) -> Result<usize> {
    let mut query = tx.prepare(
        "SELECT key,gate_since FROM work WHERE gate_since IS NOT NULL
         AND max(gate_since,coalesce(renewed_at,0))<=?1",
    )?;
    let expired = query
        .query_map([now - 7 * 86_400], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (key, since) in &expired {
        let reason = format!(
            "Gate open since {since} expired at {now} after seven days without user renewal."
        );
        tx.execute(
            "UPDATE work SET state='canceled',updated=?2,evidence=evidence||char(10)||?3 WHERE key=?1",
            params![key, now, reason],
        )?;
        if let Some(run) = run {
            record(tx, run, key, "cancellation", &reason, now)?;
        }
    }
    Ok(expired.len())
}

pub(super) fn gate_summary(tx: &Transaction<'_>) -> Result<Value> {
    let mut query = tx.prepare(
        "SELECT gate_stage,count(*) FROM factory_queue WHERE gate_stage IS NOT NULL GROUP BY gate_stage",
    )?;
    let counts = query
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, json!(row.get::<_, u32>(1)?)))
        })?
        .collect::<rusqlite::Result<serde_json::Map<String, Value>>>()?;
    Ok(Value::Object(counts))
}

pub(super) fn build_slots(tx: &Transaction<'_>, now: i64) -> Result<Value> {
    let mut query = tx.prepare(
        "SELECT slot,repo,work_key,expires FROM builder_leases JOIN claims USING(token)
         WHERE expires>?1 ORDER BY slot",
    )?;
    let slots = query
        .query_map([now], |row| {
            Ok(
                json!({"slot":row.get::<_, u32>(0)?,"repo":row.get::<_, String>(1)?,
                "key":row.get::<_, String>(2)?,"expires":row.get::<_, i64>(3)?}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let legacy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM claims WHERE resource='factory:resume:builder' AND expires>?1)",
        [now],
        |row| row.get(0),
    )?;
    Ok(json!({"free":if legacy { 0 } else { 3-slots.len() },"slots":slots}))
}

pub(super) fn build_claim(
    tx: &Transaction<'_>,
    key: &str,
    worker: &str,
    prerequisite_verified: bool,
    now: i64,
) -> Result<Value> {
    let repo: String = tx
        .query_row(
            "SELECT repo FROM work WHERE key=?1 AND owner='resume' AND due<=?2
              AND (state IN ('ready','active') OR (?3 AND state IN ('waiting','blocked')))
              AND (source='explicit' OR (admitted=1 AND baseline IS NOT NULL AND signal IS NOT NULL
                AND decision IS NOT NULL AND impact IS NOT NULL))",
            params![key, now, prerequisite_verified],
            |row| row.get(0),
        )
        .optional()?
        .ok_or("builder work is no longer runnable")?;
    let slots = build_slots(tx, now)?;
    if slots["free"] == 0
        || slots["slots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|lease| lease["repo"] == repo)
    {
        return Err("no free builder slot for this repository".into());
    }
    let other_active: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM work WHERE repo=?1 AND key<>?2 AND owner='resume' AND state='active')",
        params![repo, key],
        |row| row.get(0),
    )?;
    if other_active {
        return Err("repository already has active builder work".into());
    }
    tx.execute(
        "DELETE FROM claims WHERE expires<=?1 AND token IN (SELECT token FROM builder_leases)",
        [now],
    )?;
    let slot: u32 = tx.query_row(
        "SELECT n FROM (SELECT 1 n UNION ALL SELECT 2 UNION ALL SELECT 3)
         WHERE n NOT IN (SELECT slot FROM builder_leases) ORDER BY n LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    let mut lease = claim(
        tx,
        format!("factory:builder:{slot}"),
        worker.into(),
        1800,
        now,
    )?;
    let token = lease["claim"]
        .as_str()
        .ok_or("missing builder claim token")?;
    tx.execute(
        "INSERT INTO builder_leases VALUES (?1,?2,?3,?4)",
        params![slot, repo, key, token],
    )?;
    lease["repo"] = json!(repo);
    lease["key"] = json!(key);
    lease["slot"] = json!(slot);
    Ok(lease)
}

fn link(key: &str, evidence: &str, original_chat: Option<&str>) -> Option<String> {
    if let Some(path) = key
        .strip_prefix("pr:bitbucket/")
        .map(|key| key.split(':').next().unwrap())
    {
        if let Some((repo, id)) = path.rsplit_once('/') {
            return Some(format!("https://bitbucket.org/{repo}/pull-requests/{id}"));
        }
    }
    if let Some(path) = key
        .strip_prefix("pr:github/")
        .map(|key| key.split(':').next().unwrap())
    {
        if let Some((repo, id)) = path.rsplit_once('/') {
            return Some(format!("https://github.com/{repo}/pull/{id}"));
        }
    }
    evidence
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|ch: char| {
                matches!(ch, '(' | ')' | '[' | ']' | '<' | '>' | ',' | '.')
            })
        })
        .find(|word| {
            word.starts_with("https://")
                || word.starts_with("claude://")
                || word.starts_with("codex://")
                || word.starts_with('/') && Path::new(word).is_file()
        })
        .map(str::to_owned)
        .or_else(|| original_chat.and_then(chat_link))
}

/// Claude Code desktop sessions open by session id; legacy owners are Codex threads.
fn chat_link(chat: &str) -> Option<String> {
    if let Some(id) = chat.strip_prefix("chat:claude/") {
        return Some(format!("claude://claude.ai/epitaxy/{id}"));
    }
    chat.rsplit_once('/')
        .map(|(_, id)| format!("codex://threads/{id}"))
}

pub(super) fn digest(
    tx: &Transaction<'_>,
    check: bool,
    delivered: Option<(String, String)>,
    now: i64,
) -> Result<Value> {
    if let Some((day, evidence)) = delivered {
        required(&evidence, 1000)?;
        let changed = tx.execute(
            "UPDATE digests SET delivered=?2,evidence=?3 WHERE day=?1 AND delivered IS NULL",
            params![day, now, evidence],
        )?;
        return Ok(json!({"day":day,"recorded":changed == 1}));
    }
    let mut date = Command::new("/bin/date");
    date.env("TZ", "Australia/Sydney");
    if cfg!(target_os = "macos") {
        date.args(["-r", &now.to_string()]);
    } else {
        date.arg(format!("--date=@{now}"));
    }
    let timestamp = date.arg("+%Y-%m-%d %H").output()?;
    if !timestamp.status.success() {
        return Err("cannot read Australia/Sydney time".into());
    }
    let sydney = String::from_utf8(timestamp.stdout)?;
    let (day, hour) = sydney.trim().split_once(' ').ok_or("invalid Sydney time")?;
    if hour < "09" {
        return Ok(json!({"due":false}));
    }
    if let Some((payload, delivered)) = tx
        .query_row(
            "SELECT payload,delivered FROM digests WHERE day=?1",
            [day],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?)),
        )
        .optional()?
    {
        return Ok(
            json!({"day":day,"due":delivered.is_none(),"decisions":serde_json::from_str::<Value>(&payload)?}),
        );
    }
    if check {
        return Ok(json!({"day":day,"due":true,"needs_preparation":true}));
    }
    let retired = retire_moot_asks(tx, now)?;
    let mut query = tx.prepare(
        "SELECT key,next_action,evidence,original_chat,owner,criterion,
                (capability='production rollout decision' OR key LIKE '%:rollback-gate:%'),consequence FROM factory_queue
         WHERE state IN ('ready','active','waiting','blocked')
           AND (owner='alexander' OR gate_stage='decision')
         ORDER BY (capability='production rollout decision' OR key LIKE '%:rollback-gate:%') DESC,
                  (capability LIKE 'access%') DESC, (key LIKE '%:approval:%') DESC,
                  (source='explicit') DESC, (impact IS NOT NULL) DESC, due,key",
    )?;
    let rows = query.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, bool>(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut unblocks = Vec::with_capacity(rows.len());
    for row in &rows {
        unblocks.push(dependents(tx, &row.0)?);
    }
    // Rollback decisions stay first; otherwise the decision that frees the most work leads.
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by_key(|&i| (!rows[i].6, std::cmp::Reverse(unblocks[i])));
    let mut decisions = Vec::new();
    for index in order {
        let (key, action, evidence, chat, owner, criterion, _, consequence) =
            std::mem::take(&mut rows[index]);
        let unblocks = unblocks[index];
        let access_profile = (owner == "alexander")
            .then(|| access::profile(&key))
            .flatten();
        let action = if let Some(profile) = access_profile {
            access::recovery_action(profile, &action)
        } else if owner == "alexander" {
            action
        } else {
            format!("Decide whether to renew this criterion: {criterion}")
        };
        let decision_link = link(&key, &evidence, chat.as_deref())
            .or_else(|| access_profile.map(|_| access::RECOVERY_GUIDE.to_owned()));
        if let Some(link) = decision_link {
            let action = action.split_whitespace().collect::<Vec<_>>().join(" ");
            let hint = consequence.unwrap_or_else(|| "one word: yes, no, or defer".into());
            decisions.push(
                json!({"key":key,"line":format!("{action} {hint}"),"action":action,"link":link,
                "unblocks":unblocks,"answer":Value::Null,"answer_hint":hint}),
            );
        }
        if decisions.len() == 10 {
            break;
        }
    }
    tx.execute(
        "INSERT INTO digests VALUES (?1,?2,?3,NULL)",
        params![
            day,
            serde_json::to_string(&decisions)?,
            decisions.is_empty().then_some(now),
        ],
    )?;
    Ok(json!({"day":day,"due":!decisions.is_empty(),"decisions":decisions,"retired":retired}))
}

/// Open work this decision frees: criteria that wait on it and the other open criteria of its PR.
fn dependents(tx: &Transaction<'_>, key: &str) -> Result<u32> {
    let resource = key
        .strip_prefix("pr:")
        .map(|rest| format!("pr:{}:", rest.split(':').next().unwrap_or(rest)));
    Ok(tx.query_row(
        "SELECT count(*) FROM work WHERE key<>?1
           AND state IN ('ready','active','waiting','blocked')
           AND (repair_dependency=?1 OR (?2 IS NOT NULL AND substr(key,1,length(?2))=?2))",
        params![key, resource],
        |row| row.get(0),
    )?)
}

/// Close open asks whose criterion, the nearest existing key above them, is verified or canceled.
fn retire_moot_asks(tx: &Transaction<'_>, now: i64) -> Result<Vec<String>> {
    let mut query = tx.prepare(&format!("SELECT key FROM work WHERE {OPEN_ASK}"))?;
    let keys = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut retired = Vec::new();
    for key in keys {
        let mut ancestor = key.as_str();
        while let Some((parent, _)) = ancestor.rsplit_once(':') {
            ancestor = parent;
            let Some((state, replacement)) = tx
                .query_row(
                    "SELECT state,replacement FROM work WHERE key=?1",
                    [ancestor],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .optional()?
            else {
                continue;
            };
            if matches!(state.as_str(), "verified" | "canceled") {
                let reason = if replacement.is_some() {
                    AskDisposition::Superseded
                } else {
                    AskDisposition::Closed
                };
                let evidence = format!("criterion {ancestor} is {state}");
                reconcile_ask(tx, &key, reason, &evidence, replacement.as_deref(), now)?;
                retired.push(key.clone());
            }
            break;
        }
    }
    Ok(retired)
}

pub(super) fn route_gate(
    tx: &Transaction<'_>,
    key: &str,
    original_chat: bool,
    now: i64,
) -> Result<Value> {
    expire_gates(tx, now, None)?;
    let owner: String = tx
        .query_row(
            "SELECT CASE WHEN ?2 THEN original_chat ELSE 'resume' END FROM factory_queue
         WHERE key=?1 AND gate_stage IN ('resume','decision') AND owner<>'alexander'
           AND (?2=0 OR original_chat IS NOT NULL)",
            params![key, original_chat],
            |row| row.get(0),
        )
        .optional()?
        .ok_or("gate is not ready for Resume or has no original chat")?;
    tx.execute("UPDATE work SET owner=?2 WHERE key=?1", params![key, owner])?;
    Ok(json!({"key":key,"owner":owner}))
}

#[derive(Debug, Args)]
pub(super) struct BuildStart {
    claim: String,
    run: i64,
    #[arg(long)]
    worktree: PathBuf,
    #[arg(long)]
    evidence: String,
    #[arg(long)]
    next_action: String,
}

pub(super) fn build_start(
    tx: &Transaction<'_>,
    workspace: &Path,
    start: BuildStart,
    now: i64,
) -> Result<Value> {
    let BuildStart {
        claim,
        run,
        worktree,
        evidence,
        next_action,
    } = start;
    require_open_run(tx, run)?;
    required(&evidence, 1000)?;
    required(&next_action, 1200)?;
    let root = workspace.canonicalize()?.join(".worktrees");
    let worktree = worktree.canonicalize()?;
    if worktree.parent() != Some(root.as_path()) || !worktree.join(".git").is_file() {
        return Err(
            "builder needs a dedicated Git worktree directly under the workspace .worktrees".into(),
        );
    }
    let path = worktree.to_str().ok_or("invalid worktree path")?;
    let top = Command::new("git")
        .arg("-C")
        .arg(&worktree)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    if !top.status.success() || std::str::from_utf8(&top.stdout)?.trim_end_matches('\n') != path {
        return Err("builder worktree is not registered as a linked Git checkout".into());
    }
    let key: String = tx.query_row(
        "SELECT w.key FROM builder_leases b JOIN claims c USING(token) JOIN work w ON w.key=b.work_key
         WHERE c.token=?1 AND c.expires>?2 AND w.owner='resume' AND w.state IN ('ready','active','waiting','blocked')
           AND (w.build_worktree IS NULL OR w.build_worktree=?3)",
        params![claim, now, path],
        |row| row.get(0),
    ).optional()?.ok_or("builder lease expired or the item belongs to another worktree")?;
    tx.execute(
        "UPDATE work SET state='active',updated=?2,evidence=?3,next_action=?4,build_worktree=?5,
         build_started_at=coalesce(build_started_at,?2),build_first_action=coalesce(build_first_action,?3)
         WHERE key=?1",
        params![key, now, evidence, next_action, path],
    )?;
    advance(tx, run, &key, AdvanceKind::Command, &evidence, now)
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(super) enum PullRequestState {
    Open,
    Merged,
    Closed,
}

/// Review, approval, merge, and task asks end with their PR; deployment and runtime asks do not.
pub(super) fn ends_with_pr(suffix: &str) -> bool {
    suffix.starts_with("review-")
        || suffix.starts_with("approval:")
        || suffix.starts_with("withdraw-approval:")
        || suffix == "merge"
        || suffix.starts_with("merge:")
        || suffix.starts_with("task:")
}

pub(super) fn reconcile_pr_asks(
    tx: &Transaction<'_>,
    resource: &str,
    state: PullRequestState,
    head: Option<&str>,
    evidence: &str,
    run: Option<i64>,
    now: i64,
) -> Result<Value> {
    pr_resource(resource)?;
    required(evidence, 1000)?;
    if head.is_some_and(|head| !is_git_hash(head)) {
        return Err("source revision must be a Git commit hash".into());
    }
    if let Some(run) = run {
        require_open_run(tx, run)?;
    }
    let prefix = format!("{resource}:");
    let mut query = tx.prepare(
        "SELECT key FROM work WHERE owner='alexander'
         AND state IN ('ready','active','waiting','blocked')
         AND substr(key,1,length(?1))=?1",
    )?;
    let keys = query
        .query_map([&prefix], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut canceled = Vec::new();
    for key in keys {
        let suffix = key.strip_prefix(&prefix).unwrap();
        let reason = match state {
            PullRequestState::Merged | PullRequestState::Closed => {
                // Deployment and runtime criteria can outlive their PR.
                ends_with_pr(suffix).then_some(match state {
                    PullRequestState::Merged => AskDisposition::Merged,
                    _ => AskDisposition::Closed,
                })
            }
            PullRequestState::Open => {
                let expected = suffix.split(':').skip(1).find(|part| is_git_hash(part));
                expected
                    .zip(head)
                    .filter(|(expected, head)| {
                        let expected = expected.to_ascii_lowercase();
                        let head = head.to_ascii_lowercase();
                        !expected.starts_with(&head) && !head.starts_with(&expected)
                    })
                    .map(|_| AskDisposition::HeadMoved)
            }
        };
        if let Some(reason) = reason {
            reconcile_ask(tx, &key, reason, evidence, None, now)?;
            if let Some(run) = run {
                record(tx, run, &key, "cancellation", evidence, now)?;
            }
            canceled.push(key);
        }
    }
    let mut result = json!({"resource":resource,"canceled":canceled});
    if let Some(run) = run {
        result["advanced"] = count(tx, run)?["advanced"].clone();
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_links_open_the_owning_claude_session_or_codex_thread() {
        assert_eq!(
            link("work", "No link here", Some("chat:claude/local_abc")).as_deref(),
            Some("claude://claude.ai/epitaxy/local_abc")
        );
        assert_eq!(
            link("work", "No link here", Some("chat:local/019a")).as_deref(),
            Some("codex://threads/019a")
        );
        assert_eq!(
            link(
                "work",
                "Asked in (claude://claude.ai/epitaxy/local_def).",
                Some("chat:local/019a")
            )
            .as_deref(),
            Some("claude://claude.ai/epitaxy/local_def")
        );
    }
}
