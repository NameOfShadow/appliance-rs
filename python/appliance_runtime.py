"""Typed guest-local client for the appliance control socket."""

import json
import math
import re
import socket
from dataclasses import dataclass
from enum import Enum
from pathlib import Path
from time import monotonic

SOCKET = Path("/run/appliance/control.sock")
MAX_FRAME = 48 * 1024
SERVICE_NAME = re.compile(r"[A-Za-z0-9_.-]{1,64}")


class ControlError(Exception):
    """The peer rejected a request or returned an invalid reply."""


class ControlRejected(ControlError):
    """The server rejected the request."""


class InvalidControlReply(ControlError):
    """The server returned a malformed or unexpected reply."""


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


class LifecycleResourceKind(str, Enum):
    NETWORK = "network"
    SERVICE = "service"
    STORAGE = "storage"
    IDENTITY = "identity"


class LifecycleDesired(str, Enum):
    BAKED = "baked"
    MOUNTED = "mounted"
    ENABLED = "enabled"
    DISABLED = "disabled"
    PRESENT = "present"
    LOCKED = "locked"
    UNLOCKED = "unlocked"


class LifecyclePlanStatus(str, Enum):
    SATISFIED = "satisfied"
    PENDING = "pending"
    BLOCKED = "blocked"


class LifecycleOutcome(str, Enum):
    SATISFIED = "satisfied"
    ACCEPTED = "accepted"
    BLOCKED = "blocked"
    CHANGED = "changed"
    FAILED = "failed"


class LifecycleRetryStatus(str, Enum):
    RETRY_APPROVED = "retry-approved"


class UpdateSlot(str, Enum):
    A = "A"
    B = "B"


class UpdatePhase(str, Enum):
    STAGED = "Staged"
    ARMED = "Armed"
    ATTEMPTED = "Attempted"


class UpdateAction(str, Enum):
    STAGE = "stage"
    ARM = "arm"
    DISCARD = "discard"


@dataclass(frozen=True)
class LifecycleObservation:
    status: LifecyclePlanStatus
    detail: str


@dataclass(frozen=True)
class LifecyclePlanEntry:
    id: str
    kind: LifecycleResourceKind
    name: str
    desired: LifecycleDesired
    observed: LifecycleObservation


@dataclass(frozen=True)
class LifecyclePlan:
    revision: str
    entries: tuple[LifecyclePlanEntry, ...]


@dataclass(frozen=True)
class LifecycleApplyEntry:
    id: str
    outcome: LifecycleOutcome
    detail: str


@dataclass(frozen=True)
class LifecycleApplyReport:
    revision: str
    entries: tuple[LifecycleApplyEntry, ...]


@dataclass(frozen=True)
class LifecycleRetry:
    id: str
    status: LifecycleRetryStatus


@dataclass(frozen=True)
class UpdateAccepted:
    """Acknowledges admission to the local update worker."""


@dataclass(frozen=True)
class UpdateRelease:
    sequence: int
    system: str
    application: str


@dataclass(frozen=True)
class UpdateSlots:
    known_good: UpdateSlot
    data_schema: int
    highest_accepted: UpdateRelease
    pending: tuple[UpdateSlot, UpdatePhase] | None


@dataclass(frozen=True)
class UpdateOutcome:
    error: str | None
    slots: UpdateSlots | None


@dataclass(frozen=True)
class UpdateOperation:
    action: UpdateAction
    outcome: UpdateOutcome


@dataclass(frozen=True)
class UpdateStatus:
    running_slot: UpdateSlot
    trial: bool
    busy: bool
    slots: UpdateSlots | None
    last: UpdateOperation | None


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
        if not math.isfinite(timeout) or timeout <= 0:
            raise ValueError("timeout must be positive and finite")
        self.path = path
        self.timeout = timeout

    def _request(self, operation: str) -> str:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
            deadline = monotonic() + self.timeout
            peer.settimeout(self.timeout)
            peer.connect(str(self.path))
            remaining = deadline - monotonic()
            if remaining <= 0:
                raise TimeoutError("control request timed out")
            peer.settimeout(remaining)
            peer.sendall(operation.encode("ascii") + b"\n")
            peer.shutdown(socket.SHUT_WR)
            frame = bytearray()
            while len(frame) <= MAX_FRAME:
                remaining = deadline - monotonic()
                if remaining <= 0:
                    raise TimeoutError("control reply timed out")
                peer.settimeout(remaining)
                chunk = peer.recv(min(4096, MAX_FRAME + 1 - len(frame)))
                if not chunk:
                    break
                frame.extend(chunk)
        if len(frame) > MAX_FRAME:
            raise InvalidControlReply("control frame exceeds size limit")
        try:
            text = frame.decode("utf-8")
        except UnicodeError as error:
            raise InvalidControlReply("control frame is not UTF-8") from error
        if not text.endswith("\n") or "\n" in text[:-1] or "\r" in text:
            raise InvalidControlReply("expected one newline-terminated control frame")
        line = text[:-1]
        if line.startswith("ERR ") and line[4:]:
            raise ControlRejected(line[4:])
        if not line.startswith("OK "):
            raise InvalidControlReply("invalid control reply")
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

    def _versioned(self, operation: str) -> str:
        payload = self._request(f"v1 {operation}")
        if not payload.startswith("v1 ") or not payload[3:]:
            raise InvalidControlReply("expected a v1 control reply")
        return payload[3:]

    def _json(self, operation, decode):
        payload = self._versioned(operation)
        try:
            return decode(json.loads(
                payload, parse_constant=_invalid_constant, object_pairs_hook=_unique_fields
            ))
        except (ValueError, KeyError, TypeError, RecursionError) as error:
            raise InvalidControlReply("invalid control JSON") from error

    def lifecycle_plan(self) -> LifecyclePlan:
        plan = self._json("lifecycle plan", _lifecycle_plan)
        if not _REVISION.fullmatch(plan.revision):
            raise InvalidControlReply("invalid lifecycle revision")
        return plan

    def lifecycle_apply(self, revision: str) -> LifecycleApplyReport:
        """Apply a current plan revision and inspect each entry's outcome."""
        _validate(_REVISION, revision, "invalid lifecycle revision")
        report = self._json(f"lifecycle apply {revision}", _lifecycle_apply)
        if report.revision != revision:
            raise InvalidControlReply("mismatched lifecycle revision")
        return report

    def lifecycle_retry(self, id: str) -> LifecycleRetry:
        """Approve a failed first-boot job for retry on the next boot."""
        _validate(_JOB_ID, id, "invalid first-boot job ID")
        reply = self._json(
            f"lifecycle retry {id}",
            lambda data: LifecycleRetry(_field(data, "id", str), LifecycleRetryStatus(data["status"])),
        )
        if reply.id != id:
            raise InvalidControlReply("mismatched first-boot job ID")
        return reply

    def update_status(self) -> UpdateStatus:
        return self._json("update status", _update_status)

    def update_stage(self, id: str) -> UpdateAccepted:
        """Submit an inbox bundle to the worker. Poll status for completion."""
        _validate(_BUNDLE_ID, id, "invalid update bundle ID")
        return self._accepted(f"update stage {id}")

    def update_arm(self) -> UpdateAccepted:
        """Submit an arm operation. Confirm worker success before rebooting."""
        return self._accepted("update arm")

    def update_discard(self) -> UpdateAccepted:
        """Submit a discard operation. Poll status for completion."""
        return self._accepted("update discard")

    def _accepted(self, operation: str) -> UpdateAccepted:
        if self._versioned(operation) != "accepted":
            raise InvalidControlReply("expected update admission")
        return UpdateAccepted()


_REVISION = re.compile(r"[0-9a-f]{64}")
_JOB_ID = re.compile(r"(?!.*--)[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?")
_BUNDLE_ID = re.compile(r"[A-Za-z0-9_-]{1,64}")
_SEMVER = re.compile(
    r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(?:-([A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*))?"
    r"(?:\+[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*)?"
)


def _validate(pattern, value, message):
    if not isinstance(value, str) or not pattern.fullmatch(value):
        raise ValueError(message)


def _unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate control JSON field")
    return fields


def _invalid_constant(value):
    raise ValueError(f"invalid JSON constant {value}")


def _field(data, name, kind):
    value = data[name]
    if type(value) is not kind:
        raise ValueError(f"invalid type for {name}")
    return value


def _uint(data, name, bits):
    value = _field(data, name, int)
    if not 0 <= value < 1 << bits:
        raise ValueError(f"out of range: {name}")
    return value


def _version(data, name):
    value = _field(data, name, str)
    match = _SEMVER.fullmatch(value)
    if not match:
        raise ValueError(f"invalid version: {name}")
    for part in match.groups()[:3]:
        _unsigned(part)
    prerelease = match[4]
    if prerelease and any(
        p.isdigit() and len(p) > 1 and p.startswith("0") for p in prerelease.split(".")
    ):
        raise ValueError(f"invalid prerelease: {name}")
    return value


def _plan_entry(data):
    observed = _field(data, "observed", dict)
    return LifecyclePlanEntry(
        _field(data, "id", str),
        LifecycleResourceKind(data["kind"]),
        _field(data, "name", str),
        LifecycleDesired(data["desired"]),
        LifecycleObservation(LifecyclePlanStatus(observed["status"]), _field(observed, "detail", str)),
    )


def _lifecycle_plan(data):
    return LifecyclePlan(
        _field(data, "revision", str),
        tuple(_plan_entry(entry) for entry in _field(data, "entries", list)),
    )


def _lifecycle_apply(data):
    return LifecycleApplyReport(
        _field(data, "revision", str),
        tuple(
            LifecycleApplyEntry(_field(entry, "id", str), LifecycleOutcome(entry["outcome"]),
                                _field(entry, "detail", str))
            for entry in _field(data, "entries", list)
        ),
    )


def _update_slots(data):
    if data is None:
        return None
    pending = data["pending"]
    if pending is not None:
        slot, phase = _field(data, "pending", list)
        pending = (UpdateSlot(slot), UpdatePhase(phase))
    release = _field(data, "highest_accepted", dict)
    return UpdateSlots(
        UpdateSlot(data["known_good"]),
        _uint(data, "data_schema", 32),
        UpdateRelease(_uint(release, "sequence", 64), _version(release, "system"),
                      _version(release, "application")),
        pending,
    )


def _update_operation(data):
    if data is None:
        return None
    outcome = _field(data, "outcome", dict)
    error = outcome["error"]
    if error is not None:
        error = _field(outcome, "error", str)
    return UpdateOperation(
        UpdateAction(data["action"]),
        UpdateOutcome(error, _update_slots(outcome.get("slots"))),
    )


def _update_status(data):
    return UpdateStatus(
        UpdateSlot(data["running_slot"]),
        _field(data, "trial", bool),
        _field(data, "busy", bool),
        _update_slots(data["slots"]),
        _update_operation(data["last"]),
    )
