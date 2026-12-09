#!/usr/bin/env python3
"""Move an incomplete CPU/memory pair out of the standard resource matrix."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
from pathlib import Path


def write_json(path: Path, value: dict) -> None:
    temporary = path.with_name(path.name + f".tmp.{os.getpid()}")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    os.replace(temporary, path)


def timestamp(value: str) -> str:
    parsed = dt.datetime.fromisoformat(value.replace("Z", "+00:00"))
    return parsed.astimezone(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input-dir", type=Path, required=True)
    parser.add_argument("--visual-mode", required=True)
    parser.add_argument("--state", required=True)
    parser.add_argument("--repeat", type=int, required=True)
    parser.add_argument("--reason", required=True)
    args = parser.parse_args()

    suffix = f"{args.visual_mode}-{args.state}-{args.repeat:02d}.json"
    sources = {
        "cpu": args.input_dir / f"resources-cpu-{suffix}",
        "memory": args.input_dir / f"resources-memory-{suffix}",
    }
    values = {kind: json.loads(path.read_text()) for kind, path in sources.items()}
    stamp = timestamp(values["memory"]["started_utc"])
    targets = {
        kind: args.input_dir / f"resources-partial-{stamp}-{kind}-{suffix}"
        for kind in sources
    }
    for target in targets.values():
        if target.exists():
            raise SystemExit(f"refusing to overwrite {target}")

    for kind, value in values.items():
        value.update(
            {
                "partial": True,
                "partial_reason": args.reason,
                "standard_summary_excluded": True,
                "original_path": sources[kind].name,
                "paired_result": targets["memory" if kind == "cpu" else "cpu"].name,
            }
        )
        write_json(targets[kind], value)
    for source in sources.values():
        source.unlink()
    print(json.dumps({kind: str(path) for kind, path in targets.items()}, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
