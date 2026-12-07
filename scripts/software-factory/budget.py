#!/usr/bin/env python3
"""Choose the factory budget mode from month-to-date spend against the monthly budget."""

import argparse
import json
import time

STOP_SHARE = 0.95
PACE_SLACK = 1.1
# Early-month projections swing on a single run, so pace applies from the third day.
SETTLING = 2 * 86400


def month_bounds(now):
    local = time.localtime(now)
    start = time.mktime((local.tm_year, local.tm_mon, 1, 0, 0, 0, 0, 0, -1))
    year, month = (local.tm_year + 1, 1) if local.tm_mon == 12 else (local.tm_year, local.tm_mon + 1)
    end = time.mktime((year, month, 1, 0, 0, 0, 0, 0, -1))
    return start, end


def assess(spent, budget, now):
    start, end = month_bounds(now)
    elapsed = max(now - start, 1) / (end - start)
    pace = budget * elapsed
    projected = spent / elapsed
    if spent >= STOP_SHARE * budget:
        mode = "stop"
    elif now - start >= SETTLING and (projected > budget or spent > PACE_SLACK * pace):
        mode = "throttle"
    else:
        mode = "normal"
    return {"mode": mode, "spent": round(spent, 2), "budget": round(budget, 2), "pace": round(pace, 2),
            "projected": round(projected, 2), "remaining": round(budget - spent, 2)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spent", type=float, required=True, help="month-to-date spend in USD")
    parser.add_argument("--budget", type=float, default=10_000, help="monthly budget in USD")
    parser.add_argument("--now", type=int, default=None, help="unix seconds; defaults to now")
    args = parser.parse_args()
    if args.spent < 0 or args.budget <= 0:
        parser.error("spent must be non-negative and budget positive")
    now = time.time() if args.now is None else args.now
    print(json.dumps(assess(args.spent, args.budget, now)))


if __name__ == "__main__":
    main()
