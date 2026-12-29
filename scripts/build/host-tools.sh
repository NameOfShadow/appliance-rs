# shellcheck shell=bash
# Shared by source builds and the VM disk helper. Never source os-release as code.
allow_image_shell() {
  case "${APPLIANCE_USE_NIX:-auto}" in
    1) ;;
    auto) grep -Eq '^ID="?nixos"?$' /etc/os-release 2>/dev/null || return 1 ;;
    *) return 1 ;;
  esac
  command -v nix-shell >/dev/null 2>&1
}

select_busybox_compiler() {
  if [[ ! -v BUSYBOX_CC && ! -v BUSYBOX_CROSS_COMPILE ]] &&
      ! command -v x86_64-unknown-linux-musl-gcc >/dev/null &&
      command -v musl-gcc >/dev/null; then
    export BUSYBOX_CC=musl-gcc BUSYBOX_CROSS_COMPILE=''
  fi
}
