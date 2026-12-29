import json
import socket
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from time import sleep

from appliance_runtime import (
    MAX_FRAME,
    ControlClient,
    ControlError,
    ControlRejected,
    InvalidControlReply,
    LifecycleOutcome,
    LifecyclePlanStatus,
    LifecycleRetryStatus,
    ServiceAction,
    ServiceAdmission,
    ServicePhase,
    ServiceState,
    UpdateAccepted,
    UpdateAction,
    UpdatePhase,
    UpdateSlot,
)


class RuntimeProtocolTest(unittest.TestCase):
    def exchange(self, call, expected, reply, error=None, error_type=ControlError):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "control.sock"
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
                server.bind(str(path))
                server.listen(1)
                server.settimeout(3)

                def serve():
                    connection, _ = server.accept()
                    with connection, connection.makefile("rb") as request:
                        connection.settimeout(3)
                        wire = request.read()
                        if callable(reply):
                            reply(connection)
                        else:
                            connection.sendall(reply)
                        return wire

                with ThreadPoolExecutor(1) as pool:
                    result = pool.submit(serve)
                    if error:
                        with self.assertRaisesRegex(error_type, error):
                            call(ControlClient(path))
                    else:
                        value = call(ControlClient(path))
                    self.assertEqual(result.result(), expected)
        if not error:
            return value

    def test_service_status_and_control(self):
        status = self.exchange(
            lambda client: client.status("worker"), b"status worker\n", b"OK worker 25 running\n"
        )
        self.assertEqual((status.pid, status.state), (25, ServiceState.RUNNING))
        result = self.exchange(
            lambda client: client.control(ServiceAction.RESTART, "worker"),
            b"restart worker\n",
            b"OK accepted\n",
        )
        self.assertEqual(result, ServiceAdmission.ACCEPTED)

    def test_service_metrics_and_rejection(self):
        metrics = self.exchange(
            lambda client: client.service_metrics("worker"),
            b"v1 metrics service worker\n",
            b"OK v1 backoff - 3 - - -\n",
        )
        self.assertEqual((metrics.phase, metrics.restarts, metrics.pid), (ServicePhase.BACKOFF, 3, None))
        self.exchange(
            lambda client: client.system_metrics(),
            b"v1 metrics system\n",
            b"ERR permission denied\n",
            "permission denied",
        )

    def test_invalid_frame_and_service(self):
        for reply, error in [
            (b"OK v1 " + b"x" * MAX_FRAME, "size limit"),
            (b"OK worker 22 running\nOK worker 1 stopped\n", "one newline"),
            (b"OK other 22 running\n", "invalid service status"),
        ]:
            self.exchange(lambda client: client.status("worker"), b"status worker\n", reply, error)
        with self.assertRaises(ValueError):
            ControlClient().status("worker\nstart network")

    def versioned(self, call, operation, value):
        return self.exchange(
            call,
            f"v1 {operation}\n".encode(),
            f"OK v1 {json.dumps(value)}\n".encode(),
        )

    def test_lifecycle(self):
        revision = "0123456789abcdef" * 4
        plan = self.versioned(ControlClient.lifecycle_plan, "lifecycle plan", {
            "revision": revision,
            "entries": [{
                "id": "worker", "kind": "service", "name": "worker",
                "desired": "enabled", "observed": {"status": "pending", "detail": "disabled"},
            }],
        })
        self.assertIs(plan.entries[0].observed.status, LifecyclePlanStatus.PENDING)
        report = self.versioned(
            lambda client: client.lifecycle_apply(plan.revision), f"lifecycle apply {revision}",
            {"revision": revision, "entries": [{"id": "worker", "outcome": "blocked", "detail": "storage"}]},
        )
        self.assertIs(report.entries[0].outcome, LifecycleOutcome.BLOCKED)
        retry = self.versioned(
            lambda client: client.lifecycle_retry("seed-db"), "lifecycle retry seed-db",
            {"id": "seed-db", "status": "retry-approved"},
        )
        self.assertIs(retry.status, LifecycleRetryStatus.RETRY_APPROVED)

    def test_update_admission_and_worker_result(self):
        for call, request in [
            (lambda client: client.update_stage("Release_12"), b"v1 update stage Release_12\n"),
            (ControlClient.update_arm, b"v1 update arm\n"),
            (ControlClient.update_discard, b"v1 update discard\n"),
        ]:
            self.assertIsInstance(self.exchange(call, request, b"OK v1 accepted\n"), UpdateAccepted)
        report = {"running_slot": "A", "trial": False, "busy": True, "slots": None, "last": None}
        status = self.versioned(ControlClient.update_status, "update status", report)
        self.assertTrue(status.busy)
        self.assertIsNone(status.last)
        slots = {
            "known_good": "A", "data_schema": 4,
            "highest_accepted": {"sequence": 12, "system": "1.3.0", "application": "2.1.0"},
            "pending": ["B", "Staged"],
        }
        report.update(busy=False, slots=slots, last={"action": "arm", "outcome": {"error": "device unavailable"}})
        status = self.versioned(ControlClient.update_status, "update status", report)
        self.assertFalse(status.busy)
        self.assertEqual(status.slots.pending, (UpdateSlot.B, UpdatePhase.STAGED))
        self.assertEqual(status.slots.highest_accepted.system, "1.3.0")
        self.assertIs(status.last.action, UpdateAction.ARM)
        self.assertEqual(status.last.outcome.error, "device unavailable")
        self.assertIsNone(status.last.outcome.slots)

        slots["pending"] = ["B", "Armed"]
        report["last"]["outcome"] = {"error": None, "slots": slots}
        status = self.versioned(ControlClient.update_status, "update status", report)
        self.assertIsNone(status.last.outcome.error)
        self.assertIs(status.last.outcome.slots.pending[1], UpdatePhase.ARMED)

    def test_versioned_input_validation_precedes_socket_access(self):
        client = ControlClient(Path("/nonexistent/control.sock"))
        for call, inputs in [
            (client.lifecycle_apply, ["", "A" * 64, "a" * 65, "1" * 63 + "\n"]),
            (client.lifecycle_retry, ["", "a--b", "b-", "1a", "Upper", "a" * 64]),
            (client.update_stage, ["", "../bundle", "é", "a" * 65, "a\narm"]),
        ]:
            for value in inputs:
                with self.subTest(value=value), self.assertRaises(ValueError):
                    call(value)

    def test_versioned_rejection_and_invalid_replies(self):
        self.exchange(ControlClient.update_arm, b"v1 update arm\n", b"ERR permission denied\n",
                      "permission denied", ControlRejected)
        for reply, error in [
            (b"OK v2 accepted\n", "expected a v1"),
            (b"OK v1 accepted", "one newline"),
            (b"OK v1 accepted\r\n", "one newline"),
            (b"OK v1 accepted \n", "expected update admission"),
            (b"OK v1 \xff\n", "not UTF-8"),
        ]:
            self.exchange(ControlClient.update_arm, b"v1 update arm\n", reply, error, InvalidControlReply)
        for reply in [
            b'{"running_slot":"A","trial":0,"busy":false,"slots":null,"last":null}',
            b'{"running_slot":"A","trial":false,"busy":false,"slots":null}',
            b'{"running_slot":"A","trial":false,"busy":false,"slots":null,"last":{"action":"arm","outcome":{}}}',
            b'{"running_slot":"A","trial":false,"busy":true,"busy":false,"slots":null,"last":null}',
            b'{"running_slot":"A","trial":false,"busy":false,"slots":null,"last":'
            b'{"action":"arm","outcome":{"error":"failed","error":null}}}',
            b'{ broken }',
        ]:
            self.exchange(ControlClient.update_status, b"v1 update status\n",
                          b"OK v1 " + reply + b"\n", "invalid control JSON", InvalidControlReply)
        self.exchange(
            lambda client: client.lifecycle_apply("a" * 64),
            b"v1 lifecycle apply " + b"a" * 64 + b"\n",
            b'OK v1 {"revision":"' + b"b" * 64 + b'","entries":[]}\n',
            "mismatched lifecycle revision", InvalidControlReply,
        )
        self.exchange(lambda client: client.lifecycle_retry("seed"), b"v1 lifecycle retry seed\n",
                      b'OK v1 {"id":"other","status":"retry-approved"}\n',
                      "mismatched first-boot job ID", InvalidControlReply)

    def test_timeout_bounds_the_whole_reply(self):
        def drip_reply(connection):
            for byte in b"OK v1 accepted\n":
                try:
                    connection.sendall(bytes([byte]))
                except BrokenPipeError:
                    break
                sleep(0.02)

        self.exchange(
            lambda client: ControlClient(client.path, timeout=0.1).update_arm(),
            b"v1 update arm\n", drip_reply, "timed out", TimeoutError,
        )
