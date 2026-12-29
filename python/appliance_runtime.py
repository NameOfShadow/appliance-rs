"""Typed guest-local client for the appliance control socket."""

import re
import socket
from dataclasses import dataclass
from enum import Enum
from pathlib import Path

SOCKET = Path("/run/appliance/control.sock")
MAX_FRAME = 48 * 1024
SERVICE_NAME = re.compile(r"[A-Za-z0-9_.-]{1,64}")


class ControlError(Exception):
    """The peer rejected a request or returned an invalid reply."""


class ServiceState(str, Enum):
    RUNNING = "running"
    WAITING = "waiting"
    STOPPED = "stopped"


class ServiceAction(str, Enum):
    START = "start"
    STOP = "stop"
    RESTART = "restart"


class ServiceAdmission(str, Enum):
    ACCEPTED = "accepted"
    ALREADY_RUNNING = "already running"


class ServicePhase(str, Enum):
    WAITING = "waiting"
    STARTING = "starting"
    READY = "ready"
    UNHEALTHY = "unhealthy"
    BACKOFF = "backoff"
    STOPPING = "stopping"
    SUCCEEDED = "succeeded"
    FAILED = "failed"
    STOPPED = "stopped"


@dataclass(frozen=True)
class ServiceStatus:
    name: str
    pid: int | None
    state: ServiceState


@dataclass(frozen=True)
class ServiceMetrics:
    phase: ServicePhase
    pid: int | None
    restarts: int
    uptime_ms: int | None
    cpu_ticks: int | None
    resident_bytes: int | None


@dataclass(frozen=True)
class SystemMetrics:
    uptime_ms: int | None
    cpu_busy_ticks: int | None
    cpu_total_ticks: int | None
    memory_total_bytes: int | None
    memory_available_bytes: int | None
    data_total_bytes: int | None
    data_available_bytes: int | None
    network_rx_bytes: int | None
    network_tx_bytes: int | None


def _service(name: str, *, observable: bool = False) -> str:
    if not SERVICE_NAME.fullmatch(name) and not (observable and name == "@guest-exec"):
        raise ValueError("invalid service name")
    return name


def _unsigned(token: str, bits: int = 64) -> int:
    if not re.fullmatch(r"[0-9]{1,20}", token) or int(token) >= 1 << bits:
        raise ValueError("invalid unsigned integer")
    return int(token)


def _number(token: str, bits: int = 64) -> int | None:
    return None if token == "-" else _unsigned(token, bits)


class ControlClient:
    """Connect with the current process credentials. Admission is asynchronous."""

    def __init__(self, path: Path = SOCKET, timeout: float = 2.0) -> None:
        self.path = path
        self.timeout = timeout

    def _request(self, operation: str) -> str:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
            peer.settimeout(self.timeout)
            peer.connect(str(self.path))
            peer.sendall(operation.encode("ascii") + b"\n")
            peer.shutdown(socket.SHUT_WR)
            with peer.makefile("rb") as reply:
                frame = reply.read(MAX_FRAME + 1)
        if len(frame) > MAX_FRAME:
            raise ControlError("control frame exceeds size limit")
        try:
            text = frame.decode("utf-8")
        except UnicodeError as error:
            raise ControlError("control frame is not UTF-8") from error
        if not text.endswith("\n") or "\n" in text[:-1] or "\r" in text:
            raise ControlError("expected one newline-terminated control frame")
        line = text[:-1]
        if line.startswith("ERR "):
            raise ControlError(line[4:])
        if not line.startswith("OK "):
            raise ControlError("invalid control reply")
        return line[3:]

    def status(self, name: str) -> ServiceStatus:
        payload = self._request(f"status {_service(name)}")
        try:
            service, pid, state = payload.split()
            if service != name:
                raise ValueError("mismatched service")
            return ServiceStatus(service, _unsigned(pid, 32) or None, ServiceState(state))
        except ValueError as error:
            raise ControlError("invalid service status reply") from error

    def control(self, action: ServiceAction, name: str) -> ServiceAdmission:
        payload = self._request(f"{ServiceAction(action).value} {_service(name)}")
        try:
            return ServiceAdmission(payload)
        except ValueError as error:
            raise ControlError("invalid service admission reply") from error

    def service_metrics(self, name: str) -> ServiceMetrics:
        payload = self._request(f"v1 metrics service {_service(name, observable=True)}")
        try:
            version, phase, pid, restarts, uptime, cpu, rss = payload.split()
            if version != "v1":
                raise ValueError("unexpected protocol version")
            return ServiceMetrics(
                ServicePhase(phase), _number(pid, 32), _unsigned(restarts),
                _number(uptime), _number(cpu), _number(rss),
            )
        except ValueError as error:
            raise ControlError("invalid service metrics reply") from error

    def system_metrics(self) -> SystemMetrics:
        payload = self._request("v1 metrics system")
        try:
            version, *values = payload.split()
            if version != "v1" or len(values) != 9:
                raise ValueError("unexpected metrics reply shape")
            return SystemMetrics(*map(_number, values))
        except ValueError as error:
            raise ControlError("invalid system metrics reply") from error
