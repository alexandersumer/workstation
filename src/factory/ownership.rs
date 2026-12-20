//! A checkout belongs to a criterion across sessions. Only its current writer holds a claim.
use super::{claim, cleanup, required, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

/// Cleanup takes the exclusive lock across its final eligibility check and removal.
pub(super) fn checkout_lock(workspace: &Path) -> Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(workspace.join(".worktrees"))?;
    lock.try_lock_shared()
        .map_err(|_| "cannot reserve checkout during cleanup")?;
    Ok(lock)
}

pub(super) fn checkout(workspace: &Path, directory: &Path, repo: &str) -> Result<String> {
    let base = workspace.canonicalize()?;
    let root = base.join(".worktrees");
    let path = directory.canonicalize()?;
    if directory.is_symlink() || !cleanup::linked(&path, &root) {
        return Err("expected a registered linked worktree directly under .worktrees".into());
    }
    let slug = repo.rsplit('/').next().unwrap_or_default();
    if slug.is_empty() || matches!(slug, "." | "..") {
        return Err("invalid repository name".into());
    }
    let common = Command::new("git")
        .arg("-C")
        .arg(&path)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()?;
    if !common.status.success()
        || Path::new(std::str::from_utf8(&common.stdout)?.trim_end()).canonicalize()?
            != base.join(slug).join(".git").canonicalize()?
    {
        return Err("worktree belongs to another repository".into());
    }
    Ok(path.to_str().ok_or("invalid worktree path")?.to_owned())
}

pub(super) fn acquire(
    tx: &Transaction<'_>,
    workspace: &Path,
    key: &str,
    owner: &str,
    directory: &Path,
    now: i64,
) -> Result<Value> {
    let repo: String = tx.query_row(
        "SELECT repo FROM work WHERE key=?1 AND owner=?2 AND owner NOT IN ('resume','alexander')
         AND state IN ('ready','active','waiting','blocked')",
        [key,owner], |r|r.get(0)).optional()?.ok_or("expected open work for this owner; use build-claim for Resume")?;
    let path = checkout(workspace, directory, &repo)?;
    if tx.execute(
        "UPDATE work SET build_worktree=?2 WHERE key=?1
         AND (build_worktree IS NULL OR build_worktree=?2)
         AND NOT EXISTS (SELECT 1 FROM builder_leases b JOIN work w ON w.key=b.work_key
                         WHERE b.work_key=?1 OR w.build_worktree=?2)
         AND NOT EXISTS (SELECT 1 FROM work WHERE key<>?1 AND build_worktree=?2
             AND state IN ('candidate','ready','active','waiting','blocked'))",
        [key, &path],
    )? != 1
    {
        return Err("conflicting worktree binding or builder lease".into());
    }
    let mut lease = claim(tx, format!("worktree:{path}"), owner.to_owned(), 1800, now)?;
    lease["key"] = json!(key);
    lease["worktree"] = json!(path);
    Ok(lease)
}

pub(super) fn validate_owner(owner: &str) -> Result<()> {
    required(owner, 200)?;
    let id = owner
        .strip_prefix("chat:claude/")
        .or_else(|| owner.strip_prefix("chat:local/"))
        .unwrap_or_default();
    if id.is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err("expected a driver chat owner".into());
    }
    Ok(())
}

/// Move only named criteria, in one transaction. Do not reset gate clocks or count a move as progress.
pub(super) fn handoff(
    tx: &Transaction<'_>,
    from: &str,
    to: &str,
    keys: &[String],
    apply: bool,
    now: i64,
) -> Result<Value> {
    validate_owner(from)?;
    validate_owner(to)?;
    if from == to {
        return Err("choose a different destination".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for key in keys {
        if !seen.insert(key) {
            return Err("duplicate criterion".into());
        }
        idle(tx, from, to, key, now)?;
        let current: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM work WHERE key=?1 AND owner=?2
            AND state IN ('candidate','ready','active','waiting','blocked'))",
            [key, from],
            |r| r.get(0),
        )?;
        if !current {
            return Err("expected an open criterion assigned to the old driver".into());
        }
        if apply {
            tx.execute("UPDATE work SET owner=?2 WHERE key=?1", [key, to])?;
            // The gate trigger preserves the previous original_chat on an owner change.
            tx.execute(
                "UPDATE work SET original_chat=?2 WHERE key=?1 AND original_chat=?3",
                [key, to, from],
            )?;
        }
    }
    Ok(json!({"from":from,"to":to,"keys":keys,"applied":apply}))
}

pub(super) fn idle(tx: &Transaction<'_>, from: &str, to: &str, key: &str, now: i64) -> Result<()> {
    let busy: bool=tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM claims WHERE expires>?4 AND
             (resource IN (?1,?2,?3) OR worker IN (?1,?2) OR resource='worktree:'||(SELECT build_worktree FROM work WHERE key=?3)
              OR token IN (SELECT token FROM builder_leases WHERE work_key=?3)))
             OR EXISTS(SELECT 1 FROM receipts WHERE (target=?3 OR resource IN (?1,?2,?3)
                OR token IN (SELECT token FROM claims WHERE worker IN (?1,?2)))
              AND result IN ('pending','unknown','observing','reverting'))",
            params![from,to,key,now],|r|r.get(0))?;
    if busy {
        return Err("reconcile active claims and unresolved writes before handoff".into());
    }
    Ok(())
}
