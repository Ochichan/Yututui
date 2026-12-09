# Playback and retention method

`playback.py` drives the baseline binary without changing product admission or source code. It
creates a synthetic profile, starts ytt in a 100 by 30 tmux pane, attaches a second process through
a real PTY, and only then replaces the pane shell with ytt. Every public controller command prints
one JSON object.

The seeded fixture is a deterministic 20-minute mono PCM WAV at 8 kHz and 16 bits per sample. The
manifest records its SHA-256 digest and size. The synthetic queue row has a local path and no
playable URL, origin URL, artwork URL, or YouTube ID. mpv runs with
`YTM_MPV_EXTRA="--ao=null --volume=0"`. These results measure local-file playback and seek. They do
not measure network or network-cache behavior, and the runs do not drop OS file pages.

Prepare a seeded profile and launch it:

```sh
python3 playback.py prepare \
  --run-dir /tmp/ytt-playback-mac \
  --host mac \
  --binary /path/to/ytt \
  --fixture-mode seeded \
  --visual-mode art-animation-off
python3 playback.py launch --run-dir /tmp/ytt-playback-mac
```

`--visual-mode default` omits album-art and animation overrides.
`--visual-mode art-animation-off` writes `album_art=false` and `animations.master=false`.
`--fixture-mode none` writes no session cache and generates no fixture; use it only for empty-idle
resource samples.

The playback batch reopens the same local fixture for each sample. A cold seek is the first seek
after that reopen. The controller then makes an untimed confirmed detour to another position. The
warm seek returns to the exact cold target in the same mpv load. The run does not control OS page
cache state. Every seek waits for ytt's position epoch and for mpv's `time-pos` to reach the
requested position. Play waits for ytt progress and mpv `time-pos >= 0.1`.

```sh
python3 playback.py playback-batch \
  --run-dir /tmp/ytt-playback-mac \
  --iterations 30 \
  --output playback.jsonl
```

The retention run keeps one ytt and its guarded mpv tree alive for 15 minutes. Each cycle opens the
fixture, seeks, pauses, and sends mpv's JSON IPC `stop` command. This backend stop is fixture-only;
ytt 1.8.1 has no public remote stop command. The controller confirms mpv `idle-active=true` before
the settled sample. ytt's public status retains the last paused position after this backend stop,
so it is not used as the unload proof.

At every settled checkpoint the controller can invoke `resources.py memory --count 1`. It also
records cumulative native process I/O and file counts and bytes under the isolated cache and data
directories. macOS process I/O comes from `proc_pid_rusage` v2. Linux process I/O comes from
`/proc/<pid>/io`. Summary memory statistics accept a checkpoint only when ytt, guardian, and mpv
all have native RSS and dirty-memory values; incomplete cycles remain listed by index instead of
appearing as false minima.

```sh
python3 playback.py retention \
  --run-dir /tmp/ytt-playback-mac \
  --duration-seconds 900 \
  --cycle-seconds 30 \
  --settle-seconds 5 \
  --resource-script tools/resources.py \
  --memory-output-dir retention-memory \
  --output retention.jsonl
```

After collection, close ytt and verify that the tracked ytt, guardian, mpv, tmux session, and
attached client are gone:

```sh
python3 playback.py close --run-dir /tmp/ytt-playback-mac
python3 playback.py summarize \
  --playback-input playback.jsonl \
  --retention-input retention.jsonl \
  --output playback-retention-summary.json
```
