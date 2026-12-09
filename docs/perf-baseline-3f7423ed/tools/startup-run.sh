#!/usr/bin/env bash
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)

if (($# < 2)); then
  echo "usage: startup-run.sh BINARY OUTPUT_DIR [SAMPLES]" >&2
  exit 2
fi

binary=$1
output=$2
samples=${3:-30}

exec python3 "$script_dir/startup_benchmark.py" run \
  --binary "$binary" \
  --output "$output" \
  --samples "$samples" \
  --interaction-samples 30 \
  --path "$PATH"
