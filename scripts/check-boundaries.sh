#!/usr/bin/env bash
set -euo pipefail
script_dir=$(cd "$(dirname "$0")" && pwd)
if command -v py >/dev/null 2>&1; then
  py -3 -B "$script_dir/check-boundaries.py" "$@"
elif command -v python3 >/dev/null 2>&1; then
  python3 -B "$script_dir/check-boundaries.py" "$@"
else
  python -B "$script_dir/check-boundaries.py" "$@"
fi
