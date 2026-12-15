#!/usr/bin/env bash
# Builds Windows test executables with cargo-xwin and runs them through WSL interop.
# Usage: tools/wintest.sh [--target T] -p crate [-p crate…] [-- test-binary args]
#   e.g. tools/wintest.sh -p ruya-win -- --ignored --test-threads=1
set -euo pipefail
. "$HOME/.cargo/env"
cargo_args=(); test_args=()
while [[ $# -gt 0 ]]; do
  if [[ $1 == -- ]]; then shift; test_args=("$@"); break; fi
  cargo_args+=("$1"); shift
done
exes=$(cargo xwin test --no-run --message-format=json "${cargo_args[@]}" 2>/dev/null \
  | python3 -c 'import json,sys
for line in sys.stdin:
    try: m = json.loads(line)
    except ValueError: continue
    if m.get("reason") == "compiler-artifact" and m.get("profile", {}).get("test") and m.get("executable"):
        print(m["executable"])')
if [[ -z $exes ]]; then
  echo "no test executables (does it build? try: cargo xwin test --no-run ${cargo_args[*]})" >&2
  exit 1
fi
status=0
for exe in $exes; do
  echo "== $(basename "$exe")"
  "$exe" "${test_args[@]}" || status=1
done
exit $status
