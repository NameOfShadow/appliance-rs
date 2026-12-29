"""Exercise CI artifact selection without network access or real delays."""
import copy
import importlib.util
import json
import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location(
    "select_ci_artifact", Path(__file__).resolve().parents[1] / "select-ci-artifact.py")
SELECT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SELECT)
REPO = "owner/appliance-rs"
COMMIT = "a" * 40


class Selection(unittest.TestCase):
    def setUp(self):
        self.run = {"id": 12, "head_sha": COMMIT, "event": "workflow_dispatch", "head_branch": "main",
                    "path": ".github/workflows/build.yml", "head_repository": {"full_name": REPO},
                    "status": "completed", "conclusion": "success"}
        self.artifact = {"id": 34, "name": SELECT.ARTIFACT, "expired": False,
                         "workflow_run": {"id": 12, "head_sha": COMMIT, "head_branch": "main"}}
        self.runs = [self.run]
        self.artifacts = [self.artifact]
        self.seconds = 0
        self.queries = []

    def query(self, endpoint, key):
        self.queries.append((endpoint, key))
        return self.runs if key == "workflow_runs" else self.artifacts

    def pause(self, seconds):
        self.seconds += seconds

    def select(self, **kwargs):
        return SELECT.select(REPO, COMMIT, query=self.query, clock=lambda: self.seconds,
                             pause=self.pause, **kwargs)

    def test_release_cli_requires_retained_successful_ci_assets(self):
        with patch.object(SELECT, "select", return_value=None), \
             patch.dict("os.environ", {"GITHUB_REPOSITORY": REPO}), \
             patch("sys.argv", ["select-ci-artifact.py", "--commit", COMMIT, "--require-success"]):
            with self.assertRaisesRegex(SystemExit, "retained assets from a successful main-branch release build"):
                SELECT.main()

    def test_completed_ci_is_reused_without_waiting(self):
        self.assertEqual(self.select(), ("12", "34"))
        self.assertEqual(self.seconds, 0)
        endpoint = self.queries[0][0]
        self.assertIn("/workflows/build.yml/runs?", endpoint)
        self.assertIn("head_sha=" + COMMIT, endpoint)
        self.assertIn("event=workflow_dispatch", endpoint)
        self.assertIn("branch=main", endpoint)

    def test_untrusted_or_different_commit_runs_are_never_reused(self):
        for field, value in [("head_sha", "b" * 40), ("event", "pull_request"), ("event", "push"),
                             ("path", ".github/workflows/ci.yml"),
                             ("head_branch", "feature"), ("path", ".github/workflows/other.yml"),
                             ("head_repository", {"full_name": "other/fork"}), ("head_repository", None)]:
            with self.subTest(field=field, value=value):
                self.runs = [dict(self.run, **{field: value})]
                self.queries = []
                self.assertIsNone(self.select(discovery_seconds=0))
                self.assertEqual(len(self.queries), 1)

    def test_expired_missing_and_mismatched_artifacts_need_a_build(self):
        for update in [{"expired": True}, {"name": "unrelated"}, {"workflow_run": None},
                       {"workflow_run": {"id": 99, "head_sha": COMMIT, "head_branch": "main"}},
                       {"workflow_run": {"id": 12, "head_sha": "b" * 40, "head_branch": "main"}},
                       {"workflow_run": {"id": 12, "head_sha": COMMIT, "head_branch": "feature"}}]:
            with self.subTest(update=update):
                self.artifacts = [dict(self.artifact, **update)]
                self.assertIsNone(self.select())
        self.artifacts = []
        self.assertIsNone(self.select())

    def test_waits_for_a_queued_exact_release_build(self):
        queued = dict(self.run, status="queued", conclusion=None)
        snapshots = iter([[], [queued], [self.run]])
        original_query = self.query

        def query(endpoint, key):
            if key == "workflow_runs":
                self.runs = next(snapshots)
            return original_query(endpoint, key)

        self.query = query
        self.assertEqual(self.select(), ("12", "34"))
        self.assertEqual(self.seconds, 30)

    def test_tag_without_release_build_has_no_artifact(self):
        self.runs = []
        self.assertIsNone(self.select())
        self.assertEqual(self.seconds, 30)

    def test_failed_ci_and_wait_timeout_do_not_start_duplicate_builds(self):
        self.runs = [dict(self.run, conclusion="failure")]
        with self.assertRaisesRegex(RuntimeError, "Release build failed"):
            self.select()
        self.runs = [dict(self.run, status="in_progress", conclusion=None)]
        with self.assertRaisesRegex(RuntimeError, "Timed out"):
            self.select(wait_seconds=20)
        self.assertEqual(self.seconds, 20)

    def test_cancelled_build_has_no_artifact(self):
        self.runs = [dict(self.run, conclusion="cancelled")]
        self.assertIsNone(self.select())

    def test_previous_success_for_same_commit_can_be_reused_during_rerun(self):
        pending = copy.deepcopy(self.run)
        pending.update(id=99, status="in_progress", conclusion=None)
        self.runs = [pending, self.run]
        self.assertEqual(self.select(), ("12", "34"))

    def test_latest_failed_ci_is_not_bypassed_by_an_older_success(self):
        self.runs = [self.run, dict(self.run, id=99, conclusion="failure")]
        with self.assertRaisesRegex(RuntimeError, "Release build failed"):
            self.select()

    def test_api_errors_propagate_instead_of_triggering_another_build(self):
        def unavailable(endpoint, key):
            raise subprocess.CalledProcessError(1, ["gh", "api"])

        self.query = unavailable
        with self.assertRaises(subprocess.CalledProcessError):
            self.select()

    def test_all_api_pages_are_considered(self):
        with patch.object(SELECT.subprocess, "check_output", return_value=json.dumps(
                [{"workflow_runs": []}, {"workflow_runs": [self.run]}])) as call:
            self.assertEqual(SELECT.api_items("endpoint", "workflow_runs"), [self.run])
            self.assertIn("--paginate", call.call_args.args[0])


if __name__ == "__main__":
    unittest.main()
