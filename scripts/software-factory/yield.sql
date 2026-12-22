-- Factory yield over the last three days. Compare before and after harness changes:
-- sqlite3 -readonly -header -column "file:$WORKSPACE/.artifacts/software-factory/state.sqlite3?mode=ro" < yield.sql
SELECT lane, count(*) AS runs, sum(advanced > 0) AS runs_with_activity,
       round(100.0 * sum(coalesce(advanced,0) = 0) / count(*)) AS idle_pct,
       round(avg(ended - started) / 60.0, 1) AS avg_minutes
FROM runs
WHERE ended IS NOT NULL AND started > strftime('%s', 'now', '-3 days')
GROUP BY lane ORDER BY runs DESC;

SELECT count(*) FILTER (WHERE state = 'verified') AS verified,
       count(*) FILTER (WHERE state = 'verified' AND key GLOB 'pr:*:merge') AS verified_merge_records,
       count(*) FILTER (WHERE state = 'verified' AND key GLOB 'pr:*:runtime') AS verified_runtime_records,
       count(*) FILTER (WHERE state = 'verified' AND key GLOB 'pr:*:rollout:*') AS verified_rollout_records,
       count(*) FILTER (WHERE state = 'verified' AND key GLOB 'ask:*') AS verified_asks,
       count(*) FILTER (WHERE state = 'canceled') AS canceled,
       round(100.0 * sum(state = 'canceled') / count(*)) AS churn_pct,
       round(sum(state = 'verified') / 3.0, 1) AS verified_per_day
FROM work
WHERE state IN ('verified', 'canceled') AND updated > strftime('%s', 'now', '-3 days');

SELECT count(*) AS open_asks, round(avg(strftime('%s', 'now') - updated) / 3600.0) AS avg_age_hours,
       round(max(strftime('%s', 'now') - updated) / 86400.0, 1) AS oldest_days
FROM work
WHERE owner = 'alexander' AND state IN ('ready', 'active', 'waiting', 'blocked');

-- Count each verified target once even when multiple sends precede the same closure.
-- Exclude the newest day until its full response window has elapsed.
WITH sends AS (
    SELECT target, prepared, lag(prepared) OVER (PARTITION BY target ORDER BY prepared,id) AS previous
    FROM receipts
    WHERE action='dispatch' AND result='applied' AND target IS NOT NULL
      AND prepared >= unixepoch('now','-9 days') AND prepared <= unixepoch('now','-1 day')
)
SELECT count(*) AS dispatches, count(DISTINCT target) AS distinct_targets,
       count(*) FILTER (WHERE prepared-previous < 86400) AS repeats_within_24h,
       count(DISTINCT target) FILTER (WHERE state='verified' AND updated BETWEEN prepared+1 AND prepared+86400)
           AS verified_targets_24h,
       count(DISTINCT target) FILTER (WHERE state='verified' AND updated BETWEEN prepared+1 AND prepared+86400
           AND target NOT GLOB 'ask:*' AND target NOT GLOB 'inbox:*' AND target NOT GLOB 'audit:*'
           AND target NOT GLOB 'workstation:*') AS verified_excluding_admin_24h
FROM sends LEFT JOIN work ON key=target WHERE prepared >= unixepoch('now','-8 days');

SELECT count(*) AS unresolved, count(*) FILTER (WHERE due<=unixepoch()) AS due,
       count(*) FILTER (WHERE key GLOB 'audit:*') AS open_findings,
       round(avg(unixepoch()-coalesce(gate_since,updated))/3600.0,1) AS mean_age_hours
FROM work WHERE state IN ('waiting','blocked') OR (key GLOB 'audit:*' AND state IN ('active','ready'));
