"""Print whether a push or pull request changes anything that the macOS job tests.

GitHub's macOS runners are scarce, so changes that cannot affect the job do not wait for one.
Whenever this cannot tell, the answer is yes.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys

# The macOS job only runs Rust tests. None of them reads these files.
UNRELATED = (
    "web/",
    "docs/",
    "assets/",
    "screenshots/",
    "audits/",
    "tests/",
    "docker/",
    "examples/",
    ".config/project-harness/",
)


def needs_macos(files: list[str]) -> bool:
    return any(not f.startswith(UNRELATED) and not ("/" not in f and f.endswith(".md")) for f in files)


def _run(*command: str) -> str:
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def base(event: str, repo: str, branch: str) -> str | None:
    """The commit that all changes are counted from."""
    if event == "pull_request":
        # A pull request is checked out as its merge commit.
        return "HEAD^1"
    if event != "push":
        return None
    # Not the previous push: its run may have failed or been cancelled by this one.
    query = f"branch={branch}&event=push&status=success&per_page=1"
    runs = json.loads(_run("gh", "api", f"repos/{repo}/actions/workflows/ci.yml/runs?{query}"))
    return next((run["head_sha"] for run in runs["workflow_runs"]), None)


def main() -> int:
    env = os.environ
    try:
        since = base(env["GITHUB_EVENT_NAME"], env["GITHUB_REPOSITORY"], env["GITHUB_REF_NAME"])
        if since is None:
            needed = True
        else:
            _run("git", "merge-base", "--is-ancestor", since, "HEAD")
            changed = _run("git", "diff", "--name-only", "--no-renames", "-z", since, "HEAD")
            needed = needs_macos([f for f in changed.split("\0") if f])
    except (subprocess.CalledProcessError, KeyError, ValueError) as error:
        print(f"Could not compare the changes: {error}", file=sys.stderr)
        needed = True
    print(f"macos={'true' if needed else 'false'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
