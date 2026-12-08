//! Mechanical merge-blocker classification for the authenticated user's open PRs.
use super::{collection, encode_uuid, head_commit, head_pipelines, mine, state_name};
use crate::{pull_requests::API, runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::super::Client;

const EXCERPT_CHARS: usize = 120;
const COMMENT_FIELDS: &str = concat!(
    "pagelen=100&fields=next,values.id,values.deleted,values.content.raw,values.user.uuid,",
    "values.user.display_name,values.parent.id,values.resolution,values.inline.path,",
    "values.inline.to,values.inline.from"
);
const TASK_FIELDS: &str = "pagelen=100&fields=next,values.id,values.state,values.content.raw";
const CHECK_FIELDS: &str = concat!(
    "pagelen=100&fields=next,values.type,values.status,values.reason,",
    "values.check.kind,values.requirement.minimum_approvals"
);
const DETAIL_FIELDS: &str = concat!(
    "fields=source.branch.name,source.commit.hash,participants.approved,",
    "participants.state,participants.user.uuid"
);

pub(super) fn read(client: &Client, owner: &str, workspace: &str, max_pages: u16) -> (Value, u8) {
    let (mut listing, mut code) = mine(client, owner, workspace, max_pages);
    let open = listing["items"].as_array().cloned().unwrap_or_default();
    let mut items = Vec::new();
    for pr in &open {
        if runtime::interrupted() {
            break;
        }
        let outcome = describe(client, owner, pr, max_pages);
        let (item, partial) = outcome.unwrap_or_else(|error| {
            let repo = pr.pointer("/destination/repository/full_name");
            let item = json!({"id": pr["id"], "repo": repo, "next": null, "error": error});
            (item, true)
        });
        code |= u8::from(partial);
        items.push(item);
    }
    listing["items"] = json!(items);
    if code != 0 && listing["status"] == "complete" {
        listing["status"] = json!("partial");
    }
    (listing, code)
}

/// One PR's blocker evidence and whether any collection behind it was partial.
fn describe(
    client: &Client,
    owner: &str,
    listed: &Value,
    max_pages: u16,
) -> Result<(Value, bool), String> {
    let repo = listed
        .pointer("/destination/repository/full_name")
        .and_then(Value::as_str)
        .ok_or("Bitbucket returned a PR without a repository")?;
    let id = listed["id"]
        .as_u64()
        .ok_or("Bitbucket returned a PR without an ID")?;
    let base = format!("{API}/repositories/{repo}/pullrequests/{id}");
    let detail: Value = client.request(&format!("{base}?{DETAIL_FIELDS}"))?;
    let head = head_commit(client, repo, id, &detail)?;
    let mut partial = false;
    let mut gather = |section: &str, query: &str| -> Result<Vec<Value>, String> {
        let (result, _) = collection(
            client,
            &format!("{base}/{section}"),
            query,
            max_pages,
            |_| Ok(true),
        );
        match result["status"].as_str() {
            Some("complete") => {}
            Some("partial") => partial = true,
            _ => return Err(format!("cannot read {section}: {}", result["error"])),
        }
        Ok(result["items"].as_array().cloned().unwrap_or_default())
    };
    let comments = gather("comments", COMMENT_FIELDS)?;
    let tasks = gather("tasks", TASK_FIELDS)?;
    let checks = gather("mergeability/checks", CHECK_FIELDS)?;
    let (ci, failed_steps, build) = ci(client, repo, id, &head)?;
    // Code Insights findings are a separate API; a refusal is reported, not dropped.
    let (reports, reports_error, open_findings) = match reports(client, repo, &head, max_pages) {
        Ok((reports, open, complete)) => {
            partial |= !complete;
            (reports, Value::Null, open)
        }
        Err(error) => {
            partial = true;
            (Vec::new(), json!(error), 0)
        }
    };
    let unaddressed = unaddressed(&comments, owner);
    let open_tasks: Vec<Value> = tasks
        .iter()
        .filter(|task| task["state"] == "UNRESOLVED")
        .map(|task| json!({"id": task["id"], "excerpt": excerpt(&task["content"]["raw"])}))
        .collect();
    let participants = detail["participants"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let others = || {
        participants
            .iter()
            .filter(|p| p.pointer("/user/uuid").and_then(Value::as_str) != Some(owner))
    };
    let approvals = others().filter(|p| p["approved"] == true).count();
    let changes_requested = others()
        .filter(|p| p["state"] == "changes_requested")
        .count();
    let required = checks
        .iter()
        .find(|check| check.pointer("/check/kind") == Some(&json!("minimum_approvals")))
        .and_then(|check| check.pointer("/requirement/minimum_approvals")?.as_u64())
        .unwrap_or(1);
    // Bitbucket reports a clean merge as reason "clean"; any other failed check is a conflict.
    let conflict = checks
        .iter()
        .find(|check| check["type"] == "git_mergeability_check")
        .and_then(
            |check| match (check["reason"].as_str(), check["status"].as_str()) {
                (Some("clean"), _) => Some(false),
                (_, Some("FAILED")) => Some(true),
                _ => None,
            },
        );
    let next = if ci == "red" {
        "fix-ci"
    } else if conflict == Some(true) {
        "resolve-conflict"
    } else if !unaddressed.is_empty() || !open_tasks.is_empty() || open_findings > 0 {
        "address-comments"
    } else if (approvals as u64) < required || changes_requested > 0 {
        "await-approval"
    } else {
        "ready-to-queue"
    };
    let item = json!({
        "id": id,
        "repo": repo,
        "head": head,
        "branch": detail.pointer("/source/branch/name"),
        "queued": listed["queued"],
        "draft": listed["draft"],
        "ci": ci,
        "build": build,
        "failed_steps": failed_steps,
        "unaddressed": unaddressed,
        "open_tasks": open_tasks,
        "reports": reports,
        "reports_error": reports_error,
        "conflict": conflict,
        "approvals": approvals,
        "approvals_required": required,
        "changes_requested": changes_requested,
        "next": next,
        "partial": partial,
    });
    Ok((item, partial))
}

/// The state of the newest pipeline for the head commit, with its failed step names.
fn ci(
    client: &Client,
    repo: &str,
    id: u64,
    head: &str,
) -> Result<(&'static str, Vec<Value>, Value), String> {
    let (pipelines, _) = head_pipelines(client, repo, id, head)?;
    let Some(latest) = pipelines.first() else {
        return Ok(("none", Vec::new(), Value::Null));
    };
    let state = match state_name(latest).as_str() {
        "COMPLETED/SUCCESSFUL" => "green",
        done if done.starts_with("COMPLETED/") => "red",
        _ => "running",
    };
    let mut failed = Vec::new();
    if state != "green" {
        let uuid = latest["uuid"]
            .as_str()
            .ok_or("Bitbucket returned a pipeline without a uuid")?;
        let steps: Value = client.request(&format!(
            "{API}/repositories/{repo}/pipelines/{}/steps/?pagelen=100&fields=next,values.name,values.state",
            encode_uuid(uuid)
        ))?;
        for step in steps["values"].as_array().into_iter().flatten() {
            let step_state = state_name(step);
            if step_state.ends_with("/FAILED") || step_state.ends_with("/ERROR") {
                failed.push(step["name"].clone());
            }
        }
    }
    Ok((state, failed, latest["build_number"].clone()))
}

/// Failed or flagged Code Insights reports on the head commit, with their open annotations.
fn reports(
    client: &Client,
    repo: &str,
    head: &str,
    max_pages: u16,
) -> Result<(Vec<Value>, usize, bool), String> {
    let base = format!("{API}/repositories/{repo}/commit/{head}/reports");
    let (listing, _) = collection(
        client,
        &base,
        "pagelen=50&fields=next,values.uuid,values.title,values.result",
        max_pages,
        |_| Ok(true),
    );
    if listing["status"] == "failed" {
        return Err(format!(
            "cannot read Code Insights reports: {}",
            listing["error"]
        ));
    }
    let mut complete = listing["status"] == "complete";
    let (mut found, mut open) = (Vec::new(), 0);
    for report in listing["items"].as_array().into_iter().flatten() {
        let uuid = report["uuid"]
            .as_str()
            .ok_or("Bitbucket returned a report without a uuid")?;
        let (annotations, _) = collection(
            client,
            &format!("{base}/{}/annotations", encode_uuid(uuid)),
            "pagelen=100&fields=next,values.summary,values.path,values.line,values.severity,values.result",
            max_pages,
            |_| Ok(true),
        );
        if annotations["status"] == "failed" {
            return Err(format!(
                "cannot read report annotations: {}",
                annotations["error"]
            ));
        }
        complete &= annotations["status"] == "complete";
        // The reporter's own verdict decides: passed and ignored annotations are dropped, skipped
        // ones are listed as non-blocking, and any other result (or none) blocks.
        let flagged: Vec<Value> = annotations["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| !matches!(a["result"].as_str(), Some("PASSED" | "IGNORED")))
            .map(|a| {
                json!({
                    "summary": excerpt(&a["summary"]),
                    "path": a["path"],
                    "line": a["line"],
                    "severity": a["severity"],
                    "result": a["result"],
                    "blocking": a["result"].as_str() != Some("SKIPPED"),
                })
            })
            .collect();
        open += flagged.iter().filter(|a| a["blocking"] == true).count();
        if report["result"] == "FAILED" || !flagged.is_empty() {
            found.push(json!({"title": report["title"], "result": report["result"], "annotations": flagged}));
        }
    }
    Ok((found, open, complete))
}

fn excerpt(raw: &Value) -> String {
    let flat = raw
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= EXCERPT_CHARS {
        return flat;
    }
    format!(
        "{}…",
        flat.chars().take(EXCERPT_CHARS - 1).collect::<String>()
    )
}

/// Comments by others in unresolved threads with no later reply by the PR author.
fn unaddressed(comments: &[Value], author: &str) -> Vec<Value> {
    let by_id: BTreeMap<u64, &Value> = comments
        .iter()
        .filter_map(|c| Some((c["id"].as_u64()?, c)))
        .collect();
    let root_of = |comment: &Value| {
        let mut id = comment["id"].as_u64().unwrap_or_default();
        // Bounded so a cyclic parent chain cannot hang the read.
        for _ in 0..comments.len() {
            match by_id
                .get(&id)
                .and_then(|c| c.pointer("/parent/id")?.as_u64())
            {
                Some(parent) if by_id.contains_key(&parent) => id = parent,
                _ => break,
            }
        }
        id
    };
    let live = |c: &&Value| c["deleted"] != true;
    let is_author = |c: &Value| c.pointer("/user/uuid").and_then(Value::as_str) == Some(author);
    // Comment ids grow with creation time, so a larger ID is a later reply.
    let mut last_reply: BTreeMap<u64, u64> = BTreeMap::new();
    for c in comments.iter().filter(live).filter(|c| is_author(c)) {
        let (root, id) = (root_of(c), c["id"].as_u64().unwrap_or_default());
        let last = last_reply.entry(root).or_default();
        *last = (*last).max(id);
    }
    comments
        .iter()
        .filter(live)
        .filter(|c| !is_author(c))
        .filter_map(|c| {
            let (id, root) = (c["id"].as_u64()?, root_of(c));
            let resolved = !by_id.get(&root).map_or(&Value::Null, |r| &r["resolution"]).is_null();
            if resolved || last_reply.get(&root).is_some_and(|last| *last > id) {
                return None;
            }
            let mut item = json!({
                "id": id,
                "thread": root,
                "author": c.pointer("/user/display_name").and_then(Value::as_str).unwrap_or("unknown"),
                "excerpt": excerpt(&c["content"]["raw"]),
            });
            if let Some(path) = c.pointer("/inline/path") {
                item["path"] = path.clone();
                item["line"] = c.pointer("/inline/to").filter(|v| !v.is_null())
                    .or_else(|| c.pointer("/inline/from")).cloned().unwrap_or(Value::Null);
            }
            Some(item)
        })
        .collect()
}
