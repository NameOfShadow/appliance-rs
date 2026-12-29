"""Host-side declarative build specification for Appliance RS."""

from __future__ import annotations

import json
from dataclasses import asdict, dataclass, field
from typing import Literal


@dataclass(frozen=True)
class DHCP:
    name: str
    default_route: bool = False
    resolver: bool = False
    mode: Literal["dhcp"] = field(default="dhcp", init=False)


@dataclass(frozen=True)
class StaticIPv4:
    name: str
    address: str
    gateway: str | None = None
    dns: list[str] = field(default_factory=list)
    mode: Literal["static"] = field(default="static", init=False)


@dataclass(frozen=True)
class User:
    uid: int
    gid: int


@dataclass(frozen=True)
class Health:
    file: str
    timeout: int


@dataclass(frozen=True)
class Service:
    name: str
    program: str
    policy: Literal["once", "restart"]
    args: list[str] = field(default_factory=list)
    after: list[str] = field(default_factory=list)
    environment: dict[str, str] = field(default_factory=dict)
    directory: str | None = None
    ready_file: str | None = None
    log_file: str | None = None
    health: Health | None = None
    startup_timeout: int | None = None
    readiness_timeout: int | None = None
    restart_limit: int | None = None
    restart_delay: int | None = None
    max_restart_delay: int | None = None
    user: User | None = None


@dataclass(frozen=True)
class Command:
    name: str
    source: str | None = None
    cargo: str | None = None
    sha256: str | None = None


@dataclass(frozen=True)
class File:
    source: str
    destination: str
    mode: int = 0o644
    sha256: str | None = None
    owner: User | None = None


@dataclass(frozen=True)
class Storage:
    required: bool
    devices: list[str]


@dataclass(frozen=True)
class Group:
    name: str
    gid: int


@dataclass(frozen=True)
class Account:
    name: str
    uid: int
    gid: int
    role: Literal["admin", "login", "service"]
    home: str | None = None
    shell: str | None = None
    supplementary_groups: list[int] = field(default_factory=list)


@dataclass(frozen=True)
class Identity:
    product: str
    version: str
    hostname: str | None = None
    console_banner: str | None = None
    groups: list[Group] | None = None
    accounts: list[Account] | None = None


@dataclass(frozen=True)
class Migration:
    name: str
    program: str
    args: list[str] = field(default_factory=list)
    timeout: int | None = None


@dataclass(frozen=True)
class PinnedPythonFile:
    source: str
    destination: str
    sha256: str


@dataclass(frozen=True)
class GuestPython:
    interpreter: PinnedPythonFile
    files: list[PinnedPythonFile]
    entrypoint: str
    uid: int
    gid: int


@dataclass(frozen=True)
class BuildSpec:
    network: list[DHCP | StaticIPv4] = field(default_factory=list)
    services: list[Service] = field(default_factory=list)
    commands: list[Command] = field(default_factory=list)
    files: list[File] = field(default_factory=list)
    persistent: list[str] = field(default_factory=list)
    storage: Storage | None = None
    identity: Identity | None = None
    migrations: list[Migration] = field(default_factory=list)
    guest_python: GuestPython | None = None
    version: Literal[1] = field(default=1, init=False)

    def emit(self) -> None:
        """Write one spec to stdout for the CLI to validate and build."""
        spec = asdict(self)
        if self.guest_python is None:
            del spec["guest_python"]
        print(json.dumps(spec, ensure_ascii=True, sort_keys=True))
