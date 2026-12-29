#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
mapfile -d '' -t python_files < <(git ls-files -z '*.py')
mapfile -d '' -t shell_files < <(git ls-files -z '*.sh')
# Catch syntax, invalid or undefined names, and shared mutable defaults.
ruff check --isolated --no-cache --select E9,F63,F7,F82,B006,B008 -- "${python_files[@]}"
shellcheck --external-sources --severity=warning -- appliance "${shell_files[@]}"
actionlint
