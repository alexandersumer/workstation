//! Mechanical merge-blocker classification for the authenticated user's open PRs.
use super::{collection, encode_uuid, head_commit, head_pipelines, mine, state_name};
use crate::{pull_requests::API, runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::super::Client;

const EXCERPT_CHARS: usize = 120;
/// Authors whose top-level comments are informational, so their threads never block. Matched
/// case-insensitively on display name or nickname. `ai-review-bot` also posts actionable findings,
/// so only its decision summary (marked by `ORCHESTRATOR_DECISION`) is informational.
const INFORMATIONAL_AUTHORS: [&str; 3] = [
    "bitbucket pipelines",
    "trust greenlight",
    "obsidian-owner-bot",
];
const ORCHESTRATOR_REPORT: &str = "Review Orchestrator decision";
const ESCALATION: &str = "escalate to human review";
const REVIEW_BOT: &str = "ai-review-bot";
const ORCHESTRATOR_DECISION: &str = "[review-orchestrator-decision]";
const COMMENT_FIELDS: &str = concat!(
    "pagelen=100&fields=next,values.id,values.deleted,values.content.raw,values.user.uuid,",
    "values.user.display_name,values.user.nickname,values.parent.id,values.resolution,values.inline.path,",
    "values.inline.to,values.inline.from"
);
const TASK_FIELDS: &str = "pagelen=100&fields=next,values.id,values.state,values.content.raw";
const CHECK_FIELDS: &str = concat!(
    "pagelen=100&fields=next,values.type,values.status,values.reason,",
    "values.blocking,values.check.kind,values.check.name,values.check.id,values.requirement.minimum_approvals"
);
const DETAIL_FIELDS: &str = concat!(
    "fields=source.branch.name,source.commit.hash,participants.approved,",
    "participants.state,participants.user.uuid,participants.user.display_name,",
    "participants.user.nickname"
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
    let participants = detail["participants"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let others = || {
        participants
            .iter()
            .filter(|p| p.pointer("/user/uuid").and_then(Value::as_str) != Some(owner))
    };
    let approvers: Vec<&str> = others()
        .filter(|p| p["approved"] == true)
        .filter_map(|p| p.pointer("/user/uuid")?.as_str())
        .collect();
    let required = checks
        .iter()
        .find(|check| check.pointer("/check/kind") == Some(&json!("minimum_approvals")))
        .and_then(|check| check.pointer("/requirement/minimum_approvals")?.as_u64())
        .unwrap_or(1);
    let human_approvals = others()
        .filter(|p| p["approved"] == true)
        .filter(|p| !bot(p.get("user").unwrap_or(&Value::Null)))
        .count() as u64;
    let escalation_cleared = human_approvals >= required;
    // Code Insights findings are a separate API; a refusal is reported, not dropped.
    let (reports, reports_error, open_findings) =
        match reports(client, repo, &head, max_pages, escalation_cleared) {
            Ok((reports, open, complete)) => {
                partial |= !complete;
                (reports, Value::Null, open)
            }
            Err(error) => {
                partial = true;
                (Vec::new(), json!(error), 0)
            }
        };
    let open_tasks: Vec<Value> = tasks
        .iter()
        .filter(|task| task["state"] == "UNRESOLVED")
        .map(|task| json!({"id": task["id"], "excerpt": excerpt(&task["content"]["raw"])}))
        .collect();
    let unaddressed = unaddressed(&comments, owner, &approvers);
    let approvals = approvers.len();
    let changes_requested = others()
        .filter(|p| p["state"] == "changes_requested")
        .count();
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
    // Preserve the provider's blocking decision. A failed optional check is not a hold.
    let blocking_checks: Vec<_> = checks.iter().filter(|c| c["blocking"] == true).collect();
    let next = next_step(&Evidence {
        provider_blocked: !blocking_checks.is_empty(),
        ci,
        conflict: conflict == Some(true),
        comments_open: !unaddressed.is_empty(),
        required_changes: !open_tasks.is_empty() || open_findings > 0,
        approved: approvals as u64 >= required && changes_requested == 0,
    });
    let blocker_key = blocker_key(
        &head,
        &unaddressed,
        &failed_steps,
        &tasks,
        conflict,
        &reports,
        &blocking_checks,
    );
    let item = json!({
        "id": id,
        "repo": repo,
        "head": head,
        "blocker_key": blocker_key,
        "branch": detail.pointer("/source/branch/name"),
        "queued": listed["queued"],
        "draft": listed["draft"],
        "ci": ci,
        "build": build,
        "failed_steps": failed_steps,
        "unaddressed": unaddressed,
        "open_tasks": open_tasks,
        "blocking_checks":blocking_checks,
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

/// What decides a PR's `next` value.
struct Evidence {
    ci: &'static str,
    conflict: bool,
    comments_open: bool,
    required_changes: bool,
    provider_blocked: bool,
    approved: bool,
}

/// The first blocker that applies. A running CI is a wait, below the blockers that need work, so
/// a PR is only `ready-to-queue` once nothing is open and its CI is not still running.
fn next_step(evidence: &Evidence) -> &'static str {
    if evidence.ci == "red" {
        "fix-ci"
    } else if evidence.conflict {
        "resolve-conflict"
    } else if evidence.required_changes {
        "address-comments"
    } else if evidence.provider_blocked && evidence.ci != "running" && evidence.approved {
        "check-merge-gates"
    } else if evidence.comments_open {
        // Last speaker is a discovery signal. Only a full thread read can establish actionability.
        "review-comments"
    } else if evidence.ci == "running" {
        "await-ci"
    } else if !evidence.approved {
        "await-approval"
    } else {
        "ready-to-queue"
    }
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
    escalation_cleared: bool,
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
        let flagged = flag_annotations(&report["title"], &annotations["items"], escalation_cleared);
        open += flagged.iter().filter(|a| a["blocking"] == true).count();
        if report["result"] == "FAILED" || !flagged.is_empty() {
            found.push(json!({"title": report["title"], "result": report["result"], "annotations": flagged}));
        }
    }
    Ok((found, open, complete))
}

/// The reporter's own verdict decides: passed and ignored annotations are dropped, skipped ones
/// are listed as non-blocking, and any other result (or none) blocks. The one exception is the
/// Review Orchestrator's "escalate to human review" decision, which a human approval satisfies.
fn flag_annotations(title: &Value, annotations: &Value, escalation_cleared: bool) -> Vec<Value> {
    let orchestrator = title
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case(ORCHESTRATOR_REPORT));
    annotations
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| !matches!(a["result"].as_str(), Some("PASSED" | "IGNORED")))
        .map(|a| {
            let cleared = escalation_cleared
                && orchestrator
                && a["summary"]
                    .as_str()
                    .is_some_and(|s| s.to_lowercase().contains(ESCALATION));
            let mut item = json!({
                "summary": excerpt(&a["summary"]),
                "path": a["path"],
                "line": a["line"],
                "severity": a["severity"],
                "result": a["result"],
                "blocking": !cleared && a["result"].as_str() != Some("SKIPPED"),
            });
            if cleared {
                item["cleared_by"] = json!("human-approval");
            }
            item
        })
        .collect()
}

/// Bot accounts never count as human approvals: `ai-review-bot`, `obsidian-owner-bot`, any
/// `*-bot`, and the informational authors.
fn bot(user: &Value) -> bool {
    ["/display_name", "/nickname"].iter().any(|field| {
        user.pointer(field)
            .and_then(Value::as_str)
            .is_some_and(|n| {
                let n = n.to_lowercase();
                n.ends_with("-bot") || INFORMATIONAL_AUTHORS.contains(&n.as_str())
            })
    })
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

/// A short stable hash of everything a repair would act on, so a lane can tell whether the
/// blockers changed since its last run.
fn blocker_key(
    head: &str,
    unaddressed: &[Value],
    failed_steps: &[Value],
    tasks: &[Value],
    conflict: Option<bool>,
    reports: &[Value],
    blocking_checks: &[&Value],
) -> String {
    let mut threads: Vec<String> = unaddressed
        .iter()
        .map(|t| t["thread"].to_string())
        .collect();
    threads.sort();
    let mut steps: Vec<String> = failed_steps.iter().map(Value::to_string).collect();
    steps.sort();
    let mut open: Vec<String> = tasks
        .iter()
        .filter(|task| task["state"] == "UNRESOLVED")
        .map(|task| task["id"].to_string())
        .collect();
    open.sort();
    let mut findings: Vec<String> = reports
        .iter()
        .flat_map(|r| {
            let title = r["title"].to_string();
            r["annotations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a["blocking"] == true)
                .map(move |a| format!("{title}|{}|{}|{}", a["path"], a["line"], a["summary"]))
        })
        .collect();
    findings.extend(blocking_checks.iter().map(|check| {
        format!(
            "gate:{}|{}|{}",
            check["type"], check["check"], check["status"]
        )
    }));
    findings.sort();
    let material = format!("{head}\n{threads:?}\n{steps:?}\n{open:?}\n{conflict:?}\n{findings:?}");
    // FNV-1a: stable across Rust releases, unlike the std hasher.
    let hash = material.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, byte| {
        (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn informational(root: &Value) -> bool {
    let name = |field: &str| {
        root.pointer(field)
            .and_then(Value::as_str)
            .map(str::to_lowercase)
    };
    let known = |n: Option<String>| n.is_some_and(|n| INFORMATIONAL_AUTHORS.contains(&n.as_str()));
    known(name("/user/display_name"))
        || known(name("/user/nickname"))
        || (name("/user/display_name").as_deref() == Some(REVIEW_BOT)
            && root["content"]["raw"]
                .as_str()
                .is_some_and(|raw| raw.contains(ORCHESTRATOR_DECISION)))
}

/// One entry per unresolved thread whose newest live comment is not by the PR author or by a
/// reviewer who has approved, and whose root is not informational. `confirmation_likely` marks a
/// reply that follows an author reply: the repair worker resolves such threads.
fn unaddressed(comments: &[Value], author: &str, approvers: &[&str]) -> Vec<Value> {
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
    let uuid = |c: &Value| {
        c.pointer("/user/uuid")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    // Comment ids grow with creation time, so the largest ID in a thread is its latest comment.
    let mut threads: BTreeMap<u64, Vec<&Value>> = BTreeMap::new();
    for c in comments.iter().filter(|c| c["deleted"] != true) {
        threads.entry(root_of(c)).or_default().push(c);
    }
    threads
        .into_iter()
        .filter_map(|(root, mut thread)| {
            thread.sort_by_key(|c| c["id"].as_u64());
            let latest = *thread.last()?;
            let root_comment = *by_id.get(&root)?;
            let by = uuid(latest);
            let resolved = !root_comment["resolution"].is_null();
            let settled = by.as_deref() == Some(author)
                || by.as_deref().is_some_and(|u| approvers.contains(&u));
            if resolved || settled || informational(root_comment) {
                return None;
            }
            let authored_before = thread[..thread.len() - 1]
                .iter()
                .any(|c| uuid(c).as_deref() == Some(author));
            let mut item = json!({
                "id": latest["id"],
                "thread": root,
                "author": latest.pointer("/user/display_name").and_then(Value::as_str).unwrap_or("unknown"),
                "excerpt": excerpt(&latest["content"]["raw"]),
            });
            if authored_before && latest.get("parent").is_some_and(|p| !p.is_null()) {
                item["confirmation_likely"] = json!(true);
            }
            if let Some(path) = root_comment.pointer("/inline/path") {
                item["path"] = path.clone();
                item["line"] = root_comment.pointer("/inline/to").filter(|v| !v.is_null())
                    .or_else(|| root_comment.pointer("/inline/from")).cloned().unwrap_or(Value::Null);
            }
            Some(item)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(id: u64, uuid: &str, parent: Option<u64>) -> Value {
        let mut c = json!({"id": id, "user": {"uuid": uuid, "display_name": uuid}, "content": {"raw": "x"}});
        if let Some(parent) = parent {
            c["parent"] = json!({"id": parent});
        }
        c
    }

    #[test]
    fn a_thread_whose_latest_comment_is_by_an_approver_does_not_block() {
        let comments = [comment(1, "ann", None), comment(2, "dion", None)];
        let open = unaddressed(&comments, "me", &["dion"]);
        assert_eq!(open.len(), 1);
        assert_eq!(unaddressed(&comments, "me", &[]).len(), 2);
    }

    fn evidence(ci: &'static str) -> Evidence {
        Evidence {
            ci,
            conflict: false,
            comments_open: false,
            required_changes: false,
            provider_blocked: false,
            approved: true,
        }
    }

    #[test]
    fn running_ci_with_nothing_else_open_waits_for_ci() {
        assert_eq!(next_step(&evidence("running")), "await-ci");
        let unapproved = Evidence {
            approved: false,
            ..evidence("running")
        };
        assert_eq!(next_step(&unapproved), "await-ci");
    }

    #[test]
    fn running_ci_does_not_hide_work_the_author_can_do() {
        let comments = Evidence {
            comments_open: true,
            ..evidence("running")
        };
        assert_eq!(next_step(&comments), "review-comments");
        assert_eq!(
            next_step(&Evidence {
                required_changes: true,
                ..comments
            }),
            "address-comments"
        );
        let conflict = Evidence {
            conflict: true,
            ..evidence("running")
        };
        assert_eq!(next_step(&conflict), "resolve-conflict");
        assert_eq!(next_step(&evidence("red")), "fix-ci");
    }

    #[test]
    fn required_provider_check_prevents_queueing_even_with_green_ci() {
        let mut pr = evidence("green");
        pr.provider_blocked = true;
        assert_eq!(next_step(&pr), "check-merge-gates");
        pr.comments_open = true;
        assert_eq!(next_step(&pr), "check-merge-gates");
        pr.conflict = true;
        assert_eq!(next_step(&pr), "resolve-conflict");
    }

    #[test]
    fn green_ci_with_approvals_is_ready_and_without_them_awaits_approval() {
        assert_eq!(next_step(&evidence("green")), "ready-to-queue");
        let unapproved = Evidence {
            approved: false,
            ..evidence("green")
        };
        assert_eq!(next_step(&unapproved), "await-approval");
    }

    #[test]
    fn the_blocker_key_ignores_order_and_changes_with_the_head() {
        let threads = |ids: [u64; 2]| ids.map(|t| json!({"thread": t})).to_vec();
        let key = |head, ids| blocker_key(head, &threads(ids), &[], &[], Some(false), &[], &[]);
        assert_eq!(key("a", [1, 2]), key("a", [2, 1]));
        assert_ne!(key("a", [1, 2]), key("b", [1, 2]));
        assert_ne!(key("a", [1, 2]), key("a", [1, 3]));
    }

    fn escalation(summary: &str) -> Value {
        json!([{"summary": summary, "result": "FAILED"}])
    }

    #[test]
    fn escalation_with_enough_human_approvals_does_not_block() {
        let title = json!("Review Orchestrator decision");
        let flagged = flag_annotations(
            &title,
            &escalation("Decision: escalate to human review"),
            true,
        );
        assert_eq!(flagged[0]["blocking"], false);
        assert_eq!(flagged[0]["cleared_by"], "human-approval");
    }

    #[test]
    fn escalation_without_human_approvals_blocks_and_other_decisions_always_block() {
        let title = json!("Review Orchestrator decision");
        let escalate = escalation("Decision: escalate to human review");
        assert_eq!(
            flag_annotations(&title, &escalate, false)[0]["blocking"],
            true
        );
        let changes = escalation("Decision: request changes");
        assert_eq!(
            flag_annotations(&title, &changes, true)[0]["blocking"],
            true
        );
        let other = json!("Some other report");
        assert_eq!(
            flag_annotations(&other, &escalate, true)[0]["blocking"],
            true
        );
    }

    #[test]
    fn bot_accounts_are_not_human_approvers() {
        let user = |name: &str| json!({"display_name": name, "nickname": name});
        assert!(bot(&user("obsidian-owner-bot")));
        assert!(bot(&user("Some-Bot")));
        assert!(!bot(&user("Dion Smith")));
    }
}
