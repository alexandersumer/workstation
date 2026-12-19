#!/usr/bin/env python3
"""Choose the factory budget mode from month-to-date spend against the monthly budget."""

import argparse
import fcntl
import json
import math
from pathlib import Path
import time

STOP_SHARE = 0.95
MAX_AGE = 3600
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
    elif now - start >= SETTLING and projected > budget:
        mode = "throttle"
    else:
        mode = "normal"
    return {"mode": mode, "spent": round(spent, 2), "budget": round(budget, 2), "pace": round(pace, 2),
            "projected": round(projected, 2), "remaining": round(budget - spent, 2)}


def observed(spent, budget, now, cache):
    """Keep a single monthly reading across lanes. Never extend its age on fallback."""
    try:
        with cache.open("a+") as file:
            fcntl.flock(file, fcntl.LOCK_EX)
            file.seek(0)
            try:
                reading = json.load(file)
                at, previous = reading["at"], reading["spent"]
                valid = (type(at) in (int, float) and month_bounds(now)[0] <= at <= now
                         and type(previous) in (int, float) and math.isfinite(previous) and previous >= 0)
            except (ValueError, KeyError, TypeError, OverflowError):
                valid = False
            if spent is not None:
                # A late response must not lower another lane's month-to-date total.
                if valid and previous > spent:
                    spent = None
                else:
                    file.truncate(0)
                    json.dump({"at": now, "spent": spent}, file)
                    return dict(assess(spent, budget, now), usage="live")
            if valid and now - at <= MAX_AGE:
                result = assess(previous, budget, now)
                if result["mode"] == "normal":
                    result["mode"] = "throttle"
                return dict(result, usage="cached", age_seconds=int(now - at))
    except OSError:
        if spent is not None:
            return dict(assess(spent, budget, now), usage="live-cache-error")
    return {"mode": "stop", "usage": "unavailable", "budget": budget, "spent": None}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--unavailable", action="store_true", help="no current usage reading")
    parser.add_argument("--cache", type=Path, help="private factory usage file shared by scheduled lanes")
    source.add_argument("--spent", type=float, help="month-to-date spend in USD")
    parser.add_argument("--budget", type=float, default=10_000, help="monthly budget in USD")
    parser.add_argument("--now", type=int, default=None, help="unix seconds; defaults to now")
    args = parser.parse_args()
    if args.unavailable and not args.cache:
        parser.error("--unavailable requires --cache")
    if (not math.isfinite(args.budget) or args.budget <= 0
            or args.spent is not None and (not math.isfinite(args.spent) or args.spent < 0)):
        parser.error("spent must be non-negative and budget positive")
    now = time.time() if args.now is None else args.now
    result = (observed(args.spent, args.budget, now, args.cache) if args.cache
              else assess(args.spent, args.budget, now))
    print(json.dumps(result))


if __name__ == "__main__":
    main()
