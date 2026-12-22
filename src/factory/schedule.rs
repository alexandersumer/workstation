use super::Result;
use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, PartialEq)]
pub(super) enum Schedule {
    Paused,
    Unknown,
    // Start of the older of the last two due slots, including scheduler jitter.
    ExpectSince(i64),
}

fn scheduler() -> Result<Option<Connection>> {
    let Some(home) = std::env::var_os("HOME") else {
        return Ok(None);
    };
    let path = Path::new(&home).join(".codex/sqlite/codex.db");
    if !path.exists() {
        return Ok(None);
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_millis(250))?;
    Ok(Some(db))
}

pub(super) fn schedules(workspace: &Path, now: i64) -> Result<HashMap<String, Schedule>> {
    let Some(db) = scheduler()? else {
        return Ok(HashMap::new());
    };
    read(&db, &workspace.canonicalize()?, now)
}

// A missing or unreadable scheduler is never proof that the previous writer stopped.
pub(super) fn thread_matches(thread: &str, lane: &str, workspace: &Path, terminal: bool) -> bool {
    let (Ok(Some(db)), Ok(root)) = (scheduler(), workspace.canonicalize()) else {
        return false;
    };
    matches_run(&db, thread, lane, &root, terminal).unwrap_or(false)
}

fn matches_run(
    db: &Connection,
    thread: &str,
    lane: &str,
    workspace: &Path,
    terminal: bool,
) -> Result<bool> {
    let workspace = workspace.to_str().ok_or("invalid workspace")?;
    Ok(db.query_row(
        "SELECT count(*)=1 AND count(*) FILTER (
            WHERE r.thread_id=?1 AND CASE WHEN ?4 THEN r.status IN ('ARCHIVED','COMPLETED','FAILED','PENDING_REVIEW') ELSE r.status='IN_PROGRESS' END
         )=1
         FROM automations a LEFT JOIN automation_runs r
           ON r.automation_id=a.id AND r.thread_id=?1
         WHERE a.kind='cron' AND a.name LIKE 'Factory %'
           AND CASE lower(a.name) WHEN 'factory merge' THEN 'merge-bitbucket'
                    ELSE lower(substr(a.name,9)) END=?2
           AND CASE WHEN a.target_type='projectless'
                    THEN instr(' '||a.prompt||' ', ' --workspace '||?3||' ')>0
                    ELSE json_array_length(a.cwds)=1 AND json_extract(a.cwds,'$[0]')=?3 END",
        rusqlite::params![thread, lane, workspace, terminal],
        |row| row.get(0),
    )?)
}

fn read(db: &Connection, workspace: &Path, now: i64) -> Result<HashMap<String, Schedule>> {
    let mut jobs = db.prepare(
        "SELECT lower(substr(name,9)),status,rrule,updated_at/1000,next_run_nominal_at/1000
         FROM automations WHERE name LIKE 'Factory %' AND kind='cron'
         AND (EXISTS (SELECT 1 FROM json_each(cwds) WHERE value=?1)
              OR (target_type='projectless' AND instr(prompt||' ', '--workspace '||?1||' ')>0))",
    )?;
    let mut rows = jobs.query([workspace.to_string_lossy().as_ref()])?;
    let mut result = HashMap::new();
    while let Some(row) = rows.next()? {
        let mut lane: String = row.get(0)?;
        if lane == "merge" {
            lane = "merge-bitbucket".into();
        }
        if !super::LANES
            .iter()
            .any(|(known, _)| super::name(*known) == lane)
        {
            continue;
        }
        let schedule = match row.get::<_, String>(1)?.as_str() {
            "PAUSED" => Schedule::Paused,
            "ACTIVE" => {
                let rule: String = row.get(2)?;
                let updated: i64 = row.get(3)?;
                match cutoff(db, &rule, row.get(4)?, now) {
                    // A newly enabled job gets two scheduled opportunities.
                    Ok(since) => Schedule::ExpectSince(if since < updated { 0 } else { since }),
                    Err(_) => Schedule::Unknown,
                }
            }
            _ => Schedule::Unknown,
        };
        result
            .entry(lane)
            .and_modify(|job| *job = Schedule::Unknown)
            .or_insert(schedule);
    }
    Ok(result)
}

fn cutoff(db: &Connection, rule: &str, anchor: Option<i64>, now: i64) -> Result<i64> {
    // Allow five minutes for delayed starts, and count jobs started up to five minutes early.
    let due = now - 300;
    if let Some(interval) = rule.strip_prefix("FREQ=MINUTELY;INTERVAL=") {
        let interval = interval.parse::<i64>()?;
        if !(1..=1440).contains(&interval) {
            return Err("invalid minute interval".into());
        }
        let period = interval * 60;
        return Ok(due
            - (due - anchor.ok_or("missing nominal start")?).rem_euclid(period)
            - period
            - 300);
    }
    // Match the desktop scheduler's local wall clock across daylight saving changes.
    let (hours, minutes) = if let Some(daily) = rule.strip_prefix("FREQ=DAILY;BYHOUR=") {
        let (hours, minutes) = daily.split_once(";BYMINUTE=").ok_or("missing minute")?;
        (
            hours
                .split(',')
                .map(str::parse)
                .collect::<std::result::Result<Vec<i64>, _>>()?,
            minutes,
        )
    } else {
        (
            (0..24).collect(),
            rule.strip_prefix("FREQ=HOURLY;BYMINUTE=")
                .ok_or("unsupported schedule")?,
        )
    };
    let minutes = minutes
        .split(',')
        .map(str::parse)
        .collect::<std::result::Result<Vec<i64>, _>>()?;
    let mut slots = Vec::new();
    for day in ["-2 days", "-1 days", "0 days"] {
        for hour in &hours {
            for minute in &minutes {
                if !(0..24).contains(hour) || !(0..60).contains(minute) {
                    return Err("invalid time".into());
                }
                let time = format!("{hour:02}:{minute:02}");
                let slot: i64 = db.query_row(
                    "SELECT unixepoch(date(?1,'unixepoch','localtime',?2)||' '||?3,'utc')",
                    rusqlite::params![due, day, time],
                    |row| row.get(0),
                )?;
                if slot <= due {
                    slots.push(slot);
                }
            }
        }
    }
    slots.sort_unstable();
    slots.dedup();
    Ok(slots.iter().rev().nth(1).ok_or("missing schedule slot")? - 300)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_needs_one_matching_job_and_a_terminal_owner() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            r#"CREATE TABLE automations(id,name,kind,cwds,target_type,prompt);
            CREATE TABLE automation_runs(automation_id,thread_id,status);
            INSERT INTO automations VALUES
              (1,'Factory Merge','cron','["~"]','projectless','F --workspace /work guide'),
              (2,'Factory Resume','cron','["/work"]','project','');
            INSERT INTO automation_runs VALUES
              (1,'old','ARCHIVED'),(1,'new','IN_PROGRESS'),(2,'other','FAILED');"#,
        )?;
        let done = |thread, lane| matches_run(&db, thread, lane, Path::new("/work"), true);
        assert!(done("old", "merge-bitbucket")?);
        assert!(done("other", "resume")?);
        assert!(!done("new", "merge-bitbucket")?);
        assert!(!done("missing", "merge-bitbucket")?);
        assert!(!done("other", "merge-bitbucket")?);
        assert!(!matches_run(
            &db,
            "old",
            "merge-bitbucket",
            Path::new("/wor"),
            true
        )?);
        db.execute(
            "UPDATE automation_runs SET status='UNKNOWN' WHERE thread_id='old'",
            [],
        )?;
        assert!(!done("old", "merge-bitbucket")?);
        db.execute(
            "UPDATE automation_runs SET status='COMPLETED' WHERE thread_id='old'",
            [],
        )?;
        assert!(done("old", "merge-bitbucket")?);
        db.execute("INSERT INTO automations SELECT 3,name,kind,cwds,target_type,prompt FROM automations WHERE id=1", [])?;
        assert!(!done("old", "merge-bitbucket")?);
        Ok(())
    }

    #[test]
    fn detects_two_misses_across_overnight_gaps_and_skips_pauses() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE automations(name,status,rrule,updated_at,next_run_nominal_at,kind,cwds,target_type,prompt);
          INSERT INTO automations VALUES
          ('Factory Intake','ACTIVE','unsupported',0,NULL,'cron','[]','projectless','--workspace /work guide'),
          ('Factory Merge','ACTIVE','FREQ=DAILY;BYHOUR=9,16;BYMINUTE=30',0,NULL,'cron','[]','projectless','--workspace /work guide'),
          ('Factory Review','PAUSED','',0,NULL,'cron','[\"/work\"]','project',''),
          ('Factory Review','ACTIVE','',0,NULL,'cron','[\"/other\"]','project','');")?;
        let time =
            |s: &str| db.query_row("SELECT unixepoch(?1,'utc')", [s], |r| r.get::<_, i64>(0));
        let now = time("2026-12-21 09:35")?;
        let jobs = read(&db, Path::new("/work"), now)?;
        assert_eq!(jobs["intake"], Schedule::Unknown);
        assert_eq!(jobs["review"], Schedule::Paused);
        assert_eq!(
            jobs["merge-bitbucket"],
            Schedule::ExpectSince(time("2026-12-20 16:25")?)
        );
        assert_eq!(
            cutoff(&db, "FREQ=MINUTELY;INTERVAL=10", Some(now + 300), now)?,
            now - 1200
        );
        Ok(())
    }
}
