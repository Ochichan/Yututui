# YuTuTui 1.8.1 performance baseline

Measured December 4, 2026 at commit `3f7423ed2c012cfa410c42a412e7d10e384d4a30`. The experiment used an attached 100×30 tmux terminal, isolated profiles and local controllers on each host. The Mac ran macOS 27.3 on an Apple M5 Pro. The two NixOS 27.05 hosts ran the same x86-64 executable. Mini used a Ryzen 5 7530U and gram used a Core i5-1340P. Compiler and dependency versions, release settings, and binary and fixture hashes are in [builds.json](builds.json).

## CPU and memory

| Host | State | CPU (%) | RSS (MiB) | Dirty (MiB) |
| --- | --- | --- | --- | --- |
| mac | idle | 0.157 | 118.39 | 47.01 |
| mac | paused | 0.202 | 185.39 | 107.60 |
| mac | playing | 1.701 | 397.12 | 303.25 |
| mini | idle | 0.533 | 89.75 | 31.27 |
| mini | paused | 0.533 | 134.10 | 66.64 |
| mini | playing | 2.111 | 135.21 | 67.54 |
| gram | idle | 0.367 | 88.82 | 31.08 |
| gram | paused | 0.356 | 132.44 | 66.15 |
| gram | playing | 1.778 | 133.38 | 67.06 |

The figures cover ytt, its guardian and their descendants, including mpv. CPU is a time-weighted mean for each run, with 100% equal to one logical core. Each memory value averages two native snapshots taken after that CPU window, five seconds apart. The table shows the median across runs. Idle used an empty queue, 20 seconds of warmup and seven 60-second windows. Playing and paused each used 60 seconds of warmup and three 90-second windows. CPU sampling ran at 1 Hz. Media sessions and update checks were disabled.

The default visuals at this revision have album art and animations off. The experiment also ran the same matrix with those settings explicitly disabled. [resources.csv](resources.csv) includes both conditions, per-run CPU, both memory snapshots in bytes, and separate rows for the app, guardian, mpv and tree. In macOS, dirty is the TOTAL DIRTY column from `vmmap -summary`. In Linux, it is `Private_Dirty + Shared_Dirty` from `smaps_rollup`. Summing processes can count shared pages twice.

On the Mac the two playback snapshots often differed by over 90 MiB. A separate run sampled 30 times over 85 seconds after warmup. The app stayed at 5.3 MiB dirty while mpv ranged from 200.4 to 508.7 MiB. [Mac playback samples](mac-playback-dirty.csv)

Two Mac explicit-off paused attempts ended early, once after a terminal-input watchdog stall and once after mpv IPC disconnected. Two other pairs, idle run 1 and paused run 3, had partial memory snapshots after the guardian and mpv PIDs changed. The table and CSV use complete replacement windows. The host had concurrent build activity during part of the experiment.

## Startup and input

Each cell gives the median / p95 in milliseconds over 30 launches per profile. The clock started before tmux launched ytt. The observer required both the top navigation and bottom keybindings row, then sent one key through the attached PTY and waited for the visible response. These times include tmux and screen polling.

| Host | Profile | Launch to first screen (ms) | Launch to visible key response (ms) |
| --- | --- | --- | --- |
| mac | Fresh | 249.0 / 321.9 | 910.2 / 1116.2 |
| mac | Populated, empty app cache | 176.7 / 205.1 | 471.0 / 575.0 |
| mac | Populated, repeat launch | 42.4 / 71.7 | 77.0 / 111.7 |
| mini | Fresh | 94.3 / 98.3 | 855.6 / 870.0 |
| mini | Populated, empty app cache | 78.2 / 88.0 | 225.1 / 237.9 |
| mini | Populated, repeat launch | 16.3 / 21.5 | 42.9 / 50.6 |
| gram | Fresh | 265.7 / 277.9 | 2456.0 / 2713.5 |
| gram | Populated, empty app cache | 230.3 / 238.0 | 608.9 / 672.4 |
| gram | Populated, repeat launch | 59.3 / 67.6 | 95.2 / 103.9 |

Fresh profiles opened the language chooser. Right moved the selection to Korean. Populated profiles contained 250 synthetic local WAV entries and used `?` to open Help. Repeat launches used a cache primed immediately beforehand. OS file caches were left in place. A separate test sent Down 30 times in Settings after startup; median key-to-visible-selection latency was 5.93 ms on the Mac, 2.13 ms on mini and 7.28 ms on gram.

Startup runs used the Halfblocks rendering protocol. The table uses the first batch for every host. Gram's run-to-run variation prompted a second complete batch, which is labeled separately in the data. p95 uses the nearest rank. [Launch samples](startup.csv) · [Settings key samples](selection.csv) · [Diagnostic startup phases](startup-traces.csv)

## Local playback and memory after close

| Host | Play to 100 ms progress (ms) | First seek (ms) | Reseek (ms) |
| --- | --- | --- | --- |
| mac | 124.4 / 129.7 | 18.2 / 19.7 | 18.2 / 19.0 |
| mini | 122.8 / 133.0 | 8.9 / 10.5 | 60.5 / 61.8 |
| gram | 151.9 / 170.2 | 31.2 / 43.4 | 30.9 / 38.5 |

Each cell is the median / p95 across 30 cycles using null audio output. The 20-minute fixture is mono, 8 kHz, signed 16-bit PCM. Each second repeats an 8,000-sample block alternating +3000 and −3000 every 18 samples. The play measurement ends when both ytt and mpv report at least 100 ms of progress. Seek completion requires both positions to be within 250 ms of the target. Each cycle reopened the file, sought to a target, sought elsewhere, and returned to the first target. Timings include the local control command and status polling. [Playback samples](playback.csv)

After those 30 cycles, the same ytt process ran 30 more open, seek, pause and unload cycles over 15 minutes. The controller issued mpv's IPC stop command, verified idle playback and sampled the process tree after settling. The first and last columns below refer to settled checkpoints after the initial latency batch. [Retention samples and I/O counters](retention.csv)

| Host | First dirty (MiB) | Last dirty (MiB) | Min dirty (MiB) | Max dirty (MiB) |
| --- | --- | --- | --- | --- |
| mac | 539.95 | 101.67 | 86.05 | 539.95 |
| mini | 133.41 | 134.08 | 133.41 | 134.08 |
| gram | 161.82 | 162.69 | 161.82 | 162.69 |

## Rendering

| Host | Art 100×30 (ms) | Art + lyrics 100×30 (ms) | Art 160×50 (ms) | Art + lyrics 160×50 (ms) |
| --- | --- | --- | --- | --- |
| mac | 0.067 | 0.071 | 0.170 | 0.181 |
| mini | 0.140 | 0.143 | 0.349 | 0.346 |
| gram | 0.442 | 0.460 | 1.168 | 1.185 |

The existing Rust render benchmark drew each case 4,000 times per run using the in-process TestBackend, with seven runs per case. The table shows the median of the seven per-run p95 draw times. Frame, style and hit-map digests matched across hosts. The Mac table uses the full repeat after three cases exceeded 10% variation in mean draw time. The CSV retains the first batch and the batch that overlapped a diagnostic run. [Render benchmark](../../../examples/tui_render_perf.rs) · [Render times, allocations and digests](render.csv)

Run this case from a checkout of the measured revision.

```sh
cargo build --release --locked --example tui_render_perf
TUI_PERF_RUN_ID=local-check target/release/examples/tui_render_perf --case canvas_art_lyrics160x50
```
