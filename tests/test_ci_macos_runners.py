from __future__ import annotations

import importlib.util
import json
import subprocess
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[1]


def _load(name: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


needs = _load("ci_needs_macos")
retry = _load("retry_unassigned_jobs")
REPO = "dweb-channel/4c"


@pytest.mark.parametrize(
    ("files", "expected"),
    [
        (["web/src/App.tsx", "docs/index.md", "README.md", "screenshots/overview.webp"], False),
        (["web/src/App.tsx", ".config/project-harness/baseline.json", "AGENTS.md"], False),
        ([], False),
        (["web/src/App.tsx", "crates/cccc-core/src/lib.rs"], True),
        (["Cargo.lock"], True),
        ([".github/workflows/ci.yml"], True),
        (["crates/cccc-cli/README.md"], True),
        (["something-new/file"], True),
    ],
)
def test_macos_is_skipped_only_for_changes_it_does_not_test(files, expected):
    assert needs.needs_macos(files) is expected


def _required_result(**results) -> int:
    workflow = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))
    script = workflow["jobs"]["ci-required"]["steps"][0]["run"]
    macos = results.pop("macos")
    context = {name: {"result": "success", "outputs": {}} for name in ("quality", "web", "package")}
    context["changes"] = {"result": "success", "outputs": {"macos": macos} if macos else {}}
    context |= {name.replace("_", "-"): {"result": r, "outputs": {}} for name, r in results.items()}
    if "changes" in results:
        context["changes"] = {"result": results["changes"], "outputs": {}}
    env = {"NEEDS_CONTEXT": json.dumps(context), "PATH": "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin"}
    return subprocess.run(["bash", "-c", script], env=env, capture_output=True).returncode


def test_the_summary_accepts_a_skipped_macos_job_only_when_it_was_not_needed():
    assert _required_result(macos="true", tui_macos_smoke="success") == 0
    assert _required_result(macos="false", tui_macos_smoke="skipped") == 0
    assert _required_result(macos="true", tui_macos_smoke="skipped") != 0
    assert _required_result(macos="true", tui_macos_smoke="cancelled") != 0
    assert _required_result(macos="false", tui_macos_smoke="skipped", web="failure") != 0
    assert _required_result(macos=None, tui_macos_smoke="skipped", changes="failure") != 0


def _job(name, conclusion, **more):
    return {"id": hash(name), "name": name, "conclusion": conclusion, "steps": [{}], "runner_id": 5, **more}


LOST = _job("tui-macos-smoke", "cancelled", steps=[], runner_id=0)
LOST_FAILURE = _job("workspace (macos-15)", "failure", steps=[], runner_id=0)
NOTE = [{"message": "The job was not acquired by Runner of type hosted even after multiple attempts"}]


def _should_retry(jobs, notes=NOTE, attempt=1, latest_run_id=1, workflow="ci.yml"):
    def api(path):
        if path.endswith("/annotations"):
            return notes
        if "/actions/workflows/" in path and "/runs?" in path:
            return {"workflow_runs": [{"id": latest_run_id}]}
        return {"jobs": jobs}

    run = {"id": 1, "run_attempt": attempt, "head_branch": "main", "head_sha": "a"}
    run["path"] = f".github/workflows/{workflow}"
    return retry.should_retry(api, REPO, run)


def test_only_a_missing_runner_is_retried():
    done = _job("web", "success")
    summary = _job("ci-required", "failure")
    assert _should_retry([done, LOST, summary])
    # GitHub also marks runner-acquisition timeouts as conclusion=failure with empty steps/runner_id.
    assert _should_retry([done, LOST_FAILURE], workflow="workspace.yml")
    # A real failure, a cancelled run, a newer run of the same workflow, or too many attempts.
    assert not _should_retry([_job("web", "failure"), LOST, summary])
    assert not _should_retry([done, LOST], notes=[{"message": "The run was canceled by @someone."}])
    assert not _should_retry([done, _job("tui-macos-smoke", "cancelled")])
    assert not _should_retry([done, _job("workspace (macos-15)", "failure")])
    assert not _should_retry([done, LOST], latest_run_id=2)
    assert not _should_retry([done, LOST_FAILURE], latest_run_id=2, workflow="workspace.yml")
    assert _should_retry([done, LOST], latest_run_id=2, workflow="release.yml")
    assert not _should_retry([done, LOST], attempt=retry.ATTEMPTS)
    assert not _should_retry([done, summary])


def test_every_workflow_with_a_macos_job_is_retried():
    workflows = [
        yaml.safe_load(path.read_text(encoding="utf-8"))
        for path in (ROOT / ".github/workflows").glob("*.yml")
    ]
    watched = next(w for w in workflows if w["name"] == "Retry jobs without a runner")
    stops = {
        path.name
        for path in (ROOT / ".github/workflows").glob("*.yml")
        if (yaml.safe_load(path.read_text(encoding="utf-8")).get("concurrency") or {}).get("cancel-in-progress")
    }
    assert {f"/{name}" for name in stops} == set(retry.ONE_AT_A_TIME)
    macos = {w["name"] for w in workflows if "macos-" in json.dumps(w["jobs"], default=str)}
    assert macos - {"T1008 release cache benchmark"} <= set(watched[True]["workflow_run"]["workflows"])
