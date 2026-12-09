#!/usr/bin/env python3
"""Native CPU, RSS, and dirty-memory sampler for the three-host baseline.

The CPU command reads cumulative native counters at a fixed cadence. The memory
command is separate because vmmap and smaps_rollup reads perturb the processes.
No third-party Python modules are required.
"""

from __future__ import annotations

import argparse
import ctypes
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import time
from dataclasses import dataclass
from typing import Any, Iterable


SCHEMA = "ytt-resource-samples-v1"


@dataclass(frozen=True)
class Process:
    pid: int
    ppid: int
    start_id: int
    command: str
    cpu_ns: int
    rss_bytes: int


def utc_now() -> str:
    return dt.datetime.now(dt.timezone.utc).isoformat()


def linux_processes() -> dict[int, Process]:
    result: dict[int, Process] = {}
    ticks = os.sysconf("SC_CLK_TCK")
    page_size = os.sysconf("SC_PAGE_SIZE")
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
            close = stat.rfind(")")
            if close < 0:
                continue
            fields = stat[close + 2 :].split()
            pid = int(entry.name)
            ppid = int(fields[1])
            cpu_ticks = int(fields[11]) + int(fields[12])
            start_id = int(fields[19])
            rss_pages = int(fields[21])
            raw_command = (entry / "cmdline").read_bytes().replace(b"\0", b" ").strip()
            command = raw_command.decode("utf-8", "replace")
            if not command:
                command = stat[stat.find("(") + 1 : close]
            result[pid] = Process(
                pid=pid,
                ppid=ppid,
                start_id=start_id,
                command=command,
                cpu_ns=round(cpu_ticks * 1_000_000_000 / ticks),
                rss_bytes=max(rss_pages, 0) * page_size,
            )
        except (FileNotFoundError, PermissionError, ProcessLookupError, ValueError):
            continue
    return result


class RusageInfoV0(ctypes.Structure):
    _fields_ = [
        ("ri_uuid", ctypes.c_uint8 * 16),
        ("ri_user_time", ctypes.c_uint64),
        ("ri_system_time", ctypes.c_uint64),
        ("ri_pkg_idle_wkups", ctypes.c_uint64),
        ("ri_interrupt_wkups", ctypes.c_uint64),
        ("ri_pageins", ctypes.c_uint64),
        ("ri_wired_size", ctypes.c_uint64),
        ("ri_resident_size", ctypes.c_uint64),
        ("ri_phys_footprint", ctypes.c_uint64),
        ("ri_proc_start_abstime", ctypes.c_uint64),
        ("ri_proc_exit_abstime", ctypes.c_uint64),
    ]


def mac_processes() -> dict[int, Process]:
    proc = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    proc.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
    proc.proc_pid_rusage.restype = ctypes.c_int
    timebase = (ctypes.c_uint32 * 2)()
    system = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    if system.mach_timebase_info(ctypes.byref(timebase)) != 0 or timebase[1] == 0:
        raise RuntimeError("mach_timebase_info failed")
    timebase_numer, timebase_denom = int(timebase[0]), int(timebase[1])
    listing = subprocess.run(
        ["ps", "-axo", "pid=,ppid=,command="],
        check=True,
        text=True,
        stdout=subprocess.PIPE,
    ).stdout
    result: dict[int, Process] = {}
    for line in listing.splitlines():
        match = re.match(r"\s*(\d+)\s+(\d+)\s+(.*)", line)
        if not match:
            continue
        pid, ppid = int(match.group(1)), int(match.group(2))
        usage = RusageInfoV0()
        if proc.proc_pid_rusage(pid, 0, ctypes.byref(usage)) != 0:
            continue
        result[pid] = Process(
            pid=pid,
            ppid=ppid,
            start_id=int(usage.ri_proc_start_abstime),
            command=match.group(3),
            cpu_ns=round(
                (usage.ri_user_time + usage.ri_system_time)
                * timebase_numer
                / timebase_denom
            ),
            rss_bytes=int(usage.ri_resident_size),
        )
    return result


def all_processes() -> dict[int, Process]:
    system = platform.system()
    if system == "Linux":
        return linux_processes()
    if system == "Darwin":
        return mac_processes()
    raise RuntimeError(f"unsupported platform: {system}")


def tree(processes: dict[int, Process], root_pid: int) -> dict[int, Process]:
    if root_pid not in processes:
        raise RuntimeError(f"root pid {root_pid} is not running")
    selected = {root_pid}
    changed = True
    while changed:
        changed = False
        for process in processes.values():
            if process.ppid in selected and process.pid not in selected:
                selected.add(process.pid)
                changed = True
    return {pid: processes[pid] for pid in sorted(selected)}


def role(process: Process, root_pid: int) -> str:
    if process.pid == root_pid:
        return "ytt"
    command = process.command.lower()
    if "__mpv-guardian" in command:
        return "guardian"
    executable = command.split(maxsplit=1)[0] if command else ""
    basename = Path(executable).name.lower().strip("()")
    if basename in {"ytt", "ytt.exe"} and process.ppid == root_pid:
        return "guardian"
    if basename in {"mpv", "mpv.exe"}:
        return "mpv"
    return "other"


def total_by_role(rows: Iterable[dict[str, Any]], fields: Iterable[str]) -> dict[str, Any]:
    field_names = tuple(fields)
    totals: dict[str, Any] = {
        name: {field: None for field in field_names}
        for name in ("ytt", "guardian", "mpv", "other", "tree")
    }
    for row in rows:
        name = row["role"]
        for field in field_names:
            value = row.get(field)
            if value is not None:
                totals[name][field] = (totals[name][field] or 0) + value
                totals["tree"][field] = (totals["tree"][field] or 0) + value
    return totals


def process_identity(process: Process, root_pid: int) -> dict[str, Any]:
    return {
        "pid": process.pid,
        "ppid": process.ppid,
        "start_id": process.start_id,
        "role": role(process, root_pid),
        "command": process.command,
    }


def sleep_until(target: float) -> None:
    remaining = target - time.monotonic()
    if remaining > 0:
        time.sleep(remaining)


def cpu_sample(root_pid: int, duration: float, interval: float) -> dict[str, Any]:
    if duration <= 0 or interval <= 0:
        raise ValueError("duration and interval must be positive")
    started_utc = utc_now()
    started = time.monotonic()
    previous_time = started
    previous = tree(all_processes(), root_pid)
    samples: list[dict[str, Any]] = []
    deadline = started + duration
    sample_number = 0
    while previous_time < deadline:
        sample_number += 1
        target = min(started + sample_number * interval, deadline)
        sleep_until(target)
        sampled_at = time.monotonic()
        current = tree(all_processes(), root_pid)
        elapsed = sampled_at - previous_time
        rows: list[dict[str, Any]] = []
        for pid, process in current.items():
            prior = previous.get(pid)
            cpu_ns: int | None = None
            cpu_percent: float | None = None
            if prior is not None and prior.start_id == process.start_id:
                cpu_ns = max(process.cpu_ns - prior.cpu_ns, 0)
                cpu_percent = cpu_ns / (elapsed * 10_000_000)
            rows.append(
                {
                    **process_identity(process, root_pid),
                    "cpu_delta_ns": cpu_ns,
                    "cpu_percent_one_core": cpu_percent,
                    "rss_bytes": process.rss_bytes,
                }
            )
        samples.append(
            {
                "index": sample_number,
                "elapsed_seconds": sampled_at - started,
                "interval_seconds": elapsed,
                "processes": rows,
                "totals": total_by_role(
                    rows, ("cpu_delta_ns", "cpu_percent_one_core", "rss_bytes")
                ),
            }
        )
        previous, previous_time = current, sampled_at
    return {
        "schema": SCHEMA,
        "kind": "cpu",
        "platform": platform.platform(),
        "logical_cpus": os.cpu_count(),
        "root_pid": root_pid,
        "started_utc": started_utc,
        "finished_utc": utc_now(),
        "requested_duration_seconds": duration,
        "requested_interval_seconds": interval,
        "actual_duration_seconds": time.monotonic() - started,
        "cpu_percent_definition": "100 percent is one fully occupied logical core",
        "samples": samples,
    }


SIZE_RE = re.compile(r"^([0-9]+(?:\.[0-9]+)?)([KMGTP]?)$", re.IGNORECASE)


def parse_size(value: str) -> int:
    match = SIZE_RE.match(value.strip())
    if not match:
        raise ValueError(f"invalid size: {value!r}")
    units = {"": 1, "K": 1024, "M": 1024**2, "G": 1024**3, "T": 1024**4, "P": 1024**5}
    return round(float(match.group(1)) * units[match.group(2).upper()])


def linux_dirty(pid: int) -> dict[str, Any]:
    values: dict[str, int] = {}
    with Path(f"/proc/{pid}/smaps_rollup").open() as stream:
        for line in stream:
            name, separator, rest = line.partition(":")
            if not separator:
                continue
            parts = rest.split()
            if parts:
                values[name] = int(parts[0]) * 1024
    private = values.get("Private_Dirty", 0)
    shared = values.get("Shared_Dirty", 0)
    return {
        "private_dirty_bytes": private,
        "shared_dirty_bytes": shared,
        "dirty_bytes": private + shared,
        "metric": "smaps_rollup Private_Dirty + Shared_Dirty",
    }


def mac_dirty(pid: int) -> dict[str, Any]:
    completed = subprocess.run(
        ["vmmap", "-summary", str(pid)],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    if completed.returncode != 0:
        raise RuntimeError(f"vmmap exited {completed.returncode}: {completed.stdout.strip()}")
    for line in completed.stdout.splitlines():
        match = re.match(r"^TOTAL\s+(\S+)\s+(\S+)\s+(\S+)", line)
        if match:
            return {
                "dirty_bytes": parse_size(match.group(3)),
                "metric": "vmmap -summary TOTAL DIRTY",
            }
    raise RuntimeError("vmmap output had no region TOTAL line")


def dirty_for_process(pid: int) -> dict[str, Any]:
    if platform.system() == "Linux":
        return linux_dirty(pid)
    if platform.system() == "Darwin":
        return mac_dirty(pid)
    raise RuntimeError(f"unsupported platform: {platform.system()}")


def memory_snapshot(root_pid: int) -> dict[str, Any]:
    started = time.monotonic()
    processes = tree(all_processes(), root_pid)
    rows: list[dict[str, Any]] = []
    for process in processes.values():
        row = process_identity(process, root_pid)
        row["rss_bytes"] = process.rss_bytes
        try:
            row.update(dirty_for_process(process.pid))
            row["error"] = None
        except (FileNotFoundError, PermissionError, ProcessLookupError, RuntimeError, ValueError) as error:
            row.update({"dirty_bytes": None, "error": str(error)})
        rows.append(row)
    roles_present = sorted(row["role"] for row in rows)
    required_roles = {"ytt", "guardian", "mpv"}
    errors = [
        {"pid": row["pid"], "role": row["role"], "error": row["error"]}
        for row in rows
        if row.get("error") is not None
    ]
    return {
        "captured_utc": utc_now(),
        "collection_seconds": time.monotonic() - started,
        "complete": not errors and required_roles.issubset(roles_present),
        "required_roles": sorted(required_roles),
        "roles_present": roles_present,
        "errors": errors,
        "processes": rows,
        "totals": total_by_role(
            rows, ("rss_bytes", "dirty_bytes", "private_dirty_bytes", "shared_dirty_bytes")
        ),
    }


def memory_sample(root_pid: int, count: int, interval: float) -> dict[str, Any]:
    if count <= 0 or interval < 0:
        raise ValueError("count must be positive and interval must not be negative")
    started_utc = utc_now()
    started = time.monotonic()
    samples: list[dict[str, Any]] = []
    for index in range(count):
        if index:
            sleep_until(started + index * interval)
        sample = memory_snapshot(root_pid)
        sample["index"] = index + 1
        sample["elapsed_seconds"] = time.monotonic() - started
        samples.append(sample)
    identities = [
        tuple(sorted((row["role"], row["pid"], row["start_id"]) for row in sample["processes"]))
        for sample in samples
    ]
    stable_process_tree = len(set(identities)) == 1
    return {
        "schema": SCHEMA,
        "kind": "memory",
        "platform": platform.platform(),
        "root_pid": root_pid,
        "started_utc": started_utc,
        "finished_utc": utc_now(),
        "requested_count": count,
        "requested_interval_seconds": interval,
        "actual_duration_seconds": time.monotonic() - started,
        "complete": all(sample["complete"] for sample in samples) and stable_process_tree,
        "stable_process_tree": stable_process_tree,
        "process_tree_identities": identities,
        "samples": samples,
    }


def command_output(arguments: list[str]) -> dict[str, Any]:
    try:
        completed = subprocess.run(
            arguments, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30
        )
        return {"arguments": arguments, "returncode": completed.returncode, "output": completed.stdout.strip()}
    except (FileNotFoundError, subprocess.TimeoutExpired) as error:
        return {"arguments": arguments, "error": str(error)}


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def sysfs_values(pattern: str) -> dict[str, str]:
    values = {}
    for path in sorted(Path("/sys").glob(pattern)):
        try:
            values[str(path)] = path.read_text().strip()
        except (OSError, UnicodeError):
            continue
    return values


def host_details() -> dict[str, Any]:
    if platform.system() == "Darwin":
        return {
            "cpu_model": command_output(["sysctl", "-n", "machdep.cpu.brand_string"]),
            "memory_bytes": command_output(["sysctl", "-n", "hw.memsize"]),
            "power_source": command_output(["pmset", "-g", "batt"]),
            "power_settings": command_output(["pmset", "-g", "custom"]),
            "loadavg": command_output(["sysctl", "-n", "vm.loadavg"]),
        }
    if platform.system() != "Linux":
        raise RuntimeError(f"unsupported platform: {platform.system()}")
    cpu_model = None
    for line in Path("/proc/cpuinfo").read_text().splitlines():
        if line.startswith("model name"):
            cpu_model = line.partition(":")[2].strip()
            break
    memory = {}
    for line in Path("/proc/meminfo").read_text().splitlines():
        name, separator, value = line.partition(":")
        if separator and name in {"MemTotal", "MemAvailable"}:
            memory[name] = int(value.split()[0]) * 1024
    return {
        "cpu_model": cpu_model,
        "memory_bytes": memory,
        "governors": sysfs_values("devices/system/cpu/cpufreq/policy*/scaling_governor"),
        "drivers": sysfs_values("devices/system/cpu/cpufreq/policy*/scaling_driver"),
        "energy_preferences": sysfs_values("devices/system/cpu/cpufreq/policy*/energy_performance_preference"),
        "power_supply_status": sysfs_values("class/power_supply/*/status"),
        "power_supply_online": sysfs_values("class/power_supply/*/online"),
        "power_supply_capacity": sysfs_values("class/power_supply/*/capacity"),
        "loadavg": Path("/proc/loadavg").read_text().strip(),
    }


def host_snapshot(binary: Path) -> dict[str, Any]:
    if not binary.is_file():
        raise ValueError(f"binary does not exist: {binary}")
    tools = {}
    for name, version_arguments in {
        "python": [sys.executable, "--version"], "tmux": ["tmux", "-V"],
        "mpv": ["mpv", "--version"], "yt-dlp": ["yt-dlp", "--version"],
    }.items():
        resolved = shutil.which(version_arguments[0])
        tools[name] = {"path": str(Path(resolved).resolve()) if resolved else None,
                       "version": command_output(version_arguments)}
    return {
        "schema": SCHEMA, "kind": "host", "captured_utc": utc_now(),
        "hostname": platform.node(), "platform": platform.platform(),
        "uname": list(platform.uname()), "logical_cpus": os.cpu_count(),
        "binary": {"path": str(binary.resolve()), "size_bytes": binary.stat().st_size,
                   "sha256": file_sha256(binary)},
        "tools": tools, "details": host_details(),
    }


def write_json(path: str, value: dict[str, Any]) -> None:
    encoded = json.dumps(value, indent=2, sort_keys=True) + "\n"
    if path == "-":
        sys.stdout.write(encoded)
        return
    destination = Path(path)
    destination.parent.mkdir(parents=True, exist_ok=True)
    temporary = destination.with_name(destination.name + f".tmp.{os.getpid()}")
    temporary.write_text(encoded)
    os.replace(temporary, destination)


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(description=__doc__)
    subparsers = result.add_subparsers(dest="command", required=True)
    cpu = subparsers.add_parser("cpu", help="collect timed CPU and RSS samples")
    cpu.add_argument("--root-pid", type=int, required=True)
    cpu.add_argument("--duration", type=float, required=True)
    cpu.add_argument("--interval", type=float, default=1.0)
    cpu.add_argument("--output", required=True)
    memory = subparsers.add_parser("memory", help="collect native dirty-memory snapshots")
    memory.add_argument("--root-pid", type=int, required=True)
    memory.add_argument("--count", type=int, default=1)
    memory.add_argument("--interval", type=float, default=0.0)
    memory.add_argument("--output", required=True)
    host = subparsers.add_parser("host", help="capture host, power, tool, and binary facts")
    host.add_argument("--binary", type=Path, required=True)
    host.add_argument("--output", required=True)
    return result


def main() -> int:
    args = parser().parse_args()
    try:
        if args.command == "cpu":
            output = cpu_sample(args.root_pid, args.duration, args.interval)
        elif args.command == "memory":
            output = memory_sample(args.root_pid, args.count, args.interval)
        else:
            output = host_snapshot(args.binary)
        write_json(args.output, output)
    except (OSError, RuntimeError, ValueError) as error:
        print(f"resources.py: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
