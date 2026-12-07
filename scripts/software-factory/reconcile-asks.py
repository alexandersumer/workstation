#!/usr/bin/env python3
"""Reconcile all current head-bound PR asks from fresh read-only provider state."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import re
import subprocess

from pathlib import Path


WORKCTL = str(Path.home() / ".local/bin/workctl")
PR = re.compile(r"^(pr:(bitbucket|github)/([\w.-]+/[\w.-]+)/(\d+)):")


def read_json(*args):
    result = subprocess.run(args, stdin=subprocess.DEVNULL, capture_output=True, text=True,
                            timeout=20, check=True)
    return json.loads(result.stdout)


def reconcile(workspace, reference, run):
    resource, provider, repo, number = reference
    try:
        if provider == "bitbucket":
            item = read_json(WORKCTL, "--json", "pull-request", "read",
                             "--non-interactive", "show", f"{repo}#{number}")
            state = item["state"].lower()
            head = item.get("source", {}).get("commit", {}).get("hash")
            url = f"https://bitbucket.org/{repo}/pull-requests/{number}"
        else:
            item = read_json("gh", "pr", "view", number, "--repo", repo, "--json", "state,headRefOid,url")
            state, head, url = item["state"].lower(), item["headRefOid"], item["url"]
        if state in {"declined", "superseded"}:
            state = "closed"
        if state not in {"open", "closed", "merged"}:
            raise ValueError("unrecognized provider state")
        args = [WORKCTL, "--json", "factory", "--workspace", workspace, "reconcile-pr-asks",
                resource, state, "--evidence", f"{url} provider state {state}, source {head or 'unavailable'}"]
        if run is not None:
            args.extend(("--run", str(run)))
        if state == "open" and head:
            args.extend(("--head", head))
        return read_json(*args)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
        return {"resource": resource, "failure": type(error).__name__}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--run", type=int, help="record cancellations in this open factory run")
    args = parser.parse_args()
    references = {}
    offset = 0
    while True:
        result = read_json(WORKCTL, "--json", "factory", "--workspace", args.workspace,
                           "list", "--owner", "alexander", "--open", "--limit", "200",
                           "--offset", str(offset))
        for item in result["items"]:
            if match := PR.match(item["key"]):
                references[match[1]] = match.groups()
        if len(result["items"]) < 200:
            break
        offset += 200
    with ThreadPoolExecutor(max_workers=4) as executor:
        results = list(executor.map(lambda reference: reconcile(args.workspace, reference, args.run),
                                    references.values()))
    print(json.dumps({"checked": len(results), "canceled": [
        key for item in results for key in item.get("canceled", [])
    ], "unavailable": [item["resource"] for item in results if "failure" in item]}))


if __name__ == "__main__":
    main()
