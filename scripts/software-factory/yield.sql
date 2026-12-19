-- Factory yield over the last three days. Compare before and after harness changes:
-- sqlite3 -readonly -header -column "file:$WORKSPACE/.artifacts/software-factory/state.sqlite3?mode=ro" < yield.sql
SELECT lane, count(*) AS runs, sum(advanced > 0) AS advancing_runs,
       round(100.0 * sum(advanced = 0) / count(*)) AS idle_pct,
       round(avg(ended - started) / 60.0, 1) AS avg_minutes
FROM runs
WHERE ended IS NOT NULL AND started > strftime('%s', 'now', '-3 days')
GROUP BY lane ORDER BY runs DESC;

SELECT count(*) FILTER (WHERE state = 'verified') AS verified,
       count(*) FILTER (WHERE state = 'verified' AND key GLOB 'pr:*:merge') AS verified_merge_records,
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
