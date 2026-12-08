//! Worktree retirement from positive ledger evidence, never from age.

use super::Result;
use rusqlite::{params, Transaction};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};

/// Working directories of every process, read once; an unreadable table must not clear anything.
fn process_directories() -> Result<BTreeSet<String>> {
    let output = Command::new("lsof")
        .args(["-F", "n", "-d", "cwd"])
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() && output.stdout.is_empty() {
        return Err("cannot read process working directories".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix('n').map(str::to_owned))
        .collect())
}

fn pr_resource(key: &str) -> Option<String> {
    let rest = key.strip_prefix("pr:")?;
    let (resource, _) = rest.split_once(':').unwrap_or((rest, ""));
    Some(format!("pr:{resource}"))
}

struct Item {
    key: String,
    state: String,
    open: bool,
}

/// Why a PR's worktrees are done: its merge check verified, or a provider readback closed its asks.
fn settled_pr(tx: &Transaction<'_>, resource: &str) -> Option<String> {
    tx.query_row(
        "SELECT key FROM work WHERE substr(key,1,length(?1)+1)=?1||':'
         AND ((key=?1||':merge' AND state='verified')
           OR (state='canceled' AND (evidence LIKE 'merged: %' OR evidence LIKE 'closed: %')))
         LIMIT 1",
        params![resource],
        |r| r.get(0),
    )
    .ok()
}

pub(super) fn retire_candidates(tx: &Transaction<'_>, workspace: &Path) -> Result<Value> {
    let root = workspace.canonicalize()?.join(".worktrees");
    let busy = process_directories()?;
    let mut rows = tx.prepare(
        "SELECT build_worktree,key,state,state IN ('candidate','ready','active','waiting','blocked')
         FROM work WHERE build_worktree IS NOT NULL ORDER BY build_worktree,key",
    )?;
    let mut by_path: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for row in rows.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Item {
                key: r.get(1)?,
                state: r.get(2)?,
                open: r.get(3)?,
            },
        ))
    })? {
        let (path, item) = row?;
        by_path.entry(path).or_default().push(item);
    }
    let mut candidates = Vec::new();
    let mut kept: BTreeMap<&str, u32> = BTreeMap::new();
    for (path, items) in by_path {
        let directory = Path::new(&path);
        let pr = items.iter().find_map(|item| {
            let settled = settled_pr(tx, &pr_resource(&item.key)?)?;
            Some(format!("pull request settled by {settled}"))
        });
        let terminal = items.iter().all(|item| !item.open).then(|| {
            let item = &items[0];
            format!("criterion {} is {}", item.key, item.state)
        });
        let reason = if !directory.starts_with(&root) || !directory.join(".git").is_file() {
            "not a linked worktree under the workspace"
        } else if busy.iter().any(|cwd| Path::new(cwd).starts_with(directory)) {
            "a local process is using it"
        } else if let Some(evidence) = pr.or(terminal) {
            candidates.push(json!({"path":path,"evidence":evidence}));
            continue;
        } else {
            "criterion still open"
        };
        *kept.entry(reason).or_default() += 1;
    }
    Ok(json!({"count":candidates.len(),"candidates":candidates,"kept":kept}))
}
