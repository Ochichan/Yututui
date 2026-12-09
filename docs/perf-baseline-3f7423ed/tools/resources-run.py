#!/usr/bin/env python3
"""Run one resource scenario or a serial per-host baseline batch."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from typing import Any

TOOLS = Path(__file__).resolve().parent
PLAYBACK = TOOLS / "playback.py"
RESOURCES = TOOLS / "resources.py"
SCHEMA = "ytt-resource-run-v1"


class RunError(RuntimeError):
    pass


def utc_now() -> str:
    return dt.datetime.now(dt.timezone.utc).isoformat()


def write_json(path: Path, value: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + f".tmp.{os.getpid()}")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    os.replace(temporary, path)


def json_command(arguments: list[str]) -> dict[str, Any]:
    completed = subprocess.run(arguments, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if completed.returncode != 0:
        raise RunError(
            f"command failed ({completed.returncode}): {arguments!r}\n"
            f"stdout: {completed.stdout.strip()}\nstderr: {completed.stderr.strip()}"
        )
    try:
        value = json.loads(completed.stdout)
    except json.JSONDecodeError as error:
        raise RunError(f"command returned invalid JSON: {completed.stdout!r}") from error
    if not isinstance(value, dict) or value.get("ok") is False:
        raise RunError(f"command returned an error: {value!r}")
    return value


def control(command: str, run_dir: Path, *arguments: str) -> dict[str, Any]:
    return json_command(
        [sys.executable, str(PLAYBACK), command, "--run-dir", str(run_dir), *arguments]
    )


def result_name(kind: str, visual: str, state: str, repeat: int) -> str:
    return f"resources-{kind}-{visual}-{state}-{repeat:02d}.json"


def assert_state(proof: dict[str, Any], expected: str) -> None:
    if proof.get("state") != expected:
        raise RunError(
            f"expected {expected} state, got {proof.get('state')}: {proof.get('status')!r}"
        )
    tmux = proof.get("tmux")
    if not isinstance(tmux, dict) or tmux.get("attached") is not True:
        raise RunError("state proof has no attached tmux client")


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


def run_sampler(
    kind: str,
    root_pid: int,
    duration: float,
    interval: float,
    destination: Path,
    count: int = 1,
) -> dict[str, Any]:
    arguments = [
        sys.executable, str(RESOURCES), kind, "--root-pid", str(root_pid),
        "--output", str(destination),
    ]
    if kind == "cpu":
        arguments.extend(["--duration", str(duration), "--interval", str(interval)])
    else:
        arguments.extend(["--count", str(count), "--interval", str(interval)])
    completed = subprocess.run(arguments, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if completed.returncode != 0:
        raise RunError(f"sampler failed ({completed.returncode}): {completed.stderr.strip()}")
    return json.loads(destination.read_text())


def run_one(args: argparse.Namespace) -> dict[str, Any]:
    diagnostic_label = getattr(args, "diagnostic_label", None)
    if diagnostic_label:
        destination = args.output_dir / f"resources-diagnostic-{diagnostic_label}.json"
    else:
        destination = args.output_dir / result_name(
            args.kind, args.visual_mode, args.state, args.repeat
        )
    if destination.exists():
        raise RunError(f"refusing to overwrite result: {destination}")
    memory_after = bool(getattr(args, "memory_after", False) and args.kind == "cpu")
    memory_destination = args.output_dir / result_name(
        "memory", args.visual_mode, args.state, args.repeat
    )
    if memory_after and memory_destination.exists():
        raise RunError(f"refusing to overwrite result: {memory_destination}")
    visual_tag = "d" if args.visual_mode == "default" else "o"
    state_tag = {"idle": "i", "paused": "p", "playing": "r"}[args.state]
    run_dir = args.work_root / f"{args.kind[0]}-{visual_tag}-{state_tag}-{args.repeat:02d}"
    if run_dir.exists():
        raise RunError(f"refusing to reuse work directory: {run_dir}")
    run_dir_length = len(str(run_dir.resolve()))
    if run_dir_length > 64:
        raise RunError(
            f"work path is too long for Unix mpv IPC sockets ({run_dir_length}): "
            f"{run_dir}; use a short --work-root such as /tmp/rm"
        )
    artifact: dict[str, Any] = {
        "schema": SCHEMA,
        "host": args.host,
        "revision": "3f7423ed2c012cfa410c42a412e7d10e384d4a30",
        "kind": args.kind,
        "visual_mode": args.visual_mode,
        "state": args.state,
        "repeat": args.repeat,
        "diagnostic": bool(diagnostic_label),
        "diagnostic_label": diagnostic_label,
        "warmup_seconds": args.warmup,
        "sample_duration_seconds": args.duration if args.kind == "cpu" else None,
        "sample_interval_seconds": args.interval if args.kind == "cpu" else None,
        "started_utc": utc_now(),
        "work_dir": str(run_dir),
        "controls": {
            "audio_output": "null",
            "media_session_disabled": True,
            "fixture_transport": "none" if args.state == "idle" else "local_file",
            "os_media_pages": "warm after launch and state warmup",
        },
    }
    launched = False
    try:
        fixture_mode = "none" if args.state == "idle" else "seeded"
        prepared = control(
            "prepare", run_dir,
            "--host", args.host,
            "--binary", str(args.binary),
            "--visual-mode", args.visual_mode,
            "--fixture-mode", fixture_mode,
        )
        artifact["prepare"] = prepared
        profile = prepared["profile"]
        config_path = Path(profile["config"]) / "config.json"
        session_path = Path(profile["cache"]) / "session.json"
        artifact["loaded_config"] = json.loads(config_path.read_text())
        artifact["session_seed_present_at_launch"] = session_path.exists()
        if args.state == "idle" and artifact["session_seed_present_at_launch"]:
            raise RunError("empty idle profile has a session seed")

        launched = True
        launch = control("launch", run_dir)
        artifact["launch"] = launch
        root_pid = launch.get("root_pid")
        if not isinstance(root_pid, int):
            raise RunError(f"launch omitted root pid: {launch!r}")
        transitions = []
        if args.state in {"playing", "paused"}:
            transitions.append(control("play", run_dir))
        if args.state == "paused":
            transitions.append(control("pause", run_dir))
        artifact["transitions"] = transitions

        time.sleep(args.warmup)
        before = control("status", run_dir)
        assert_state(before, args.state)
        artifact["proof_before"] = before
        artifact["samples"] = run_sampler(
            args.kind,
            root_pid,
            args.duration,
            args.interval,
            run_dir / "resource-samples.json",
            getattr(args, "memory_count", 1),
        )
        if args.kind == "memory" and not memory_samples_complete(artifact["samples"]):
            raise RunError("memory pass has errors, missing required roles, or unstable processes")
        after = control("status", run_dir)
        assert_state(after, args.state)
        artifact["proof_after"] = after
        memory_samples = None
        memory_after_proof = None
        if memory_after:
            memory_samples = run_sampler(
                "memory",
                root_pid,
                0,
                args.memory_interval,
                run_dir / "resource-memory-samples.json",
                args.memory_count,
            )
            if not memory_samples_complete(memory_samples):
                artifact["partial_memory_samples"] = memory_samples
                raise RunError(
                    "paired memory pass has errors, missing required roles, or unstable processes"
                )
            memory_after_proof = control("status", run_dir)
            assert_state(memory_after_proof, args.state)
        artifact["close"] = control("close", run_dir)
        launched = False
        if artifact["close"].get("clean") is not True:
            raise RunError(f"unclean process cleanup: {artifact['close']!r}")
        artifact.update({"finished_utc": utc_now(), "ok": True})
        write_json(destination, artifact)
        if memory_samples is not None and memory_after_proof is not None:
            memory_artifact = {
                key: value
                for key, value in artifact.items()
                if key not in {"kind", "samples", "proof_before", "proof_after"}
            }
            memory_artifact.update(
                {
                    "kind": "memory",
                    "paired_cpu_result": destination.name,
                    "memory_pass_separate_from_cpu_timing": True,
                    "sample_duration_seconds": None,
                    "sample_interval_seconds": args.memory_interval,
                    "memory_snapshot_count": args.memory_count,
                    "memory_snapshot_interval_seconds": args.memory_interval,
                    "proof_before": after,
                    "proof_after": memory_after_proof,
                    "samples": memory_samples,
                }
            )
            write_json(memory_destination, memory_artifact)
        print(json.dumps({"event": "completed", "result": str(destination)}), flush=True)
        return artifact
    except Exception as error:
        artifact.update({"ok": False, "error": str(error), "failed_utc": utc_now()})
        if launched:
            try:
                artifact["close_after_failure"] = control("close", run_dir)
            except Exception as close_error:
                artifact["close_after_failure_error"] = str(close_error)
        write_json(destination, artifact)
        raise


def run_batch(args: argparse.Namespace) -> None:
    args.output_dir.mkdir(parents=True, exist_ok=True)
    host_path = args.output_dir / "resources-host.json"
    if host_path.exists():
        raise RunError(f"refusing to overwrite host facts: {host_path}")
    completed = subprocess.run(
        [sys.executable, str(RESOURCES), "host", "--binary", str(args.binary),
         "--output", str(host_path)],
        text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    if completed.returncode != 0:
        raise RunError(f"host capture failed: {completed.stderr.strip()}")

    cases = []
    for visual_mode in ("default", "art-animation-off"):
        for state, repeats in (
            ("idle", args.idle_repeats),
            ("paused", args.active_repeats),
            ("playing", args.active_repeats),
        ):
            warmup = args.idle_warmup if state == "idle" else args.active_warmup
            duration = args.idle_duration if state == "idle" else args.active_duration
            for repeat in range(1, repeats + 1):
                cases.append(("cpu", visual_mode, state, repeat, warmup, duration))

    for index, case in enumerate(cases, 1):
        kind, visual_mode, state, repeat, warmup, duration = case
        print(json.dumps({
            "event": "starting", "index": index, "total": len(cases), "kind": kind,
            "visual_mode": visual_mode, "state": state, "repeat": repeat,
        }), flush=True)
        run_one(argparse.Namespace(
            host=args.host, binary=args.binary, output_dir=args.output_dir,
            work_root=args.work_root, kind=kind, visual_mode=visual_mode, state=state,
            repeat=repeat, warmup=warmup, duration=duration, interval=args.interval,
            memory_after=True, memory_count=args.memory_count,
            memory_interval=args.memory_interval,
        ))


def add_common(result: argparse.ArgumentParser) -> None:
    result.add_argument("--host", choices=("mac", "mini", "gram"), required=True)
    result.add_argument("--binary", type=Path, required=True)
    result.add_argument("--output-dir", type=Path, required=True)
    result.add_argument("--work-root", type=Path, required=True)


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(description=__doc__)
    subparsers = result.add_subparsers(dest="command", required=True)
    one = subparsers.add_parser("one")
    add_common(one)
    one.add_argument("--kind", choices=("cpu", "memory"), required=True)
    one.add_argument("--visual-mode", choices=("default", "art-animation-off"), required=True)
    one.add_argument("--state", choices=("idle", "paused", "playing"), required=True)
    one.add_argument("--repeat", type=int, required=True)
    one.add_argument("--warmup", type=float, required=True)
    one.add_argument("--duration", type=float, default=1.0)
    one.add_argument("--interval", type=float, default=1.0)
    one.add_argument("--memory-after", action="store_true")
    one.add_argument("--memory-count", type=int, default=2)
    one.add_argument("--memory-interval", type=float, default=5.0)
    one.add_argument("--diagnostic-label")
    batch = subparsers.add_parser("batch")
    add_common(batch)
    batch.add_argument("--idle-repeats", type=int, default=7)
    batch.add_argument("--active-repeats", type=int, default=3)
    batch.add_argument("--idle-warmup", type=float, default=20.0)
    batch.add_argument("--active-warmup", type=float, default=60.0)
    batch.add_argument("--idle-duration", type=float, default=60.0)
    batch.add_argument("--active-duration", type=float, default=90.0)
    batch.add_argument("--interval", type=float, default=1.0)
    batch.add_argument("--memory-count", type=int, default=2)
    batch.add_argument("--memory-interval", type=float, default=5.0)
    return result


def main() -> int:
    args = parser().parse_args()
    try:
        run_one(args) if args.command == "one" else run_batch(args)
    except (OSError, RunError, ValueError) as error:
        print(f"resources-run.py: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
