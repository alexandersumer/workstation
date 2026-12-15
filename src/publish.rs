//! Direct-to-main publishing for this repository.
//!
//! Only the publisher can push to main. Task worktrees can integrate concurrent
//! commits before pushing. The primary checkout only ever fast-forwards.
use crate::error::Result;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const REMOTE: &str = "origin";
const REMOTE_REF: &str = "refs/heads/main";
const TRACKING_REF: &str = "refs/remotes/origin/main";
/// Set by `publish` on its own push so the hook can tell it from a bare `git push`.
const PUBLISH_MARKER: &str = "WORKSTATION_TOOLS_PUBLISH";
/// The push landed, but the canonical checkout could not follow it.
const UNSYNCHRONIZED: u8 = 3;
const IN_PROGRESS: &[(&str, &str)] = &[
    ("MERGE_HEAD", "merge"),
    ("CHERRY_PICK_HEAD", "cherry-pick"),
    ("REVERT_HEAD", "revert"),
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase"),
    ("BISECT_LOG", "bisect"),
];

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|err| format!("cannot run git {}: {err}", args.join(" ")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn is_ancestor(dir: &Path, ancestor: &str, descendant: &str) -> bool {
    git(dir, &["merge-base", "--is-ancestor", ancestor, descendant]).is_ok()
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

fn current_worktree() -> Result<PathBuf> {
    let cwd =
        std::env::current_dir().map_err(|err| format!("cannot read current directory: {err}"))?;
    git(&cwd, &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .map_err(|_| "publish must run inside a checkout of this repository".to_owned())
}

/// Names the Git operation a checkout is in the middle of, if any.
fn operation_in_progress(dir: &Path) -> Result<Option<&'static str>> {
    for (marker, name) in IN_PROGRESS {
        let path = git(dir, &["rev-parse", "--git-path", marker])?;
        if dir.join(path).exists() {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

fn tracked_changes(dir: &Path) -> Result<bool> {
    git(dir, &["status", "--porcelain", "--untracked-files=no"]).map(|status| !status.is_empty())
}

fn check_ready(worktree: &Path) -> Result<()> {
    if let Some(operation) = operation_in_progress(worktree)? {
        return Err(format!(
            "a {operation} is in progress here; finish or abort it before publishing"
        ));
    }
    if tracked_changes(worktree)? {
        return Err(
            "this checkout has uncommitted tracked changes; commit or discard them before publishing"
                .into(),
        );
    }

    Ok(())
}

fn fetch_main(worktree: &Path) -> Result<String> {
    git(
        worktree,
        &[
            "fetch",
            "--quiet",
            "--no-write-fetch-head",
            REMOTE,
            &format!("{REMOTE_REF}:{TRACKING_REF}"),
        ],
    )
    .map_err(|reason| format!("cannot fetch {REMOTE}/main: {reason}"))?;
    git(worktree, &["rev-parse", "--verify", TRACKING_REF])
}

fn integrate_main(worktree: &Path, tip: &str) -> Result<()> {
    // Stream validation output. Leave conflicts in the task checkout.
    let status = Command::new("git")
        .args([
            "merge",
            "--no-ff",
            "--no-edit",
            "--no-overwrite-ignore",
            tip,
        ])
        .current_dir(worktree)
        .status()
        .map_err(|err| format!("cannot merge {REMOTE}/main: {err}"))?;
    if !status.success() {
        return Err("Integration stopped. Check git status and the merge output before resuming ./task finish.".into());
    }
    check_ready(worktree)
}

fn publish(worktree: &Path, integrate: bool) -> Result<String> {
    check_ready(worktree)?;
    let mut head = git(worktree, &["rev-parse", "--verify", "HEAD"])?;
    let mut tip = fetch_main(worktree)?;
    if is_ancestor(worktree, &head, &tip) {
        println!(
            "Nothing to publish: {} is already in {REMOTE}/main.",
            short(&head)
        );
        return Ok(tip);
    }
    let mut retries = if integrate { 2 } else { 0 };
    loop {
        if !is_ancestor(worktree, &tip, &head) {
            if !integrate {
                return Err(format!(
                    "{REMOTE}/main advanced to {} and is not in this checkout. Integrate it here (`git merge {REMOTE}/main`), rerun the affected checks, then publish again.",
                    short(&tip)
                ));
            }
            integrate_main(worktree, &tip)?;
            head = git(worktree, &["rev-parse", "--verify", "HEAD"])?;
        }
        let push = Command::new("git")
            .args(["push", REMOTE, &format!("{head}:{REMOTE_REF}")])
            .current_dir(worktree)
            .env(PUBLISH_MARKER, "1")
            .output()
            .map_err(|err| format!("cannot run git push: {err}"))?;

        // A lost push response or a second publisher can obscure a successful
        // push. Verify inclusion without writing an old SHA over a newer tip.
        let latest = fetch_main(worktree)?;
        if is_ancestor(worktree, &head, &latest) {
            println!(
                "Published {} to {REMOTE}/main (remote tip verified).",
                short(&head)
            );
            return Ok(latest);
        }
        if push.status.success() || !is_ancestor(worktree, &tip, &latest) {
            return Err(format!("{REMOTE}/main does not contain {} after the push. Inspect the remote before retrying.", short(&head)));
        }
        if latest == tip || retries == 0 {
            return Err(format!(
                "{REMOTE} rejected the push. Inspect the error before retrying.\n{}",
                String::from_utf8_lossy(&push.stderr).trim()
            ));
        }
        retries -= 1;
        tip = latest;
    }
}

pub(crate) fn publish_command(args: &[String]) -> Result<ExitCode> {
    let integrate = match args {
        [] => false,
        [flag] if flag == "--integrate" => true,
        _ => return Err("Usage: workstation-tools publish [--integrate]".into()),
    };
    let worktree = current_worktree()?;
    if integrate
        && (!worktree.join(".git").is_file()
            || git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"])? != "HEAD"
            || git(&worktree, &["config", "--get", "core.hooksPath"])? != ".githooks")
    {
        return Err(
            "Automatic integration requires a detached task worktree with tracked hooks.".into(),
        );
    }
    if git(&worktree, &["remote", "get-url", "--push", "--all", REMOTE])?
        != git(&worktree, &["remote", "get-url", REMOTE])?
    {
        return Err("Expected one matching fetch and push URL for origin.".into());
    }
    let tip = publish(&worktree, integrate)?;
    match synchronize_canonical(&worktree, &tip) {
        Ok(outcome) => {
            println!("{outcome}");
            if !integrate {
                println!(
                    "Verify hosted checks for the task commit before reporting the work as done."
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(reason) => {
            eprintln!(
                "{REMOTE}/main is at {}, but the canonical checkout was NOT synchronized: {reason}. Leave its local work intact and report this.",
                short(&tip)
            );
            Ok(ExitCode::from(UNSYNCHRONIZED))
        }
    }
}

/// Fast-forwards the primary checkout to `tip`, only when nothing local is at stake.
fn synchronize_canonical(worktree: &Path, tip: &str) -> Result<String> {
    let listing = git(worktree, &["worktree", "list", "--porcelain"])?;
    let canonical = listing
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .ok_or("cannot find the primary checkout")?;
    let label = canonical.display();
    if listing.lines().nth(1) == Some("bare") {
        return Err(format!("{label} is a bare repository"));
    }
    let branch = git(&canonical, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map_err(|_| format!("{label} has a detached HEAD"))?;
    if branch != "main" {
        return Err(format!("{label} is on {branch}, not main"));
    }
    if let Some(operation) = operation_in_progress(&canonical)? {
        return Err(format!("{label} has a {operation} in progress"));
    }
    if tracked_changes(&canonical)? {
        return Err(format!("{label} has uncommitted tracked changes"));
    }
    let head = git(&canonical, &["rev-parse", "--verify", "HEAD"])?;
    if head == tip {
        return Ok(format!(
            "Canonical checkout {label} already matches {REMOTE}/main."
        ));
    }
    if !is_ancestor(&canonical, &head, tip) {
        return Err(format!(
            "{label} has local commits that are not in {REMOTE}/main"
        ));
    }
    git(
        &canonical,
        &[
            "merge",
            "--quiet",
            "--ff-only",
            "--no-overwrite-ignore",
            tip,
        ],
    )
    .map_err(|reason| format!("{label} could not fast-forward: {reason}"))?;
    Ok(format!(
        "Canonical checkout {label} fast-forwarded to {}.",
        short(tip)
    ))
}

/// Git's pre-push hook: `<remote name> <remote url>` as arguments and one
/// `<local ref> <local sha> <remote ref> <remote sha>` line per pushed ref.
pub(crate) fn pre_push_command(args: &[String]) -> Result<()> {
    let [name, url] = args else {
        return Err("usage: workstation-tools pre-push REMOTE_NAME REMOTE_URL".into());
    };
    let cwd =
        std::env::current_dir().map_err(|err| format!("cannot read current directory: {err}"))?;
    let canonical_url = git(&cwd, &["remote", "get-url", "--push", REMOTE]).ok();
    if name != REMOTE && canonical_url.as_deref() != Some(url.as_str()) {
        return Ok(());
    }
    let mut updates = String::new();
    std::io::stdin()
        .read_to_string(&mut updates)
        .map_err(|err| format!("cannot read pushed refs: {err}"))?;
    let rule = format!(
        "This repository publishes directly to {REMOTE}/main with `cargo run -- publish`; it has no branches or pull requests on {REMOTE}."
    );
    let mut pushing = false;
    for update in updates.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<_> = update.split_whitespace().collect();
        let [_, local, remote_ref, remote] = fields[..] else {
            return Err(format!("unexpected pre-push input: {update}"));
        };
        let absent = |commit: &str| commit.bytes().all(|byte| byte == b'0');
        if remote_ref != REMOTE_REF {
            return Err(format!("refusing to push {remote_ref}. {rule}"));
        }
        if absent(local) {
            return Err(format!("refusing to delete {REMOTE}/main. {rule}"));
        }
        if !absent(remote) && !is_ancestor(&cwd, remote, local) {
            return Err(format!(
                "refusing a push that is not a fast-forward of {REMOTE}/main; never force-push. Fetch, integrate, revalidate, then publish again. {rule}"
            ));
        }
        pushing = true;
    }
    if pushing && std::env::var(PUBLISH_MARKER).as_deref() != Ok("1") {
        return Err(format!(
            "refusing a bare `git push`. Run `cargo run -- publish` instead: it pushes this fast-forward, verifies the remote tip, and fast-forwards the canonical checkout. {rule}"
        ));
    }
    Ok(())
}
