#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 6 ]]; then
  echo "usage: playback-run-host.sh HOST BINARY PLAYBACK_PY RESOURCES_PY RUN_DIR OUTPUT_DIR" >&2
  exit 2
fi

host=$1
binary=$2
playback=$3
resources=$4
run_dir=$5
output_dir=$6

if [[ -e $run_dir || -e $output_dir ]]; then
  echo "run or output path already exists" >&2
  exit 2
fi

mkdir -p "$output_dir/retention-memory"

cleanup() {
  "$playback" close --run-dir "$run_dir" \
    >"$output_dir/close.json" 2>"$output_dir/close.stderr" || true
}
trap cleanup EXIT

"$playback" prepare \
  --run-dir "$run_dir" \
  --host "$host" \
  --binary "$binary" \
  --fixture-mode seeded \
  --visual-mode art-animation-off \
  >"$output_dir/prepare.json"
cp "$run_dir/playback-manifest.json" "$output_dir/playback-manifest.json"

"$playback" launch --run-dir "$run_dir" >"$output_dir/launch.json"
"$playback" playback-batch \
  --run-dir "$run_dir" \
  --iterations 30 \
  --output "$output_dir/playback-raw.jsonl" \
  >"$output_dir/playback-run.json"
"$playback" retention \
  --run-dir "$run_dir" \
  --duration-seconds 900 \
  --cycle-seconds 30 \
  --settle-seconds 5 \
  --resource-script "$resources" \
  --memory-output-dir "$output_dir/retention-memory" \
  --output "$output_dir/retention-raw.jsonl" \
  >"$output_dir/retention-run.json"
"$playback" close --run-dir "$run_dir" >"$output_dir/close.json"
trap - EXIT

"$playback" summarize \
  --playback-input "$output_dir/playback-raw.jsonl" \
  --retention-input "$output_dir/retention-raw.jsonl" \
  --output "$output_dir/playback-retention-summary.json" \
  >"$output_dir/summary-command.json"

sha256sum \
  "$output_dir"/*.json \
  "$output_dir"/*.jsonl \
  "$output_dir"/retention-memory/*.json \
  >"$output_dir/SHA256SUMS"
