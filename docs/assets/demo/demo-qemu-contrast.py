#!/usr/bin/env python3
"""Pass through the CLI's QEMU arguments and request ACPI shutdown after login."""
import json
import os
from pathlib import Path
import selectors
import socket
import subprocess
import sys
import time

# The project and evidence live in the disposable workspace mounted at /tmp.
qmp = "/tmp/evidence/contrast/edge-qmp.sock"
log = Path("/tmp/evidence/contrast/guest-serial.log")
assert not os.path.exists(qmp), "QEMU monitor socket already exists"

def request_poweroff():
    with socket.socket(socket.AF_UNIX) as control:
        control.settimeout(4)
        control.connect(qmp)
        with control.makefile("rwb") as stream:
            assert "QMP" in json.loads(stream.readline())
            for command in ("qmp_capabilities", "system_powerdown"):
                stream.write(json.dumps({"execute": command}).encode() + b"\n")
                stream.flush()
                while True:
                    event = json.loads(stream.readline())
                    if "event" in event:
                        continue
                    assert "return" in event, event
                    break

with log.open("wb") as serial, subprocess.Popen(
    ["qemu-system-x86_64", *sys.argv[1:], "-qmp", f"unix:{qmp},server=on,wait=off"],
    stdin=subprocess.DEVNULL,
    stdout=subprocess.PIPE,
) as guest, selectors.DefaultSelector() as selector:
    selector.register(guest.stdout, selectors.EVENT_READ)
    booted_at = None
    requested = False
    tail = b""
    deadline = time.monotonic() + 80
    try:
        while time.monotonic() < deadline:
            if selector.select(0.1):
                data = os.read(guest.stdout.fileno(), 8192)
                if not data:
                    break
                serial.write(data)
                serial.flush()
                sys.stdout.buffer.write(data)
                sys.stdout.buffer.flush()
                tail = (tail + data)[-4096:]
                if booted_at is None and b"login:" in tail:
                    booted_at = time.monotonic()
            if booted_at and not requested and time.monotonic() - booted_at >= 2.5:
                request_poweroff()
                requested = True
        if not requested or guest.wait(timeout=5) != 0:
            raise RuntimeError("guest boot or clean exit could not be verified")
        if b"Power down" not in log.read_bytes():
            raise RuntimeError("guest power-down marker missing")
    finally:
        if guest.poll() is None:
            guest.terminate()
            guest.wait(timeout=5)
        Path(qmp).unlink(missing_ok=True)
