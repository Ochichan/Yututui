<p align="center">
  <img src="assets/icons/yututui-mark.svg" width="120" alt="YuTuTui! mark">
</p>

# YuTuTui!

**English** · [한국어](README.ko.md) · [日本語](README.ja.md)

[![Release](https://img.shields.io/github/v/release/Ochichan/Yututui)](https://github.com/Ochichan/Yututui/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/Ochichan/Yututui/ci-pr.yml?branch=main&label=CI)](https://github.com/Ochichan/Yututui/actions/workflows/ci-pr.yml)
[![Downloads](https://img.shields.io/github/downloads/Ochichan/Yututui/total?color=f6c177)](https://github.com/Ochichan/Yututui/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-8aadf4.svg)](LICENSE)

A fast, cozy terminal music player for YouTube Music — plus six other catalogs, synced lyrics, a 3D Braille radio globe, and a tiny side-pane deck you can dock beside your code. Run `ytt`, control it with keyboard or mouse, and enjoy your music without leaving the terminal. Built in Rust with ratatui (MIT).

[Install](#install) · [Highlights](#whats-inside) · [Side-pane Deck](#side-pane-deck) · [Atlas globe](#atlas-mode) · [Manual](MANUAL.md) · [Deep dive](#deep-dive-for-technical-minds)

![The player with centered cover art and docked playback controls](docs/media/hero.gif)

[Static screenshot](docs/media/player.png) · **[Interactive web tour](https://ochichan.github.io/Yututui/)** · [Full manual](MANUAL.md) ([한국어](MANUAL.ko.md) · [日本語](MANUAL.ja.md))

---

## Install

Package managers (`brew`, `scoop`, `nix`, `yay`) install `ytt` together with its runtime helpers (`mpv`, `yt-dlp`, `ffmpeg`). The direct install scripts and source build install `ytt` itself, check what's missing, and show you the copy-paste command to add it.

| OS | Command |
| --- | --- |
| **macOS** | `brew install Ochichan/tap/yututui` |
| **Windows** | `scoop bucket add extras; scoop bucket add yututui https://github.com/Ochichan/scoop-bucket; scoop install yututui` |
| **Linux (Nix)** | `nix run github:Ochichan/Yututui` |
| **Linux (Arch)** | `yay -S yututui-bin` |
| **Linux (other)** | Run the direct installer below |
| **From source** | `./install.sh --build` (needs [Rust](https://rustup.rs)) |

```sh
# macOS / Linux direct installer
curl -fsSL https://raw.githubusercontent.com/Ochichan/Yututui/main/install.sh | bash
```

```powershell
# Windows direct installer
irm https://raw.githubusercontent.com/Ochichan/Yututui/main/install.ps1 | iex
```

Run `ytt` in your terminal (or open **YuTuTui!** from the Windows Start Menu). If a helper tool is missing, `ytt` shows a setup card on launch — or run `ytt doctor` anytime.

---

## Quick start

```sh
ytt
```

1. Press **`s`**, type a song or artist, and hit **`Enter`**.
2. Pick a track with **`↑`/`↓`** and press **`Enter`** to play.
3. Press **`Ctrl+K`** for the fuzzy **Command Palette** — jump to playlists, chapters, bookmarks, settings, or preview themes live.
4. Press **`?`** anytime for a live cheat sheet reflecting your own keybindings.

Want a guided intro? Turn on **Settings → General → Beginner Mode** for a nine-step walkthrough starting with English / 한국어 / 日本語.

<details>
<summary>Preview Beginner Mode</summary>

![Choosing the UI language in the first step of Beginner Mode](docs/media/onboarding.png)

</details>

---

## What's inside

### Album art, synced lyrics & A-B loops

Crisp cover art renders automatically over Kitty, Sixel, or iTerm2 image protocols (falling back cleanly to halfblocks where needed). Hit **`Shift+L`** for synced lyrics — click any visible line to jump straight there, or nudge timing by 0.1 s with **`z`** / **`Shift+Z`**.

Practicing a riff or replaying a favorite chorus? Press **`b`** to cycle an **A-B loop** (`Off → A → A-B → Off`), or enable **Skip non-music segments** in Playback settings to hop past YouTube intros and talk breaks via [SponsorBlock](https://sponsor.ajay.app/).

<a id="side-pane-deck"></a>

### Side-pane Deck (`ytt deck`)

Keep a compact music card pinned in a tmux, `masil`, or Zellij split right next to your editor:

```sh
tmux split-window -h -l 34 "ytt deck"
```

`ytt deck` connects to a running `ytt` or automatically starts the headless `ytt daemon` in the background. You get cover art, a clickable seekbar, animated equalizer bars, transport/volume controls, and — in a taller pane — a `Tab`-switchable **Up Next / Lyrics** drawer. Closing the deck with `q` leaves your music playing.

### Seven catalogs, one search box

Press **`Tab`** in Search to switch between **YouTube Music**, **SoundCloud**, **Audius**, **Jamendo**, **Internet Archive**, **Radio Browser**, and your own **OpenSubsonic / Navidrome** server — or search them all at once with `[SRC]` badges.

![Search results with the catalog picker open](docs/media/sources.png)

<a id="atlas-mode"></a>

### Radio & the Atlas 3D globe

Press **`Alt+Shift+R`** to flip into dedicated Radio mode, then **`a`** to spin **Atlas** — an interactive 3D Braille/ASCII globe of live internet radio stations around the world. Drag to spin, scroll to zoom, click any blip to tune in, or hit `r` to land somewhere random. No image protocol required.

![Atlas globe rotating and zooming toward East Asia, with the station panel beside it](docs/media/atlas.gif)

*8-second preview.* [Full 27-second demo (silent)](docs/media/atlas.mp4) · [Atlas guide](MANUAL.md#atlas-mode)

<a id="dj-gem"></a>

### DJ Gem & Momoring

Hit **`Ctrl+R`** to start an endless radio station seeded from what you're listening to — press **`w`** anytime to see *why* a track was picked.

Want natural-language requests like *"rainy-day piano"* or *"build me a late-night coding playlist"*? Add an optional Gemini API key in **Settings → DJ Gem** and press **`g`**. On the empty chat screen, **Momoring** brews beside her cauldron in Braille and animates to your music in your active theme's colors (no API key needed to see her).

<p align="center">
  <img src="docs/media/dj-gem-momoring.gif" width="306" alt="Close-up of Momoring animating beside her cauldron on the DJ Gem start screen">
</p>

[DJ Gem & Momoring guide](MANUAL.md#dj-gem)

### Make it yours: themes, animations, EQ & offline Local Deck

- **14 themes + 40 terminal animations**: Preview themes live from `Ctrl+K`, customize all 34 color roles, or run an aquarium, ASCII donut, fireworks, plasma, or pipes behind the player.
- **Audio & video**: 10-band EQ with presets, output-device picker, loudness normalization, and **`v`** to pop open a track's music video in a small mpv window.
- **Downloads & Local Deck**: Press **`d`** (`Shift+D` for a whole list) to save tagged `.m4a` tracks with cover art, then open **`Alt+Shift+L`** in Library for an offline **Local Deck** with instant `Ctrl+F` search.
- **Plays nicely with your desktop**: Media keys, macOS Control Center + `yututray` menu-bar mini player, Windows SMTC + system tray mini player, Linux MPRIS, `ytt -r` shell commands, and `ytt daemon` for terminal-free playback.
- **Stays out of your RAM**: Launches in tens of milliseconds, sits around ~5 MiB idle (~25–39 MiB while playing) with a ~10 MiB binary — and switches to CP437 **Retro mode** on bare Linux TTYs or old SSH boxes. *(Full numbers in [Deep dive for technical minds](#deep-dive-for-technical-minds).)*

![Aquarium animation around the player, with a Beginner Mode tip open](docs/media/animations.gif)

<details>
<summary>More screenshots: audio/EQ settings & track context menu</summary>

<a href="docs/media/audio-output.png"><img src="docs/media/audio-output.png" width="620" alt="Playback settings showing the audio output, EQ preset and frequency sliders"></a>

<a href="docs/media/context-menu.png"><img src="docs/media/context-menu.png" width="620" alt="A search result context menu with play, queue, favorite, playlist and download actions"></a>

</details>

---

## Everyday keys

Press **`?`** in-app for the complete, always-current list (rebind actions in **Settings → Hotkeys**).

| Key | Action |
| --- | --- |
| `Space` · `,` / `.` | Play / pause · previous / next |
| `←` / `→` · `↑` / `↓` | Seek · volume |
| `Ctrl+K` | Command Palette (fuzzy actions, jumps, live theme preview) |
| `s` · `l` · `c` | Search (`Tab` picks catalog) · Library · Queue |
| `x` · `r` · `b` | Shuffle · repeat · A-B loop (`Alt+Shift+B` clears) |
| `f` · `d` / `Shift+D` | Like / dislike · download track / whole list |
| `Shift+L` · `z` / `Shift+Z` | Synced lyrics (click a line to seek) · shift timing ±0.1 s |
| `v` · `!` / `@` | Music video window · previous / next chapter |
| `Ctrl+B` · `Shift+S` | Bookmarks & listening records · sleep timer |
| `Shift+B` | Collapse / expand the docked player bar |
| `Alt+Shift+R` · `a` | Radio mode · Atlas 3D globe (inside Radio) |
| `Alt+Shift+L` | Local Deck (from Library) |
| `Ctrl+R` · `w` · `g` | Endless streaming · explain pick · DJ Gem chat |
| `o` · `?` · `Ctrl+Q` | Settings · key guide · quit |

> **Tip:** Mouse clicks, right-click menus, scroll-wheel volume, and drag-selection work throughout the UI. Korean 두벌식 keyboard layouts also work for shortcuts without switching IME (`ㅂ` acts like `q`).

---

<a id="troubleshooting"></a>

## Quick troubleshooting

Start with `ytt doctor` (or `ytt doctor --verbose` for YouTube stream issues, `ytt doctor terminal --json` for terminal capabilities).

<a id="playback"></a>

| Symptom | Quick fix |
| --- | --- |
| Nothing plays or errors on play | Run `ytt doctor` to check `mpv` (≥ 0.33 on macOS/Linux) and `yt-dlp`. |
| Worked yesterday, fails today | YouTube changed something — run `ytt tools update` (or `ytt tools use system` to roll back). |
| 403 / 429 or "YouTube rejected the stream" | Run `ytt doctor --verbose`, check cookies / JS runtime, and see the [PO Token Guide](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide). |
| No album art | Off by default — enable **Settings → General → Album art** and restart. |
| Blocky art in Apple Terminal / VS Code | Those terminals don't support native image protocols; halfblocks are the intended fallback. |
| Wrong audio output device | Pick your output in **Settings → Playback → Audio output**. |

More symptom tables (terminals, Spotify, scrobbling, OS media controls, DJ Gem, Atlas) live in the Deep Dive below and the [Manual](MANUAL.md#chapter-9). Still stuck? [Open an issue](https://github.com/Ochichan/Yututui/issues) with your OS.

---

<a id="deep-dive-for-technical-minds"></a>
<a id="reference"></a>

<details>
<summary><b>Deep dive for technical minds</b> — benchmarks, architecture, CLI reference &amp; power-user setups</summary>

<br>

### Benchmarks & resource footprint

Measured on the full process tree (`ytt`, its guardian, and `mpv`) in an attached 100×30 tmux terminal across an empty idle queue and playback of a 20-minute local WAV through null audio (8 s warmup). CPU is % of one logical core; dirty memory uses macOS `vmmap` TOTAL DIRTY (Dec 9, 2026) and Linux `smaps_rollup` `Private_Dirty + Shared_Dirty` (Dec 5, 2026).

| Machine | Idle CPU (%) | Playing CPU (%) | Idle dirty (MiB) | Playing dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.165 | 2.815 | 4.45 | 39.47 |
| NixOS · Ryzen 5 7530U | 0.150 | 1.249 | 5.66 | 24.84 |
| NixOS · i5-1340P | 0.150 | 1.498 | 5.68 | 24.78 |

Because `ytt` starts the guardian and `mpv` lazily on first play and retires idle `mpv` after 30 seconds once media is unloaded, idle runs keep only the TUI process resident (4.45 MiB dirty on macOS; 34.57 MiB RSS on Ryzen 5 7530U; 31.70 MiB RSS on i5-1340P). Headless audio flags, `--cache=auto`, `--cache-secs=120` on network streams, and macOS allocator pressure relief keep Mac playback dirty memory flat near 39 MiB on local WAV and 32.04 MiB on HTTP WAV (23.86 MiB after stop). The stripped macOS arm64 release `ytt` binary is 10.05 MiB (down 31.1% from 1.8.1's 14.59 MiB and 47.8% from pre-optimization `opt-level = 3`'s 19.26 MiB) with no features removed.

<details>
<summary>Startup, seek, and rendering details</summary>

Startup medians (p50 across 30 launches per profile on macOS and 10 on NixOS, measured from tmux launch to first screen / visible key response):

| Machine | Fresh (ms) | Populated, empty app cache (ms) | Populated, repeat launch (ms) |
| --- | ---: | ---: | ---: |
| macOS · M5 Pro | 44.0 / 60.8 (p95: 52.5 / 70.0) | 22.1 / 37.1 (p95: 26.1 / 41.6) | 22.7 / 37.2 (p95: 26.7 / 42.3) |
| NixOS · Ryzen 5 7530U | 16.5 / 22.2 | 12.7 / 18.9 | 12.8 / 19.0 |
| NixOS · i5-1340P | 48.7 / 59.0 | 37.6 / 48.7 | 37.9 / 48.2 |

On macOS, internal startup traces reach `first_draw` in 5.21 ms (fresh) and 6.60 ms (populated), cutting attached-tmux fresh `first_screen` from 294.0 ms to 44.0 ms by preflighting multiplexer liveness, short-circuiting known halfblocks-only terminals, and deferring first-run config `fsync` past frame 1.

Local playback and seek medians (null audio; seek/pause Dec 5 across 15 cycles; macOS first play re-measured Dec 9):

| Machine | Cold seek (ms) | Warm reseek (ms) | Pause (ms) | First play from idle (ms) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 1.55 | 32.94 | 1.81 | 295.1 (274.9 HTTP) |
| NixOS · Ryzen 5 7530U | 1.18 | 32.84 | 0.73 | 509.2 |
| NixOS · i5-1340P | 2.56 | 34.12 | 2.31 | 889.7 |

With `mpv` warm, a new track reaches 100 ms of playback progress in a median of 112–126 ms. In `tui_render_perf` (macOS M5 Pro, 21 cases × 4,000 draws), 17 of 21 scenes make `0` heap allocations (`0 B`) per draw, cutting total allocations by 90.7% (1,339,144 → 124,467), allocated bytes by 97.8% (222.74 MiB → 4.84 MiB), and p95 update-to-draw time by 24.0%–44.2%.

</details>

<details>
<summary>1.8.1 pre-optimization baseline &amp; 1.7.7 streaming reference</summary>

1.8.1 baseline (Dec 4, 2026; local WAV through null audio):

| Machine | Idle CPU (%) | Playing CPU (%) | Idle dirty (MiB) | Playing dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.157 | 1.701 | 47.01 | 303.25 |
| NixOS · Ryzen 5 7530U | 0.533 | 2.111 | 31.27 | 67.54 |
| NixOS · i5-1340P | 0.367 | 1.778 | 31.08 | 67.06 |

See the [1.8.1 measurement report and samples](docs/performance/1.8.1/README.md) for methodology and raw CSVs.

1.7.7 YouTube streaming reference (Sep 30, 2026; 100×30 terminal, art/animations off, `8QPyFlJNmus` + Streaming ON, null audio; different machines use OS-native dirty/private WS metrics and are not an OS ranking):

| OS | State | TUI CPU % | TUI DIRTY / WS MiB | Tree CPU % | Tree DIRTY / WS MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| macOS (M5 Pro) | Idle | 0.078 | 6.56 | 0.100 | 47.39 |
| macOS (M5 Pro) | Playback + Streaming | 0.222 | 22.27 | 1.730 | 192.57 |
| Debian (Ryzen 5 7530U) | Idle | 0.267 | 10.12 | 0.372 | 26.96 |
| Debian (Ryzen 5 7530U) | Playback + Streaming | 0.422 | 12.50 | 2.350 | 54.90 |
| Windows (i5-1340P) | Idle | 0.427 | 4.04 | 0.514 | 16.86 |
| Windows (i5-1340P) | Playback + Streaming | 0.800 | 5.51 | 3.834 | 37.80 |

</details>

---

### Process safety, InnerTube & terminal lifecycle

- **Playback resolution**: Anonymous YouTube Music/video search and stream resolution try a direct InnerTube client first (with in-memory stream caching and failure cooldowns) and fall back automatically to `yt-dlp` when cookies, PO tokens, or explicit `--ytdl-format` overrides apply.
- **No orphan `mpv` processes**: `ytt` launches `mpv` through a private guardian process that watches a heartbeat on every OS. macOS and Linux also pass an inherited `fd://` IPC lease (requires `mpv ≥ 0.33`), Linux adds `PR_SET_PDEATHSIG`, and Windows uses kill-on-close Job Objects. The interactive TUI starts `mpv` lazily on first play and retires it after 30 s idle once media is unloaded; `ytt daemon` also stays free of idle `mpv` processes until playback starts.
- **Terminal-lifetime detection**: The Unix TUI exits cleanly when its terminal disappears — covering direct/conmon PTYs and supported `tmux`, `masil`, GNU `screen`, and `Zellij` clients (ambiguous multiplexer queries require two independent failures before exiting). Inside retained ConPTY / tmux-control brokers or repeated same-type nested multiplexers, use `ytt daemon` or a host-side supervisor. Full matrix: [docs/terminal-compatibility.md](docs/terminal-compatibility.md).
- **Shared core**: Playback policies (`PositionClock`, SponsorBlock skip policy, crossfade gates, A-B loop state) live in `crates/yututui-core` so the TUI and headless daemon share identical rules.

---

### Verify downloads (checksums & provenance)

Every release ships `checksums.txt` (SHA-256) and GitHub build-provenance attestations:

```sh
# Pin installer to the latest release instead of main:
curl -fsSL https://github.com/Ochichan/Yututui/releases/latest/download/install.sh | bash

# Verify checksums (archive + checksums.txt in the same folder):
sha256sum -c --ignore-missing checksums.txt        # macOS: shasum -a 256 -c

# Verify GitHub build provenance (GitHub CLI):
gh attestation verify yututui-linux-x64.tar.gz --repo Ochichan/Yututui
```

---

### Tray companion (`yututray` on macOS & Windows)

macOS and Windows releases include `yututray`, the native menu-bar / notification-area mini player.

| Channel | Installed binaries | Start tray |
| --- | --- | --- |
| macOS Homebrew | `ytt`, `yututray`, runtime tools | `yututray --background` |
| Windows Scoop | `ytt.exe`, `yututray.exe`, runtime tools, Start Menu shortcut | `yututray --background` or **YuTuTray!** |
| Direct installers / source scripts | `ytt`; macOS/Windows also install `yututray` | `yututray --background` |
| Linux | `ytt` with MPRIS integration | No separate tray app |

Start-at-login is opt-in (`yututray --install-startup`). `yututray --background` runs tray-only; `--mini` opens the mini player (re-running `yututray` focuses the existing mini player instead of spawning a second icon). Unpinned windows auto-hide like a popover; pinning keeps it always on top and remembers monitor-relative position.

---

### Remote control (`ytt -r`), headless daemon & `ytt deck`

Control a running `ytt` or `ytt daemon` from any shell over a user-private local Unix socket / Windows named pipe (never LAN/HTTP):

```sh
ytt -r pp                         # play / pause (aliases: toggle, play, pause)
ytt -r next / prev                # skip tracks
ytt -r volume 40                  # set volume; also: up / down
ytt -r seek-to 90                 # jump to 1:30
ytt -r ab-loop [cycle|a|b|clear]  # track-scoped A-B loop
ytt -r chapter next               # next chapter; also: prev
ytt -r streaming on               # endless streaming: on / off / toggle
ytt -r play "lofi"                # daemon: search and play first result
ytt -r status [--json]            # now playing
ytt -r info                       # owner mode, protocol & capabilities
ytt -r queue-list / queue-play 2  # 1-based queue listing and jump
ytt -r settings-show              # non-secret settings summary
ytt -r watch [--json] [all]       # live Protocol v8 NDJSON event stream

ytt daemon start [--resume]       # headless background player
ytt daemon stop                   # stop daemon and reap mpv

ytt deck [--no-art] [--no-visualizer] [--no-auto-start] [--resume] [--theme <preset>]
```

Launching `ytt` twice attaches/focuses rather than spawning a second player (`ytt --new-instance` overrides). Media keys on i3/sway: `bindsym XF86AudioPlay exec ytt -r pp`. Full flags: `ytt -r --help`, `ytt daemon --help`, `ytt deck --help`.

---

### Scrobbling, Spotify transfers, cookies, `yt-dlp`, sync & music servers

<details>
<summary><b>Scrobbling (Last.fm / ListenBrainz)</b></summary>

Uses the standard half-track / 4-minute rule, syncs likes to Last.fm loves, persists pending scrobbles in `scrobble-queue.jsonl` before delivery, and runs in both TUI and daemon.

- **Last.fm**: **Settings → Accounts** or `ytt auth lastfm` (self-built binaries can set `scrobble.lastfm.api_key` / `api_secret` in `config.json`).
- **ListenBrainz**: paste your [user token](https://listenbrainz.org/settings/) in **Settings → Accounts** or `ytt auth listenbrainz <token>` (self-hosted: `scrobble.listenbrainz.api_url`).

</details>

<details>
<summary><b>Spotify import / export</b></summary>

```sh
ytt auth spotify --client-id <YOUR-CLIENT-ID>   # one-time PKCE connect (no client secret)
ytt transfer import <spotify-url-or-id>          # → new YTM playlist
ytt transfer import liked --to likes             # Spotify likes → YTM likes (order kept)
ytt transfer import <url> --to local:Name        # → local Library playlist (no YTM cookies needed)
ytt transfer import <url> --media music-video    # → official-family MV playlist
ytt transfer import <url> --policy strict        # conservative review-heavy matching
ytt transfer export ytm:<id> --to spotify        # create/append (non-destructive)
ytt transfer export ytm:<id> --to spotify:<22-char-id> --sync --dry-run
                                                  # preview destructive exact mirror
ytt transfer backup --dir ~/music-backup --csv   # back up all YTM playlists
ytt transfer resume <job-id>                     # resume after rate limit / interruption
```

Also available in-app via **Settings → Accounts → Import from Spotify…**. For full Spotify Developer Dashboard setup (`http://127.0.0.1:9271/callback`, Web API, User Management allowlist under [Spotify's 2026 Dev-Mode rules](https://developer.spotify.com/documentation/web-api/tutorials/february-2026-migration-guide)), see [Chapter 5 of the Manual](MANUAL.md#chapter-5).

</details>

<details>
<summary><b>Sign-in cookies &amp; file locations</b></summary>

- **YouTube access & cookies (optional)**: For PO-token plugins, follow yt-dlp's [PO Token Guide](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide) (`ytt doctor --verbose` lists loaded plugin dirs; YouTube OAuth login no longer works in yt-dlp). For account-only content, export Netscape-format cookies to `~/Music/yututui/cookies.txt` (Windows: `%USERPROFILE%\Music\yututui\cookies.txt`) and treat the file like a password.
- **Config & data**: `~/Library/Application Support/yututui/config.json` (macOS) · `~/.config/yututui/config.json` (Linux) · `%APPDATA%\yututui\config.json` (Windows). Same folder holds `playlists.json`, `scrobble-queue.jsonl`, and `transfers/`.
- **Downloads**: `~/Music/yututui` (override via **Download dir** or `YTM_DOWNLOAD_DIR`). `GEMINI_API_KEY` and `YTM_DOWNLOAD_DIR` override saved settings at launch.

</details>

<details>
<summary><b>yt-dlp selection (<code>ytt tools</code>)</b></summary>

`ytt` manages a SHA-256-verified copy of `yt-dlp` and picks the newer of managed vs system `PATH`.

```sh
ytt tools status --why        # inspect active choice & candidates
ytt tools update              # refresh managed copy
ytt tools use system          # ignore managed copy and use PATH
ytt tools use managed         # pin managed copy
ytt tools use /path/to/yt-dlp # pin specific binary
ytt tools unpin               # restore automatic selection
```

`YTM_YTDLP` overrides all pins. App-parsed `yt-dlp` calls ignore user `yt-dlp.conf` by default (`YTM_YTDLP_USER_CONFIG=1` re-enables it; mpv's `ytdl_hook` always honors your config).

</details>

<details>
<summary><b>Encrypted WebDAV sync (<code>ytt sync</code>)</b></summary>

End-to-end encrypted sync of favorites, history, playlists, taste signals, and listening records over WebDAV (Nextcloud, ownCloud, NAS). Off by default; HTTPS required except loopback; custom CA (PEM) pinning supported.

```sh
ytt sync setup | status [--json] | now
ytt sync pair create | pair join <CODE> | pair join --resume | pair cancel
ytt sync devices [--json] | revoke <DEVICE_ID> | recovery export --to <DIR> | audit [--json]
```

Keep your recovery kit off-machine and retain at least one approved device. Also available under **Settings (`o`) → Sync** and detailed in [Chapter 7 of the Manual](MANUAL.md#chapter-7).

</details>

<details>
<summary><b>OpenSubsonic / Navidrome server (<code>ytt server</code>)</b></summary>

```sh
ytt server setup | status [--json] | remove
ytt server scrobbles list [--json] | retry <OPAQUE_ID> | mark-sent <OPAQUE_ID>
ytt server playlists pending [--json] | abandon <LOCAL_PLAYLIST_ID>
ytt server history enable --experimental | disable
```

Secrets are prompted without echo (salted per-request tokens; never passed via argv). Also under **Settings (`o`) → Music server** ([Chapter 8 of the Manual](MANUAL.md#chapter-8)).

</details>

<details>
<summary><b>Personal data export &amp; import (<code>ytt data</code>)</b></summary>

```sh
ytt data export [--to DIR] [--schema 1|2|3]   # owner-only versioned JSON (unencrypted; excludes secrets/paths/media)
ytt data import <FILE> [--apply]              # dry-run preview by default; causal merge on --apply
```

See [Chapter 6 of the Manual](MANUAL.md#chapter-6) for schema details and running-owner locking rules.

</details>

---

### Extended troubleshooting

<details>
<summary><b>Display, terminals, Spotify, accounts &amp; extras</b></summary>

| Area | Symptom | Fix |
| --- | --- | --- |
| **Install** | `ytt: command not found` | Open a new shell, or add the `PATH` line printed by the installer. |
| **Terminal** | TUI closes with a liveness error | Run `ytt doctor terminal --json` and note the failure class/stage. Use `ytt daemon` when playback should outlive the terminal ([details](docs/terminal-compatibility.md#terminal-lifetime-detection)). |
| **Terminal** | `Ctrl+Backspace` acts like `Ctrl+H` | Direct modern terminals negotiate an exact protocol; legacy/multiplexed sessions reserve ambiguous `^H` for word deletion while default-bound ([details](docs/terminal-compatibility.md#keyboard-input-modes)). |
| **Terminal** | Bare Linux TTY / old SSH looks garbled | Enable **Retro mode** (**Settings → Graphics**) for CP437 + ASCII art. |
| **Video** | `v` does nothing over SSH / bare TTY | Music video overlay is an `mpv` GUI window and needs a desktop session. |
| **Spotify** | HTTP 403 / "not allowlisted" | Add your Spotify account under *User Management* in your Spotify app dashboard and check Client ID. |
| **Spotify** | `INVALID_CLIENT` / redirect mismatch | Must be literally `http://127.0.0.1:9271/callback` (IP, not `localhost`, no trailing slash). |
| **Spotify** | Port `9271` busy / no browser on SSH | Change `spotify.redirect_port` in `config.json` (and dashboard); on headless/SSH use the URL saved to `spotify_auth_url.txt`. |
| **Spotify** | "Needs a YouTube Music cookie" | Importing to a YTM playlist/likes requires cookies; `--to local:Name` works without one. |
| **Accounts** | Scrobbles missing | Check **Settings → Accounts**; restart `ytt daemon` after connecting. |
| **OS Media** | Missing / duplicate flyout entry | Enable **Settings → Playback → OS media controls** and play a track; run `ytt register-media-identity` once (`mpv ≥ 0.39` auto-disables its duplicate session). |
| **DJ Gem** | No response / Momoring still | Set Gemini API key + turn on **DJ Gem chat** (`GEMINI_API_KEY` overrides). Momoring animates on an empty chat screen while a queued track is playing with animations enabled (`A`). |
| **Atlas** | Won't open or no panel | Enter Radio mode (`Alt+Shift+R`) in a wider terminal, press `a`, and use `Tab` for the panel. |
| **Keys** | Remapped into chaos | **Settings → General → Reset keybindings**. |

</details>

</details>

---

## Security, thanks & license

- **Security**: Please report vulnerabilities via [GitHub private vulnerability reporting](https://github.com/Ochichan/Yututui/security/advisories/new) instead of a public issue. Details and artifact verification live in [SECURITY.md](SECURITY.md).
- **Thanks**: Shout-out to [@ZZNN75](https://github.com/ZZNN75) for testing and bug reports.
- **License & attributions**: [MIT](LICENSE). Atlas coastlines come from [Natural Earth](https://www.naturalearthdata.com/) (public domain) via [omarchy-radio-atlas](https://github.com/AksharP5/omarchy-radio-atlas) (MIT); station listings come from [Radio Browser](https://www.radio-browser.info/).
