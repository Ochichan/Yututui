"""Derive dispersion and time/allocation summaries from the unedited Rust output."""
import argparse
import json
import statistics
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("batch", type=Path)
args = parser.parse_args()
rows = {}
for path in sorted(args.batch.glob("baseline-*.json")):
    report = json.loads(path.read_text())
    (case,) = report["cases"]
    rows.setdefault(case["name"], []).append(case)
if len(rows) != 4 or any(len(runs) != 7 for runs in rows.values()):
    raise SystemExit("Expected four cases with seven runs each")
summary = {}
for name, runs in rows.items():
    means = [r["mean_draw_ns"] for r in runs]
    cv = statistics.stdev(means) / statistics.mean(means)
    summary[name] = {
        "run_count": len(runs),
        "draw_count": sum(r["measured_draws"] for r in runs),
        "median_run_p50_ms": statistics.median(r["p50_draw_ns"] for r in runs) / 1e6,
        "median_run_p95_ms": statistics.median(r["p95_draw_ns"] for r in runs) / 1e6,
        "mean_draw_cv_across_runs": cv,
        "at_or_below_10_percent_cv": cv <= 0.10,
        "median_allocations_per_draw": statistics.median(
            sum(b["allocations"] for b in r["batches"]) / r["measured_draws"] for r in runs
        ),
    }
print(json.dumps(summary, indent=2))
