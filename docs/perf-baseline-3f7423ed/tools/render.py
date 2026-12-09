"""Run the four album-art cases from the repository benchmark in rotating order."""
import argparse
import json
import os
import statistics
import subprocess
import tempfile
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=7)
    args = parser.parse_args()
    cases = ["canvas_art100x30", "canvas_art160x50", "canvas_art_lyrics100x30", "canvas_art_lyrics160x50"]
    groups = {case: [] for case in cases}
    args.output.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="ytt-render-") as temporary:
        env = dict(os.environ)
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR",
                    "XDG_STATE_HOME", "YTM_CONFIG_DIR", "YTM_CACHE_DIR", "YTM_DATA_DIR"):
            path = Path(temporary, key)
            path.mkdir(mode=0o700)
            env[key] = str(path)
        for index in range(args.rounds):
            offset = index % len(cases)
            for case in cases[offset:] + cases[:offset]:
                run_id = f"baseline-{index + 1}-{case}"
                target = args.output / f"{run_id}.json"
                env["TUI_PERF_RUN_ID"] = run_id
                subprocess.run([args.binary, "--case", case, "--output", target], env=env, check=True)
                groups[case].append(json.loads(target.read_text())["cases"][0])
    summary = {}
    for case, runs in groups.items():
        for field in ("hit_map_digest", "buffer_style_digest", "checkpoint_digest"):
            if len({row[field] for row in runs}) != 1:
                raise ValueError(f"unstable {field} for {case}")
        point = runs[0]
        summary[case] = {
            "runs": len(runs),
            "draws_per_run": point["measured_draws"],
            "median_run_p95_ms": statistics.median(run["p95_draw_ns"] / 1e6 for run in runs),
            "all_run_p95_ms": [round(run["p95_draw_ns"] / 1e6, 5) for run in runs],
            "hit_map_digest": point["hit_map_digest"],
            "buffer_style_digest": point["buffer_style_digest"],
            "checkpoint_digest": point["checkpoint_digest"],
        }
        for field in ("allocations", "reallocations", "allocated_bytes"):
            if field in point["batches"][0]:
                per_draw = [sum(batch[field] for batch in run["batches"]) / run["measured_draws"] for run in runs]
                summary[case]["median_" + field + "_per_draw"] = statistics.median(per_draw)
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")


if __name__ == "__main__":
    main()
