//! Worktree retirement from positive evidence, never from age: ledger state, a settled pull request, or merged content.

use super::Result;
use crate::pull_requests::read::{BranchLookup, BranchState};
use rusqlite::{params, Connection};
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
fn settled_pr(conn: &Connection, resource: &str) -> Option<String> {
    conn.query_row(
        "SELECT key FROM work WHERE substr(key,1,length(?1)+1)=?1||':'
         AND ((key=?1||':merge' AND state='verified')
           OR (state='canceled' AND (evidence LIKE 'merged: %' OR evidence LIKE 'closed: %')))
         LIMIT 1",
        params![resource],
        |r| r.get(0),
    )
    .ok()
}

pub(super) fn retire_candidates(conn: &Connection, workspace: &Path) -> Result<Value> {
    let root = workspace.canonicalize()?.join(".worktrees");
    let busy = process_directories()?;
    let mut rows = conn.prepare(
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
    let mut kept: BTreeMap<String, u32> = BTreeMap::new();
    let unbound = unbound_worktrees(&root, &by_path);
    for (path, items) in by_path {
        let directory = Path::new(&path);
        let pr = items.iter().find_map(|item| {
            let settled = settled_pr(conn, &pr_resource(&item.key)?)?;
            Some(format!("pull request settled by {settled}"))
        });
        let terminal = items.iter().all(|item| !item.open).then(|| {
            let item = &items[0];
            format!("criterion {} is {}", item.key, item.state)
        });
        let reason = if !directory.starts_with(&root) || !directory.join(".git").is_file() {
            "not a linked worktree under the workspace".to_owned()
        } else if busy.iter().any(|cwd| Path::new(cwd).starts_with(directory)) {
            "a local process is using it".to_owned()
        } else if let Some(held) = held(directory) {
            held
        } else if let Some(evidence) = pr.or(terminal) {
            candidates.push(json!({"path":path,"evidence":evidence}));
            continue;
        } else {
            "criterion still open".to_owned()
        };
        *kept.entry(reason).or_default() += 1;
    }
    let mut lookup = Lookup::default();
    for path in unbound {
        let directory = Path::new(&path);
        let reason = if !directory.join(".git").is_file() {
            "not a linked worktree under the workspace".to_owned()
        } else if busy.iter().any(|cwd| Path::new(cwd).starts_with(directory)) {
            "a local process is using it".to_owned()
        } else if let Some(lock) = locked(directory) {
            lock
        } else if let Some(id) = reviewed_pr(directory) {
            // A review checkout only ever holds scratch, so its local files go with it.
            match lookup.review(directory, id) {
                Ok(evidence) => {
                    candidates.push(json!({"path":path,"evidence":evidence,"discard_local":true}));
                    continue;
                }
                Err(reason) => reason.to_owned(),
            }
        } else if let Some(held) = held(directory) {
            held
        } else {
            match lookup.assess(directory) {
                Ok(evidence) => {
                    candidates.push(json!({"path":path,"evidence":evidence}));
                    continue;
                }
                Err(reason) => reason.to_owned(),
            }
        };
        *kept.entry(reason).or_default() += 1;
    }
    Ok(
        json!({"count":candidates.len(),"candidates":candidates,"kept":kept,"lookup_errors":lookup.errors}),
    )
}

/// Directories under the workspace the ledger never bound through build-start.
fn unbound_worktrees(root: &Path, bound: &BTreeMap<String, Vec<Item>>) -> Vec<String> {
    let known: BTreeSet<&Path> = bound.keys().map(|path| Path::new(path.as_str())).collect();
    let mut paths: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .filter(|path| !known.contains(path.as_path()))
        .filter_map(|path| path.to_str().map(str::to_owned))
        .collect();
    paths.sort();
    paths
}

/// Why `git worktree clean` would refuse the worktree: a git lock or local changes.
fn held(directory: &Path) -> Option<String> {
    locked(directory).or_else(|| {
        git_text(directory, &["status", "--porcelain"])
            .is_some_and(|status| !status.is_empty())
            .then(|| "uncommitted changes".to_owned())
    })
}

fn locked(directory: &Path) -> Option<String> {
    let git_dir = git_text(directory, &["rev-parse", "--absolute-git-dir"])?;
    let reason = std::fs::read_to_string(Path::new(&git_dir).join("locked")).ok()?;
    let reason = crate::presentation::safe_text(reason.trim());
    Some(if reason.is_empty() {
        "locked".to_owned()
    } else {
        format!("locked: {reason}")
    })
}

/// The pull request a Review lane checkout (`<repo>-review-<id>`, detached HEAD) was made for.
fn reviewed_pr(directory: &Path) -> Option<u64> {
    let name = directory.file_name()?.to_str()?;
    let id = review_id(name)?;
    git_text(directory, &["symbolic-ref", "-q", "HEAD"])
        .is_none()
        .then_some(id)
}

fn review_id(name: &str) -> Option<u64> {
    let (_, id) = name.rsplit_once("-review-")?;
    id.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| id.parse().ok())
        .flatten()
        .filter(|id| *id > 0)
}

fn git(directory: &Path, args: &[&str]) -> Option<std::process::Output> {
    Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(directory)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()
}

fn git_text(directory: &Path, args: &[&str]) -> Option<String> {
    let output = git(directory, args).filter(|output| output.status.success())?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Whether HEAD is reachable from `revision`; None when git cannot say.
fn contained_in(directory: &Path, revision: &str) -> Option<bool> {
    let status = git(
        directory,
        &["merge-base", "--is-ancestor", "HEAD", revision],
    )?
    .status;
    match status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

/// Whether the branch ever carried work of its own: a reflog entry past its creation,
/// or an upstream other than the default branch.
fn had_own_work(directory: &Path, branch: &str, default: &str) -> bool {
    let upstream = git_text(directory, &["config", &format!("branch.{branch}.merge")]);
    if upstream.is_some_and(|merge| {
        let name = merge
            .strip_prefix("refs/heads/")
            .unwrap_or(&merge)
            .to_owned();
        default.rsplit('/').next() != Some(name.as_str())
    }) {
        return true;
    }
    git_text(
        directory,
        &[
            "reflog",
            "show",
            "--format=%gs",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_some_and(|log| log.lines().any(|line| !line.starts_with("branch: Created")))
}

/// `workspace/slug` of a Bitbucket origin remote.
fn bitbucket_repository(url: &str) -> Option<String> {
    let rest = url.split_once("bitbucket.org")?.1;
    let rest = rest.trim_start_matches([':', '/']).trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (workspace, slug) = rest.split_once('/')?;
    (!slug.contains('/')).then(|| format!("{workspace}/{slug}"))
}

#[derive(Default)]
struct Lookup {
    client: Option<std::result::Result<BranchLookup, String>>,
    errors: BTreeSet<String>,
}

impl Lookup {
    /// Positive evidence for an unbound worktree, or the reason it is kept.
    fn assess(&mut self, directory: &Path) -> std::result::Result<String, &'static str> {
        match git_text(directory, &["status", "--porcelain"]) {
            Some(status) if status.is_empty() => {}
            Some(_) => return Err("uncommitted changes"),
            None => return Err(self.failed("git status failed")),
        }
        let Some(branch) = git_text(directory, &["symbolic-ref", "-q", "--short", "HEAD"]) else {
            return Err("detached HEAD");
        };
        let default = git_text(
            directory,
            &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
        )
        .unwrap_or_else(|| "origin/main".into());
        let contained = contained_in(directory, &default) == Some(true);
        if contained && had_own_work(directory, &branch, &default) {
            return Ok(format!("branch {branch} is contained in {default}"));
        }
        let Some(repository) = git_text(directory, &["remote", "get-url", "origin"])
            .as_deref()
            .and_then(bitbucket_repository)
        else {
            return Err(if contained {
                "no own commits"
            } else {
                "no pull-request lookup for this remote"
            });
        };
        let client = self
            .client
            .get_or_insert_with(BranchLookup::connect)
            .as_ref()
            .map_err(Clone::clone);
        let state = client.and_then(|client| client.state(&repository, &branch));
        match state {
            Err(error) => Err(self.failed(&error)),
            Ok(BranchState::None) if contained => Err("no own commits"),
            Ok(BranchState::None) => Err("no settled pull request and not in the default branch"),
            Ok(BranchState::Open) => Err("pull request still open"),
            Ok(BranchState::Settled { id, state, head }) => match contained_in(directory, &head) {
                Some(true) => Ok(format!("pull request {repository}/{id} is {state}")),
                Some(false) => Err("commits newer than the settled pull request"),
                None => Err("settled pull request head is not in the local clone"),
            },
        }
    }

    /// Positive evidence that a review checkout's pull request is settled.
    fn review(&mut self, directory: &Path, id: u64) -> std::result::Result<String, &'static str> {
        let Some(repository) = git_text(directory, &["remote", "get-url", "origin"])
            .as_deref()
            .and_then(bitbucket_repository)
        else {
            return Err("no pull-request lookup for this remote");
        };
        let client = self
            .client
            .get_or_insert_with(BranchLookup::connect)
            .as_ref()
            .map_err(Clone::clone);
        match client.and_then(|client| client.pull_request_state(&repository, id)) {
            Err(error) => Err(self.failed(&error)),
            Ok(state) if state == "OPEN" => Err("review of an open pull request"),
            Ok(state) => Ok(format!(
                "reviewed pull request {repository}/{id} is {}",
                state.to_lowercase()
            )),
        }
    }

    fn failed(&mut self, error: &str) -> &'static str {
        if self.errors.len() < 5 {
            self.errors.insert(crate::presentation::safe_text(error));
        }
        "pull-request lookup failed"
    }
}

#[cfg(test)]
mod tests {
    use super::{bitbucket_repository, review_id};

    #[test]
    fn review_checkouts_name_their_pull_request() {
        assert_eq!(review_id("alta-review-9378"), Some(9378));
        assert_eq!(review_id("alta-contrib-review-6911"), Some(6911));
        for name in [
            "alta-review-9378-fix",
            "alta-review-",
            "alta-review-0",
            "alta-fix",
        ] {
            assert_eq!(review_id(name), None, "{name}");
        }
    }

    #[test]
    fn bitbucket_remotes_name_their_repository() {
        for url in [
            "ssh://git@bitbucket.org/atlassian/alta.git",
            "git@bitbucket.org:atlassian/alta.git",
            "https://bitbucket.org/atlassian/alta",
        ] {
            assert_eq!(bitbucket_repository(url).as_deref(), Some("atlassian/alta"));
        }
        assert_eq!(bitbucket_repository("git@github.com:o/r.git"), None);
    }
}
