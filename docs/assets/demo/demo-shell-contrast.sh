#!/usr/bin/env bash
set -eu
unset APPLIANCE_BACKEND APPLIANCE_REGISTRY RUSTFLAGS CARGO_TARGET_DIR
export APPLIANCE_CACHE_DIR=/tmp/cache CARGO_HOME=/tmp/cargo
export PATH="/tmp/bin:$PATH" QEMU=/tmp/demo-qemu-contrast.py CARGO_BUILD_JOBS=2
export PS1='\$ '
export PROMPT_COMMAND='if [[ ${PWD##*/} == edge ]]; then PS1="edge \$ "; else PS1="\$ "; fi'
exec bash --noprofile --norc -i
