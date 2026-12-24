"""Rerun a workflow whose only problem is that GitHub had no runner for a job.

GitHub cancels a job that got no runner within 15 minutes. Nothing was tested then, so the
job is tried again. A run with any real failure is left alone.
"""

from __future__ import annotations

import json
import os
import subprocess
from collections.abc import Callable

Api = Callable[[str], object]
ATTEMPTS = 4
NO_RUNNER = "was not acquired by Runner"
# Rerunning an old commit there would cancel the run of the newest one.
ONE_AT_A_TIME = ("/ci.yml", "/workspace.yml")
# Fails because another job did not succeed.
SUMMARY = "ci-required"


def without_runner(api: Api, repo: str, job: dict) -> bool:
    if job["conclusion"] != "cancelled" or job.get("steps") or job.get("runner_id"):
        return False
    notes = api(f"repos/{repo}/check-runs/{job['id']}/annotations")
    return any(NO_RUNNER in (note.get("message") or "") for note in notes)


def should_retry(api: Api, repo: str, run: dict) -> bool:
    if run["run_attempt"] >= ATTEMPTS:
        return False
    if run["path"].endswith(ONE_AT_A_TIME):
        head = api(f"repos/{repo}/commits/{run['head_branch']}")
        if head["sha"] != run["head_sha"]:
            return False
    jobs = api(f"repos/{repo}/actions/runs/{run['id']}/jobs?filter=latest&per_page=100")["jobs"]
    failed = [
        job
        for job in jobs
        if job["conclusion"] not in ("success", "skipped", "neutral") and job["name"] != SUMMARY
    ]
    return bool(failed) and all(without_runner(api, repo, job) for job in failed)


def _api(path: str) -> object:
    result = subprocess.run(["gh", "api", path], check=True, capture_output=True, text=True)
    return json.loads(result.stdout)


def main() -> int:
    repo = os.environ["GITHUB_REPOSITORY"]
    run = _api(f"repos/{repo}/actions/runs/{os.environ['RUN_ID']}")
    if not should_retry(_api, repo, run):
        print("Nothing to retry.")
        return 0
    subprocess.run(["gh", "run", "rerun", str(run["id"]), "--failed", "--repo", repo], check=True)
    print(f"Retried run {run['id']} after attempt {run['run_attempt']}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
