#!/usr/bin/env python3
"""Deterministic playback controller for the three-host 3f7423ed baseline.

The controller keeps product playback admission intact. It uses a generated local WAV,
an isolated profile, a ytt process in a tmux pane, and a second PTY that stays attached
as a real tmux client. Commands print one JSON object to stdout.
"""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
import pathlib
import platform
import pty
import shlex
import shutil
import signal
import socket
import statistics
import struct
import subprocess
import sys
import time
import wave
from typing import Any, Callable


FIXTURE_SECONDS = 20 * 60
FIXTURE_RATE = 8_000
FIXTURE_CHANNELS = 1
FIXTURE_SAMPLE_WIDTH = 2
TMUX_WIDTH = 100
TMUX_HEIGHT = 30


class ControllerError(RuntimeError):
    pass


def now_ns() -> int:
    return time.monotonic_ns()


def emit(value: dict[str, Any]) -> None:
    print(json.dumps(value, sort_keys=True, separators=(",", ":")))


def load_json(path: pathlib.Path) -> dict[str, Any]:
    try:
        value = json.loads(path.read_text())
    except (OSError, json.JSONDecodeError) as error:
        raise ControllerError(f"could not read {path}: {error}") from error
    if not isinstance(value, dict):
        raise ControllerError(f"expected a JSON object in {path}")
    return value


def write_json(path: pathlib.Path, value: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    temporary.replace(path)


def sha256_file(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def create_fixture(path: pathlib.Path, seconds: int) -> None:
    """Write a repeatable low-rate PCM tone without external encoders."""
    path.parent.mkdir(parents=True, exist_ok=True)
    expected_frames = seconds * FIXTURE_RATE
    if path.exists():
        try:
            with wave.open(str(path), "rb") as existing:
                matches = (
                    existing.getnchannels() == FIXTURE_CHANNELS
                    and existing.getsampwidth() == FIXTURE_SAMPLE_WIDTH
                    and existing.getframerate() == FIXTURE_RATE
                    and existing.getnframes() == expected_frames
                )
            if matches:
                return
        except (OSError, wave.Error):
            pass

    temporary = path.with_suffix(".tmp.wav")
    one_second = bytearray()
    # An approximately 220 Hz integer square wave is stable across Python and CPU versions.
    half_period = FIXTURE_RATE // (2 * 220)
    for frame in range(FIXTURE_RATE):
        sample = 3_000 if (frame // half_period) % 2 == 0 else -3_000
        one_second.extend(struct.pack("<h", sample))
    with wave.open(str(temporary), "wb") as target:
        target.setnchannels(FIXTURE_CHANNELS)
        target.setsampwidth(FIXTURE_SAMPLE_WIDTH)
        target.setframerate(FIXTURE_RATE)
        for _ in range(seconds):
            target.writeframesraw(one_second)
    temporary.replace(path)


def require_program(name: str) -> str:
    result = shutil.which(name)
    if result is None:
        raise ControllerError(f"required program is not on PATH: {name}")
    return str(pathlib.Path(result).resolve())


def profile_paths(run_dir: pathlib.Path) -> dict[str, pathlib.Path]:
    profile = run_dir / "profile"
    return {
        "home": profile / "home",
        "config": profile / "config",
        "data": profile / "data",
        "cache": profile / "cache",
        "runtime": profile / "runtime",
        "tools": profile / "tools",
        "downloads": profile / "downloads",
        "logs": run_dir / "logs",
    }


def isolated_overrides(
    paths: dict[str, pathlib.Path], manifest: dict[str, Any]
) -> dict[str, str]:
    overrides = {
            "HOME": str(paths["home"]),
            "XDG_CONFIG_HOME": str(paths["config"]),
            "XDG_DATA_HOME": str(paths["data"]),
            "XDG_CACHE_HOME": str(paths["cache"]),
            "XDG_RUNTIME_DIR": str(paths["runtime"]),
            "YTM_CONFIG_DIR": str(paths["config"]),
            "YTM_DATA_DIR": str(paths["data"]),
            "YTM_CACHE_DIR": str(paths["cache"]),
            "YTM_TOOLS_DIR": str(paths["tools"]),
            "YTM_DOWNLOAD_DIR": str(paths["downloads"]),
            "YTM_MPV": manifest["tools"]["mpv"],
            "YTM_MPV_EXTRA": "--ao=null --volume=0",
            "YTM_NO_MEDIA_SESSION": "1",
            "NO_COLOR": "1",
            "TERM": "xterm-256color",
    }
    if manifest["tools"].get("yt_dlp"):
        overrides["YTM_YTDLP"] = manifest["tools"]["yt_dlp"]
    return overrides


def isolated_env(paths: dict[str, pathlib.Path], manifest: dict[str, Any]) -> dict[str, str]:
    env = os.environ.copy()
    env.update(isolated_overrides(paths, manifest))
    return env


def synthetic_song(fixture: pathlib.Path, seconds: int) -> dict[str, Any]:
    fixture_text = str(fixture.resolve())
    return {
        "video_id": f"local:{fixture_text}",
        "title": "3f7423ed deterministic fixture",
        "artist": "YuTuTui performance harness",
        "artists": [],
        "duration": f"{seconds // 60}:{seconds % 60:02d}",
        "album": None,
        "album_artist": None,
        "album_artists": [],
        "album_release_date": None,
        "album_release_date_precision": None,
        "album_total_tracks": None,
        "album_type": None,
        "album_art_url": None,
        "disc_number": None,
        "track_number": None,
        "explicit": None,
        "isrc": None,
        "origin_key": None,
        "origin_url": None,
        "import_session_id": None,
        "import_source_order": None,
        "duration_secs": seconds,
        "source": "youtube",
        "playable": None,
        "local_path": fixture_text,
        "yt_video_id": None,
        "radio_country_code": None,
    }


def seed_profile(
    paths: dict[str, pathlib.Path],
    fixture: pathlib.Path | None,
    seconds: int,
    visual_mode: str,
) -> None:
    config = {
        "autoplay_on_start": False,
        "media_controls": False,
        "update_check_enabled": False,
        "download_dir": str(paths["downloads"]),
    }
    if visual_mode == "art-animation-off":
        config["album_art"] = False
        config["animations"] = {"master": False}
    write_json(paths["config"] / "config.json", config)
    session_path = paths["cache"] / "session.json"
    if fixture is None:
        session_path.unlink(missing_ok=True)
        return
    snapshot = {
        "songs": [synthetic_song(fixture, seconds)],
        "order": [0],
        "cursor": 0,
        "shuffle": False,
        "repeat": "off",
    }
    session = {
        "schema_version": 2,
        "app_version": "1.8.1",
        "last_mode": "normal",
        "normal_queue": snapshot,
        "radio_queue": None,
        "local_queue": None,
    }
    write_json(session_path, session)


def manifest_path(run_dir: pathlib.Path) -> pathlib.Path:
    return run_dir / "playback-manifest.json"


def write_launch_script(manifest: dict[str, Any]) -> pathlib.Path:
    paths = {name: pathlib.Path(value) for name, value in manifest["profile"].items()}
    overrides = isolated_overrides(paths, manifest)
    command = [
        "env",
        *[f"{key}={value}" for key, value in sorted(overrides.items())],
        manifest["binary"],
    ]
    script = pathlib.Path(manifest["run_dir"]) / "launch-ytt.sh"
    script.write_text("#!/bin/sh\nexec " + shlex.join(command) + "\n")
    script.chmod(0o700)
    return script


def prepare(args: argparse.Namespace) -> dict[str, Any]:
    run_dir = args.run_dir.resolve()
    paths = profile_paths(run_dir)
    for path in paths.values():
        path.mkdir(parents=True, exist_ok=True)
    paths["runtime"].chmod(0o700)
    fixture = run_dir / "fixture" / "deterministic-20m-mono-8khz-s16le.wav"
    seeded_fixture = fixture if args.fixture_mode == "seeded" else None
    if seeded_fixture is not None:
        create_fixture(seeded_fixture, args.fixture_seconds)
    seed_profile(paths, seeded_fixture, args.fixture_seconds, args.visual_mode)

    binary = args.binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise ControllerError(f"ytt binary is not executable: {binary}")
    mpv = require_program("mpv")
    yt_dlp = shutil.which("yt-dlp")
    socket_name = f"ytt-perf-{args.host}-{hashlib.sha256(str(run_dir).encode()).hexdigest()[:10]}"
    session_name = f"playback-{args.host}"
    if seeded_fixture is not None:
        fixture_hash = sha256_file(seeded_fixture)
        song = synthetic_song(seeded_fixture, args.fixture_seconds)
        if any(
            song[field] for field in ("playable", "origin_url", "album_art_url", "yt_video_id")
        ):
            raise ControllerError("synthetic track unexpectedly contains a remote target")
        fixture_manifest: dict[str, Any] = {
            "mode": "seeded",
            "path": str(seeded_fixture),
            "sha256": fixture_hash,
            "size_bytes": seeded_fixture.stat().st_size,
            "duration_seconds": args.fixture_seconds,
            "codec": "pcm_s16le",
            "sample_rate_hz": FIXTURE_RATE,
            "channels": FIXTURE_CHANNELS,
            "transport": "local_file",
            "network_cache_claim": False,
            "remote_urls_present": False,
        }
    else:
        fixture_manifest = {
            "mode": "none",
            "path": None,
            "remote_urls_present": False,
            "network_cache_claim": False,
        }
    manifest: dict[str, Any] = {
        "schema": 1,
        "host": args.host,
        "run_dir": str(run_dir),
        "binary": str(binary),
        "profile": {name: str(path) for name, path in paths.items()},
        "fixture": fixture_manifest,
        "audio": {"output": "null", "mpv_extra": "--ao=null --volume=0"},
        "visual_mode": args.visual_mode,
        "tools": {
            "tmux": require_program("tmux"),
            "mpv": mpv,
            "yt_dlp": str(pathlib.Path(yt_dlp).resolve()) if yt_dlp else None,
            "python": str(pathlib.Path(sys.executable).resolve()),
        },
        "tmux": {
            "socket_name": socket_name,
            "session": session_name,
            "pane": f"{session_name}:0.0",
            "size": [TMUX_WIDTH, TMUX_HEIGHT],
        },
        "state": "prepared",
        "prepared_unix_ns": time.time_ns(),
    }
    manifest["launch_script"] = str(write_launch_script(manifest))
    write_json(manifest_path(run_dir), manifest)
    return manifest


def tmux_command(manifest: dict[str, Any], *arguments: str) -> list[str]:
    return [
        manifest["tools"]["tmux"],
        "-L",
        manifest["tmux"]["socket_name"],
        *arguments,
    ]


def run_tmux(
    manifest: dict[str, Any], *arguments: str, check: bool = True
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        tmux_command(manifest, *arguments),
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=check,
    )


def hold_client(args: argparse.Namespace) -> int:
    command = [args.tmux, "-L", args.socket_name, "attach-session", "-t", args.session]
    master, slave = pty.openpty()
    env = os.environ.copy()
    env["TERM"] = "xterm-256color"
    child = subprocess.Popen(
        command, stdin=slave, stdout=slave, stderr=slave, env=env, close_fds=True
    )
    os.close(slave)
    try:
        while True:
            try:
                data = os.read(master, 65536)
            except OSError:
                break
            if not data:
                break
            os.write(sys.stdout.fileno(), data)
    finally:
        os.close(master)
    return child.wait()


def wait_until(
    predicate: Callable[[], Any], timeout: float, description: str, interval: float = 0.02
) -> Any:
    deadline = time.monotonic() + timeout
    last_error: Exception | None = None
    while time.monotonic() < deadline:
        try:
            value = predicate()
            if value:
                return value
        except (ControllerError, OSError, subprocess.SubprocessError) as error:
            last_error = error
        time.sleep(interval)
    detail = f": {last_error}" if last_error else ""
    raise ControllerError(f"timed out waiting for {description}{detail}")


def remote(manifest: dict[str, Any], *arguments: str) -> dict[str, Any]:
    paths = {name: pathlib.Path(path) for name, path in manifest["profile"].items()}
    completed = subprocess.run(
        [manifest["binary"], "-r", *arguments, "--json"],
        env=isolated_env(paths, manifest),
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if completed.returncode != 0:
        raise ControllerError(
            f"ytt -r {' '.join(arguments)} failed ({completed.returncode}): "
            f"{completed.stderr.strip()}"
        )
    try:
        value = json.loads(completed.stdout)
    except json.JSONDecodeError as error:
        raise ControllerError(f"remote output was not JSON: {completed.stdout!r}") from error
    if not isinstance(value, dict) or value.get("ok") is not True:
        raise ControllerError(f"remote command was rejected: {value!r}")
    return value


def status_snapshot(manifest: dict[str, Any]) -> dict[str, Any]:
    response = remote(manifest, "status")
    status = response.get("status")
    if not isinstance(status, dict):
        raise ControllerError(f"status response omitted its snapshot: {response!r}")
    return status


def tmux_clients(manifest: dict[str, Any]) -> list[dict[str, Any]]:
    completed = run_tmux(
        manifest,
        "list-clients",
        "-F",
        "#{client_pid}\t#{client_tty}\t#{session_name}",
        check=False,
    )
    if completed.returncode != 0:
        return []
    clients = []
    for line in completed.stdout.splitlines():
        fields = line.split("\t")
        if len(fields) == 3:
            clients.append({"pid": int(fields[0]), "tty": fields[1], "session": fields[2]})
    return clients


def root_pid(manifest: dict[str, Any]) -> int | None:
    completed = run_tmux(
        manifest,
        "display-message",
        "-p",
        "-t",
        manifest["tmux"]["pane"],
        "#{pane_pid}",
        check=False,
    )
    if completed.returncode != 0:
        return None
    try:
        return int(completed.stdout.strip())
    except ValueError:
        return None


def process_rows() -> list[dict[str, Any]]:
    completed = subprocess.run(
        ["ps", "-axo", "pid=,ppid=,comm=,args="],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=True,
    )
    rows = []
    for line in completed.stdout.splitlines():
        fields = line.strip().split(None, 3)
        if len(fields) < 3:
            continue
        rows.append(
            {
                "pid": int(fields[0]),
                "ppid": int(fields[1]),
                "comm": fields[2],
                "args": fields[3] if len(fields) == 4 else fields[2],
            }
        )
    return rows


def process_tree(pid: int | None) -> list[dict[str, Any]]:
    if pid is None:
        return []
    rows = process_rows()
    wanted = {pid}
    changed = True
    while changed:
        changed = False
        for row in rows:
            if row["ppid"] in wanted and row["pid"] not in wanted:
                wanted.add(row["pid"])
                changed = True
    tree = []
    for row in rows:
        if row["pid"] not in wanted:
            continue
        command = pathlib.Path(row["comm"]).name
        arguments = row["args"]
        argument_executable = (
            pathlib.Path(arguments.split(maxsplit=1)[0].strip("()")).name.lower()
            if arguments
            else ""
        )
        if row["pid"] == pid:
            role = "ytt"
        elif argument_executable in {"mpv", "mpv.exe"}:
            role = "mpv"
        elif "__mpv-guardian" in arguments:
            role = "guardian"
        elif row["ppid"] == pid and argument_executable in {"ytt", "ytt.exe"}:
            role = "guardian"
        else:
            role = "other"
        tree.append({**row, "role": role})
    return sorted(tree, key=lambda row: row["pid"])


def classify(status: dict[str, Any]) -> str:
    elapsed = status.get("elapsed_ms")
    if status.get("paused") is True and elapsed is None:
        return "idle"
    if status.get("paused") is True:
        return "paused"
    if elapsed is not None:
        return "playing"
    return "loading"


def runtime_evidence(manifest: dict[str, Any]) -> dict[str, Any]:
    pid = root_pid(manifest)
    clients = tmux_clients(manifest)
    status = status_snapshot(manifest)
    backend: dict[str, Any] = {}
    try:
        endpoint = mpv_socket_path(manifest)
        backend["idle_active"] = mpv_request(
            endpoint, ["get_property", "idle-active"], 9020
        ).get("data")
        backend["time_pos_seconds"] = mpv_request(
            endpoint, ["get_property", "time-pos"], 9021
        ).get("data")
    except (ControllerError, OSError):
        backend["idle_active"] = None
        backend["time_pos_seconds"] = None
    state = "idle" if backend["idle_active"] is True else classify(status)
    return {
        "host": manifest["host"],
        "root_pid": pid,
        "tmux": {
            "socket_name": manifest["tmux"]["socket_name"],
            "session": manifest["tmux"]["session"],
            "pane": manifest["tmux"]["pane"],
            "clients": clients,
            "attached": bool(clients),
        },
        "process_tree": process_tree(pid),
        "status": status,
        "backend": backend,
        "state": state,
        "fixture": manifest["fixture"],
        "profile": manifest["profile"],
        "visual_mode": manifest["visual_mode"],
        "sampled_unix_ns": time.time_ns(),
    }


def launch(args: argparse.Namespace) -> dict[str, Any]:
    path = manifest_path(args.run_dir.resolve())
    manifest = load_json(path)
    if root_pid(manifest) is not None:
        raise ControllerError("tmux playback session is already running")
    paths = {name: pathlib.Path(value) for name, value in manifest["profile"].items()}
    launch_script = pathlib.Path(manifest["launch_script"])
    if not launch_script.is_file() or not os.access(launch_script, os.X_OK):
        raise ControllerError(f"launch script is not executable: {launch_script}")
    # The app verifies terminal liveness during startup. Create the pane with a shell first,
    # attach a real PTY client, then replace that shell with ytt.
    run_tmux(
        manifest,
        "new-session",
        "-d",
        "-s",
        manifest["tmux"]["session"],
        "-x",
        str(TMUX_WIDTH),
        "-y",
        str(TMUX_HEIGHT),
    )
    holder_log = paths["logs"] / "tmux-client.log"
    holder_output = holder_log.open("ab", buffering=0)
    holder = subprocess.Popen(
        [
            sys.executable,
            str(pathlib.Path(__file__).resolve()),
            "_hold-client",
            "--tmux",
            manifest["tools"]["tmux"],
            "--socket-name",
            manifest["tmux"]["socket_name"],
            "--session",
            manifest["tmux"]["session"],
        ],
        stdin=subprocess.DEVNULL,
        stdout=holder_output,
        stderr=subprocess.STDOUT,
        start_new_session=True,
        close_fds=True,
    )
    holder_output.close()
    manifest["tmux"]["client_holder_pid"] = holder.pid
    manifest["state"] = "launched"
    manifest["launched_unix_ns"] = time.time_ns()
    write_json(path, manifest)
    try:
        wait_until(lambda: tmux_clients(manifest), 10.0, "an attached tmux client")
        run_tmux(
            manifest,
            "send-keys",
            "-t",
            manifest["tmux"]["pane"],
            f"exec {shlex.quote(str(launch_script))}",
            "C-m",
        )
        wait_until(lambda: status_snapshot(manifest), 20.0, "ytt remote status")
        endpoint = mpv_socket_path(manifest)
        wait_until(
            lambda: (
                reply
                if isinstance(
                    (reply := mpv_request(
                        endpoint, ["get_property", "idle-active"], 9008
                    )).get("data"),
                    bool,
                )
                else None
            ),
            20.0,
            "responsive mpv IPC",
            0.02,
        )
    except Exception:
        run_tmux(
            manifest, "kill-session", "-t", manifest["tmux"]["session"], check=False
        )
        try:
            os.kill(holder.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        raise
    evidence = runtime_evidence(manifest)
    if not evidence["tmux"]["attached"]:
        raise ControllerError("ytt has no attached tmux client")
    if evidence["root_pid"] is None:
        raise ControllerError("ytt pane has no root pid")
    return {"operation": "launch", **evidence}


def load_manifest(args: argparse.Namespace) -> dict[str, Any]:
    return load_json(manifest_path(args.run_dir.resolve()))


def wait_status(
    manifest: dict[str, Any], predicate: Callable[[dict[str, Any]], bool], description: str
) -> dict[str, Any]:
    return wait_until(
        lambda: (snapshot if predicate(snapshot := status_snapshot(manifest)) else None),
        20.0,
        description,
        0.01,
    )


def play(args: argparse.Namespace) -> dict[str, Any]:
    manifest = load_manifest(args)
    before = status_snapshot(manifest)
    endpoint = mpv_socket_path(manifest)
    idle_before = wait_until(
        lambda: mpv_request(endpoint, ["get_property", "idle-active"], 9009),
        20.0,
        "responsive mpv IPC before play",
        0.02,
    )
    start = now_ns()
    if idle_before.get("data") is True:
        response = remote(manifest, "queue-play", "1")
    elif before.get("paused") is True:
        response = remote(manifest, "play-pause")
    else:
        response = {"ok": True, "reason": "already_playing"}
    after = wait_status(
        manifest,
        lambda value: value.get("paused") is False
        and isinstance(value.get("elapsed_ms"), int)
        and value["elapsed_ms"] >= 100,
        "confirmed playback progress",
    )
    backend = wait_until(
        lambda: (
            reply
            if isinstance(
                (reply := mpv_request(endpoint, ["get_property", "time-pos"], 9010)).get(
                    "data"
                ),
                (int, float),
            )
            and reply["data"] >= 0.1
            else None
        ),
        20.0,
        "mpv playback progress",
        0.01,
    )
    end = now_ns()
    return {
        "operation": "play",
        "latency_ns": end - start,
        "confirmed_progress_ms": after["elapsed_ms"],
        "backend_time_pos_seconds": backend["data"],
        "backend_idle_before": idle_before.get("data"),
        "before": before,
        "after": after,
        "command_response": response,
        "proof": runtime_evidence(manifest),
    }


def pause(args: argparse.Namespace) -> dict[str, Any]:
    manifest = load_manifest(args)
    before = status_snapshot(manifest)
    start = now_ns()
    response = (
        remote(manifest, "play-pause")
        if before.get("paused") is not True
        else {"ok": True, "reason": "already_paused"}
    )
    after = wait_status(manifest, lambda value: value.get("paused") is True, "paused state")
    return {
        "operation": "pause",
        "latency_ns": now_ns() - start,
        "before": before,
        "after": after,
        "command_response": response,
        "proof": runtime_evidence(manifest),
    }


def seek(args: argparse.Namespace) -> dict[str, Any]:
    manifest = load_manifest(args)
    before = status_snapshot(manifest)
    if before.get("elapsed_ms") is None:
        raise ControllerError("seek requires a loaded fixture; run play first")
    target_ms = round(args.seconds * 1000)
    start = now_ns()
    response = remote(manifest, "seek-to", str(args.seconds))
    after = wait_status(
        manifest,
        lambda value: isinstance(value.get("elapsed_ms"), int)
        and abs(value["elapsed_ms"] - target_ms) <= args.tolerance_ms
        and value.get("position_epoch", 0) > before.get("position_epoch", -1),
        f"confirmed seek near {target_ms} ms",
    )
    endpoint = mpv_socket_path(manifest)
    backend = wait_until(
        lambda: (
            reply
            if isinstance(
                (reply := mpv_request(endpoint, ["get_property", "time-pos"], 9011)).get(
                    "data"
                ),
                (int, float),
            )
            and abs(reply["data"] * 1000 - target_ms) <= args.tolerance_ms
            else None
        ),
        20.0,
        f"mpv position near {target_ms} ms",
        0.01,
    )
    return {
        "operation": "seek",
        "temperature": args.temperature,
        "target_ms": target_ms,
        "tolerance_ms": args.tolerance_ms,
        "latency_ns": now_ns() - start,
        "backend_time_pos_seconds": backend["data"],
        "before": before,
        "after": after,
        "command_response": response,
        "proof": runtime_evidence(manifest),
    }


def sample(args: argparse.Namespace) -> dict[str, Any]:
    manifest = load_manifest(args)
    evidence = runtime_evidence(manifest)
    evidence["operation"] = "sample"
    if args.output is not None:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        with args.output.open("a") as target:
            target.write(json.dumps(evidence, sort_keys=True, separators=(",", ":")) + "\n")
    return evidence


def mpv_socket_path(manifest: dict[str, Any]) -> pathlib.Path:
    pid = root_pid(manifest)
    if pid is None:
        raise ControllerError("ytt is not running")
    runtime = pathlib.Path(manifest["profile"]["runtime"])
    return runtime / f"yututui-{os.geteuid()}" / f"yututui-mpv-{pid}.sock"


def mpv_request(endpoint: pathlib.Path, command: list[Any], request_id: int) -> dict[str, Any]:
    payload = json.dumps({"command": command, "request_id": request_id}).encode() + b"\n"
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(5.0)
        client.connect(str(endpoint))
        client.sendall(payload)
        buffered = b""
        while True:
            chunk = client.recv(65536)
            if not chunk:
                break
            buffered += chunk
            while b"\n" in buffered:
                line, buffered = buffered.split(b"\n", 1)
                try:
                    value = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if isinstance(value, dict) and value.get("request_id") == request_id:
                    return value
    raise ControllerError(f"mpv request {request_id} received no reply")


def unload(args: argparse.Namespace) -> dict[str, Any]:
    """Stop the fixture at mpv IPC so retention can reopen the synthetic queue row."""
    manifest = load_manifest(args)
    before = status_snapshot(manifest)
    endpoint = mpv_socket_path(manifest)
    start = now_ns()
    stop_reply = mpv_request(endpoint, ["stop"], 9001)
    if stop_reply.get("error") != "success":
        raise ControllerError(f"mpv stop was not confirmed: {stop_reply!r}")
    idle_reply = wait_until(
        lambda: (
            reply
            if (reply := mpv_request(endpoint, ["get_property", "idle-active"], 9002)).get(
                "data"
            )
            is True
            else None
        ),
        5.0,
        "mpv idle-active after fixture unload",
        0.02,
    )
    after = wait_status(
        manifest,
        lambda value: value.get("paused") is True,
        "paused app state after fixture unload",
    )
    return {
        "operation": "unload",
        "control_path": "mpv_ipc_stop_fixture_only",
        "latency_ns": now_ns() - start,
        "before": before,
        "after": after,
        "fixture_loaded": False,
        "mpv_stop_response": stop_reply,
        "mpv_idle_response": idle_reply,
        "proof": runtime_evidence(manifest),
    }


def directory_usage(path: pathlib.Path) -> dict[str, int]:
    files = 0
    bytes_used = 0
    if not path.exists():
        return {"files": files, "bytes": bytes_used}
    for root, _directories, names in os.walk(path):
        for name in names:
            candidate = pathlib.Path(root) / name
            try:
                stat = candidate.stat()
            except OSError:
                continue
            if candidate.is_file():
                files += 1
                bytes_used += stat.st_size
    return {"files": files, "bytes": bytes_used}


def process_io_snapshot(tree_rows: list[dict[str, Any]]) -> dict[str, Any]:
    rows = []
    system = platform.system()
    if system == "Darwin":
        fields = [
            "ri_user_time",
            "ri_system_time",
            "ri_pkg_idle_wkups",
            "ri_interrupt_wkups",
            "ri_pageins",
            "ri_wired_size",
            "ri_resident_size",
            "ri_phys_footprint",
            "ri_proc_start_abstime",
            "ri_proc_exit_abstime",
            "ri_child_user_time",
            "ri_child_system_time",
            "ri_child_pkg_idle_wkups",
            "ri_child_interrupt_wkups",
            "ri_child_pageins",
            "ri_child_elapsed_abstime",
            "ri_diskio_bytesread",
            "ri_diskio_byteswritten",
        ]

        class RusageInfoV2(ctypes.Structure):
            _fields_ = [("ri_uuid", ctypes.c_uint8 * 16)] + [
                (name, ctypes.c_uint64) for name in fields
            ]

        proc = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)
        proc.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
        proc.proc_pid_rusage.restype = ctypes.c_int
        for process in tree_rows:
            usage = RusageInfoV2()
            error = None
            if proc.proc_pid_rusage(process["pid"], 2, ctypes.byref(usage)) == 0:
                read_bytes = int(usage.ri_diskio_bytesread)
                write_bytes = int(usage.ri_diskio_byteswritten)
            else:
                read_bytes = None
                write_bytes = None
                error = f"proc_pid_rusage errno {ctypes.get_errno()}"
            rows.append(
                {
                    "pid": process["pid"],
                    "role": process["role"],
                    "read_bytes": read_bytes,
                    "write_bytes": write_bytes,
                    "error": error,
                }
            )
    elif system == "Linux":
        for process in tree_rows:
            values: dict[str, int] = {}
            error = None
            try:
                for line in pathlib.Path(f"/proc/{process['pid']}/io").read_text().splitlines():
                    name, separator, raw = line.partition(":")
                    if separator:
                        values[name] = int(raw.strip())
            except (OSError, ValueError) as caught:
                error = str(caught)
            rows.append(
                {
                    "pid": process["pid"],
                    "role": process["role"],
                    "read_bytes": values.get("read_bytes"),
                    "write_bytes": values.get("write_bytes"),
                    "read_chars": values.get("rchar"),
                    "write_chars": values.get("wchar"),
                    "error": error,
                }
            )
    else:
        raise ControllerError(f"process IO is unsupported on {system}")

    totals = {
        role: {"read_bytes": 0, "write_bytes": 0, "read_chars": 0, "write_chars": 0}
        for role in ("ytt", "guardian", "mpv", "other", "tree")
    }
    for row in rows:
        role = row["role"]
        for field in ("read_bytes", "write_bytes", "read_chars", "write_chars"):
            value = row.get(field)
            if isinstance(value, int):
                totals[role][field] += value
                totals["tree"][field] += value
    return {
        "metric": (
            "proc_pid_rusage v2 cumulative disk IO"
            if system == "Darwin"
            else "/proc/<pid>/io cumulative process IO"
        ),
        "processes": rows,
        "totals": totals,
    }


def append_jsonl(path: pathlib.Path, value: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a") as target:
        target.write(json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n")


def retention(args: argparse.Namespace) -> dict[str, Any]:
    manifest = load_manifest(args)
    started = time.monotonic()
    deadline = started + args.duration_seconds
    cycle = 0
    while time.monotonic() < deadline:
        cycle_started = time.monotonic()
        play_result = play(argparse.Namespace(run_dir=args.run_dir))
        seek_seconds = args.seek_seconds + (cycle % 4) * args.seek_step_seconds
        seek_result = seek(
            argparse.Namespace(
                run_dir=args.run_dir,
                seconds=seek_seconds,
                temperature="warm" if cycle else "cold",
                tolerance_ms=args.tolerance_ms,
            )
        )
        pause_result = pause(argparse.Namespace(run_dir=args.run_dir))
        unload_result = unload(argparse.Namespace(run_dir=args.run_dir))
        time.sleep(args.settle_seconds)
        evidence = runtime_evidence(manifest)
        paths = {name: pathlib.Path(value) for name, value in manifest["profile"].items()}
        native_memory_output = None
        native_memory_totals = None
        if args.resource_script is not None:
            if args.memory_output_dir is None:
                raise ControllerError(
                    "--memory-output-dir is required with --resource-script"
                )
            root = evidence.get("root_pid")
            if not isinstance(root, int):
                raise ControllerError("settled retention checkpoint has no ytt root pid")
            native_memory_output = args.memory_output_dir / f"cycle-{cycle:03d}.json"
            completed = subprocess.run(
                [
                    sys.executable,
                    str(args.resource_script),
                    "memory",
                    "--root-pid",
                    str(root),
                    "--count",
                    "1",
                    "--output",
                    str(native_memory_output),
                ],
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )
            if completed.returncode != 0:
                raise ControllerError(
                    f"retention memory checkpoint {cycle} failed: {completed.stderr.strip()}"
                )
            memory_document = load_json(native_memory_output)
            memory_samples = memory_document.get("samples")
            if isinstance(memory_samples, list) and memory_samples:
                native_memory_totals = memory_samples[-1].get("totals")
        record = {
            "operation": "retention_cycle",
            "host": manifest["host"],
            "cycle": cycle,
            "elapsed_seconds": time.monotonic() - started,
            "requested_duration_seconds": args.duration_seconds,
            "settle_seconds": args.settle_seconds,
            "play": play_result,
            "seek": seek_result,
            "pause": pause_result,
            "unload": unload_result,
            "settled": evidence,
            "profile_file_usage": {
                "cache": directory_usage(paths["cache"]),
                "data": directory_usage(paths["data"]),
            },
            "process_io": process_io_snapshot(evidence["process_tree"]),
            "cache_io_scope": (
                "profile file sizes only; native IO and dirty memory are sampled separately"
            ),
            "native_memory_output": (
                str(native_memory_output) if native_memory_output is not None else None
            ),
            "native_memory_totals": native_memory_totals,
            "recorded_unix_ns": time.time_ns(),
        }
        append_jsonl(args.output, record)
        cycle += 1
        delay = min(
            max(0.0, args.cycle_seconds - (time.monotonic() - cycle_started)),
            max(0.0, deadline - time.monotonic()),
        )
        if delay:
            time.sleep(delay)
    return {
        "operation": "retention",
        "host": manifest["host"],
        "duration_seconds": time.monotonic() - started,
        "cycles": cycle,
        "output": str(args.output),
        "final": runtime_evidence(manifest),
    }


def playback_batch(args: argparse.Namespace) -> dict[str, Any]:
    manifest = load_manifest(args)
    started = time.monotonic()
    for iteration in range(args.iterations):
        cycle_started = time.monotonic()
        play_result = play(argparse.Namespace(run_dir=args.run_dir))
        cold_seconds = args.cold_seek_seconds + (iteration % 4) * args.seek_step_seconds
        cold_result = seek(
            argparse.Namespace(
                run_dir=args.run_dir,
                seconds=cold_seconds,
                temperature="cold",
                tolerance_ms=args.tolerance_ms,
            )
        )
        detour_seconds = args.detour_seek_seconds + (iteration % 4) * args.seek_step_seconds
        detour_result = seek(
            argparse.Namespace(
                run_dir=args.run_dir,
                seconds=detour_seconds,
                temperature="detour",
                tolerance_ms=args.tolerance_ms,
            )
        )
        warm_result = seek(
            argparse.Namespace(
                run_dir=args.run_dir,
                seconds=cold_seconds,
                temperature="warm",
                tolerance_ms=args.tolerance_ms,
            )
        )
        pause_result = pause(argparse.Namespace(run_dir=args.run_dir))
        unload_result = unload(argparse.Namespace(run_dir=args.run_dir))
        record = {
            "operation": "playback_cycle",
            "host": manifest["host"],
            "iteration": iteration,
            "elapsed_seconds": time.monotonic() - started,
            "cycle_seconds": time.monotonic() - cycle_started,
            "play": play_result,
            "cold_seek": cold_result,
            "detour_seek": detour_result,
            "warm_seek": warm_result,
            "pause": pause_result,
            "unload": unload_result,
            "temperature_definition": (
                "cold is the first seek after reopening the local fixture; after a confirmed "
                "detour, warm reseeks the exact cold target in the same mpv load; OS file "
                "pages are not dropped"
            ),
            "recorded_unix_ns": time.time_ns(),
        }
        append_jsonl(args.output, record)
        if args.settle_seconds:
            time.sleep(args.settle_seconds)
    return {
        "operation": "playback_batch",
        "host": manifest["host"],
        "iterations": args.iterations,
        "duration_seconds": time.monotonic() - started,
        "output": str(args.output),
        "final": runtime_evidence(manifest),
    }


def alive_pids(pids: set[int]) -> list[int]:
    current = {row["pid"] for row in process_rows()}
    return sorted(pids & current)


def close(args: argparse.Namespace) -> dict[str, Any]:
    manifest = load_manifest(args)
    pid = root_pid(manifest)
    tree_before = process_tree(pid)
    tracked = {row["pid"] for row in tree_before}
    response: dict[str, Any] | None
    try:
        response = remote(manifest, "quit")
    except ControllerError:
        response = None
        run_tmux(manifest, "send-keys", "-t", manifest["tmux"]["pane"], "C-c", check=False)
    try:
        wait_until(lambda: root_pid(manifest) is None, 5.0, "tmux pane shutdown")
    except ControllerError:
        run_tmux(
            manifest, "kill-session", "-t", manifest["tmux"]["session"], check=False
        )
        wait_until(lambda: root_pid(manifest) is None, 5.0, "forced tmux pane shutdown")
    wait_until(lambda: not alive_pids(tracked), 20.0, "ytt, guardian, and mpv cleanup")
    clients_after = tmux_clients(manifest)
    holder_pid = manifest["tmux"].get("client_holder_pid")
    if isinstance(holder_pid, int):
        try:
            os.kill(holder_pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    manifest["state"] = "closed"
    manifest["closed_unix_ns"] = time.time_ns()
    write_json(manifest_path(args.run_dir.resolve()), manifest)
    return {
        "operation": "close",
        "host": manifest["host"],
        "command_response": response,
        "tracked_processes": tree_before,
        "alive_tracked_pids": alive_pids(tracked),
        "tmux_clients_after": clients_after,
        "clean": not alive_pids(tracked) and not clients_after,
    }


def read_jsonl(path: pathlib.Path) -> list[dict[str, Any]]:
    rows = []
    try:
        lines = path.read_text().splitlines()
    except OSError as error:
        raise ControllerError(f"could not read {path}: {error}") from error
    for number, line in enumerate(lines, start=1):
        if not line.strip():
            continue
        try:
            value = json.loads(line)
        except json.JSONDecodeError as error:
            raise ControllerError(f"invalid JSON at {path}:{number}: {error}") from error
        if not isinstance(value, dict):
            raise ControllerError(f"expected an object at {path}:{number}")
        rows.append(value)
    return rows


def metric_summary(values: list[float | int]) -> dict[str, Any]:
    ordered = sorted(values)
    if not ordered:
        return {"count": 0, "median": None, "p95": None, "min": None, "max": None}
    p95_index = max(0, (95 * len(ordered) + 99) // 100 - 1)
    return {
        "count": len(ordered),
        "median": statistics.median(ordered),
        "p95": ordered[p95_index],
        "min": ordered[0],
        "max": ordered[-1],
    }


def summarize(args: argparse.Namespace) -> dict[str, Any]:
    playback_rows = read_jsonl(args.playback_input)
    retention_rows = read_jsonl(args.retention_input)
    play_latencies = [row["play"]["latency_ns"] for row in playback_rows]
    cold_latencies = [row["cold_seek"]["latency_ns"] for row in playback_rows]
    warm_latencies = [row["warm_seek"]["latency_ns"] for row in playback_rows]
    pause_latencies = [row["pause"]["latency_ns"] for row in playback_rows]

    memory_fields = (
        "rss_bytes",
        "dirty_bytes",
        "private_dirty_bytes",
        "shared_dirty_bytes",
    )
    retention_memory: dict[str, Any] = {}
    for field in memory_fields:
        values = []
        for row in retention_rows:
            totals = row.get("native_memory_totals")
            tree = totals.get("tree") if isinstance(totals, dict) else None
            value = tree.get(field) if isinstance(tree, dict) else None
            expected_roles = {
                process.get("role")
                for process in row.get("settled", {}).get("process_tree", [])
                if process.get("role") in {"ytt", "guardian", "mpv"}
            }
            complete = expected_roles == {"ytt", "guardian", "mpv"} and all(
                isinstance(totals.get(role, {}).get(field), (int, float))
                for role in expected_roles
            ) if isinstance(totals, dict) else False
            if complete and isinstance(value, (int, float)):
                values.append(value)
        retention_memory[field] = {
            **metric_summary(values),
            "first": values[0] if values else None,
            "last": values[-1] if values else None,
            "last_minus_first": values[-1] - values[0] if values else None,
            "first_five_median": statistics.median(values[:5]) if values else None,
            "last_five_median": statistics.median(values[-5:]) if values else None,
            "last_five_minus_first_five_median": (
                statistics.median(values[-5:]) - statistics.median(values[:5])
                if values
                else None
            ),
        }

    root_pids = {
        row.get("settled", {}).get("root_pid")
        for row in retention_rows
        if isinstance(row.get("settled"), dict)
    }
    fixture = None
    if playback_rows:
        fixture = playback_rows[0].get("play", {}).get("proof", {}).get("fixture")
    io_fields = ("read_bytes", "write_bytes", "read_chars", "write_chars")
    retention_io = {}
    for field in io_fields:
        values = [
            row.get("process_io", {}).get("totals", {}).get("tree", {}).get(field)
            for row in retention_rows
        ]
        values = [value for value in values if isinstance(value, int)]
        retention_io[field] = {
            "first": values[0] if values else None,
            "last": values[-1] if values else None,
            "last_minus_first": values[-1] - values[0] if values else None,
        }
    incomplete_memory_cycles = []
    for row in retention_rows:
        totals = row.get("native_memory_totals")
        roles = {
            process.get("role")
            for process in row.get("settled", {}).get("process_tree", [])
            if process.get("role") in {"ytt", "guardian", "mpv"}
        }
        complete = roles == {"ytt", "guardian", "mpv"} and isinstance(totals, dict) and all(
            isinstance(totals.get(role, {}).get("rss_bytes"), (int, float))
            and isinstance(totals.get(role, {}).get("dirty_bytes"), (int, float))
            for role in roles
        )
        if not complete:
            incomplete_memory_cycles.append(row.get("cycle"))
    summary = {
        "schema": "ytt-playback-baseline-v1",
        "host": playback_rows[0].get("host") if playback_rows else None,
        "fixture": fixture,
        "playback": {
            "cycles": len(playback_rows),
            "play_to_confirmed_backend_progress_ns": metric_summary(play_latencies),
            "cold_seek_to_confirmed_backend_position_ns": metric_summary(cold_latencies),
            "warm_seek_to_confirmed_backend_position_ns": metric_summary(warm_latencies),
            "pause_to_confirmed_state_ns": metric_summary(pause_latencies),
            "temperature_definition": (
                playback_rows[0].get("temperature_definition") if playback_rows else None
            ),
            "all_backend_confirmed": all(
                row.get("play", {}).get("backend_time_pos_seconds", 0) >= 0.1
                and row.get("cold_seek", {}).get("backend_time_pos_seconds") is not None
                and row.get("warm_seek", {}).get("backend_time_pos_seconds") is not None
                and row.get("unload", {}).get("mpv_idle_response", {}).get("data") is True
                for row in playback_rows
            ),
        },
        "retention": {
            "cycles": len(retention_rows),
            "requested_duration_seconds": (
                retention_rows[0].get("requested_duration_seconds")
                if retention_rows
                else None
            ),
            "elapsed_seconds": (
                retention_rows[-1].get("elapsed_seconds") if retention_rows else None
            ),
            "same_ytt_root_pid": len(root_pids) == 1 and None not in root_pids,
            "root_pids": sorted(pid for pid in root_pids if isinstance(pid, int)),
            "settled_backend_idle": all(
                row.get("settled", {}).get("backend", {}).get("idle_active") is True
                for row in retention_rows
            ),
            "tree_memory": retention_memory,
            "complete_memory_samples": len(retention_rows) - len(incomplete_memory_cycles),
            "incomplete_memory_cycles": incomplete_memory_cycles,
            "tree_process_io": retention_io,
            "cache_bytes": metric_summary(
                [row["profile_file_usage"]["cache"]["bytes"] for row in retention_rows]
            ),
            "data_bytes": metric_summary(
                [row["profile_file_usage"]["data"]["bytes"] for row in retention_rows]
            ),
        },
        "raw": {
            "playback": str(args.playback_input),
            "retention": str(args.retention_input),
        },
        "generated_unix_ns": time.time_ns(),
    }
    write_json(args.output, summary)
    return summary


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(description=__doc__)
    subparsers = result.add_subparsers(dest="command", required=True)

    prepare_parser = subparsers.add_parser("prepare")
    prepare_parser.add_argument("--run-dir", type=pathlib.Path, required=True)
    prepare_parser.add_argument("--host", choices=("mac", "mini", "gram"), required=True)
    prepare_parser.add_argument("--binary", type=pathlib.Path, required=True)
    prepare_parser.add_argument("--fixture-seconds", type=int, default=FIXTURE_SECONDS)
    prepare_parser.add_argument(
        "--fixture-mode", choices=("none", "seeded"), default="seeded"
    )
    prepare_parser.add_argument(
        "--visual-mode",
        choices=("default", "art-animation-off"),
        default="art-animation-off",
    )
    prepare_parser.set_defaults(handler=prepare)

    for name, handler in (
        ("launch", launch),
        ("status", sample),
        ("sample", sample),
        ("play", play),
        ("pause", pause),
        ("seek", seek),
        ("unload", unload),
        ("playback-batch", playback_batch),
        ("retention", retention),
        ("close", close),
    ):
        command_parser = subparsers.add_parser(name)
        command_parser.add_argument("--run-dir", type=pathlib.Path, required=True)
        command_parser.set_defaults(handler=handler)
        if name in ("status", "sample"):
            command_parser.add_argument("--output", type=pathlib.Path)
        if name == "seek":
            command_parser.add_argument("--seconds", type=float, required=True)
            command_parser.add_argument(
                "--temperature", choices=("cold", "warm"), required=True
            )
            command_parser.add_argument("--tolerance-ms", type=int, default=250)
        if name == "retention":
            command_parser.add_argument("--output", type=pathlib.Path, required=True)
            command_parser.add_argument("--duration-seconds", type=float, default=900.0)
            command_parser.add_argument("--cycle-seconds", type=float, default=30.0)
            command_parser.add_argument("--settle-seconds", type=float, default=5.0)
            command_parser.add_argument("--seek-seconds", type=float, default=180.0)
            command_parser.add_argument("--seek-step-seconds", type=float, default=60.0)
            command_parser.add_argument("--tolerance-ms", type=int, default=250)
            command_parser.add_argument("--resource-script", type=pathlib.Path)
            command_parser.add_argument("--memory-output-dir", type=pathlib.Path)
        if name == "playback-batch":
            command_parser.add_argument("--output", type=pathlib.Path, required=True)
            command_parser.add_argument("--iterations", type=int, default=30)
            command_parser.add_argument("--cold-seek-seconds", type=float, default=180.0)
            command_parser.add_argument("--detour-seek-seconds", type=float, default=420.0)
            command_parser.add_argument("--seek-step-seconds", type=float, default=30.0)
            command_parser.add_argument("--tolerance-ms", type=int, default=250)
            command_parser.add_argument("--settle-seconds", type=float, default=0.25)

    summary_parser = subparsers.add_parser("summarize")
    summary_parser.add_argument("--playback-input", type=pathlib.Path, required=True)
    summary_parser.add_argument("--retention-input", type=pathlib.Path, required=True)
    summary_parser.add_argument("--output", type=pathlib.Path, required=True)
    summary_parser.set_defaults(handler=summarize)

    holder = subparsers.add_parser("_hold-client", help=argparse.SUPPRESS)
    holder.add_argument("--tmux", required=True)
    holder.add_argument("--socket-name", required=True)
    holder.add_argument("--session", required=True)
    holder.set_defaults(handler=hold_client)
    return result


def main() -> int:
    args = parser().parse_args()
    try:
        result = args.handler(args)
        if isinstance(result, int):
            return result
        emit(result)
        return 0
    except ControllerError as error:
        emit({"ok": False, "error": str(error), "command": args.command})
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
