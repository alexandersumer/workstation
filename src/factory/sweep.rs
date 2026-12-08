//! Retire asks whose pull requests settled, from fresh provider readback.

use super::progress::{self, AskDisposition};
use super::{is_git_hash, name, now, Result};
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
    Open(Option<String>),
    Merged,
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

/// The pull requests an ask names; `None` when it refers to none, or is a rollout on one.
fn collect(key: &str, next_action: &str) -> Option<Ask> {
    let mut prs = BTreeSet::new();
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

/// Bitbucket reads go through `workctl pull-request read show`; tests substitute the reader binary.
fn read(pr: &Pr) -> Result<State> {
    let (item, head) = if pr.github {
        let mut command = Command::new("gh");
        command
            .args(["pr", "view", &pr.id.to_string(), "--repo", &pr.repo])
            .args(["--json", "state,headRefOid"]);
        let item = run_reader(command)?;
        let head = item["headRefOid"].as_str().map(str::to_owned);
        (item, head)
    } else {
        let reader = match std::env::var_os("WORKCTL_FACTORY_PR_READER") {
            Some(reader) => reader.into(),
            None => std::env::current_exe()?,
        };
        let mut command = Command::new(reader);
        command
            .args([
                "--json",
                "pull-request",
                "read",
                "--non-interactive",
                "show",
            ])
            .arg(format!("{}#{}", pr.repo, pr.id));
        let item = run_reader(command)?;
        let head = item
            .pointer("/source/commit/hash")
            .and_then(Value::as_str)
            .map(str::to_owned);
        (item, head)
    };
    match item["state"]
        .as_str()
        .map(str::to_ascii_uppercase)
        .as_deref()
    {
        Some("OPEN") => Ok(State::Open(head)),
        Some("MERGED") => Ok(State::Merged),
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
        if let Some(Ok(State::Open(Some(head)))) = reads.get(pr) {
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
            Ok(State::Open(_)) => open = true,
            Ok(State::Merged) => settled.push(format!("{} merged", pr.url())),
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

pub(super) fn run(conn: &mut Connection, dry_run: bool) -> Result<Value> {
    // Provider reads can be slow; never hold the ledger write lock for them.
    let rows = {
        let mut query = conn.prepare(
            "SELECT key,next_action FROM work
             WHERE owner='alexander' AND state IN ('waiting','blocked') ORDER BY key",
        )?;
        let rows = query
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut kept = rows.len();
    let asks: Vec<Ask> = rows
        .iter()
        .filter_map(|(key, next_action)| collect(key, next_action))
        .collect();
    let prs: BTreeSet<Pr> = asks.iter().flat_map(|ask| ask.prs.clone()).collect();
    let reads = read_all(&prs);
    let tx = (!dry_run)
        .then(|| conn.transaction_with_behavior(TransactionBehavior::Immediate))
        .transpose()?;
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
    Ok(json!({
        "dry_run": dry_run,
        "retired": retired,
        "kept": kept,
        "unreadable": unreadable,
    }))
}
