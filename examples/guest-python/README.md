# Guest Python HTTP service

Use a format 2 project with an inline `[spec]` and an x86_64 Linux musl
CPython bundle prepared in a disposable environment. Use the package
producer's pinned inputs and retain its license notices. Run the following
from the appliance project directory after assembling this guest tree:

- `guest-tree/lib/ld-musl-x86_64.so.1` holds the pinned loader as a regular file.
- `guest-tree/lib/libc.so` holds a regular copy of musl libc if a native dependency needs it.
- `guest-tree/opt/appliance-python/bin/python3` holds the dynamic interpreter.
- `guest-tree/opt/appliance-python/lib/python3.12/` holds the matching standard library, native modules and any site-packages. Match the directory to your interpreter version.
- `guest-tree/opt/appliance-python/app/main.py` is a copy of [main.py](main.py).

Materialize symlink targets as files and include any shared libraries needed
by the selected interpreter and modules. Place pinned system libraries directly in `guest-tree/lib`. Shared libraries inside the
private prefix need a usable ELF runpath from the consuming binary or module.

Generate the declaration once and append it to your inline manifest. Review
and keep the pinned declaration alongside your project's bundle preparation
recipe.

```sh
python3 /path/to/appliance-rs/tools/lock-guest-python.py guest-tree \
  /opt/appliance-python/app/main.py --uid 65534 --gid 65534 > guest-python.toml
cat guest-python.toml >> appliance.toml
appliance build
```

The app serves `GET /health` on TCP port 8080 in the guest. Its JSON response
includes the service's runtime UID. To manage the service from Python inside
the appliance, copy `python/appliance_runtime.py` into the appropriate
application directory before generating the inventory and grant the caller
the relevant runtime permissions.

With the directory that holds the SDK on Python's import path, run this from
an authorized guest session to inspect the lifecycle plan:

```sh
PYTHONPATH=/opt/appliance-python/app /opt/appliance-python/bin/python3 -c \
  'from appliance_runtime import ControlClient; print(ControlClient().lifecycle_plan())'
```

See the [Python runtime SDK guide](../../docs/runtime-sdk.md#python-runtime-client)
for lifecycle changes and installed A/B update operations.

## FastAPI and Uvicorn

To use [asgi.py](asgi.py), prepare the same guest tree with CPython 3.12
and install the [hashed wheel lock](requirements-asgi-cp312-musl.txt)
with pip in a matching disposable x86_64 musl environment. The lock includes
the native musllinux Pydantic core wheel. Run this from the preparation
environment with the guest tree and example files available.

```sh
python3.12 -m pip install --require-hashes --only-binary=:all: --no-compile \
  --target guest-tree/opt/appliance-python/lib/python3.12/site-packages \
  -r requirements-asgi-cp312-musl.txt
cp asgi.py guest-tree/opt/appliance-python/app/asgi.py
```

Generate the inventory with `/opt/appliance-python/app/asgi.py` as the
entrypoint and build as above. Uvicorn serves the same health endpoint in
the foreground. This example needs a guest boot test with the prepared
interpreter and native wheels.
