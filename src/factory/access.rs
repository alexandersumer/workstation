//! One recovery record per supported credential, shared by all lanes.

use super::{name, now, required, Result};
use clap::{Subcommand, ValueEnum};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(super) enum Profile {
    Bitbucket,
    Twg,
    TwgBitbucket,
    Runtime,
    Micros,
    Logs,
    Risk,
    Checks,
    Config,
    Metrics,
    Switcheroo,
}

pub(super) const RECOVERY_GUIDE: &str =
    "https://github.com/simply-alexander/workstation/blob/main/docs/software-factory.md#recover-factory-access";

pub(super) fn profile(key: &str) -> Option<&str> {
    let profile = key.strip_prefix("access:")?;
    Profile::from_str(profile, false).ok()?;
    Some(profile)
}

pub(super) fn recovery_action(profile: &str, action: &str) -> String {
    match action.strip_prefix("Rerun without --check/--non-interactive and ") {
        Some(instruction) => {
            format!("Run workctl auth preflight --profile {profile} and {instruction}")
        }
        None => action.to_owned(),
    }
}

#[derive(Debug, Subcommand)]
pub(super) enum Action {
    /// Record a credential failure or a provider-confirmed missing grant.
    Record {
        #[arg(value_enum)]
        profile: Profile,
        #[arg(long)]
        evidence: String,
        #[arg(long)]
        grant: Option<String>,
    },
    /// Attempt non-interactive recovery for every open credential.
    Retry,
    /// Close a grant request after the exact provider operation succeeds.
    Clear {
        #[arg(value_enum)]
        profile: Profile,
        #[arg(long)]
        evidence: String,
    },
}

pub(super) fn run(conn: &mut Connection, command: Action) -> Result<Value> {
    match command {
        Action::Record {
            profile,
            evidence,
            grant,
        } => {
            required(&evidence, 1000)?;
            if let Some(grant) = &grant {
                required(grant, 600)?;
            }
            let profile = name(profile);
            let key = format!("access:{profile}");
            conn.execute(
                "INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,state,evidence,admitted,updated)
                 VALUES(?1,'factory','explicit',?2,?3,?4,?5,?6,'blocked',?7,0,?6)
                 ON CONFLICT(key) DO UPDATE SET
                 owner=CASE WHEN work.capability='access:grant' AND work.state='blocked' THEN work.owner ELSE excluded.owner END,
                 next_action=CASE WHEN work.capability='access:grant' AND work.state='blocked' THEN work.next_action ELSE excluded.next_action END,
                 capability=CASE WHEN work.capability='access:grant' AND work.state='blocked' THEN work.capability ELSE excluded.capability END,
                 due=excluded.due,state=excluded.state,evidence=excluded.evidence,updated=excluded.updated",
                params![key, format!("Restore {profile} access"),
                    if grant.is_some() { "alexander" } else { "resume" },
                    grant.as_deref().unwrap_or("Retry the supported workctl auth recovery"),
                    if grant.is_some() { "access:grant" } else { "access:credential" },
                    now(), evidence],
            )?;
            Ok(json!({"key":key}))
        }
        Action::Clear { profile, evidence } => {
            required(&evidence, 1000)?;
            let key = format!("access:{}", name(profile));
            let verified = conn.execute(
                "UPDATE work SET state='verified',evidence=?2,updated=?3
                 WHERE key=?1 AND state IN ('waiting','blocked')",
                params![key, evidence, now()],
            )?;
            Ok(json!({"key":key,"verified":verified == 1}))
        }
        Action::Retry => retry(conn),
    }
}

fn retry(conn: &Connection) -> Result<Value> {
    let mut query = conn.prepare(
        "SELECT key,capability,updated FROM work
         WHERE capability IN ('access:credential','access:grant') AND state IN ('waiting','blocked')
         ORDER BY key",
    )?;
    let records = query
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut results = Vec::new();
    for (key, capability, updated) in records {
        let Some(profile) = profile(&key) else {
            continue;
        };
        let output = Command::new(std::env::current_exe()?)
            .args([
                "--json",
                "auth",
                "preflight",
                "--profile",
                profile,
                "--non-interactive",
                "--timeout",
                "8",
                "--coordination-timeout",
                "4",
            ])
            .stdin(Stdio::null())
            .output()?;
        let result: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        let human_action = result["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|target| target["status"] == "blocked")
            .and_then(|target| target["action"].as_str())
            .map(|action| recovery_action(profile, action));
        let recovered = output.status.success() && result.is_object();
        if capability == "access:credential" {
            if recovered {
                conn.execute(
                    "UPDATE work SET state='verified',updated=?3,
                     evidence=evidence||char(10)||'Non-interactive auth preflight verified recovery.'
                     WHERE key=?1 AND updated=?2 AND state IN ('waiting','blocked')",
                    params![key, updated, now()],
                )?;
            } else if let Some(action) = human_action.as_deref() {
                conn.execute(
                    "UPDATE work SET owner='alexander',next_action=?3,updated=?4
                     WHERE key=?1 AND updated=?2 AND state IN ('waiting','blocked')",
                    params![key, updated, action, now()],
                )?;
            }
        }
        results.push(json!({"key":key,"credential_recovered":recovered,
            "requires_provider_readback":capability == "access:grant",
            "human_action":human_action}));
    }
    Ok(json!({"attempts":results}))
}
