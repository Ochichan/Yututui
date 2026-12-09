#!/usr/bin/env python3
"""Render the three-host resource summaries as a compact Markdown report."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from typing import Any


HOSTS = ("mac", "mini", "gram")
VISUALS = ("default", "art-animation-off")
STATES = ("idle", "paused", "playing")
ROLES = ("ytt", "guardian", "mpv", "other", "tree")
MIB = 1024 * 1024


def number(value: float | None, digits: int = 3) -> str:
    return "-" if value is None else f"{value:.{digits}f}"


def mib(value: float | None) -> str:
    return "-" if value is None else f"{value / MIB:.2f}"


def load(root: Path, host: str, name: str) -> dict[str, Any]:
    return json.loads((root / host / name).read_text())


def host_model(host: str, facts: dict[str, Any]) -> str:
    model = facts["details"]["cpu_model"]
    return model["output"] if isinstance(model, dict) else model


def host_memory(facts: dict[str, Any]) -> float:
    value = facts["details"]["memory_bytes"]
    if "output" in value:
        return float(value["output"])
    return float(value["MemTotal"])


def build(root: Path) -> str:
    summaries = {host: load(root, host, "resources-summary.json") for host in HOSTS}
    facts = {host: load(root, host, "resources-host.json") for host in HOSTS}
    lines = [
        "# Resource baseline at 3f7423ed",
        "",
        "The standard matrix contains 26 CPU runs and 26 paired memory passes per host. "
        "Idle used seven repeats per visual condition. Paused and playing used three. "
        "Idle warmed for 20 seconds and sampled CPU for 60 seconds. Paused and playing "
        "warmed for 60 seconds and sampled CPU for 90 seconds. CPU samples ran at 1 Hz. "
        "Each CPU run was followed by two memory-only snapshots five seconds apart.",
        "",
        "CPU is one-core percent, so 100% is one fully occupied logical core. RSS and dirty "
        "memory use MiB. macOS dirty memory is `vmmap -summary` TOTAL DIRTY. Linux dirty "
        "memory is `Private_Dirty + Shared_Dirty` from `smaps_rollup`.",
        "",
        "The default and explicit-off configs are effectively equivalent at this revision. "
        "Defaults already disable album art and animations. Explicit-off records "
        "`album_art=false` and `animations.master=false`. Differences between the two "
        "measured blocks therefore show run order and host variability, not an effects-on comparison.",
        "",
        "## Hosts",
        "",
        "| Host | Platform | CPU | Logical CPUs | RAM GiB | Governor or power | Binary SHA-256 |",
        "| --- | --- | --- | ---: | ---: | --- | --- |",
    ]
    for host in HOSTS:
        detail = facts[host]["details"]
        if host == "mac":
            power = detail["power_source"]["output"].splitlines()[0]
        else:
            power = ", ".join(sorted(set(detail["governors"].values())))
        lines.append(
            f"| {host} | {facts[host]['platform']} | {host_model(host, facts[host])} | "
            f"{facts[host]['logical_cpus']} | {host_memory(facts[host]) / 1024**3:.2f} | "
            f"{power} | `{facts[host]['binary']['sha256']}` |"
        )

    lines.extend([
        "",
        "## Whole-tree means",
        "",
        "| Host | Visual config | State | Runs | CPU % | RSS MiB | Dirty MiB |",
        "| --- | --- | --- | ---: | ---: | ---: | ---: |",
    ])
    for host in HOSTS:
        summary = summaries[host]
        for visual in VISUALS:
            for state in STATES:
                cpu_group = summary["groups"][f"cpu/{visual}/{state}"]
                memory = summary["groups"][f"memory/{visual}/{state}"]["roles"]["tree"]
                cpu = cpu_group["roles"]["tree"]["cpu_percent_one_core"]["mean"]
                lines.append(
                    f"| {host} | {visual} | {state} | {cpu_group['run_count']} | "
                    f"{number(cpu)} | {mib(memory['rss_bytes']['mean'])} | "
                    f"{mib(memory['dirty_bytes']['mean'])} |"
                )

    lines.extend([
        "",
        "## Per-process means",
        "",
        "| Host | Visual config | State | Process | CPU % | RSS MiB | Dirty MiB |",
        "| --- | --- | --- | --- | ---: | ---: | ---: |",
    ])
    for host in HOSTS:
        summary = summaries[host]
        for visual in VISUALS:
            for state in STATES:
                cpu_roles = summary["groups"][f"cpu/{visual}/{state}"]["roles"]
                memory_roles = summary["groups"][f"memory/{visual}/{state}"]["roles"]
                for role in ROLES:
                    lines.append(
                        f"| {host} | {visual} | {state} | {role} | "
                        f"{number(cpu_roles[role]['cpu_percent_one_core']['mean'])} | "
                        f"{mib(memory_roles[role]['rss_bytes']['mean'])} | "
                        f"{mib(memory_roles[role]['dirty_bytes']['mean'])} |"
                    )

    historical = {
        ("mac", "ytt", "idle"): (0.078, 23.36, 6.56),
        ("mac", "ytt", "playing"): (0.222, 50.77, 22.27),
        ("mac", "tree", "idle"): (0.100, 141.06, 47.39),
        ("mac", "tree", "playing"): (1.730, 312.55, 192.57),
        ("mini", "ytt", "idle"): (0.267, 30.67, 10.12),
        ("mini", "ytt", "playing"): (0.422, 33.80, 12.50),
        ("mini", "tree", "idle"): (0.372, 93.74, 26.96),
        ("mini", "tree", "playing"): (2.350, 133.56, 54.90),
    }
    lines.extend([
        "",
        "## Historical 1.7.7 reference",
        "",
        "The README's 1.7.7 Mac and Debian measurements used art and animations off. "
        "The Debian host used the same Ryzen model as Mini. The old playback condition used "
        "a real YouTube Music stream, while this baseline uses a warm local WAV. These values "
        "provide context but are not a like-for-like regression test.",
        "",
        "| Host | Process | State | Version | CPU % | RSS MiB | Dirty MiB |",
        "| --- | --- | --- | --- | ---: | ---: | ---: |",
    ])
    for (host, role, state), old in historical.items():
        current_cpu = summaries[host]["groups"][
            f"cpu/art-animation-off/{state}"
        ]["roles"][role]["cpu_percent_one_core"]["mean"]
        current_memory = summaries[host]["groups"][
            f"memory/art-animation-off/{state}"
        ]["roles"][role]
        lines.append(
            f"| {host} | {role} | {state} | 1.7.7 | {old[0]:.3f} | "
            f"{old[1]:.2f} | {old[2]:.2f} |"
        )
        lines.append(
            f"| {host} | {role} | {state} | 1.8.1 | {current_cpu:.3f} | "
            f"{mib(current_memory['rss_bytes']['mean'])} | "
            f"{mib(current_memory['dirty_bytes']['mean'])} |"
        )

    diagnostic_path = root / "mac" / "resources-diagnostic-mac-default-playing-30x2s.json"
    diagnostic = json.loads(diagnostic_path.read_text())
    samples = diagnostic["samples"]["samples"]
    tree_dirty = [sample["totals"]["tree"]["dirty_bytes"] for sample in samples]
    mpv_dirty = [sample["totals"]["mpv"]["dirty_bytes"] for sample in samples]
    tree_rss = [sample["totals"]["tree"]["rss_bytes"] for sample in samples]
    lines.extend([
        "",
        "## Mac playback memory diagnostic",
        "",
        f"The independent diagnostic captured {len(samples)} complete native snapshots at a "
        "requested two-second cadence after a 60-second warmup. All snapshots contain stable "
        "ytt, guardian, and mpv identities with no collection errors.",
        "",
        "| Series | First MiB | Last MiB | Minimum MiB | Maximum MiB |",
        "| --- | ---: | ---: | ---: | ---: |",
        f"| mpv DIRTY | {mpv_dirty[0] / MIB:.2f} | {mpv_dirty[-1] / MIB:.2f} | "
        f"{min(mpv_dirty) / MIB:.2f} | {max(mpv_dirty) / MIB:.2f} |",
        f"| tree DIRTY | {tree_dirty[0] / MIB:.2f} | {tree_dirty[-1] / MIB:.2f} | "
        f"{min(tree_dirty) / MIB:.2f} | {max(tree_dirty) / MIB:.2f} |",
        f"| tree RSS | {tree_rss[0] / MIB:.2f} | {tree_rss[-1] / MIB:.2f} | "
        f"{min(tree_rss) / MIB:.2f} | {max(tree_rss) / MIB:.2f} |",
        "",
        "The sequence is non-monotonic and has repeated rises and drops. This diagnostic does "
        "not establish a leak or its absence.",
        "",
        "## Limitations and excluded runs",
        "",
        "- Mac host load overlapped unrelated compilers, tests, and media work. Two explicit-off "
        "paused attempts failed under that overlap. One ended after terminal liveness was lost. "
        "The other saw mpv IPC close and restart, which unloaded the paused fixture. Both are "
        "preserved as timestamped failure artifacts and excluded from standard groups.",
        "- The original Mac explicit-off idle repeat 1 and paused repeat 3 memory passes had a "
        "partial first snapshot because guardian and mpv exited between tree discovery and vmmap. "
        "Their CPU and memory pairs are preserved as timestamped `resources-partial-*` artifacts "
        "and excluded. Both replacement pairs passed strict complete-tree validation.",
        "- Default and explicit-off are behaviorally equivalent here. Their measured difference "
        "must not be described as an animation or album-art effect.",
        "- Playback used a deterministic 20-minute local PCM WAV with null audio. OS media pages "
        "were warm. No network streaming or audio-device cost is represented.",
        "- Linux `Shared_Dirty` is retained separately in raw data. It was zero in these runs. "
        "Summed process RSS can count shared pages more than once.",
        "",
        "Raw scenario files, host facts, and JSON summaries are under each host directory. "
        "The two Mac replacement pairs passed the strict complete-tree check. The original "
        "partial pairs remain available for audit.",
        "",
    ])
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.write_text(build(args.root))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
