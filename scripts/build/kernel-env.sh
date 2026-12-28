#!/usr/bin/env bash
set -euo pipefail
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$PROJECT_ROOT/scripts/build/host-tools.sh"
missing=false
TOOLS=(make flex bison bc gcc perl nice ionice flock)
if [[ "${APPLIANCE_KERNEL_LLVM:-1}" == 1 ]]; then TOOLS+=(clang ld.lld llvm-ar); fi
for tool in "${TOOLS[@]}"; do
  if ! command -v "$tool" >/dev/null 2>&1; then missing=true; fi
done
if [[ "$missing" == true ]]; then
  if [[ "${APPLIANCE_KERNEL_SHELL:-0}" == 1 ]] || ! allow_image_shell; then
    echo "Missing kernel build tools; run appliance doctor and provide the kernel toolchain" >&2
    exit 1
  fi
  export APPLIANCE_KERNEL_SHELL=1 APPLIANCE_BACKEND_ROOT="$PROJECT_ROOT"
  exec nix-shell -p gnumake gcc binutils flex bison bc perl elfutils \
    llvmPackages_21.clang-unwrapped llvmPackages_21.llvm llvmPackages_21.lld rust-bindgen \
    --run 'exec "$APPLIANCE_BACKEND_ROOT/scripts/build/kernel-env.sh"'
fi
exec "$PROJECT_ROOT/scripts/build/build-kernel.sh"
