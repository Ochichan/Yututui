# Packaging — one-click install channels

These files are the **source of truth** for the external package repos. The `build`
workflow (`.github/workflows/build.yml`) renders them on every `v*` tag and pushes the
results out, so the tap / bucket / AUR package stay in sync with each release automatically.
**Edit the templates here — never the copies in the external repos** (CI overwrites them).

| File | Renders to | One command it powers |
| --- | --- | --- |
| `homebrew/yututui.rb.tmpl` | `Ochichan/homebrew-tap` → `Formula/yututui.rb` | `brew install Ochichan/tap/yututui` |
| `scoop/yututui.json.tmpl` | `Ochichan/scoop-bucket` → `bucket/yututui.json` | `scoop install yututui` |
| `aur/PKGBUILD.tmpl` | AUR → `yututui-bin` | `yay -S yututui-bin` |

Each renders from the release's `checksums.txt` (the SHA-256 of every archive), so the
published formula/manifest always points at the exact bytes of that release.

## What CI does on a `v*` tag

After the native release build matrix and the `release` job (which publishes the archives,
installer scripts, build-provenance attestations, and a combined `checksums.txt`), three publish
jobs run on non-prerelease `v*` tags (tags without `-`):

- **`publish-homebrew`** — fills the version and the four macOS/Linux SHA-256 digests into
  `homebrew/yututui.rb.tmpl` and pushes `Formula/yututui.rb` to `Ochichan/homebrew-tap`. The
  formula installs prebuilt binaries (`bin.install "ytt"`, plus `bin.install "yututray"` on macOS)
  and declares `depends_on` for `ffmpeg`, `mpv`, and `yt-dlp`.
- **`publish-scoop`** — fills the version and the Windows SHA-256 digest into
  `scoop/yututui.json.tmpl` and pushes `bucket/yututui.json` to `Ochichan/scoop-bucket`. The
  manifest declares `depends` on `extras/mpv`, `main/yt-dlp`, and `main/ffmpeg`, exposes both
  `ytt.exe` and `yututray.exe`, creates a `YuTuTray!` Start Menu shortcut for the notification-area
  helper, registers media identity in `post_install`, and reads `checksums.txt` via
  `autoupdate.hash`. Tray login startup is opt-in via `yututray --install-startup`.
- **`publish-aur`** — substitutes the version into `aur/PKGBUILD.tmpl` and passes it to the
  `deploy-aur` action, which runs `updpkgsums`, regenerates `.SRCINFO`, and pushes to
  `yututui-bin`.

Each publish job **no-ops cleanly if its secret is missing**, so tagging still publishes the GitHub
Release even if a channel secret is unset.

## One-time setup (you, the maintainer)

### 1. Secrets (repo → Settings → Secrets and variables → Actions)

- **`TAP_TOKEN`** — a *fine-grained* Personal Access Token with **Contents: Read and write**
  selected for **both** `Ochichan/homebrew-tap` and `Ochichan/scoop-bucket` (one token can
  cover multiple repos under your account). Used by `publish-homebrew` and `publish-scoop`.
- **`AUR_SSH_PRIVATE_KEY`** — the private half of an SSH key whose public half is registered
  on your AUR account (https://aur.archlinux.org → My Account → SSH Public Key). Used by
  `publish-aur`.

### 2. Repos

- `Ochichan/homebrew-tap` (`Formula/yututui.rb`) and `Ochichan/scoop-bucket`
  (`bucket/yututui.json`) are updated automatically on each non-prerelease `v*` tag.
- AUR `yututui-bin` is updated automatically on each non-prerelease `v*` tag through `publish-aur`.

### 3. Windows users + the `extras` bucket

mpv lives in Scoop's **extras** bucket (yt-dlp and ffmpeg are in **main**, added by default).
So the manifest's `depends` on `extras/mpv` requires that bucket to be present. The README's
Windows command adds it first:

```powershell
scoop bucket add extras
scoop bucket add yututui https://github.com/Ochichan/scoop-bucket
scoop install yututui
```

## Testing before a release tag

To exercise the 5-leg native build matrix and GitHub Release packaging without pushing to external
package channels, push a hyphenated pre-release tag:

```sh
git tag vX.Y.Z-rc1 && git push origin vX.Y.Z-rc1
```

That builds all five targets and publishes a GitHub Release with `checksums.txt` and build
provenance, while skipping `publish-homebrew`, `publish-scoop`, and `publish-aur` (those jobs run
only on final tags without `-`). Delete the pre-release and tag afterwards.
