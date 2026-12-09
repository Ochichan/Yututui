# Startup baseline method

`startup-run.sh` launches `startup_benchmark.py` for one host. The runner uses a unique tmux
server for each app process. A tmux client stays attached through a real pseudo-terminal for the
whole launch. The pane is 100 by 30 cells and tmux's status line is off.

The runner replaces the process environment with an allowlist. `HOME`, every XDG store, every
YTM store, the download and recording directories, temporary directories, and the desktop
companion stores point inside the per-run fake profile. The terminal uses Halfblocks with text
sizing and keyboard enhancement disabled. mpv receives `--ao=null --volume=0
--audio-display=no`. The allowlist also preserves tmux's `TMUX` and `TMUX_PANE` identity so the
app can verify that the attached client owns the measured pane.

## Conditions

- `fresh` starts with empty app and XDG stores for every sample.
- `populated_app_cold` clones a fixed initialized profile with 250 deterministic local WAV
  entries, then empties the YTM and XDG cache stores.
- `populated_warm` starts from the same cache-empty clone, runs one untimed primer through the
  first visible key response, exits it cleanly, and times the repeat launch.

The runner rotates condition order every sample. It does not drop OS page caches.

## Timestamps

The launch clock starts immediately before the external `tmux respawn-pane` command that execs
`ytt`. A fully drawn screen has the top navigation tokens `yututui`, `Player`, `Search`, and
`Library`, plus the bottom `keybindings` row. For a genuine fresh profile, the first screen is the
Beginner Mode language chooser. The runner writes Right through the attached client
pseudo-terminal and waits for the visible selection to move from English to Korean. Existing
populated profiles receive `?`; their visible response is the unique `Help · keybindings`
overlay. Raw samples label both first-input actions.

Each successful sample records these durations in milliseconds:

- launch to the first fully drawn screen;
- launch to the first visible key response;
- key write to the visible response.

The screen observer uses `tmux capture-pane` every 2 ms, so the external durations include tmux
command and polling overhead. Separate diagnostic launches set `YTM_STARTUP_TRACE=1` and retain
every internal phase mark. Summary p95 values use the nearest-rank definition.

## Steady-state interaction

One separate warm-profile session closes the startup help overlay and opens the General tab in
Settings. After the pane stays unchanged for 20 ms, each sample writes one Down-arrow sequence
through the attached client pseudo-terminal. The timer stops when the escaped pane capture changes,
which includes the selection marker and highlight style. After each measured Down, an untimed Up
restores the exact prior pane before the next sample. The runner takes 30 samples in the same loaded
session and records every duration in `startup-interactions.ndjson`. It exits with Ctrl-C while
Settings remains open, so it never saves the draft.
