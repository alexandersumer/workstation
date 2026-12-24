//! An opt-in LaunchAgent can observe factory coverage while the agent host is stopped.

use super::{name, open, status, Lane, Result, LANES};
use clap::{Subcommand, ValueEnum};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn label(home: &Path) -> crate::error::Result<String> {
    crate::launchd::agent_label(home, "software-factory")
}

/// Free-space floors for the workspace volume; each crossing notifies once.
const DISK_FLOORS: [(u128, &str); 2] = [
    (10_000_000_000, "Disk nearly full: under 10 GB free"),
    (50_000_000_000, "Disk space low: under 50 GB free"),
];
/// fseventsd idles in single-digit megabytes; on 2026-12-17 it had silently grown to
/// 29 GB and filled swap. `scripts/fseventsd-guard` restarts it above 2 GB, so passing
/// 4 GB means the guard is not running.
const FSEVENTSD_CEILING: (u128, &str) = (
    4_000_000_000,
    "fseventsd is over 4 GB: the fseventsd guard is not keeping it down",
);
const APPLESCRIPT: &str = r#"on run argv
    display notification (item 1 of argv) with title "Software factory"
end run"#;

#[derive(Debug, Subcommand)]
pub(super) enum Action {
    /// Show the LaunchAgent definition for the currently installed executable.
    Plist,
    /// Evaluate health; optionally notify once per new issue that needs attention.
    Tick {
        #[arg(long)]
        notify: bool,
    },
    /// Show or change this workspace's expected interval for a factory lane.
    Cadence {
        lane: Lane,
        #[arg(value_parser = clap::value_parser!(i64).range(60..=86400))]
        seconds: Option<i64>,
    },
    /// Show or change this workspace's desktop notification setting.
    Notifications {
        setting: Option<NotificationSetting>,
    },
    /// Install and start the generated watchdog in the current macOS account.
    Install {
        /// Apply installation; without this flag, print the definition.
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Clone, Debug, ValueEnum)]
pub(super) enum NotificationSetting {
    On,
    Off,
}

fn escape(value: &Path) -> Result<String> {
    Ok(value
        .to_str()
        .ok_or("watchdog requires UTF-8 paths")?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;"))
}

fn definition(label: &str, workspace: &Path, executable: &Path) -> Result<String> {
    let workspace = escape(workspace)?;
    let executable = escape(executable)?;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>{label}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{executable}</string><string>factory</string>
        <string>--workspace</string><string>{workspace}</string>
        <string>watchdog</string><string>tick</string><string>--notify</string>
    </array>
    <key>RunAtLoad</key><true/>
    <key>StartInterval</key><integer>300</integer>
</dict>
</plist>
"#
    ))
}

/// The watchdog is opt-in. Refresh only the existing definition owned by workctl.
pub(crate) fn installed_agent(home: &Path) -> Result<Option<PathBuf>> {
    if !cfg!(target_os = "macos") {
        return Ok(None);
    }
    let label = label(home)?;
    let path = home
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(format!("{} is not a regular watchdog definition", path.display()).into())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let workspace = Command::new("/usr/bin/plutil")
        .args([
            "-extract",
            "ProgramArguments.3",
            "raw",
            "-expect",
            "string",
            "-n",
            "-o",
            "-",
        ])
        .arg(&path)
        .output()?;
    if !workspace.status.success() {
        return Err(format!("{} does not name a watchdog workspace", path.display()).into());
    }
    let workspace = PathBuf::from(String::from_utf8(workspace.stdout)?);
    if !workspace.is_absolute()
        || fs::read_to_string(&path)?
            != definition(&label, &workspace, &home.join(".local/bin/workctl"))?
    {
        return Err(format!(
            "{} differs from the managed watchdog definition",
            path.display()
        )
        .into());
    }
    Ok(Some(path))
}

pub(super) fn run(workspace: &Path, command: Action, now: i64) -> Result<Value> {
    let workspace = workspace.canonicalize()?;
    match command {
        Action::Tick { notify } => tick(
            &workspace,
            notify,
            now,
            crate::storage::available(&workspace),
            fseventsd_resident_bytes(),
            send_notification,
        ),
        Action::Cadence { lane, seconds } => {
            let conn = open(&workspace, now)?;
            let lane = name(lane);
            if let Some(seconds) = seconds {
                conn.execute(
                    "INSERT INTO watchdog VALUES(?1,?2)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    [&format!("cadence:{lane}"), &seconds.to_string()],
                )?;
            }
            let default = LANES
                .iter()
                .find(|(candidate, _)| name(*candidate) == lane)
                .map(|(_, cadence)| *cadence)
                .expect("known factory lane");
            Ok(json!({"lane":lane,"cadence_seconds":cadence(&conn, &lane, default)?}))
        }
        Action::Notifications { setting } => {
            let conn = open(&workspace, now)?;
            if let Some(setting) = setting {
                let value = match setting {
                    NotificationSetting::On => "on",
                    NotificationSetting::Off => "off",
                };
                conn.execute(
                    "INSERT INTO watchdog VALUES('notifications',?1)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    [value],
                )?;
            }
            Ok(json!({"desktop_notifications": notifications_enabled(&conn)?}))
        }
        Action::Plist | Action::Install { apply: false } => {
            let home = std::env::home_dir().ok_or("missing home directory")?;
            let label = label(&home)?;
            let contents = definition(&label, &workspace, &std::env::current_exe()?)?;
            Ok(json!({"label":label,"plist":contents}))
        }
        Action::Install { apply: true } => install(&workspace),
    }
}

pub(super) fn cadence(conn: &Connection, lane: &str, default: i64) -> Result<i64> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM watchdog WHERE key=?1",
            [format!("cadence:{lane}")],
            |row| row.get(0),
        )
        .optional()?;
    Ok(value
        .map(|value| value.parse())
        .transpose()?
        .unwrap_or(default))
}

fn notifications_enabled(conn: &Connection) -> Result<bool> {
    let setting: Option<String> = conn
        .query_row(
            "SELECT value FROM watchdog WHERE key='notifications'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(setting.as_deref() != Some("off"))
}

fn tick(
    workspace: &Path,
    notify: bool,
    now: i64,
    free_bytes: Option<u128>,
    fseventsd_bytes: Option<u128>,
    send: impl FnOnce(&str) -> Result<()>,
) -> Result<Value> {
    let mut conn = open(workspace, now)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut report = status(&tx, now, workspace)?;
    report["disk_free_bytes"] = json!(free_bytes.map(|bytes| bytes as u64));
    report["fseventsd_resident_bytes"] = json!(fseventsd_bytes.map(|bytes| bytes as u64));
    if notify && notifications_enabled(&tx)? {
        let alerts = desktop_alerts(&report);
        let previous: Option<String> = tx
            .query_row("SELECT value FROM watchdog WHERE key='alerts'", [], |r| {
                r.get(0)
            })
            .optional()?;
        let previous: Vec<String> = previous
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        if alerts != previous {
            let new_alerts: Vec<&str> = alerts
                .iter()
                .filter(|alert| !previous.contains(alert))
                .map(String::as_str)
                .collect();
            if !new_alerts.is_empty() {
                send(&new_alerts.join(" · "))?;
            }
            tx.execute(
                "INSERT INTO watchdog VALUES('alerts',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [serde_json::to_string(&alerts)?],
            )?;
        }
    }
    tx.commit()?;
    Ok(report)
}

fn desktop_alerts(report: &Value) -> Vec<String> {
    let mut alerts = Vec::new();
    if report["schedule_error"].is_string() {
        alerts.push("Factory schedule unavailable. Using fallback intervals".into());
    }
    for lane in report["lanes"].as_array().into_iter().flatten() {
        let Some(name) = lane["lane"].as_str() else {
            continue;
        };
        if let Some(state @ ("overdue" | "stalled" | "unknown-schedule")) = lane["state"].as_str() {
            alerts.push(format!("{name}: {state}"));
        } else if lane["coverage"] == "failed" {
            alerts.push(format!("{name}: last run failed"));
        }
    }
    if report["overdue"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
    {
        alerts.push("Eligible factory work is overdue".into());
    }
    if report["unsettled"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
    {
        alerts.push("Factory writes need readback".into());
    }
    if let Some(free) = report["disk_free_bytes"].as_u64() {
        if let Some((_, alert)) = DISK_FLOORS
            .iter()
            .find(|(floor, _)| (free as u128) < *floor)
        {
            alerts.push((*alert).into());
        }
    }
    if report["fseventsd_resident_bytes"]
        .as_u64()
        .is_some_and(|bytes| bytes as u128 > FSEVENTSD_CEILING.0)
    {
        alerts.push(FSEVENTSD_CEILING.1.into());
    }
    alerts
}

/// Resident size of the system fseventsd; `ps` reports it without root.
fn fseventsd_resident_bytes() -> Option<u128> {
    let output = Command::new("/bin/ps")
        .args(["-Axco", "rss=,comm="])
        .output()
        .ok()?;
    resident_bytes(&String::from_utf8_lossy(&output.stdout), "fseventsd")
}

fn resident_bytes(ps: &str, command: &str) -> Option<u128> {
    ps.lines().find_map(|line| {
        let (kib, name) = line.trim().split_once(char::is_whitespace)?;
        (name.trim() == command)
            .then(|| kib.parse::<u128>().ok())
            .flatten()
            .map(|kib| kib * 1024)
    })
}

fn send_notification(message: &str) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("desktop notifications require macOS".into());
    }
    let result = Command::new("/usr/bin/osascript")
        .args(["-e", APPLESCRIPT, "--", message])
        .output()?;
    if !result.status.success() {
        return Err("macOS rejected the watchdog notification".into());
    }
    Ok(())
}

fn install(workspace: &Path) -> Result<Value> {
    if !cfg!(target_os = "macos") {
        return Err("watchdog installation requires macOS".into());
    }
    let uid = unsafe { libc::geteuid() };
    let home = account_home(uid)?;
    let agents = home.join("Library/LaunchAgents");
    fs::create_dir_all(&agents)?;
    if !fs::symlink_metadata(&agents)?.is_dir() {
        return Err("LaunchAgents is not a regular directory".into());
    }
    let executable = home.join(".local/bin/workctl");
    if !executable.is_file()
        || std::env::current_exe()?.canonicalize()? != executable.canonicalize()?
    {
        return Err("run watchdog installation with the installed workctl binary".into());
    }
    let label = label(&home)?;
    let path = agents.join(format!("{label}.plist"));
    let contents = definition(&label, workspace, &executable)?;
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && fs::read_to_string(&path)? == contents => {}
        Ok(_) => {
            return Err(
                "existing watchdog definition differs; leave it in place and inspect it".into(),
            )
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            use std::io::Write;
            let mut document = tempfile::NamedTempFile::new_in(&agents)?;
            document.write_all(contents.as_bytes())?;
            document.as_file().sync_all()?;
            document.persist_noclobber(&path)?;
        }
        Err(error) => return Err(error.into()),
    }
    crate::launchd::refresh(&home, &label, &path)?;
    let service = format!("gui/{uid}/{label}");
    if !Command::new("/bin/launchctl")
        .args(["print", &service])
        .output()?
        .status
        .success()
    {
        return Err("watchdog was not visible after installation".into());
    }
    Ok(json!({"label":label,"path":path,"loaded":true}))
}

fn account_home(uid: libc::uid_t) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // Copy the account lookup immediately before invoking any other libc routine.
    let account = unsafe { libc::getpwuid(uid) };
    if account.is_null() {
        return Err("cannot find the current account's home".into());
    }
    let path = unsafe { std::ffi::CStr::from_ptr((*account).pw_dir) };
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn only_the_opted_in_managed_watchdog_is_refreshed() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        assert_eq!(installed_agent(root).unwrap(), None);
        let label = label(root).unwrap();
        let path = root
            .join("Library/LaunchAgents")
            .join(format!("{label}.plist"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let workspace = root.join("research & development");
        let binary = root.join(".local/bin/workctl");
        fs::write(&path, definition(&label, &workspace, &binary).unwrap()).unwrap();
        assert_eq!(installed_agent(root).unwrap(), Some(path.clone()));

        fs::write(
            &path,
            definition(&label, &workspace, &root.join("other-workctl")).unwrap(),
        )
        .unwrap();
        assert!(installed_agent(root).is_err());
    }

    fn tick_with_notice(workspace: &Path, now: i64) -> (Value, Option<String>) {
        tick_with_free_space(workspace, now, None)
    }

    fn tick_with_free_space(
        workspace: &Path,
        now: i64,
        free_bytes: Option<u128>,
    ) -> (Value, Option<String>) {
        tick_with_host(workspace, now, free_bytes, None)
    }

    fn tick_with_host(
        workspace: &Path,
        now: i64,
        free_bytes: Option<u128>,
        fseventsd_bytes: Option<u128>,
    ) -> (Value, Option<String>) {
        let mut notice = None;
        let report = tick(
            workspace,
            true,
            now,
            free_bytes,
            fseventsd_bytes,
            |message| {
                notice = Some(message.to_owned());
                Ok(())
            },
        )
        .unwrap();
        (report, notice)
    }

    #[test]
    fn disabling_desktop_notifications_keeps_health_checks_running() {
        let workspace = tempfile::tempdir().unwrap();
        let now = 10_000;
        let conn = open(workspace.path(), now).unwrap();
        conn.execute(
            "INSERT INTO runs(lane,started,ended,outcome) VALUES('review',?1,?1,'failed')",
            [now],
        )
        .unwrap();
        for (setting, enabled) in [
            (NotificationSetting::Off, false),
            (NotificationSetting::On, true),
        ] {
            let result = run(
                workspace.path(),
                Action::Notifications {
                    setting: Some(setting),
                },
                now,
            )
            .unwrap();
            assert_eq!(result["desktop_notifications"], enabled);
            let (report, notice) = tick_with_notice(workspace.path(), now);
            assert_eq!(report["alerts"], json!(["review: degraded"]));
            assert_eq!(
                notice.as_deref(),
                enabled.then_some("review: last run failed")
            );
        }
    }

    #[test]
    fn low_disk_space_notifies_once_per_floor_crossed() {
        let workspace = tempfile::tempdir().unwrap();
        let now = 10_000;
        open(workspace.path(), now).unwrap();
        let gb = 1_000_000_000;
        let (report, notice) = tick_with_free_space(workspace.path(), now, Some(200 * gb));
        assert_eq!(report["disk_free_bytes"], 200 * gb as u64);
        assert!(notice.is_none());
        assert_eq!(
            tick_with_free_space(workspace.path(), now, Some(40 * gb))
                .1
                .as_deref(),
            Some("Disk space low: under 50 GB free")
        );
        assert!(tick_with_free_space(workspace.path(), now, Some(30 * gb))
            .1
            .is_none());
        assert_eq!(
            tick_with_free_space(workspace.path(), now, Some(gb))
                .1
                .as_deref(),
            Some("Disk nearly full: under 10 GB free")
        );
        assert!(tick_with_free_space(workspace.path(), now, Some(200 * gb))
            .1
            .is_none());
        assert_eq!(
            tick_with_free_space(workspace.path(), now, Some(40 * gb))
                .1
                .as_deref(),
            Some("Disk space low: under 50 GB free")
        );
    }

    #[test]
    fn fseventsd_growth_notifies_once_until_it_recovers() {
        let workspace = tempfile::tempdir().unwrap();
        let now = 10_000;
        open(workspace.path(), now).unwrap();
        let mb = 1_000_000;
        let (report, notice) = tick_with_host(workspace.path(), now, None, Some(40 * mb));
        assert_eq!(report["fseventsd_resident_bytes"], 40 * mb as u64);
        assert!(notice.is_none());
        let alert = Some(FSEVENTSD_CEILING.1);
        assert_eq!(
            tick_with_host(workspace.path(), now, None, Some(5_000 * mb))
                .1
                .as_deref(),
            alert
        );
        assert!(
            tick_with_host(workspace.path(), now, None, Some(9_000 * mb))
                .1
                .is_none()
        );
        assert!(tick_with_host(workspace.path(), now, None, Some(40 * mb))
            .1
            .is_none());
        assert_eq!(
            tick_with_host(workspace.path(), now, None, Some(5_000 * mb))
                .1
                .as_deref(),
            alert
        );
    }

    #[test]
    fn resident_size_comes_from_the_exact_command() {
        let ps = "  7680 fseventsd-helper\n 13568 fseventsd\n   512 launchd\n";
        assert_eq!(resident_bytes(ps, "fseventsd"), Some(13568 * 1024));
        assert_eq!(resident_bytes(ps, "mds"), None);
    }

    #[test]
    fn partial_scans_stay_visible_and_failed_or_missed_runs_notify_once() {
        let workspace = tempfile::tempdir().unwrap();
        let now = 10_000;
        let conn = open(workspace.path(), now).unwrap();
        conn.execute(
            "INSERT INTO runs(lane,started,ended,outcome) VALUES('review',?1,?1,'partial')",
            [now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO watchdog VALUES('alerts','[\"review: degraded\"]')",
            [],
        )
        .unwrap();
        let (report, notice) = tick_with_notice(workspace.path(), now);
        assert_eq!(report["alerts"], json!(["review: degraded"]));
        assert!(notice.is_none());

        conn.execute("UPDATE runs SET outcome='failed'", [])
            .unwrap();
        assert!(tick(workspace.path(), true, now, None, None, |_| Err(
            "send failed".into()
        ))
        .is_err());
        assert_eq!(
            tick_with_notice(workspace.path(), now).1.as_deref(),
            Some("review: last run failed")
        );
        assert!(tick_with_notice(workspace.path(), now).1.is_none());

        conn.execute("UPDATE runs SET started=0,ended=0", [])
            .unwrap();
        assert_eq!(
            tick_with_notice(workspace.path(), now).1.as_deref(),
            Some("review: overdue")
        );
        conn.execute(
            "UPDATE runs SET started=?1,ended=?1,outcome='complete'",
            [now],
        )
        .unwrap();
        assert!(tick_with_notice(workspace.path(), now).1.is_none());
        conn.execute("UPDATE runs SET outcome='failed'", [])
            .unwrap();
        assert_eq!(
            tick_with_notice(workspace.path(), now).1.as_deref(),
            Some("review: last run failed")
        );
    }

    #[test]
    fn new_overdue_work_and_write_readback_alerts_do_not_repeat_active_alerts() {
        let workspace = tempfile::tempdir().unwrap();
        let now = 10_000;
        let conn = open(workspace.path(), now).unwrap();
        conn.execute(
            "INSERT INTO work(key,repo,source,criterion,owner,next_action,capability,due,
                              state,evidence,admitted,updated)
             VALUES('item','repo','source','done','owner','check','capability',?1,'ready','',?1,?1)",
            [now],
        )
        .unwrap();
        assert_eq!(
            tick_with_notice(workspace.path(), now).1.as_deref(),
            Some("Eligible factory work is overdue")
        );
        conn.execute(
            "INSERT INTO receipts(resource,token,action,expected,intent,deadline,prepared,result)
             VALUES('resource','token','action','expected','intent',?1,?1,'pending')",
            [now],
        )
        .unwrap();
        assert_eq!(
            tick_with_notice(workspace.path(), now).1.as_deref(),
            Some("Factory writes need readback")
        );
        conn.execute("UPDATE work SET state='verified'", [])
            .unwrap();
        assert!(tick_with_notice(workspace.path(), now).1.is_none());
    }
}
