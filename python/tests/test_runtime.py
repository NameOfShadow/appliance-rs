import socket
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from appliance_runtime import (
    MAX_FRAME,
    ControlClient,
    ControlError,
    ServiceAction,
    ServiceAdmission,
    ServicePhase,
    ServiceState,
)


class RuntimeProtocolTest(unittest.TestCase):
    def exchange(self, call, expected, reply, error=None):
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
                        connection.sendall(reply)
                        return wire

                with ThreadPoolExecutor(1) as pool:
                    result = pool.submit(serve)
                    if error:
                        with self.assertRaisesRegex(ControlError, error):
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
