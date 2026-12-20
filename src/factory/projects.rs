//! Stable recovery handles for project drivers. A lane or a person may own a gate temporarily.
use super::{ownership, required, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::{json, Value};

pub(super) fn owner(tx: &Transaction<'_>, project: &str) -> Result<String> {
    Ok(tx
        .query_row(
            "SELECT owner FROM projects WHERE project=?1",
            [project],
            |r| r.get(0),
        )
        .optional()?
        .ok_or("unknown project")?)
}

fn keys(tx: &Transaction<'_>, driver: &str) -> Result<Vec<String>> {
    let mut query = tx.prepare(
        "SELECT key FROM work WHERE owner=?1 AND state NOT IN ('verified','canceled') ORDER BY key",
    )?;
    let rows = query.query_map([driver], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn list(tx: &Transaction<'_>) -> Result<Value> {
    let mut projects = Vec::new();
    let mut drivers =
        tx.prepare("SELECT project,owner,reference FROM projects ORDER BY project")?;
    for row in drivers.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    })? {
        let (project, driver, reference) = row?;
        projects.push(json!({"project":project,"owner":driver,"keys":keys(tx,&driver)?,"reference":reference}));
    }
    let mut unbound = Vec::new();
    let mut issues = Vec::new();
    let mut query=tx.prepare(
        "SELECT w.key,w.owner,w.project FROM work w LEFT JOIN projects p ON w.project=p.project
         WHERE w.state NOT IN ('verified','canceled') AND w.owner GLOB 'chat:*' AND w.owner IS NOT p.owner ORDER BY w.key")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let item = json!({"key":row.get::<_,String>(0)?,"owner":row.get::<_,String>(1)?});
        if row.get::<_, Option<String>>(2)?.is_some() {
            issues.push(item)
        } else {
            unbound.push(item)
        }
    }
    let mut gates = tx.prepare(
        "SELECT key,owner,original_chat FROM work
        WHERE state NOT IN ('verified','canceled') AND owner NOT GLOB 'chat:*'
        AND project IS NULL AND original_chat IS NOT NULL ORDER BY key",
    )?;
    let unbound_gates = gates
        .query_map([], |r| {
            Ok(
                json!({"key":r.get::<_,String>(0)?, "owner":r.get::<_,String>(1)?,
            "original_chat":r.get::<_,String>(2)?}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"projects":projects,"unbound":unbound,"unbound_gates":unbound_gates,"issues":issues}))
}

pub(super) fn bind(
    tx: &Transaction<'_>,
    project: &str,
    driver: &str,
    expected: &[String],
    reference: Option<&str>,
    apply: bool,
) -> Result<Value> {
    ownership::validate_owner(driver)?;
    required(project, 100)?;
    if !project.split('-').all(|word| {
        !word.is_empty()
            && word
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }) {
        return Err("use a lower-case project handle".into());
    }
    if let Some(reference) = reference {
        required(reference, 1000)?;
    }
    let mut supplied = expected.to_vec();
    supplied.sort();
    if keys(tx, driver)? != supplied {
        return Err("list all current driver keys exactly once, including candidates".into());
    }
    if tx.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE project=?1 OR owner=?2)
        OR EXISTS(SELECT 1 FROM work WHERE owner=?2 AND project IS NOT NULL AND state NOT IN ('verified','canceled'))",
        [project,driver],|r|r.get::<_,bool>(0))? {
        return Err("project or driver already bound".into());
    }
    if apply {
        tx.execute(
            "INSERT INTO projects(project,owner,reference) VALUES (?1,?2,?3)",
            params![project, driver, reference],
        )?;
        tx.execute("UPDATE work SET project=?1,original_chat=?2 WHERE owner=?2 AND state NOT IN ('verified','canceled')",[project,driver])?;
    }
    Ok(
        json!({"project":project,"owner":driver,"keys":supplied,"reference":reference,"applied":apply}),
    )
}

pub(super) fn brief(tx: &Transaction<'_>, project: &str) -> Result<Value> {
    let driver = owner(tx, project)?;
    let reference: Option<String> = tx.query_row(
        "SELECT reference FROM projects WHERE project=?1",
        [project],
        |r| r.get(0),
    )?;
    let mut query = tx.prepare(
        "SELECT key,repo,state,owner,criterion,evidence,next_action,due,decision,repair_dependency,
            build_worktree,gate_since,renewed_at,gate_stage,signal,impact,consequence,updated
         FROM factory_queue WHERE project=?1 AND state NOT IN ('verified','canceled')
         ORDER BY state='candidate',due,key",
    )?;
    let mut rows = query.query([project])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        let mut item = json!({});
        for name in row.as_ref().column_names() {
            match row.get_ref(name)? {
                rusqlite::types::ValueRef::Null => (),
                rusqlite::types::ValueRef::Integer(n) => item[name] = json!(n),
                value => item[name] = json!(value.as_str()?),
            }
        }
        items.push(item);
    }
    let mut recent = tx.prepare(
        "SELECT key,state,evidence FROM work WHERE project=?1
        AND state IN ('verified','canceled') ORDER BY updated DESC,key LIMIT 5",
    )?;
    let settled=recent.query_map([project], |r|Ok(json!({"key":r.get::<_,String>(0)?,"state":r.get::<_,String>(1)?,"evidence":r.get::<_,String>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(
        json!({"project":project,"owner":driver,"reference":reference,"items":items,"recently_settled":settled}),
    )
}

pub(super) fn handoff(
    tx: &Transaction<'_>,
    project: &str,
    from: &str,
    to: &str,
    apply: bool,
    now: i64,
) -> Result<Value> {
    if owner(tx, project)? != from {
        return Err("project driver changed; refresh brief".into());
    }
    if !keys(tx, to)?.is_empty()
        || tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE owner=?1)",
            [to],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err("destination already owns work or a project".into());
    }
    let moving = keys(tx, from)?;
    if tx.query_row("SELECT EXISTS(SELECT 1 FROM work WHERE state NOT IN ('verified','canceled')
        AND ((owner=?1 AND project IS NOT ?2) OR (project=?2 AND owner GLOB 'chat:*' AND owner<>?1)))",
        [from,project],|r|r.get::<_,bool>(0))? {
        return Err("split project binding; reconcile ownership first".into());
    }
    // Validate even when all work is temporarily with a lane or a person.
    ownership::idle(tx, from, to, "", now)?;
    let mut delegated=tx.prepare("SELECT key FROM work WHERE project=?1 AND owner<>?2 AND state NOT IN ('verified','canceled')")?;
    for key in delegated.query_map([project, from], |r| r.get::<_, String>(0))? {
        ownership::idle(tx, from, to, &key?, now)?;
    }
    if apply {
        tx.execute(
            "UPDATE projects SET owner=?2 WHERE project=?1",
            [project, to],
        )?;
    }
    let mut result = ownership::handoff(tx, from, to, &moving, apply, now)?;
    if apply {
        tx.execute("UPDATE work SET original_chat=?2 WHERE project=?1 AND state NOT IN ('verified','canceled')",[project,to])?;
    }
    result["project"] = json!(project);
    Ok(result)
}

/// Recover a historical return address without reopening a gate or recording progress.
pub(super) fn bind_gate(
    tx: &Transaction<'_>,
    project: &str,
    key: &str,
    previous: &str,
    apply: bool,
    now: i64,
) -> Result<Value> {
    let driver = owner(tx, project)?;
    if previous != "none" {
        ownership::validate_owner(previous)?;
    }
    let gate: String = tx
        .query_row(
            "SELECT owner FROM work WHERE key=?1 AND original_chat IS nullif(?2,'none') AND project IS NULL
         AND owner NOT GLOB 'chat:*' AND state NOT IN ('verified','canceled')",
            [key, previous],
            |row| row.get(0),
        )
        .optional()?
        .ok_or("expected an unbound open gate with that return address")?;
    ownership::idle(tx, previous, &driver, key, now)?;
    if apply {
        tx.execute(
            "UPDATE work SET project=?2,original_chat=?3 WHERE key=?1",
            [key, project, &driver],
        )?;
    }
    Ok(
        json!({"key":key,"owner":gate,"project":project,"from":previous,"to":driver,"applied":apply}),
    )
}
