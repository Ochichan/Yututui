# Resource baseline at 3f7423ed

The standard matrix contains 26 CPU runs and 26 paired memory passes per host. Idle used seven repeats per visual condition. Paused and playing used three. Idle warmed for 20 seconds and sampled CPU for 60 seconds. Paused and playing warmed for 60 seconds and sampled CPU for 90 seconds. CPU samples ran at 1 Hz. Each CPU run was followed by two memory-only snapshots five seconds apart.

CPU is one-core percent, so 100% is one fully occupied logical core. RSS and dirty memory use MiB. macOS dirty memory is `vmmap -summary` TOTAL DIRTY. Linux dirty memory is `Private_Dirty + Shared_Dirty` from `smaps_rollup`.

The default and explicit-off configs are effectively equivalent at this revision. Defaults already disable album art and animations. Explicit-off records `album_art=false` and `animations.master=false`. Differences between the two measured blocks therefore show run order and host variability, not an effects-on comparison.

## Hosts

| Host | Platform | CPU | Logical CPUs | RAM GiB | Governor or power | Binary SHA-256 |
| --- | --- | --- | ---: | ---: | --- | --- |
| mac | macOS-27.3-arm64-arm-64bit | Apple M5 Pro | 18 | 64.00 | Now drawing from 'AC Power' | `b4e8bb4194cd83d2f1c30c69bf147c2ccf978b36005fea5fd299408699aac2fb` |
| mini | Linux-7.3.7-x86_64-with-glibc2.42 | AMD Ryzen 5 7530U with Radeon Graphics | 12 | 13.57 | powersave | `6e07f4de04af526055db0acb4b3284a5c2e5b78efcc0d529f6dfffe8dd263034` |
| gram | Linux-7.3.7-x86_64-with-glibc2.42 | 13th Gen Intel(R) Core(TM) i5-1340P | 16 | 15.33 | powersave | `6e07f4de04af526055db0acb4b3284a5c2e5b78efcc0d529f6dfffe8dd263034` |

## Whole-tree means

| Host | Visual config | State | Runs | CPU % | RSS MiB | Dirty MiB |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| mac | default | idle | 7 | 0.157 | 118.89 | 47.62 |
| mac | default | paused | 3 | 0.190 | 185.43 | 107.53 |
| mac | default | playing | 3 | 1.872 | 397.94 | 312.71 |
| mac | art-animation-off | idle | 7 | 0.127 | 118.89 | 46.44 |
| mac | art-animation-off | paused | 3 | 0.116 | 186.58 | 108.60 |
| mac | art-animation-off | playing | 3 | 1.846 | 425.73 | 351.45 |
| mini | default | idle | 7 | 0.519 | 89.67 | 31.28 |
| mini | default | paused | 3 | 0.526 | 134.11 | 66.66 |
| mini | default | playing | 3 | 2.067 | 135.09 | 67.52 |
| mini | art-animation-off | idle | 7 | 0.576 | 89.76 | 31.27 |
| mini | art-animation-off | paused | 3 | 0.596 | 134.23 | 66.70 |
| mini | art-animation-off | playing | 3 | 1.859 | 135.01 | 67.35 |
| gram | default | idle | 7 | 0.357 | 88.88 | 31.08 |
| gram | default | paused | 3 | 0.356 | 132.68 | 66.17 |
| gram | default | playing | 3 | 1.759 | 133.51 | 67.05 |
| gram | art-animation-off | idle | 7 | 0.407 | 89.07 | 31.08 |
| gram | art-animation-off | paused | 3 | 0.326 | 132.61 | 66.20 |
| gram | art-animation-off | playing | 3 | 1.596 | 133.82 | 67.26 |

## Per-process means

| Host | Visual config | State | Process | CPU % | RSS MiB | Dirty MiB |
| --- | --- | --- | --- | ---: | ---: | ---: |
| mac | default | idle | ytt | 0.117 | 15.14 | 5.23 |
| mac | default | idle | guardian | 0.033 | 6.42 | 2.67 |
| mac | default | idle | mpv | 0.006 | 97.33 | 39.72 |
| mac | default | idle | other | - | - | - |
| mac | default | idle | tree | 0.157 | 118.89 | 47.62 |
| mac | default | paused | ytt | 0.142 | 15.96 | 5.28 |
| mac | default | paused | guardian | 0.040 | 6.44 | 2.69 |
| mac | default | paused | mpv | 0.007 | 163.03 | 99.57 |
| mac | default | paused | other | - | - | - |
| mac | default | paused | tree | 0.190 | 185.43 | 107.53 |
| mac | default | playing | ytt | 0.154 | 16.01 | 5.30 |
| mac | default | playing | guardian | 0.024 | 6.44 | 2.68 |
| mac | default | playing | mpv | 1.693 | 375.49 | 304.73 |
| mac | default | playing | other | - | - | - |
| mac | default | playing | tree | 1.872 | 397.94 | 312.71 |
| mac | art-animation-off | idle | ytt | 0.096 | 15.17 | 5.23 |
| mac | art-animation-off | idle | guardian | 0.026 | 6.42 | 2.66 |
| mac | art-animation-off | idle | mpv | 0.005 | 97.30 | 38.55 |
| mac | art-animation-off | idle | other | - | - | - |
| mac | art-animation-off | idle | tree | 0.127 | 118.89 | 46.44 |
| mac | art-animation-off | paused | ytt | 0.087 | 16.00 | 5.30 |
| mac | art-animation-off | paused | guardian | 0.024 | 6.41 | 2.67 |
| mac | art-animation-off | paused | mpv | 0.005 | 164.17 | 100.63 |
| mac | art-animation-off | paused | other | - | - | - |
| mac | art-animation-off | paused | tree | 0.116 | 186.58 | 108.60 |
| mac | art-animation-off | playing | ytt | 0.156 | 16.13 | 5.37 |
| mac | art-animation-off | playing | guardian | 0.027 | 6.43 | 2.68 |
| mac | art-animation-off | playing | mpv | 1.662 | 403.16 | 343.40 |
| mac | art-animation-off | playing | other | - | - | - |
| mac | art-animation-off | playing | tree | 1.846 | 425.73 | 351.45 |
| mini | default | idle | ytt | 0.376 | 31.99 | 11.47 |
| mini | default | idle | guardian | 0.143 | 8.92 | 1.28 |
| mini | default | idle | mpv | 0.000 | 48.76 | 18.52 |
| mini | default | idle | other | - | - | - |
| mini | default | idle | tree | 0.519 | 89.67 | 31.28 |
| mini | default | paused | ytt | 0.389 | 33.04 | 11.49 |
| mini | default | paused | guardian | 0.137 | 9.03 | 1.28 |
| mini | default | paused | mpv | 0.000 | 92.04 | 53.89 |
| mini | default | paused | other | - | - | - |
| mini | default | paused | tree | 0.526 | 134.11 | 66.66 |
| mini | default | playing | ytt | 0.619 | 33.40 | 11.50 |
| mini | default | playing | guardian | 0.170 | 8.81 | 1.28 |
| mini | default | playing | mpv | 1.278 | 92.88 | 54.74 |
| mini | default | playing | other | - | - | - |
| mini | default | playing | tree | 2.067 | 135.09 | 67.52 |
| mini | art-animation-off | idle | ytt | 0.414 | 32.04 | 11.48 |
| mini | art-animation-off | idle | guardian | 0.162 | 8.90 | 1.28 |
| mini | art-animation-off | idle | mpv | 0.000 | 48.82 | 18.51 |
| mini | art-animation-off | idle | other | - | - | - |
| mini | art-animation-off | idle | tree | 0.576 | 89.76 | 31.27 |
| mini | art-animation-off | paused | ytt | 0.426 | 33.20 | 11.53 |
| mini | art-animation-off | paused | guardian | 0.170 | 8.95 | 1.28 |
| mini | art-animation-off | paused | mpv | 0.000 | 92.07 | 53.89 |
| mini | art-animation-off | paused | other | - | - | - |
| mini | art-animation-off | paused | tree | 0.596 | 134.23 | 66.70 |
| mini | art-animation-off | playing | ytt | 0.552 | 33.32 | 11.52 |
| mini | art-animation-off | playing | guardian | 0.156 | 8.99 | 1.28 |
| mini | art-animation-off | playing | mpv | 1.152 | 92.71 | 54.55 |
| mini | art-animation-off | playing | other | - | - | - |
| mini | art-animation-off | playing | tree | 1.859 | 135.01 | 67.35 |
| gram | default | idle | ytt | 0.260 | 31.92 | 11.48 |
| gram | default | idle | guardian | 0.098 | 8.82 | 1.28 |
| gram | default | idle | mpv | 0.000 | 48.14 | 18.32 |
| gram | default | idle | other | - | - | - |
| gram | default | idle | tree | 0.357 | 88.88 | 31.08 |
| gram | default | paused | ytt | 0.256 | 32.84 | 11.52 |
| gram | default | paused | guardian | 0.100 | 8.76 | 1.28 |
| gram | default | paused | mpv | 0.000 | 91.07 | 53.37 |
| gram | default | paused | other | - | - | - |
| gram | default | paused | tree | 0.356 | 132.68 | 66.17 |
| gram | default | playing | ytt | 0.485 | 32.93 | 11.51 |
| gram | default | playing | guardian | 0.093 | 8.93 | 1.28 |
| gram | default | playing | mpv | 1.181 | 91.65 | 54.26 |
| gram | default | playing | other | - | - | - |
| gram | default | playing | tree | 1.759 | 133.51 | 67.05 |
| gram | art-animation-off | idle | ytt | 0.295 | 31.91 | 11.49 |
| gram | art-animation-off | idle | guardian | 0.112 | 8.85 | 1.28 |
| gram | art-animation-off | idle | mpv | 0.000 | 48.31 | 18.31 |
| gram | art-animation-off | idle | other | - | - | - |
| gram | art-animation-off | idle | tree | 0.407 | 89.07 | 31.08 |
| gram | art-animation-off | paused | ytt | 0.244 | 32.65 | 11.54 |
| gram | art-animation-off | paused | guardian | 0.081 | 8.97 | 1.28 |
| gram | art-animation-off | paused | mpv | 0.000 | 91.00 | 53.39 |
| gram | art-animation-off | paused | other | - | - | - |
| gram | art-animation-off | paused | tree | 0.326 | 132.61 | 66.20 |
| gram | art-animation-off | playing | ytt | 0.444 | 32.72 | 11.53 |
| gram | art-animation-off | playing | guardian | 0.085 | 8.84 | 1.28 |
| gram | art-animation-off | playing | mpv | 1.067 | 92.26 | 54.46 |
| gram | art-animation-off | playing | other | - | - | - |
| gram | art-animation-off | playing | tree | 1.596 | 133.82 | 67.26 |

## Historical 1.7.7 reference

The README's 1.7.7 Mac and Debian measurements used art and animations off. The Debian host used the same Ryzen model as Mini. The old playback condition used a real YouTube Music stream, while this baseline uses a warm local WAV. These values provide context but are not a like-for-like regression test.

| Host | Process | State | Version | CPU % | RSS MiB | Dirty MiB |
| --- | --- | --- | --- | ---: | ---: | ---: |
| mac | ytt | idle | 1.7.7 | 0.078 | 23.36 | 6.56 |
| mac | ytt | idle | 1.8.1 | 0.096 | 15.17 | 5.23 |
| mac | ytt | playing | 1.7.7 | 0.222 | 50.77 | 22.27 |
| mac | ytt | playing | 1.8.1 | 0.156 | 16.13 | 5.37 |
| mac | tree | idle | 1.7.7 | 0.100 | 141.06 | 47.39 |
| mac | tree | idle | 1.8.1 | 0.127 | 118.89 | 46.44 |
| mac | tree | playing | 1.7.7 | 1.730 | 312.55 | 192.57 |
| mac | tree | playing | 1.8.1 | 1.846 | 425.73 | 351.45 |
| mini | ytt | idle | 1.7.7 | 0.267 | 30.67 | 10.12 |
| mini | ytt | idle | 1.8.1 | 0.414 | 32.04 | 11.48 |
| mini | ytt | playing | 1.7.7 | 0.422 | 33.80 | 12.50 |
| mini | ytt | playing | 1.8.1 | 0.552 | 33.32 | 11.52 |
| mini | tree | idle | 1.7.7 | 0.372 | 93.74 | 26.96 |
| mini | tree | idle | 1.8.1 | 0.576 | 89.76 | 31.27 |
| mini | tree | playing | 1.7.7 | 2.350 | 133.56 | 54.90 |
| mini | tree | playing | 1.8.1 | 1.859 | 135.01 | 67.35 |

## Mac playback memory diagnostic

The independent diagnostic captured 30 complete native snapshots at a requested two-second cadence after a 60-second warmup. All snapshots contain stable ytt, guardian, and mpv identities with no collection errors.

| Series | First MiB | Last MiB | Minimum MiB | Maximum MiB |
| --- | ---: | ---: | ---: | ---: |
| mpv DIRTY | 508.70 | 312.20 | 200.40 | 508.70 |
| tree DIRTY | 516.67 | 320.17 | 208.37 | 516.67 |
| tree RSS | 566.16 | 367.92 | 291.55 | 596.70 |

The sequence is non-monotonic and has repeated rises and drops. This diagnostic does not establish a leak or its absence.

## Limitations and excluded runs

- Mac host load overlapped unrelated compilers, tests, and media work. Two explicit-off paused attempts failed under that overlap. One ended after terminal liveness was lost. The other saw mpv IPC close and restart, which unloaded the paused fixture. Both are preserved as timestamped failure artifacts and excluded from standard groups.
- The original Mac explicit-off idle repeat 1 and paused repeat 3 memory passes had a partial first snapshot because guardian and mpv exited between tree discovery and vmmap. Their CPU and memory pairs are preserved as timestamped `resources-partial-*` artifacts and excluded. Both replacement pairs passed strict complete-tree validation.
- Default and explicit-off are behaviorally equivalent here. Their measured difference must not be described as an animation or album-art effect.
- Playback used a deterministic 20-minute local PCM WAV with null audio. OS media pages were warm. No network streaming or audio-device cost is represented.
- Linux `Shared_Dirty` is retained separately in raw data. It was zero in these runs. Summed process RSS can count shared pages more than once.

Raw scenario files, host facts, and JSON summaries are under each host directory. The two Mac replacement pairs passed the strict complete-tree check. The original partial pairs remain available for audit.
