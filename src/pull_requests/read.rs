//! Read-only Bitbucket evidence for factory workers.
mod blockers;

use super::{check_curl, print_review_request, repository, valid_slug, Client, LogTail, API};
use crate::{presentation, runtime};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Debug, clap::Args)]
pub(crate) struct Options {
    /// Maximum pages per collection. A result stopped at this budget is partial.
    #[arg(long, global = true, default_value_t = 5, value_parser = clap::value_parser!(u16).range(1..=20))]
    max_pages: u16,
    /// Allow silent OAuth refresh without browser login
    #[arg(long, global = true)]
    non_interactive: bool,
    #[command(subcommand)]
    command: Read,
}

#[derive(Debug, clap::Subcommand)]
enum Read {
    /// Identify the active Bitbucket account
    Identity,
    /// List the authenticated user's open PRs in one workspace, including queued PRs
    Mine {
        #[arg(value_parser = workspace)]
        workspace: String,
    },
    /// Classify what blocks each of the authenticated user's open PRs in one workspace
    Blockers {
        #[arg(value_parser = workspace)]
        workspace: String,
    },
    /// List open PRs in one repository
    Open {
        #[arg(value_parser = repository)]
        repository: String,
        /// Only PRs by this author (Bitbucket account id or UUID); repeatable
        #[arg(long, value_parser = author_filter)]
        author: Vec<String>,
        /// Only PRs updated at or after this ISO 8601 time
        #[arg(long, value_parser = updated_since)]
        updated_since: Option<String>,
    },
    /// Read a specific PR in any state or one of its evidence collections
    Show {
        #[arg(value_parser = print_review_request::pull_request)]
        pull_request: print_review_request::Reference,
        #[arg(long, value_enum)]
        section: Option<Section>,
    },
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum Section {
    Activity,
    Checks,
    Comments,
    Pipelines,
    Tasks,
}

impl Section {
    fn path(self) -> &'static str {
        match self {
            Self::Activity => "activity",
            Self::Checks => "mergeability/checks",
            Self::Comments => "comments",
            Self::Pipelines => "pipelines",
            Self::Tasks => "tasks",
        }
    }

    /// Activity items embed whole comments, so 50 of them can pass the response size cap.
    fn query(self) -> &'static str {
        match self {
            Self::Activity => "pagelen=20",
            _ => "pagelen=50",
        }
    }
}

fn workspace(value: &str) -> Result<String, String> {
    if !valid_slug(value) {
        return Err("expected a Bitbucket workspace slug".into());
    }
    Ok(value.to_ascii_lowercase())
}

/// One Bitbucket query clause for an author, matched by UUID or by account id.
fn author_filter(value: &str) -> Result<String, String> {
    let uuid = value.trim_matches(['{', '}']);
    let is_uuid = uuid.len() == 36 && uuid.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit());
    if is_uuid {
        return Ok(format!("author.uuid=\"{{{}}}\"", uuid.to_ascii_lowercase()));
    }
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_' | b'.'))
    {
        return Err("expected a Bitbucket account id or UUID".into());
    }
    Ok(format!("author.account_id=\"{value}\""))
}

fn updated_since(value: &str) -> Result<String, String> {
    let shaped = value.len() >= 10
        && value.as_bytes()[..4].iter().all(u8::is_ascii_digit)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'+' | b'.'));
    if !shaped {
        return Err("expected an ISO 8601 time such as 2026-12-01T00:00:00Z".into());
    }
    Ok(format!("updated_on>=\"{value}\""))
}

/// The server-side `q` filter, URL-encoded, or nothing when no filter is given.
/// Bitbucket ignores the `state` parameter once `q` is present, so the state joins `q`.
fn filter_query(authors: &[String], updated: Option<&str>) -> String {
    if authors.is_empty() && updated.is_none() {
        return String::new();
    }
    let mut clauses = vec!["state=\"OPEN\"".to_owned()];
    match authors {
        [] => {}
        [one] => clauses.push(one.clone()),
        many => clauses.push(format!("({})", many.join(" OR "))),
    }
    clauses.extend(updated.map(str::to_owned));
    let mut encoded = String::from("&q=");
    for byte in clauses.join(" AND ").bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

const OPEN_QUERY: &str = concat!(
    "state=OPEN&pagelen=50&fields=next,values.id,values.title,values.state,values.draft,",
    "values.queued,values.updated_on,values.author,values.source.commit.hash,",
    "values.destination.repository.full_name,values.links.html.href"
);

fn collection(
    client: &Client,
    endpoint: &str,
    query: &str,
    max_pages: u16,
    mut include: impl FnMut(&Value) -> Result<bool, String>,
) -> (Value, u8) {
    let mut items = Vec::new();
    let coverage = client.bounded_page(endpoint, query, max_pages.into(), |item: Value| {
        if include(&item)? {
            items.push(item);
        }
        Ok(false)
    });
    match coverage {
        Ok(false) => (json!({"status": "complete", "items": items}), 0),
        otherwise => {
            let status = if items.is_empty() && otherwise.is_err() {
                "failed"
            } else {
                "partial"
            };
            let error = otherwise
                .err()
                .unwrap_or_else(|| "Bitbucket page budget reached".into());
            (json!({"status": status, "items": items, "error": error}), 1)
        }
    }
}

fn open_pr(
    item: &Value,
    in_scope: impl FnOnce(&str) -> bool,
    owner: Option<&str>,
) -> Result<Option<(String, u64)>, String> {
    let invalid = || "Bitbucket returned an invalid or out-of-scope PR reference".to_owned();
    let repo = item
        .pointer("/destination/repository/full_name")
        .and_then(Value::as_str)
        .filter(|repo| in_scope(repo))
        .ok_or_else(invalid)?;
    let id = item["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or_else(invalid)?;
    let state = item["state"].as_str().ok_or_else(invalid)?;
    let matches_owner = match owner {
        Some(uuid) => item["author"]["uuid"].as_str().ok_or_else(invalid)? == uuid,
        None => true,
    };
    Ok((state == "OPEN" && matches_owner).then(|| (repo.to_ascii_lowercase(), id)))
}

fn mine(client: &Client, owner: &str, workspace: &str, max_pages: u16) -> (Value, u8) {
    let uuid = owner.trim_matches(['{', '}']);
    let endpoint = format!("{API}/workspaces/{workspace}/pullrequests/%7B{uuid}%7D");
    let mut seen = BTreeSet::new();
    collection(client, &endpoint, OPEN_QUERY, max_pages, |item| {
        let key = open_pr(
            item,
            |repo| {
                repository(repo).is_ok()
                    && repo
                        .split_once('/')
                        .is_some_and(|(slug, _)| slug.eq_ignore_ascii_case(workspace))
            },
            Some(owner),
        )?;
        Ok(key.is_some_and(|key| seen.insert(key)))
    })
}

fn read(options: Options) -> Result<(Value, u8), String> {
    let _signals =
        runtime::Signals::install().map_err(|_| "Cannot install cancellation handlers")?;
    check_curl()?;
    let client = Client::connect(options.non_interactive, false)?;
    let owner = client
        .owner
        .as_deref()
        .expect("verified Bitbucket identity");
    let max_pages = options.max_pages;
    Ok(match options.command {
        Read::Identity => (json!({"uuid": owner, "account_id": client.account_id}), 0),
        Read::Mine { workspace } => mine(&client, owner, &workspace, max_pages),
        Read::Blockers { workspace } => blockers::read(&client, owner, &workspace, max_pages),
        Read::Open {
            repository,
            author,
            updated_since,
        } => {
            let endpoint = format!("{API}/repositories/{repository}/pullrequests");
            let filter = filter_query(&author, updated_since.as_deref());
            let query = format!("{OPEN_QUERY}&sort=-updated_on{filter}");
            let mut seen = BTreeSet::new();
            collection(&client, &endpoint, &query, max_pages, |item| {
                let key = open_pr(item, |repo| repo.eq_ignore_ascii_case(&repository), None)?;
                Ok(key.is_some_and(|key| seen.insert(key)))
            })
        }
        Read::Show {
            pull_request,
            section,
        } => {
            let repo = pull_request.repository;
            let id = pull_request.id;
            let endpoint = format!("{API}/repositories/{repo}/pullrequests/{id}");
            if matches!(section, Some(Section::Pipelines)) {
                pipelines(&client, &repo, id)?
            } else if let Some(section) = section {
                collection(
                    &client,
                    &format!("{endpoint}/{}", section.path()),
                    section.query(),
                    max_pages,
                    |_| Ok(true),
                )
            } else {
                let result: Value = client.request(&endpoint)?;
                if result["id"].as_u64() != Some(id) || !result["state"].is_string() {
                    return Err("Bitbucket returned a different or invalid pull request".into());
                }
                (result, 0)
            }
        }
    })
}

const LOG_LINES: usize = 200;
const FAILURE_LINES: usize = 40;
const LOG_LINE_BYTES: usize = 400;
const PIPELINES_DETAILED: usize = 5;

/// The full commit hash of a PR's head, which pipelines filter on.
fn head_commit(client: &Client, repo: &str, id: u64, pr: &Value) -> Result<String, String> {
    let head = pr
        .pointer("/source/commit/hash")
        .and_then(Value::as_str)
        .filter(|hash| hash.len() >= 7 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Bitbucket returned a pull request without a head commit")?
        .to_ascii_lowercase();
    // The PR's newest commit carries the full hash that pipelines filter on.
    let commits: Value = client.request(&format!(
        "{API}/repositories/{repo}/pullrequests/{id}/commits?pagelen=1&fields=values.hash"
    ))?;
    let full = |hash: &str| hash.len() == 40 && hash.starts_with(&head);
    if let Some(hash) = commits
        .pointer("/values/0/hash")
        .and_then(Value::as_str)
        .filter(|hash| full(hash))
    {
        return Ok(hash.to_ascii_lowercase());
    }
    // Merged PRs list their commits differently, so resolve the short hash directly.
    let commit: Value = client.request(&format!(
        "{API}/repositories/{repo}/commit/{head}?fields=hash"
    ))?;
    Ok(commit["hash"]
        .as_str()
        .filter(|hash| full(hash))
        .ok_or("Bitbucket did not return the head commit of the pull request")?
        .to_ascii_lowercase())
}

/// Pipelines of a PR's head commit, newest first, and whether the list is partial.
fn head_pipelines(
    client: &Client,
    repo: &str,
    id: u64,
    head: &str,
) -> Result<(Vec<Value>, bool), String> {
    let endpoint = format!("{API}/repositories/{repo}/pipelines");
    // One page only: Bitbucket's next links for pipelines leave the repository path.
    let page: Value = client.request(&format!(
        "{endpoint}?sort=-created_on&pagelen=100&target.commit.hash={head}"
    ))?;
    let matching = page["values"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| pipeline_matches(item, head, id))
        .cloned()
        .collect();
    Ok((matching, page["next"].is_string()))
}

/// Pipelines for a PR's current head, newest first, with the log tail of each failed step.
fn pipelines(client: &Client, repo: &str, id: u64) -> Result<(Value, u8), String> {
    let pr: Value = client.request(&format!("{API}/repositories/{repo}/pullrequests/{id}"))?;
    let head = head_commit(client, repo, id, &pr)?;
    let endpoint = format!("{API}/repositories/{repo}/pipelines");
    let (matching, partial) = head_pipelines(client, repo, id, &head)?;
    let mut listing =
        json!({"status": if partial { "partial" } else { "complete" }, "items": matching});
    let code = u8::from(partial);
    let items = listing["items"].as_array().cloned().unwrap_or_default();
    let mut detailed = Vec::new();
    for pipeline in items.iter().take(PIPELINES_DETAILED) {
        detailed.push(pipeline_detail(client, &endpoint, pipeline)?);
    }
    listing["items"] = json!(detailed);
    listing["head"] = json!(head);
    // Commit statuses name builds that never reached a step, such as a failed pipeline setup.
    let statuses: Value = client.request(&format!(
        "{API}/repositories/{repo}/pullrequests/{id}/statuses?pagelen=50&fields=next,values.name,values.state,values.description,values.url"
    ))?;
    listing["statuses"] = json!(statuses["values"]);
    listing["omitted"] = json!(items.len().saturating_sub(PIPELINES_DETAILED));
    Ok((listing, code))
}

fn pipeline_matches(pipeline: &Value, head: &str, id: u64) -> bool {
    let commit = pipeline
        .pointer("/target/commit/hash")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    commit.starts_with(head)
        || head.starts_with(&commit) && !commit.is_empty()
        || pipeline
            .pointer("/target/pullrequest/id")
            .and_then(Value::as_u64)
            == Some(id)
            && commit.is_empty()
}

fn state_name(value: &Value) -> String {
    let state = value["state"]["name"].as_str().unwrap_or("UNKNOWN");
    match value.pointer("/state/result/name").and_then(Value::as_str) {
        Some(result) => format!("{state}/{result}"),
        None => state.into(),
    }
}

fn pipeline_detail(client: &Client, endpoint: &str, pipeline: &Value) -> Result<Value, String> {
    let uuid = pipeline["uuid"]
        .as_str()
        .filter(|uuid| {
            uuid.bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b'{' | b'}' | b'-'))
        })
        .ok_or("Bitbucket returned a pipeline without a valid uuid")?;
    let base = format!("{endpoint}/{}", encode_uuid(uuid));
    let steps: Value = client.request(&format!(
        "{base}/steps/?pagelen=100&fields=next,values.name,values.uuid,values.state"
    ))?;
    let mut listed = Vec::new();
    let mut counts = std::collections::BTreeMap::new();
    for step in steps["values"].as_array().into_iter().flatten() {
        let state = state_name(step);
        let failed = state.ends_with("/FAILED") || state.ends_with("/ERROR");
        let mut entry = json!({"name": step["name"], "state": state});
        if failed {
            let step_uuid = step["uuid"]
                .as_str()
                .filter(|uuid| {
                    uuid.bytes()
                        .all(|b| b.is_ascii_hexdigit() || matches!(b, b'{' | b'}' | b'-'))
                })
                .ok_or("Bitbucket returned a step without a valid uuid")?;
            match client.request::<LogTail>(&format!("{base}/steps/{}/log", encode_uuid(step_uuid)))
            {
                Ok(LogTail(bytes)) => {
                    let (lines, truncated, matches) = log_tail(&bytes);
                    entry["failure_lines"] = json!(matches);
                    entry["log_tail"] = json!(lines);
                    entry["log_truncated"] = json!(truncated);
                }
                Err(error) => entry["log_error"] = json!(error),
            }
        }
        *counts.entry(state_of(step)).or_insert(0u32) += 1;
        if failed {
            listed.push(entry);
        }
    }
    Ok(json!({
        "build_number": pipeline["build_number"],
        "uuid": uuid,
        "state": state_name(pipeline),
        "result": pipeline.pointer("/state/result"),
        "created_on": pipeline["created_on"],
        "completed_on": pipeline["completed_on"],
        "commit": pipeline.pointer("/target/commit/hash"),
        "steps_total": steps["values"].as_array().map_or(0, Vec::len),
        "step_states": counts,
        "failed_steps": listed,
        "steps_status": if steps["next"].is_string() { "partial" } else { "complete" },
    }))
}

fn state_of(step: &Value) -> String {
    state_name(step)
}

fn encode_uuid(uuid: &str) -> String {
    uuid.replace('{', "%7B").replace('}', "%7D")
}

/// The last lines of a log with control characters removed, long lines cut, and
/// credential-looking values masked.
fn log_tail(bytes: &[u8]) -> (Vec<String>, bool, Vec<String>) {
    static SECRET: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let secret = SECRET.get_or_init(|| {
        regex::Regex::new(
            r#"(?i)(bearer\s+|(?:authorization|token|password|passwd|secret|api[_-]?key|access[_-]?key|private[_-]?key|credentials?)\w*\s*[:=]\s*(?:(?:bearer|basic)\s+)?)[^\s'"]+"#,
        )
        .expect("static secret pattern")
    });
    let ansi = regex::Regex::new("\u{1b}\\[[0-9;?]*[ -/]*[@-~]").expect("static ANSI pattern");
    let text = ansi
        .replace_all(&String::from_utf8_lossy(bytes), "")
        .into_owned();
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            let clean: String = line
                .chars()
                .filter(|c| !c.is_control() || *c == '\t')
                .collect();
            let clean = secret.replace_all(&clean, "${1}[redacted]").into_owned();
            match clean.char_indices().nth(LOG_LINE_BYTES) {
                Some((at, _)) => format!("{}…", &clean[..at]),
                None => clean,
            }
        })
        .collect();
    let failure = regex::Regex::new(r"✗|✘|×|\bFAIL\b|AssertionError|panicked|\bError:|\bFAILED\b")
        .expect("static failure pattern");
    let matches: Vec<String> = lines
        .iter()
        .filter(|line| failure.is_match(line) && !line.contains('✓'))
        .take(FAILURE_LINES)
        .cloned()
        .collect();
    let truncated = lines.len() > LOG_LINES;
    if truncated {
        lines.drain(..lines.len() - LOG_LINES);
    }
    (lines, truncated, matches)
}

/// What Bitbucket says about the pull requests opened from one source branch.
pub(crate) enum BranchState {
    None,
    Open,
    /// The newest merged or declined pull request and the source tip it carried.
    Settled {
        id: u64,
        state: String,
        head: String,
    },
}

/// Looks pull requests up by source branch for factory worktree retirement.
pub(crate) struct BranchLookup(Client);

impl BranchLookup {
    pub(crate) fn connect() -> Result<Self, String> {
        let _signals =
            runtime::Signals::install().map_err(|_| "Cannot install cancellation handlers")?;
        check_curl()?;
        Client::connect(true, false).map(Self)
    }

    pub(crate) fn state(&self, repository: &str, branch: &str) -> Result<BranchState, String> {
        if !valid_slug(repository.split('/').next().unwrap_or_default())
            || repository.matches('/').count() != 1
            || branch.is_empty()
            || branch.contains(['"', '\\'])
        {
            return Err("branch or repository cannot be queried".into());
        }
        let mut encoded = String::new();
        for byte in format!("source.branch.name=\"{branch}\"").bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                encoded.push(char::from(byte));
            } else {
                use std::fmt::Write;
                write!(&mut encoded, "%{byte:02X}").expect("encode Bitbucket query");
            }
        }
        let query = format!(
            "state=OPEN&state=MERGED&state=DECLINED&pagelen=50&fields=next,values.id,values.state,values.source.branch.name,values.source.commit.hash&q={encoded}"
        );
        let endpoint = format!("{API}/repositories/{repository}/pullrequests");
        let mut found = BranchState::None;
        let partial = self.0.bounded_page(&endpoint, &query, 2, |item: Value| {
            if item.pointer("/source/branch/name").and_then(Value::as_str) != Some(branch) {
                return Ok(false);
            }
            let id = item["id"]
                .as_u64()
                .ok_or("Bitbucket returned an invalid pull request ID")?;
            match item["state"].as_str() {
                Some("OPEN") => {
                    found = BranchState::Open;
                    return Ok(true);
                }
                Some(state @ ("MERGED" | "DECLINED")) => {
                    let newer =
                        !matches!(&found, BranchState::Settled { id: known, .. } if *known > id);
                    let head = item.pointer("/source/commit/hash").and_then(Value::as_str);
                    if let (true, Some(head)) = (newer, head) {
                        found = BranchState::Settled {
                            id,
                            state: state.to_lowercase(),
                            head: head.to_owned(),
                        };
                    }
                }
                _ => {}
            }
            Ok(false)
        })?;
        if partial && !matches!(found, BranchState::Open) {
            return Err("Bitbucket page budget reached".into());
        }
        Ok(found)
    }

    /// The provider state of one pull request, such as `OPEN` or `MERGED`.
    pub(crate) fn pull_request_state(&self, repository: &str, id: u64) -> Result<String, String> {
        if !valid_slug(repository.split('/').next().unwrap_or_default())
            || repository.matches('/').count() != 1
        {
            return Err("repository cannot be queried".into());
        }
        let pr: Value = self.0.request(&format!(
            "{API}/repositories/{repository}/pullrequests/{id}?fields=state"
        ))?;
        pr["state"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "Bitbucket returned no pull request state".into())
    }
}

pub(crate) fn run(options: Options) -> u8 {
    let (mut result, code) = match read(options) {
        Ok(result) => result,
        Err(error) => (json!({"status": "failed", "error": error}), 1),
    };
    if runtime::interrupted() {
        return 130;
    }
    result["schema_version"] = json!(1);
    let output = presentation::json(&result);
    if output == 0 {
        code
    } else {
        output
    }
}
