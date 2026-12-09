#!/usr/bin/env python3
"""Summarize raw resource-run artifacts without discarding per-repeat values."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import statistics
from typing import Any


ROLES = ("ytt", "guardian", "mpv", "other", "tree")


def finite(values: list[float | int | None]) -> list[float]:
    return [float(value) for value in values if value is not None]


def describe(values: list[float | int | None]) -> dict[str, Any]:
    present = finite(values)
    if not present:
        return {"count": 0, "values": [], "mean": None, "median": None, "min": None, "max": None}
    return {
        "count": len(present),
        "values": present,
        "mean": statistics.fmean(present),
        "median": statistics.median(present),
        "min": min(present),
        "max": max(present),
        "sample_stdev": statistics.stdev(present) if len(present) > 1 else None,
    }


def cpu_run(samples: dict[str, Any]) -> dict[str, Any]:
    result = {}
    raw_samples = samples["samples"]
    for role in ROLES:
        intervals = []
        cpu_ns = []
        rss = []
        for sample in raw_samples:
            total = sample["totals"][role]
            if total["cpu_delta_ns"] is not None:
                intervals.append(float(sample["interval_seconds"]))
                cpu_ns.append(float(total["cpu_delta_ns"]))
            rss.append(total["rss_bytes"])
        elapsed = sum(intervals)
        result[role] = {
            "cpu_percent_one_core": sum(cpu_ns) / (elapsed * 10_000_000) if elapsed else None,
            "cpu_observed_seconds": elapsed,
            "rss_bytes": describe(rss),
        }
    return result


def memory_run(samples: dict[str, Any]) -> dict[str, Any]:
    result = {}
    for role in ROLES:
        result[role] = {}
        for field in (
            "rss_bytes", "dirty_bytes", "private_dirty_bytes", "shared_dirty_bytes"
        ):
            values = [sample["totals"][role].get(field) for sample in samples["samples"]]
            result[role][field] = describe(values)
    return result


def memory_samples_complete(samples: dict[str, Any]) -> bool:
    required = {"ytt", "guardian", "mpv"}
    identities = []
    for sample in samples.get("samples", []):
        rows = sample.get("processes", [])
        if any(row.get("error") is not None for row in rows):
            return False
        if not required.issubset(row.get("role") for row in rows):
            return False
        identities.append(
            tuple(sorted((row["role"], row["pid"], row["start_id"]) for row in rows))
        )
    return bool(identities) and len(set(identities)) == 1


def summarize(input_dir: Path) -> dict[str, Any]:
    runs = []
    diagnostics = []
    failures = []
    partials = []
    configs: dict[str, list[dict[str, Any]]] = {}
    for path in sorted(input_dir.glob("resources-*.json")):
        if path.name in {"resources-host.json", "resources-summary.json"}:
            continue
        value = json.loads(path.read_text())
        if value.get("schema") != "ytt-resource-run-v1":
            continue
        if value.get("partial") is True:
            partials.append({
                "path": path.name,
                "reason": value.get("partial_reason"),
                "paired_result": value.get("paired_result"),
            })
            continue
        if value.get("ok") is not True:
            failures.append({"path": path.name, "error": value.get("error")})
            continue
        kind = value["kind"]
        if kind == "memory" and not memory_samples_complete(value["samples"]):
            failures.append({
                "path": path.name,
                "error": "incomplete memory tree: errors, missing required roles, or unstable processes",
            })
            continue
        metrics = cpu_run(value["samples"]) if kind == "cpu" else memory_run(value["samples"])
        if value.get("diagnostic") is True:
            diagnostics.append({
                "path": path.name,
                "label": value.get("diagnostic_label"),
                "kind": kind,
                "visual_mode": value["visual_mode"],
                "state": value["state"],
                "metrics": metrics,
            })
            continue
        runs.append({
            "path": path.name,
            "kind": kind,
            "visual_mode": value["visual_mode"],
            "state": value["state"],
            "repeat": value["repeat"],
            "warmup_seconds": value["warmup_seconds"],
            "duration_seconds": value.get("sample_duration_seconds"),
            "metrics": metrics,
        })
        normalized_config = dict(value["loaded_config"])
        if "download_dir" in normalized_config:
            normalized_config["download_dir"] = "<isolated-downloads>"
        configs.setdefault(value["visual_mode"], []).append(normalized_config)

    groups: dict[str, Any] = {}
    for kind in ("cpu", "memory"):
        for visual in ("default", "art-animation-off"):
            for state in ("idle", "paused", "playing"):
                selected = [
                    run for run in runs
                    if (run["kind"], run["visual_mode"], run["state"])
                    == (kind, visual, state)
                ]
                if not selected:
                    continue
                key = f"{kind}/{visual}/{state}"
                group: dict[str, Any] = {
                    "run_count": len(selected),
                    "repeats": [run["repeat"] for run in selected],
                    "warmup_seconds": sorted({run["warmup_seconds"] for run in selected}),
                    "duration_seconds": sorted({run["duration_seconds"] for run in selected}),
                    "roles": {},
                }
                for role in ROLES:
                    if kind == "cpu":
                        group["roles"][role] = {
                            "cpu_percent_one_core": describe([
                                run["metrics"][role]["cpu_percent_one_core"] for run in selected
                            ]),
                            "rss_bytes": describe([
                                run["metrics"][role]["rss_bytes"]["mean"] for run in selected
                            ]),
                        }
                    else:
                        group["roles"][role] = {
                            field: describe([
                                run["metrics"][role][field]["mean"] for run in selected
                            ])
                            for field in (
                                "rss_bytes", "dirty_bytes", "private_dirty_bytes",
                                "shared_dirty_bytes",
                            )
                        }
                groups[key] = group

    canonical_configs = {
        visual: values[0] if values and all(value == values[0] for value in values) else values
        for visual, values in configs.items()
    }
    effective_equivalence = None
    if "default" in canonical_configs and "art-animation-off" in canonical_configs:
        default = canonical_configs["default"]
        disabled = canonical_configs["art-animation-off"]
        effective_equivalence = {
            "config_files_equal": default == disabled,
            "note": (
                "The files differ because explicit-off records album_art=false and "
                "animations.master=false. At revision 3f7423ed those are also defaults."
            ),
        }
    return {
        "schema": "ytt-resource-summary-v1",
        "input_dir": str(input_dir.resolve()),
        "run_count": len(runs),
        "failures": failures,
        "partials": partials,
        "diagnostics": diagnostics,
        "configs": canonical_configs,
        "visual_condition_equivalence": effective_equivalence,
        "groups": groups,
        "runs": runs,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input-dir", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    value = summarize(args.input_dir)
    args.output.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
