#!/usr/bin/env python3
"""Measure ytt startup and first-key response through an attached tmux client."""

from __future__ import annotations

import argparse
import contextlib
import datetime as dt
import fcntl
import hashlib
import json
import math
import os
import pathlib
import platform
import pty
import re
import select
import shutil
import signal
import statistics
import struct
import subprocess
import sys
import tempfile
import termios
import time
import uuid
import wave


SCHEMA = "ytt.startup-baseline.v1"
WIDTH = 100
HEIGHT = 30
DEFAULT_SAMPLES = 30
DOWNLOAD_COUNT = 250
POLL_SECONDS = 0.002
STARTUP_TIMEOUT_SECONDS = 20.0
INPUT_TIMEOUT_SECONDS = 30.0
EXIT_TIMEOUT_SECONDS = 10.0
FIRST_DRAW_TOKENS = ("yututui", "Player", "Search", "Library", "keybindings")
INPUT_RESPONSE_TOKEN = "Help · keybindings"
CONDITIONS = ("fresh", "populated_app_cold", "populated_warm")


class RunFailure(RuntimeError):
    pass


def run_command(
    argv: list[str],
    *,
    check: bool = True,
    timeout: float | None = None,
    text: bool = True,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        argv,
        check=check,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
        text=text,
    )


def tmux(socket: pathlib.Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    return run_command(["tmux", "-S", str(socket), *args], check=check, timeout=5.0)


def sha256_file(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def command_output(argv: list[str]) -> dict[str, object]:
    try:
        result = run_command(argv, check=False, timeout=10.0)
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"argv": argv, "error": str(error)}
    return {
        "argv": argv,
        "returncode": result.returncode,
        "stdout": result.stdout.strip(),
        "stderr": result.stderr.strip(),
    }


def host_manifest(binary: pathlib.Path) -> dict[str, object]:
    commands = [
        ["uname", "-a"],
        ["tmux", "-V"],
        ["python3", "--version"],
        [str(binary), "--version"],
    ]
    if sys.platform == "darwin":
        commands.extend(
            [
                ["sysctl", "-n", "machdep.cpu.brand_string"],
                ["sysctl", "-n", "hw.logicalcpu"],
                ["sysctl", "-n", "hw.memsize"],
                ["pmset", "-g", "batt"],
            ]
        )
    else:
        commands.extend(
            [
                ["lscpu"],
                ["nproc"],
                ["sh", "-c", "grep -E '^(MemTotal|MemAvailable):' /proc/meminfo"],
                [
                    "sh",
                    "-c",
                    "for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do "
                    "[ -r \"$f\" ] && printf '%s=%s\\n' \"$f\" \"$(cat \"$f\")\"; done",
                ],
                [
                    "sh",
                    "-c",
                    "for f in /sys/class/power_supply/*/online /sys/class/power_supply/*/status; do "
                    "[ -r \"$f\" ] && printf '%s=%s\\n' \"$f\" \"$(cat \"$f\")\"; done",
                ],
            ]
        )
    return {
        "schema": SCHEMA,
        "captured_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        "hostname": platform.node(),
        "platform": platform.platform(),
        "python": sys.version,
        "binary": {"path": str(binary), "sha256": sha256_file(binary)},
        "commands": [command_output(command) for command in commands],
    }


def write_json(path: pathlib.Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    temporary.replace(path)


def append_ndjson(path: pathlib.Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n")
        handle.flush()
        os.fsync(handle.fileno())


def make_profile_dirs(root: pathlib.Path) -> None:
    directories = (
        root / "home",
        root / "xdg" / "config",
        root / "xdg" / "data",
        root / "xdg" / "cache",
        root / "xdg" / "state",
        root / "xdg" / "runtime",
        root / "ytt" / "config",
        root / "ytt" / "data",
        root / "ytt" / "cache",
        root / "ytt" / "tools",
        root / "ytt" / "downloads",
        root / "ytt" / "recordings",
        root / "ytt" / "desktop-config",
        root / "ytt" / "desktop-data",
        root / "ytt" / "desktop-cache",
        root / "tmp",
    )
    for directory in directories:
        directory.mkdir(parents=True, exist_ok=True)
    (root / "xdg" / "runtime").chmod(0o700)


def isolated_environment(root: pathlib.Path, path_value: str, trace: bool) -> dict[str, str]:
    environment = {
        "PATH": path_value,
        "HOME": str(root / "home"),
        "XDG_CONFIG_HOME": str(root / "xdg" / "config"),
        "XDG_DATA_HOME": str(root / "xdg" / "data"),
        "XDG_CACHE_HOME": str(root / "xdg" / "cache"),
        "XDG_STATE_HOME": str(root / "xdg" / "state"),
        "XDG_RUNTIME_DIR": str(root / "xdg" / "runtime"),
        "YTM_CONFIG_DIR": str(root / "ytt" / "config"),
        "YTM_DATA_DIR": str(root / "ytt" / "data"),
        "YTM_CACHE_DIR": str(root / "ytt" / "cache"),
        "YTM_TOOLS_DIR": str(root / "ytt" / "tools"),
        "YTM_DOWNLOAD_DIR": str(root / "ytt" / "downloads"),
        "YTM_RECORDING_DIR": str(root / "ytt" / "recordings"),
        "YTM_DESKTOP_CONFIG_DIR": str(root / "ytt" / "desktop-config"),
        "YTM_DESKTOP_DATA_DIR": str(root / "ytt" / "desktop-data"),
        "YTM_DESKTOP_CACHE_DIR": str(root / "ytt" / "desktop-cache"),
        "YTM_MPV_EXTRA": "--ao=null --volume=0 --audio-display=no",
        "YTM_TUI_IMAGE_PROTOCOL": "halfblocks",
        "YTM_TUI_KEYBOARD_ENHANCEMENT": "off",
        "YTM_TUI_WIN32_INPUT": "off",
        "YTM_TUI_TEXT_SIZING": "off",
        "TMPDIR": str(root / "tmp"),
        "TMP": str(root / "tmp"),
        "TEMP": str(root / "tmp"),
        "TERM": "tmux-256color",
        "COLORTERM": "truecolor",
        "RUST_LOG": "ytt::startup=info",
        "LC_ALL": "C.UTF-8" if sys.platform != "darwin" else "en_US.UTF-8",
        "LANG": "C.UTF-8" if sys.platform != "darwin" else "en_US.UTF-8",
    }
    if trace:
        environment["YTM_STARTUP_TRACE"] = "1"
    return environment


def make_populated_template(root: pathlib.Path) -> None:
    make_profile_dirs(root)
    config = {
        "beginner_mode": False,
        "mouse": False,
        "album_art": False,
        "media_controls": False,
        "update_check_enabled": False,
        "animations": {"master": False, "pause_unfocused": True, "fps": 30},
    }
    write_json(root / "ytt" / "config" / "config.json", config)
    downloads = root / "ytt" / "downloads"
    for index in range(DOWNLOAD_COUNT):
        artist = downloads / f"artist-{index // 25:02d}" / f"album-{index // 10:02d}"
        artist.mkdir(parents=True, exist_ok=True)
        target = artist / f"{index:04d} - synthetic startup fixture.wav"
        with contextlib.closing(wave.open(str(target), "wb")) as output:
            output.setnchannels(1)
            output.setsampwidth(2)
            output.setframerate(8000)
            output.writeframes(b"\x00\x00" * 8)


def clear_app_caches(root: pathlib.Path) -> None:
    for relative in (pathlib.Path("ytt/cache"), pathlib.Path("xdg/cache")):
        target = root / relative
        shutil.rmtree(target, ignore_errors=True)
        target.mkdir(parents=True, exist_ok=True)


def capture_pane(socket: pathlib.Path, *, escape_sequences: bool = False) -> str:
    arguments = ["capture-pane", "-p", "-J"]
    if escape_sequences:
        arguments.append("-e")
    arguments.extend(("-t", "bench:0.0"))
    result = tmux(socket, *arguments)
    return result.stdout


def pane_is_drawn(text: str) -> bool:
    return all(token in text for token in FIRST_DRAW_TOKENS)


def help_is_visible(text: str) -> bool:
    return INPUT_RESPONSE_TOKEN in text


def drain_client(master_fd: int) -> int:
    total = 0
    while True:
        readable, _, _ = select.select([master_fd], [], [], 0)
        if not readable:
            return total
        try:
            data = os.read(master_fd, 65536)
        except BlockingIOError:
            return total
        except OSError:
            return total
        if not data:
            return total
        total += len(data)


def make_controlling_terminal() -> None:
    os.setsid()
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


def wait_for_screen(
    socket: pathlib.Path,
    master_fd: int,
    predicate,
    timeout_seconds: float,
) -> tuple[int, str, int]:
    deadline = time.monotonic() + timeout_seconds
    reads = 0
    last = ""
    while time.monotonic() < deadline:
        drain_client(master_fd)
        try:
            last = capture_pane(socket)
        except (OSError, subprocess.SubprocessError):
            last = ""
        reads += 1
        if predicate(last):
            return time.monotonic_ns(), last, reads
        time.sleep(POLL_SECONDS)
    raise RunFailure(f"screen predicate timed out after {timeout_seconds:.1f}s; pane={last!r}")


def wait_for_stable_screen(socket: pathlib.Path, master_fd: int) -> str:
    deadline = time.monotonic() + 2.0
    previous: str | None = None
    equal_since = time.monotonic()
    while time.monotonic() < deadline:
        drain_client(master_fd)
        current = capture_pane(socket, escape_sequences=True)
        now = time.monotonic()
        if current == previous:
            if now - equal_since >= 0.02:
                return current
        else:
            previous = current
            equal_since = now
        time.sleep(POLL_SECONDS)
    raise RunFailure("pane did not become stable before steady-state input sampling")


def measure_steady_state_interactions(
    socket: pathlib.Path,
    master_fd: int,
    count: int,
) -> list[dict[str, object]]:
    os.write(master_fd, b"?")
    wait_for_screen(socket, master_fd, lambda text: not help_is_visible(text), 5.0)
    os.write(master_fd, b"o")
    wait_for_screen(
        socket,
        master_fd,
        lambda text: all(
            token in text for token in ("General", "Playback", "Hotkeys", "Graphics", "Beginner Mode")
        ),
        5.0,
    )
    results: list[dict[str, object]] = []
    for index in range(1, count + 1):
        before = wait_for_stable_screen(socket, master_fd)
        key_sent_ns = time.monotonic_ns()
        os.write(master_fd, b"\x1b[B")
        deadline = time.monotonic() + 5.0
        polls = 0
        after = before
        while time.monotonic() < deadline:
            drain_client(master_fd)
            after = capture_pane(socket, escape_sequences=True)
            polls += 1
            if after != before:
                visible_ns = time.monotonic_ns()
                results.append(
                    {
                        "schema": SCHEMA,
                        "sample_index": index,
                        "key": "Down",
                        "surface": "Settings.General",
                        "input_to_visible_selection_ms": (visible_ns - key_sent_ns) / 1_000_000.0,
                        "capture_polls": polls,
                        "before_sha256": hashlib.sha256(before.encode()).hexdigest(),
                        "after_sha256": hashlib.sha256(after.encode()).hexdigest(),
                        "reset_key": "Up (untimed)",
                    }
                )
                break
            time.sleep(POLL_SECONDS)
        else:
            raise RunFailure(f"Down key {index} produced no visible Settings selection change")
        os.write(master_fd, b"\x1b[A")
        reset_deadline = time.monotonic() + 5.0
        while time.monotonic() < reset_deadline:
            drain_client(master_fd)
            if capture_pane(socket, escape_sequences=True) == before:
                break
            time.sleep(POLL_SECONDS)
        else:
            raise RunFailure(f"untimed Up reset after Down key {index} did not restore the pane")
    return results


def wait_for_attached_client(socket: pathlib.Path, client_pid: int) -> dict[str, object]:
    deadline = time.monotonic() + 5.0
    last = ""
    while time.monotonic() < deadline:
        result = tmux(
            socket,
            "list-clients",
            "-F",
            "#{client_pid}\t#{client_tty}\t#{client_session}",
            check=False,
        )
        last = result.stdout.strip()
        for line in last.splitlines():
            fields = line.split("\t")
            if len(fields) == 3 and fields[0] == str(client_pid) and fields[1].startswith("/"):
                attached = tmux(socket, "display-message", "-p", "-t", "bench", "#{session_attached}")
                if attached.stdout.strip() != "1":
                    raise RunFailure(f"expected one attached tmux client, got {attached.stdout!r}")
                return {"pid": client_pid, "tty": fields[1], "session": fields[2]}
        time.sleep(0.01)
    raise RunFailure(f"tmux client did not attach through a PTY; clients={last!r}")


def wait_for_process_exit(socket: pathlib.Path, timeout_seconds: float) -> bool:
    deadline = time.monotonic() + timeout_seconds
    while time.monotonic() < deadline:
        result = tmux(socket, "list-panes", "-t", "bench", "-F", "#{pane_dead}", check=False)
        if result.returncode != 0 or result.stdout.strip() == "1":
            return True
        time.sleep(0.02)
    return False


def parse_startup_trace(root: pathlib.Path) -> list[dict[str, object]]:
    pattern = re.compile(r'label="(?P<label>[^"]+)" elapsed_ms=(?P<elapsed>[0-9.]+)')
    events: list[dict[str, object]] = []
    for log_path in sorted((root / "ytt" / "cache").glob("yututui.log*")):
        if not log_path.is_file():
            continue
        for line_number, line in enumerate(
            log_path.read_text(encoding="utf-8", errors="replace").splitlines(), start=1
        ):
            match = pattern.search(line)
            if match:
                events.append(
                    {
                        "label": match.group("label"),
                        "elapsed_ms": float(match.group("elapsed")),
                        "log_file": log_path.name,
                        "line": line_number,
                        "raw": line,
                    }
                )
    return events


def launch_once(
    binary: pathlib.Path,
    profile: pathlib.Path,
    path_value: str,
    *,
    condition: str,
    sample_index: int,
    phase: str,
    trace: bool,
    interaction_count: int = 0,
) -> dict[str, object]:
    make_profile_dirs(profile)
    started_at = dt.datetime.now(dt.timezone.utc).isoformat()
    run_id = uuid.uuid4().hex
    socket_root = pathlib.Path(tempfile.mkdtemp(prefix="ytt-startup-tmux-"))
    socket = socket_root / "server.sock"
    master_fd = -1
    slave_fd = -1
    client: subprocess.Popen[bytes] | None = None
    evidence: dict[str, object] = {}
    try:
        tmux(
            socket,
            "new-session",
            "-d",
            "-s",
            "bench",
            "-x",
            str(WIDTH),
            "-y",
            str(HEIGHT),
            "sh",
            "-c",
            "exec sleep 3600",
        )
        tmux(socket, "set-option", "-t", "bench", "status", "off")
        tmux(socket, "set-option", "-t", "bench", "set-clipboard", "off")
        tmux(socket, "set-window-option", "-t", "bench", "remain-on-exit", "on")
        master_fd, slave_fd = pty.openpty()
        fcntl.ioctl(slave_fd, termios.TIOCSWINSZ, struct.pack("HHHH", HEIGHT, WIDTH, 0, 0))
        os.set_blocking(master_fd, False)
        client_environment = os.environ.copy()
        client_environment["TERM"] = "xterm-256color"
        client_environment["COLORTERM"] = "truecolor"
        client = subprocess.Popen(
            ["tmux", "-S", str(socket), "attach-session", "-t", "bench"],
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            preexec_fn=make_controlling_terminal,
            close_fds=True,
            env=client_environment,
        )
        os.close(slave_fd)
        slave_fd = -1
        evidence = wait_for_attached_client(socket, client.pid)

        environment = isolated_environment(profile, path_value, trace)
        launch = [f"{key}={value}" for key, value in sorted(environment.items())]
        launch.append(str(binary))
        launch_command = (
            'exec env -i TMUX="$TMUX" TMUX_PANE="$TMUX_PANE" '
            + " ".join(shlex_quote(item) for item in launch)
        )
        launch_ns = time.monotonic_ns()
        tmux(socket, "respawn-pane", "-k", "-t", "bench:0.0", launch_command)
        first_draw_ns, first_screen, draw_polls = wait_for_screen(
            socket, master_fd, pane_is_drawn, STARTUP_TIMEOUT_SECONDS
        )
        if condition == "fresh":
            first_input_key = "Right"
            first_input_bytes = b"\x1b[C"
            response_predicate = lambda text: "› 한국어 ‹" in text
            response_description = "Beginner Mode language selection moved to Korean"
        else:
            first_input_key = "?"
            first_input_bytes = b"?"
            response_predicate = help_is_visible
            response_description = INPUT_RESPONSE_TOKEN
        key_sent_ns = time.monotonic_ns()
        os.write(master_fd, first_input_bytes)
        response_ns, response_screen, input_polls = wait_for_screen(
            socket, master_fd, response_predicate, INPUT_TIMEOUT_SECONDS
        )
        interactions = (
            measure_steady_state_interactions(socket, master_fd, interaction_count)
            if interaction_count
            else []
        )
        pane_pid = int(
            tmux(socket, "display-message", "-p", "-t", "bench:0.0", "#{pane_pid}")
            .stdout.strip()
        )
        os.write(master_fd, b"\x03")
        cleanup_method = "client_pty_ctrl_c"
        graceful_exit = wait_for_process_exit(socket, EXIT_TIMEOUT_SECONDS / 2)
        if not graceful_exit:
            os.kill(pane_pid, signal.SIGINT)
            cleanup_method = "exact_pane_pid_sigint_fallback"
            graceful_exit = wait_for_process_exit(socket, EXIT_TIMEOUT_SECONDS)
        if not graceful_exit:
            raise RunFailure("ytt did not exit after client Ctrl-C and exact-PID SIGINT cleanup")
        return {
            "schema": SCHEMA,
            "run_id": run_id,
            "started_at": started_at,
            "condition": condition,
            "sample_index": sample_index,
            "phase": phase,
            "trace": trace,
            "width": WIDTH,
            "height": HEIGHT,
            "tmux_client": evidence,
            "launch_to_first_draw_ms": (first_draw_ns - launch_ns) / 1_000_000.0,
            "launch_to_first_key_response_ms": (response_ns - launch_ns) / 1_000_000.0,
            "input_to_visible_response_ms": (response_ns - key_sent_ns) / 1_000_000.0,
            "first_input_key": first_input_key,
            "response_description": response_description,
            "draw_capture_polls": draw_polls,
            "input_capture_polls": input_polls,
            "first_screen_sha256": hashlib.sha256(first_screen.encode()).hexdigest(),
            "response_screen_sha256": hashlib.sha256(response_screen.encode()).hexdigest(),
            "graceful_exit": graceful_exit,
            "cleanup_method": cleanup_method,
            "trace_events": parse_startup_trace(profile) if trace else [],
            "interaction_samples": interactions,
        }
    finally:
        if client is not None and client.poll() is None:
            client.terminate()
            try:
                client.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                client.kill()
                client.wait(timeout=2.0)
        if master_fd >= 0:
            os.close(master_fd)
        if slave_fd >= 0:
            os.close(slave_fd)
        with contextlib.suppress(Exception):
            tmux(socket, "kill-server", check=False)
        shutil.rmtree(socket_root, ignore_errors=True)


def shlex_quote(value: str) -> str:
    import shlex

    return shlex.quote(value)


def clone_profile(source: pathlib.Path, destination: pathlib.Path) -> None:
    shutil.copytree(source, destination)
    (destination / "xdg" / "runtime").chmod(0o700)


def percentile_nearest_rank(values: list[float], percentile: float) -> float:
    ordered = sorted(values)
    rank = max(1, math.ceil(percentile * len(ordered)))
    return ordered[rank - 1]


def summarize(
    samples: list[dict[str, object]],
    failures: list[dict[str, object]],
    interactions: list[dict[str, object]],
) -> dict[str, object]:
    metrics = (
        "launch_to_first_draw_ms",
        "launch_to_first_key_response_ms",
        "input_to_visible_response_ms",
    )
    conditions: dict[str, object] = {}
    for condition in CONDITIONS:
        condition_samples = [sample for sample in samples if sample["condition"] == condition]
        values: dict[str, object] = {}
        for metric in metrics:
            observations = [float(sample[metric]) for sample in condition_samples]
            values[metric] = {
                "count": len(observations),
                "median": statistics.median(observations) if observations else None,
                "p95_nearest_rank": percentile_nearest_rank(observations, 0.95)
                if observations
                else None,
                "min": min(observations) if observations else None,
                "max": max(observations) if observations else None,
            }
        conditions[condition] = {
            "successful_samples": len(condition_samples),
            "failed_samples": sum(1 for failure in failures if failure["condition"] == condition),
            "metrics_ms": values,
        }
    interaction_values = [float(sample["input_to_visible_selection_ms"]) for sample in interactions]
    return {
        "schema": SCHEMA,
        "generated_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        "statistic": "median and p95 nearest-rank within each host and condition",
        "conditions": conditions,
        "total_successes": len(samples),
        "total_failures": len(failures),
        "steady_state_interaction": {
            "surface": "Settings.General",
            "key": "Down",
            "successful_samples": len(interaction_values),
            "metrics_ms": {
                "input_to_visible_selection_ms": {
                    "count": len(interaction_values),
                    "median": statistics.median(interaction_values) if interaction_values else None,
                    "p95_nearest_rank": percentile_nearest_rank(interaction_values, 0.95)
                    if interaction_values
                    else None,
                    "min": min(interaction_values) if interaction_values else None,
                    "max": max(interaction_values) if interaction_values else None,
                }
            },
        },
        "limitations": [
            "OS page caches were not dropped; launch order rotates across conditions.",
            "External timestamps include tmux respawn/send and capture-pane polling overhead.",
            f"Screen detection polls every {POLL_SECONDS * 1000:.1f} ms and requires the top navigation and bottom keybindings rows.",
            "Halfblocks and text-sizing-off overrides model a deterministic non-graphics tmux terminal.",
            "The populated fixture has 250 deterministic local WAV entries and no remote media.",
        ],
    }


def run_benchmark(args: argparse.Namespace) -> int:
    binary = pathlib.Path(args.binary).resolve()
    output = pathlib.Path(args.output).resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise SystemExit(f"startup_benchmark.py: binary is not executable: {binary}")
    output.mkdir(parents=True, exist_ok=True)
    samples_path = output / "startup-samples.ndjson"
    traces_path = output / "startup-traces.ndjson"
    interactions_path = output / "startup-interactions.ndjson"
    failures_path = output / "startup-failures.ndjson"
    for path in (samples_path, traces_path, interactions_path, failures_path):
        if path.exists() and not args.resume:
            raise SystemExit(f"startup_benchmark.py: refusing to overwrite {path}; use a new output or --resume")
    write_json(output / "startup-host.json", host_manifest(binary))

    completed: set[tuple[str, int]] = set()
    samples: list[dict[str, object]] = []
    failures: list[dict[str, object]] = []
    interactions: list[dict[str, object]] = []
    if args.resume and samples_path.exists():
        for line in samples_path.read_text(encoding="utf-8").splitlines():
            sample = json.loads(line)
            samples.append(sample)
            completed.add((sample["condition"], int(sample["sample_index"])))
    if args.resume and failures_path.exists():
        failures.extend(json.loads(line) for line in failures_path.read_text().splitlines() if line)
    if args.resume and interactions_path.exists():
        interactions.extend(
            json.loads(line) for line in interactions_path.read_text().splitlines() if line
        )

    path_value = args.path or os.environ.get("PATH", "")
    with tempfile.TemporaryDirectory(
        prefix="ytt-startup-work-", ignore_cleanup_errors=True
    ) as temporary:
        work = pathlib.Path(temporary)
        template = work / "populated-template"
        make_populated_template(template)
        seed_result = launch_once(
            binary,
            template,
            path_value,
            condition="populated_template",
            sample_index=0,
            phase="template_prime",
            trace=False,
        )
        write_json(output / "startup-template-prime.json", seed_result)
        clear_app_caches(template)

        orders = (
            CONDITIONS,
            ("populated_app_cold", "populated_warm", "fresh"),
            ("populated_warm", "fresh", "populated_app_cold"),
        )
        for sample_index in range(1, args.samples + 1):
            for condition in orders[(sample_index - 1) % len(orders)]:
                if (condition, sample_index) in completed:
                    continue
                profile = work / f"{condition}-{sample_index:02d}"
                if condition == "fresh":
                    make_profile_dirs(profile)
                else:
                    clone_profile(template, profile)
                    clear_app_caches(profile)
                if condition == "populated_warm":
                    try:
                        launch_once(
                            binary,
                            profile,
                            path_value,
                            condition=condition,
                            sample_index=sample_index,
                            phase="warm_primer",
                            trace=False,
                        )
                    except Exception as error:
                        failure = {
                            "schema": SCHEMA,
                            "condition": condition,
                            "sample_index": sample_index,
                            "phase": "warm_primer",
                            "error": repr(error),
                        }
                        failures.append(failure)
                        append_ndjson(failures_path, failure)
                        shutil.rmtree(profile, ignore_errors=True)
                        continue
                try:
                    sample = launch_once(
                        binary,
                        profile,
                        path_value,
                        condition=condition,
                        sample_index=sample_index,
                        phase="timed",
                        trace=False,
                    )
                except Exception as error:
                    failure = {
                        "schema": SCHEMA,
                        "condition": condition,
                        "sample_index": sample_index,
                        "phase": "timed",
                        "error": repr(error),
                    }
                    failures.append(failure)
                    append_ndjson(failures_path, failure)
                else:
                    samples.append(sample)
                    append_ndjson(samples_path, sample)
                    print(
                        f"{condition} {sample_index:02d}/{args.samples}: "
                        f"draw={sample['launch_to_first_draw_ms']:.3f} ms "
                        f"first-key={sample['launch_to_first_key_response_ms']:.3f} ms "
                        f"input={sample['input_to_visible_response_ms']:.3f} ms",
                        flush=True,
                    )
                finally:
                    shutil.rmtree(profile, ignore_errors=True)

        trace_conditions = () if args.resume and traces_path.exists() else CONDITIONS
        for condition in trace_conditions:
            profile = work / f"trace-{condition}"
            if condition == "fresh":
                make_profile_dirs(profile)
            else:
                clone_profile(template, profile)
                clear_app_caches(profile)
            if condition == "populated_warm":
                launch_once(
                    binary,
                    profile,
                    path_value,
                    condition=condition,
                    sample_index=0,
                    phase="trace_warm_primer",
                    trace=False,
                )
            try:
                traced = launch_once(
                    binary,
                    profile,
                    path_value,
                    condition=condition,
                    sample_index=0,
                    phase="diagnostic_trace",
                    trace=True,
                )
            except Exception as error:
                failure = {
                    "schema": SCHEMA,
                    "condition": condition,
                    "sample_index": 0,
                    "phase": "diagnostic_trace",
                    "error": repr(error),
                }
                failures.append(failure)
                append_ndjson(failures_path, failure)
            else:
                append_ndjson(traces_path, traced)
            finally:
                shutil.rmtree(profile, ignore_errors=True)

        if len(interactions) < args.interaction_samples:
            profile = work / "steady-state-interaction"
            clone_profile(template, profile)
            clear_app_caches(profile)
            try:
                launch_once(
                    binary,
                    profile,
                    path_value,
                    condition="steady_state_interaction",
                    sample_index=0,
                    phase="interaction_warm_primer",
                    trace=False,
                )
                interaction_run = launch_once(
                    binary,
                    profile,
                    path_value,
                    condition="steady_state_interaction",
                    sample_index=0,
                    phase="interaction_measurement",
                    trace=False,
                    interaction_count=args.interaction_samples,
                )
            except Exception as error:
                failure = {
                    "schema": SCHEMA,
                    "condition": "steady_state_interaction",
                    "sample_index": 0,
                    "phase": "interaction_measurement",
                    "error": repr(error),
                }
                failures.append(failure)
                append_ndjson(failures_path, failure)
            else:
                for interaction in interaction_run["interaction_samples"]:
                    interaction["run_id"] = interaction_run["run_id"]
                    interaction["started_at"] = interaction_run["started_at"]
                    interactions.append(interaction)
                    append_ndjson(interactions_path, interaction)
            finally:
                shutil.rmtree(profile, ignore_errors=True)

    summary = summarize(samples, failures, interactions)
    write_json(output / "startup-summary.json", summary)
    expected = args.samples * len(CONDITIONS)
    if len(samples) != expected or len(interactions) != args.interaction_samples or failures:
        print(
            f"startup_benchmark.py: {len(samples)}/{expected} timed samples succeeded; "
            f"{len(interactions)}/{args.interaction_samples} interaction samples; "
            f"{len(failures)} failures",
            file=sys.stderr,
        )
        return 1
    return 0


def summarize_existing(args: argparse.Namespace) -> int:
    output = pathlib.Path(args.output).resolve()
    samples_path = output / "startup-samples.ndjson"
    failures_path = output / "startup-failures.ndjson"
    interactions_path = output / "startup-interactions.ndjson"
    samples = [json.loads(line) for line in samples_path.read_text().splitlines() if line]
    failures = (
        [json.loads(line) for line in failures_path.read_text().splitlines() if line]
        if failures_path.exists()
        else []
    )
    interactions = (
        [json.loads(line) for line in interactions_path.read_text().splitlines() if line]
        if interactions_path.exists()
        else []
    )
    write_json(output / "startup-summary.json", summarize(samples, failures, interactions))
    return 0


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    run_parser = subparsers.add_parser("run")
    run_parser.add_argument("--binary", required=True)
    run_parser.add_argument("--output", required=True)
    run_parser.add_argument("--samples", type=int, default=DEFAULT_SAMPLES)
    run_parser.add_argument("--interaction-samples", type=int, default=DEFAULT_SAMPLES)
    run_parser.add_argument("--path", help="PATH passed into each isolated app launch")
    run_parser.add_argument("--resume", action="store_true")
    summary_parser = subparsers.add_parser("summarize")
    summary_parser.add_argument("--output", required=True)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    if args.command == "run":
        if args.samples < 1:
            raise SystemExit("startup_benchmark.py: --samples must be positive")
        if args.interaction_samples < 1:
            raise SystemExit("startup_benchmark.py: --interaction-samples must be positive")
        return run_benchmark(args)
    return summarize_existing(args)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except KeyboardInterrupt:
        raise SystemExit(130)
