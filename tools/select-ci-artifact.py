#!/usr/bin/env python3
"""Reuse a successful main-branch CI artifact for the exact release commit."""
import argparse
import json
import os
import subprocess
import time
from pathlib import Path
from urllib.parse import urlencode

ARTIFACT = "appliance-rs-linux-x86_64"


def api_items(endpoint, key):
    pages = json.loads(subprocess.check_output(
        ["gh", "api", "--paginate", "--slurp", endpoint], text=True, timeout=60))
    return [item for page in pages for item in page[key]]


def select(repo, commit, *, query=api_items, clock=time.monotonic, pause=time.sleep,
           wait_seconds=7200, discovery_seconds=30):
    started = clock()
    endpoint = f"repos/{repo}/actions/workflows/ci.yml/runs?" + urlencode({
        "head_sha": commit, "event": "push", "branch": "main", "per_page": 100,
    })
    announced = False
    while True:
        # Check provenance even though the API request already filters runs.
        runs = [run for run in query(endpoint, "workflow_runs") if (
            run.get("head_sha") == commit
            and run.get("event") == "push"
            and run.get("head_branch") == "main"
            and run.get("path") == ".github/workflows/ci.yml"
            and (run.get("head_repository") or {}).get("full_name", "").lower() == repo.lower()
        )]
        runs.sort(key=lambda run: int(run["id"]), reverse=True)
        if (runs and runs[0].get("status") == "completed"
                and runs[0].get("conclusion") in {"failure", "timed_out", "action_required"}):
            raise RuntimeError(f"CI failed for {commit}; refusing a redundant release build")
        for run in runs:
            if run.get("status") != "completed" or run.get("conclusion") != "success":
                continue
            artifacts = query(f"repos/{repo}/actions/runs/{run['id']}/artifacts?per_page=100", "artifacts")
            for artifact in artifacts:
                origin = artifact.get("workflow_run") or {}
                if (artifact.get("name") == ARTIFACT and artifact.get("expired") is False
                        and origin.get("id") == run["id"] and origin.get("head_sha") == commit
                        and origin.get("head_branch") == "main"):
                    return str(int(run["id"])), str(int(artifact["id"]))

        pending = any(run.get("status") != "completed" for run in runs)
        if not pending and runs:
            if any(run.get("conclusion") in {"failure", "timed_out", "action_required"} for run in runs):
                raise RuntimeError(f"CI failed for {commit}; refusing a redundant release build")
            return None  # Cancelled runs, missing artifacts or expired retention.
        elapsed = clock() - started
        if not pending and elapsed >= discovery_seconds:
            return None  # Tag-only push without a corresponding main CI run.
        if elapsed >= wait_seconds:
            raise RuntimeError(f"Timed out waiting for CI for {commit}")
        if not announced:
            print(f"Waiting for main CI for {commit} to provide verified release assets", flush=True)
            announced = True
        remaining = wait_seconds - elapsed if pending else discovery_seconds - elapsed
        pause(min(15, remaining))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--require-success", action="store_true", help="fail if successful CI assets are unavailable")
    args = parser.parse_args()
    result = select(os.environ["GITHUB_REPOSITORY"], args.commit)
    if result is None and args.require_success:
        raise SystemExit("Release requires retained assets from successful main CI for this exact commit.")
    run_id, artifact_id = result or ("", "")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
        output.write(f"run-id={run_id}\nartifact-id={artifact_id}\n")
    print(f"Reusing CI run {run_id}, artifact {artifact_id}" if result else "No reusable CI artifact; building release")


if __name__ == "__main__":
    main()
