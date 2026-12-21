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

pub(super) fn schedules(workspace: &Path, now: i64) -> Result<HashMap<String, Schedule>> {
    let Some(home) = std::env::var_os("HOME") else {
        return Ok(HashMap::new());
    };
    let path = Path::new(&home).join(".codex/sqlite/codex.db");
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_millis(250))?;
    read(&db, &workspace.canonicalize()?, now)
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
