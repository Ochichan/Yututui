<p align="center">
  <img src="assets/icons/yututui-mark.svg" width="120" alt="YuTuTui! mark">
</p>

# YuTuTui!

[English](README.md) · [한국어](README.ko.md) · **日本語**

[![Release](https://img.shields.io/github/v/release/Ochichan/Yututui)](https://github.com/Ochichan/Yututui/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/Ochichan/Yututui/ci-pr.yml?branch=main&label=CI)](https://github.com/Ochichan/Yututui/actions/workflows/ci-pr.yml)
[![Downloads](https://img.shields.io/github/downloads/Ochichan/Yututui/total?color=f6c177)](https://github.com/Ochichan/Yututui/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-8aadf4.svg)](LICENSE)

ターミナルを離れずに楽しめる YouTube Music 中心の音楽プレイヤーです。7つの音楽カタログ、クリックで飛べる同期歌詞、点字で回る 3D ラジオ地球儀、コードの横に並べておけるサイドペイン用ミニデッキまでまとめました。`ytt` で起動し、キーボードでもマウスでも気軽に操作できます。Rust + ratatui 製（MIT）。

[インストール](#インストール) · [見どころ](#なにが楽しいのか) · [サイドデッキ](#side-pane-deck) · [Atlas 地球儀](#atlas-mode) · [マニュアル](MANUAL.ja.md) · [Deep dive](#deep-dive-for-technical-minds)

![中央のアルバムアートと下部の再生コントロールを備えたプレイヤー](docs/media/hero.gif)

[静止画を見る](docs/media/player.png) · **[インタラクティブな Web ツアー](https://ochichan.github.io/Yututui/)** · [フルマニュアル](MANUAL.ja.md) ([English](MANUAL.md) · [한국어](MANUAL.ko.md))

---

## インストール

パッケージマネージャ（`brew`、`scoop`、`nix`、`yay`）は `ytt` と補助ツール（`mpv`、`yt-dlp`、`ffmpeg`）をまとめて導入します。直接インストーラとソースビルドは `ytt` のみを入れ、足りないツールがあればコピーできる導入コマンドを案内します。

| OS | コマンド |
| --- | --- |
| **macOS** | `brew install Ochichan/tap/yututui` |
| **Windows** | `scoop bucket add extras; scoop bucket add yututui https://github.com/Ochichan/scoop-bucket; scoop install yututui` |
| **Linux (Nix)** | `nix run github:Ochichan/Yututui` |
| **Linux (Arch)** | `yay -S yututui-bin` |
| **Linux (その他)** | 下の直接インストーラを実行 |
| **ソースからビルド** | `./install.sh --build`（[Rust](https://rustup.rs) が必要） |

```sh
# macOS / Linux 直接インストーラ
curl -fsSL https://raw.githubusercontent.com/Ochichan/Yututui/main/install.sh | bash
```

```powershell
# Windows 直接インストーラ
irm https://raw.githubusercontent.com/Ochichan/Yututui/main/install.ps1 | iex
```

ターミナルで `ytt` を実行するか、Windows のスタートメニューから **YuTuTui!** を開くだけです。補助ツールが足りないときは初回カードで案内され、いつでも `ytt doctor` で診断できます。

---

## クイックスタート

```sh
ytt
```

1. **`s`** を押して曲名やアーティスト名を入力し、**`Enter`**。
2. **`↑`/`↓`** で選んで **`Enter`** で再生。
3. **`Ctrl+K`** であいまい検索できる **コマンドパレット** を開けば、プレイリスト・チャプター・ブックマーク・設定へのジャンプや、テーマのリアルタイムプレビューができます。
4. いつでも **`?`** を押せば、自分のキー変更まで反映したライブ一覧が開きます。

順番に案内してほしいときは **設定 → 全般 → ビギナーモード** をオンにしてください。次回起動時に English / 한국어 / 日本語 の選択から 9 ステップのツアーが始まります。

<details>
<summary>ビギナーモードを見る</summary>

![ビギナーモードの最初のステップで UI 言語を選ぶ画面](docs/media/onboarding.png)

</details>

---

## なにが楽しいのか

### アルバムアート、クリックできる同期歌詞、A-B ループ

Kitty、Sixel、iTerm2 の画像プロトコルを自動検出してジャケットを描画します（非対応ターミナルでは halfblocks へきれいにフォールバック）。**`Shift+L`** で同期歌詞を表示でき、見えている行をクリックすればその瞬間へ即ジャンプ。ずれが気になるときは **`z`** / **`Shift+Z`** で 0.1 秒ずつ微調整できます。

サビやフレーズを繰り返したいときは **`b`** で **A-B ループ**（`Off → A → A-B → Off`）。**設定 → 再生 → 音楽以外の区間をスキップ** をオンにすれば、[SponsorBlock](https://sponsor.ajay.app/) データで YouTube 曲のトーク部分をスキップすることもできます。

<a id="side-pane-deck"></a>

### 作業ペインの横に置くサイドデッキ (`ytt deck`)

tmux、`masil`、Zellij の分割ペインに小さな音楽カードを常駐させておけます:

```sh
tmux split-window -h -l 34 "ytt deck"
```

起動中の `ytt` に接続し、プレイヤーが動いていなければ自動で `ytt daemon` をバックグラウンド起動します。ジャケット、クリックできるシークバー、動くイコライザーバー、再生/音量操作に加え、縦幅があれば **`Tab`** で **Up Next / 歌詞** ドロワーも切り替えられます。`q` でデッキだけ閉じても音楽は止まりません。

### 7 つのカタログを 1 つの検索窓で

検索中に **`Tab`** を押すと、**YouTube Music**、**SoundCloud**、**Audius**、**Jamendo**、**Internet Archive**、**Radio Browser**、そして自分の **OpenSubsonic / Navidrome** サーバーを切り替えられます。全部まとめて検索することもでき、結果には `[SRC]` バッジが付きます。

![カタログ選択メニューを開いた検索結果](docs/media/sources.png)

<a id="atlas-mode"></a>

### ラジオモード & 3D Atlas 地球儀

**`Alt+Shift+R`** でラジオモードに切り替え、**`a`** を押すと **Atlas** が開きます。世界中のインターネットラジオ局を点字/ASCII の 3D 地球儀で回しながら探せます。ドラッグで回転、ホイールで拡大、マーカーをクリックしてそのまま再生、**`r`** でランダムな国の放送局へひとっ飛び。画像プロトコルは不要です。

![東アジア側へ回転・拡大する Atlas 地球儀と放送局パネル](docs/media/atlas.gif)

*8秒プレビュー。* [27秒フル動画（無音）](docs/media/atlas.mp4) · [Atlas の使い方](MANUAL.ja.md#atlas-mode)

<a id="dj-gem"></a>

### DJ Gem とマスコット「モモリン」

**`Ctrl+R`** を押すと、いま聴いている曲に合わせて終わらないステーションが自動で続きます。なぜその曲が選ばれたか知りたいときは **`w`** を押してみてください。

*「雨の日に合うピアノ」「深夜コーディング用のプレイリスト作って」* のように自然な言葉で頼みたいときは、**設定 → DJ Gem** に任意の Gemini API キーを入れて **`g`**。空のチャット画面では点字マスコットの **モモリン** が大釜の横であなたのテーマ色に合わせて動きます（見るだけなら API キー不要）。

<p align="center">
  <img src="docs/media/dj-gem-momoring.gif" width="306" alt="DJ Gem 開始画面で大釜の横のモモリンが動くクローズアップ">
</p>

[DJ Gem とモモリンのガイド](MANUAL.ja.md#dj-gem)

### 好みにカスタマイズ: テーマ・アニメ・EQ・ローカルデッキ

- **14 テーマ + 40 種のターミナルアニメーション**: `Ctrl+K` からテーマをライブプレビューでき、34 の色ロールも編集可能。水槽、ASCII ドーナツ、花火、プラズマ、パイプなど 40 種の背景アニメーションで遊べます。
- **オーディオ & ミュージックビデオ**: プリセット付き 10 バンド EQ、出力デバイス選択、ラウドネス正規化、さらに **`v`** で小さな mpv ウィンドウに MV を表示できます。
- **ダウンロード & オフラインのローカルデッキ**: **`d`**（一覧全体は `Shift+D`）でジャケット・タグ付き `.m4a` を保存でき、ライブラリで **`Alt+Shift+L`** を押せばオフライン専用の **ローカルデッキ** と高速な `Ctrl+F` 検索が使えます。
- **どこからでも操作**: メディアキー、macOS コントロールセンター + `yututray` メニューバー版、Windows SMTC + トレイ版、Linux MPRIS、シェルからの `ytt -r`、ターミナル不要の `ytt daemon` まで対応。
- **軽快で省メモリ**: 数十ミリ秒で起動し、待機時は約 ~5 MiB（再生中 ~25–39 MiB）、バイナリも約 ~10 MiB。裸の Linux コンソールや古い SSH では CP437 **レトロモード** に切り替えられます。*（詳しい計測値は [Deep dive for technical minds](#deep-dive-for-technical-minds) にまとめています。）*

![ビギナーモードのヒントが開いたプレイヤー周囲の水槽アニメーション](docs/media/animations.gif)

<details>
<summary>追加スクリーンショット: オーディオ・EQ 設定と右クリックメニュー</summary>

<a href="docs/media/audio-output.png"><img src="docs/media/audio-output.png" width="620" alt="オーディオ出力・EQ プリセット・周波数スライダーを表示する再生設定"></a>

<a href="docs/media/context-menu.png"><img src="docs/media/context-menu.png" width="620" alt="再生・キュー追加・お気に入り・プレイリスト・ダウンロードを備えた検索結果の右クリックメニュー"></a>

</details>

---

## よく使うキー

アプリ内で **`?`** を押すと現在の全キー一覧を確認できます（**設定 → ホットキー** で変更可能）。

| キー | 動作 |
| --- | --- |
| `Space` · `,` / `.` | 再生 / 一時停止 · 前 / 次の曲 |
| `←` / `→` · `↑` / `↓` | シーク · 音量 |
| `Ctrl+K` | コマンドパレット（あいまい検索・ジャンプ・テーマのライブプレビュー） |
| `s` · `l` · `c` | 検索（`Tab` でカタログ切替） · ライブラリ · キュー |
| `x` · `r` · `b` | シャッフル · リピート · A-B ループ（`Alt+Shift+B` で解除） |
| `f` · `d` / `Shift+D` | 高評価 / 低評価 · 1 曲 / 一覧まとめてダウンロード |
| `Shift+L` · `z` / `Shift+Z` | 同期歌詞（行クリックでシーク） · タイミング ±0.1 秒調整 |
| `v` · `!` / `@` | MV ウィンドウ · 前 / 次のチャプター |
| `Ctrl+B` · `Shift+S` | ブックマーク・リスニング記録 · スリープタイマー |
| `Shift+B` | 下部プレイヤーバーの折りたたみ / 展開 |
| `Alt+Shift+R` · `a` | ラジオモード · Atlas 3D 地球儀（ラジオ内） |
| `Alt+Shift+L` | ローカルデッキ（ライブラリから） |
| `Ctrl+R` · `w` · `g` | 無限ストリーミング · おすすめ理由表示 · DJ Gem チャット |
| `o` · `?` · `Ctrl+Q` | 設定 · キーヘルプ · 終了 |

> **ヒント:** クリック、右クリックメニュー、ホイール音量調整、ドラッグ範囲選択が画面全体で使えます。ハングル 2 ボル式配列でも IME を切り替えずショートカットが効きます。

---

<a id="トラブルシューティング"></a>

## クイックトラブルシューティング

困ったらまず `ytt doctor` を実行してください（YouTube ストリームの失敗は `ytt doctor --verbose`、ターミナル機能確認は `ytt doctor terminal --json`）。

<a id="再生"></a>

| 症状 | まず試すこと |
| --- | --- |
| 再生できない / エラーになる | `ytt doctor` で `mpv`（macOS/Linux は 0.33 以降）と `yt-dlp` を確認してください。 |
| 昨日は動いたのに今日は失敗する | YouTube 側の変更かもしれません。`ytt tools update`（戻すなら `ytt tools use system`）を実行してください。 |
| 403 / 429 やストリーム拒否エラー | `ytt doctor --verbose` で Cookie と JS ランタイムを確認し、[PO Token Guide](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide) を参照してください。 |
| アルバムアートが出ない | 既定ではオフです。**設定 → 全般 → アルバムアート** をオンにして再起動してください。 |
| Apple Terminal / VS Code で画像が粗い | ネイティブ画像プロトコル非対応のため、halfblocks 表示が意図された動作です。 |
| 違うオーディオ機器から音が出る | **設定 → 再生 → オーディオ出力** から出力先を選んでください。 |

ターミナル・Spotify・スクロブル・OS 連携・DJ Gem・Atlas の詳しい症状表は下の Deep Dive と [マニュアル第 9 章](MANUAL.ja.md#chapter-9) にあります。解決しない場合は OS を添えて [Issue](https://github.com/Ochichan/Yututui/issues) を開いてください。

---

<a id="deep-dive-for-technical-minds"></a>
<a id="リファレンス"></a>

<details>
<summary><b>Deep dive for technical minds</b> — ベンチマーク・アーキテクチャ・CLI リファレンス・詳細設定</summary>

<br>

### ベンチマークとリソース使用量

100×30 の tmux ターミナル上で、空キュー待機時と 20 分ローカル WAV 無音再生時のプロセスツリー合計（`ytt`・guardian・`mpv`）を 8 秒安定化後に測定しました。CPU 100% は論理コア 1 基基準、ダーティメモリは macOS `vmmap` TOTAL DIRTY（2026-12-09）および Linux `smaps_rollup` `Private_Dirty + Shared_Dirty`（2026-12-05）です。

| マシン | 待機 CPU (%) | 再生 CPU (%) | 待機 dirty (MiB) | 再生 dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.165 | 2.815 | 4.45 | 39.47 |
| NixOS · Ryzen 5 7530U | 0.150 | 1.249 | 5.66 | 24.84 |
| NixOS · i5-1340P | 0.150 | 1.498 | 5.68 | 24.78 |

`ytt` は初回再生時に guardian と `mpv` をオンデマンド起動し、メディア解放後 30 秒の待機で終了するため、待機中は TUI プロセスのみ常駐します（macOS dirty 4.45 MiB、Ryzen 5 7530U RSS 34.57 MiB、i5-1340P RSS 31.70 MiB）。ヘッドレス設定、`--cache=auto`、ネットワークストリームの `--cache-secs=120` 上限、macOS アロケータ解放により、Mac 再生時の dirty RAM はローカル WAV 約 39 MiB、HTTP WAV 32.04 MiB（停止後 23.86 MiB）に収まります。macOS arm64 リリース版 `ytt` バイナリは機能を削らず 10.05 MiB（1.8.1 の 14.59 MiB 比 -31.1%、最適化前 `opt-level = 3` の 19.26 MiB 比 -47.8%）です。

<details>
<summary>起動・シーク・描画の詳細</summary>

起動時間の中央値（macOS 30 回・NixOS 10 回、tmux 起動から初回描画 / 初回キー応答まで、ms）:

| マシン | 新規プロファイル (ms) | データあり・空キャッシュ (ms) | データあり・再起動 (ms) |
| --- | ---: | ---: | ---: |
| macOS · M5 Pro | 44.0 / 60.8 (p95: 52.5 / 70.0) | 22.1 / 37.1 (p95: 26.1 / 41.6) | 22.7 / 37.2 (p95: 26.7 / 42.3) |
| NixOS · Ryzen 5 7530U | 16.5 / 22.2 | 12.7 / 18.9 | 12.8 / 19.0 |
| NixOS · i5-1340P | 48.7 / 59.0 | 37.6 / 48.7 | 37.9 / 48.2 |

macOS 内部トレースでは `first_draw` が新規 5.21 ms・データあり 6.60 ms となり、マルチプレクサ死活確認の先行並列化・halfblocks 専用端末の短絡・初回設定 `fsync` の初回描画後への遅延により、接続済み tmux 新規プロファイルの初回描画を 294.0 ms から 44.0 ms へ短縮しました。

ローカル再生・シーク中央値（無音出力、シーク・一時停止は 12-05 の 15 サイクル、macOS 待機後初回再生は 12-09 再計測）:

| マシン | 初回シーク (ms) | 再シーク (ms) | 一時停止 (ms) | 待機からの初回再生 (ms) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 1.55 | 32.94 | 1.81 | 295.1 (HTTP 274.9) |
| NixOS · Ryzen 5 7530U | 1.18 | 32.84 | 0.73 | 509.2 |
| NixOS · i5-1340P | 2.56 | 34.12 | 2.31 | 889.7 |

`mpv` 起動済みでは新しい曲が中央値 112–126 ms で 100 ms 再生位置に達します。`tui_render_perf`（macOS M5 Pro、21 シーン × 4,000 回）では 21 中 17 シーンが 1 フレームあたり `0` 回（`0 B`）のヒープ確保となり、総確保回数 -90.7%（1,339,144 → 124,467）、確保バイト数 -97.8%（222.74 MiB → 4.84 MiB）、p95 更新〜描画時間 24.0–44.2% 高速化を達成しました。

</details>

<details>
<summary>1.8.1 最適化前の基準値 &amp; 1.7.7 YouTube ストリーミング参考値</summary>

1.8.1 基準値（2026-12-04、ローカル WAV 無音出力）:

| マシン | 待機 CPU (%) | 再生 CPU (%) | 待機 dirty (MiB) | 再生 dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.157 | 1.701 | 47.01 | 303.25 |
| NixOS · Ryzen 5 7530U | 0.533 | 2.111 | 31.27 | 67.54 |
| NixOS · i5-1340P | 0.367 | 1.778 | 31.08 | 67.06 |

計測方法と生 CSV は [1.8.1 測定レポートとサンプル](docs/performance/1.8.1/README.md) を参照してください。

1.7.7 YouTube ストリーミング参考値（2026-09-30、100×30、アート・アニメ無効、`8QPyFlJNmus` + Streaming ON、無音出力。機器・OS 固有指標のため OS 順位比較ではありません）:

| OS | 状態 | TUI CPU % | TUI DIRTY / WS MiB | ツリー CPU % | ツリー DIRTY / WS MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| macOS (M5 Pro) | Idle | 0.078 | 6.56 | 0.100 | 47.39 |
| macOS (M5 Pro) | 再生 + Streaming | 0.222 | 22.27 | 1.730 | 192.57 |
| Debian (Ryzen 5 7530U) | Idle | 0.267 | 10.12 | 0.372 | 26.96 |
| Debian (Ryzen 5 7530U) | 再生 + Streaming | 0.422 | 12.50 | 2.350 | 54.90 |
| Windows (i5-1340P) | Idle | 0.427 | 4.04 | 0.514 | 16.86 |
| Windows (i5-1340P) | 再生 + Streaming | 0.800 | 5.51 | 3.834 | 37.80 |

</details>

---

### プロセス保護、InnerTube とターミナル寿命検知

- **高速なストリーム解決**: 匿名の YouTube Music/動画検索とストリーム解決はまず直接 InnerTube クライアントを試し（メモリ内キャッシュ・失敗クールダウン付き）、Cookie・PO トークン・明示的な `--ytdl-format` が必要な場合だけ自動で `yt-dlp` にフォールバックします。
- **孤児 `mpv` の防止**: `ytt` は全 OS で heartbeat を監視する非公開 guardian 経由で `mpv` を起動します。macOS・Linux は継承 `fd://` IPC lease（`mpv ≥ 0.33` 必須）、Linux は `PR_SET_PDEATHSIG`、Windows は kill-on-close Job Object を併用します。対話型 TUI は初回再生時に `mpv` を遅延起動して 30 秒待機後に終了し、`ytt daemon` も再生要求まで待機 `mpv` を持ちません。
- **ターミナル寿命検知**: Unix TUI は直接/conmon PTY や対応する `tmux`・`masil`・GNU `screen`・`Zellij` クライアントの喪失を検知して終了します（曖昧な照会は独立した 2 回の失敗でのみ終了）。保持型 ConPTY / tmux-control broker や同種マルチプレクサのネスト環境では `ytt daemon` やホスト側 supervisor を使ってください。詳細: [docs/terminal-compatibility.md](docs/terminal-compatibility.md)。
- **共通コア**: `PositionClock`、SponsorBlock スキップ判定、クロスフェード制御、A-B ループ状態は `crates/yututui-core` に集約し、TUI とデーモンで同一ルールを共有します。

---

### ダウンロード検証（チェックサム & provenance）

すべてのリリースに `checksums.txt`（SHA-256）と GitHub ビルド provenance attestation が付きます:

```sh
# main ではなく最新リリースに固定したインストーラを実行:
curl -fsSL https://github.com/Ochichan/Yututui/releases/latest/download/install.sh | bash

# チェックサム確認（成果物と checksums.txt を同じフォルダに置いて）:
sha256sum -c --ignore-missing checksums.txt        # macOS: shasum -a 256 -c

# GitHub ビルド provenance 検証（GitHub CLI）:
gh attestation verify yututui-linux-x64.tar.gz --repo Ochichan/Yututui
```

---

### トレイ補助アプリ (`yututray`, macOS / Windows)

macOS と Windows リリースにはネイティブのメニューバー / 通知領域ミニプレイヤー `yututray` が同梱されます。

| チャンネル | 同梱されるもの | トレイ起動 |
| --- | --- | --- |
| macOS Homebrew | `ytt`, `yututray`, 補助ツール | `yututray --background` |
| Windows Scoop | `ytt.exe`, `yututray.exe`, 補助ツール, スタートメニューショートカット | `yututray --background` または **YuTuTray!** |
| 直接インストーラ / ソーススクリプト | `ytt`（macOS/Windows は `yututray` 同梱） | `yututray --background` |
| Linux | MPRIS 連携入りの `ytt` | 別トレイアプリなし |

ログイン時起動は任意です（`yututray --install-startup`）。`yututray --background` はトレイ専用、`--mini` はミニプレイヤーを開きます（起動中の再実行では既存インスタンスのミニプレイヤーを表示）。ピン留めなしはポップオーバー動作、ピン留め時は最前面固定とモニター相対位置復元を行います。

---

### リモート操作 (`ytt -r`)、ヘッドレスデーモン & `ytt deck`

同一マシンの現在ユーザー専用 Unix ソケット / Windows 名前付きパイプで実行中の `ytt` / `ytt daemon` を操作します（LAN/HTTP リモートではありません）:

```sh
ytt -r pp                         # 再生 / 一時停止（別名: toggle, play, pause）
ytt -r next / prev                # 曲移動
ytt -r volume 40                  # 音量指定（up / down も可）
ytt -r seek-to 90                 # 1:30 へジャンプ
ytt -r ab-loop [cycle|a|b|clear]  # A-B ループ制御
ytt -r chapter next               # 次のチャプター（prev も可）
ytt -r streaming on               # 無限ストリーミング: on / off / toggle
ytt -r play "lofi"                # デーモン: 検索して先頭を再生
ytt -r status [--json]            # 現在の再生状態
ytt -r info                       # owner 種別・プロトコル・機能一覧
ytt -r queue-list / queue-play 2  # 1 始まりのキュー一覧・再生
ytt -r settings-show              # 機密を含まない設定要約
ytt -r watch [--json] [all]       # リアルタイム Protocol v8 NDJSON ストリーム

ytt daemon start [--resume]       # ターミナル不要のバックグラウンド再生
ytt daemon stop                   # デーモン停止と mpv 回収

ytt deck [--no-art] [--no-visualizer] [--no-auto-start] [--resume] [--theme <preset>]
```

`ytt` を二度起動しても重複プレイヤーは開きません（必要なら `ytt --new-instance`）。i3/sway のメディアキー例: `bindsym XF86AudioPlay exec ytt -r pp`。全オプションは `ytt -r --help`、`ytt daemon --help`、`ytt deck --help`。

---

### スクロブル、Spotify 移行、Cookie、`yt-dlp`、同期、音楽サーバー

<details>
<summary><b>スクロブル (Last.fm / ListenBrainz)</b></summary>

標準の半曲/4分ルールに従い、高評価を Last.fm love と同期します。未送信分は `scrobble-queue.jsonl` に保存して再送でき、TUI とデーモンの両方で動作します。

- **Last.fm**: **設定 → アカウント** または `ytt auth lastfm`（自前ビルドは `config.json` の `scrobble.lastfm.api_key` / `api_secret` で設定可）。
- **ListenBrainz**: **設定 → アカウント** に [ユーザートークン](https://listenbrainz.org/settings/) を入力または `ytt auth listenbrainz <token>`（セルフホスト: `scrobble.listenbrainz.api_url`）。

</details>

<details>
<summary><b>Spotify インポート / エクスポート</b></summary>

```sh
ytt auth spotify --client-id <YOUR-CLIENT-ID>   # 初回 PKCE 接続（シークレット不要）
ytt transfer import <spotify-url-or-id>          # → 新規 YTM プレイリスト
ytt transfer import liked --to likes             # Spotify いいね → YTM 高評価（順序維持）
ytt transfer import <url> --to local:Name        # → ローカルライブラリ（YTM Cookie 不要）
ytt transfer import <url> --media music-video    # → 公式系 MV プレイリスト
ytt transfer import <url> --policy strict        # 確認重視の厳格マッチング
ytt transfer export ytm:<id> --to spotify        # 作成/追記（非破壊）
ytt transfer export ytm:<id> --to spotify:<22-char-id> --sync --dry-run
                                                  # 破壊的完全ミラーの事前確認
ytt transfer backup --dir ~/music-backup --csv   # 全 YTM プレイリストのバックアップ
ytt transfer resume <job-id>                     # 中断・制限後の再開
```

アプリ内では **設定 → アカウント → Spotify からインポート…** から実行できます。Spotify Developer Dashboard の手順（`http://127.0.0.1:9271/callback`、Web API、[2026 年 Dev Mode 規則](https://developer.spotify.com/documentation/web-api/tutorials/february-2026-migration-guide) に基づく User Management 許可リスト）は [マニュアル第 5 章](MANUAL.ja.md#chapter-5) を参照してください。

</details>

<details>
<summary><b>サインイン Cookie とファイル保存先</b></summary>

- **YouTube アクセス & Cookie（任意）**: PO トークンプラグインは yt-dlp の [PO Token Guide](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide) を参照してください（`ytt doctor --verbose` が読み込みディレクトリを表示。yt-dlp の YouTube OAuth ログインは現在動作しません）。アカウント必須コンテンツは Netscape 形式の Cookie を `~/Music/yututui/cookies.txt`（Windows: `%USERPROFILE%\Music\yututui\cookies.txt`）に保存し、パスワード同等に管理してください。
- **設定とデータ**: `~/Library/Application Support/yututui/config.json` (macOS) · `~/.config/yututui/config.json` (Linux) · `%APPDATA%\yututui\config.json` (Windows)。同じフォルダに `playlists.json`、`scrobble-queue.jsonl`、`transfers/` が置かれます。
- **ダウンロード先**: `~/Music/yututui`（**Download dir** 設定または `YTM_DOWNLOAD_DIR` で変更）。`GEMINI_API_KEY` と `YTM_DOWNLOAD_DIR` は起動時に保存設定より優先されます。

</details>

<details>
<summary><b>yt-dlp の選択 (<code>ytt tools</code>)</b></summary>

`ytt` は SHA-256 検証済みの管理版 `yt-dlp` を保持し、管理版とシステム `PATH` の新しい方を自動選択します。

```sh
ytt tools status --why        # 実際の選択と候補を表示
ytt tools update              # 管理版を更新
ytt tools use system          # 管理版を無視し PATH を使用
ytt tools use managed         # 管理版に固定
ytt tools use /path/to/yt-dlp # 特定バイナリに固定
ytt tools unpin               # 自動選択に戻す
```

`YTM_YTDLP` が最優先です。アプリがパースする `yt-dlp` 呼び出しは既定でユーザー設定ファイルを無視します（`YTM_YTDLP_USER_CONFIG=1` で有効化可。mpv の `ytdl_hook` は常に設定を反映）。

</details>

<details>
<summary><b>WebDAV 暗号化同期 (<code>ytt sync</code>)</b></summary>

お気に入り・履歴・プレイリスト・嗜好シグナル・リスニング記録を WebDAV（Nextcloud / ownCloud / NAS）経由で端末間エンドツーエンド暗号化同期します。既定はオフ、loopback 以外は HTTPS 必須、カスタム CA（PEM）ピン留め対応。

```sh
ytt sync setup | status [--json] | now
ytt sync pair create | pair join <CODE> | pair join --resume | pair cancel
ytt sync devices [--json] | revoke <DEVICE_ID> | recovery export --to <DIR> | audit [--json]
```

リカバリーキットは別媒体に保管し、承認済み端末を最低 1 台残してください。アプリ内は **設定（`o`）→ 同期**、詳細は [マニュアル第 7 章](MANUAL.ja.md#chapter-7)。

</details>

<details>
<summary><b>自分の音楽サーバー — OpenSubsonic / Navidrome (<code>ytt server</code>)</b></summary>

```sh
ytt server setup | status [--json] | remove
ytt server scrobbles list [--json] | retry <OPAQUE_ID> | mark-sent <OPAQUE_ID>
ytt server playlists pending [--json] | abandon <LOCAL_PLAYLIST_ID>
ytt server history enable --experimental | disable
```

パスワードと API キーは非表示入力で受け取り、リクエストごとの salted トークンで認証します。アプリ内は **設定（`o`）→ 音楽サーバー**（[マニュアル第 8 章](MANUAL.ja.md#chapter-8)）。

</details>

<details>
<summary><b>個人データのエクスポート・インポート (<code>ytt data</code>)</b></summary>

```sh
ytt data export [--to DIR] [--schema 1|2|3]   # 所有者専用 JSON（非暗号化。機密・パス・音源は除外）
ytt data import <FILE> [--apply]              # 既定はプレビュー。--apply で因果順マージ
```

スキーマの違いと実行中オーナーのロック規則は [マニュアル第 6 章](MANUAL.ja.md#chapter-6) を参照してください。

</details>

---

### 詳細トラブルシューティング

<details>
<summary><b>表示・ターミナル・Spotify・アカウント・その他の症状</b></summary>

| 項目 | 症状 | 対処 |
| --- | --- | --- |
| **導入** | `ytt: command not found` | 新しいターミナルを開くか、インストーラが表示した `PATH` 行を追加してください。 |
| **ターミナル** | liveness エラーで TUI が終了 | `ytt doctor terminal --json` で failure class / stage を確認。端末終了後も再生を続けるには `ytt daemon` を使います（[詳細](docs/terminal-compatibility.md#terminal-lifetime-detection)）。 |
| **ターミナル** | `Ctrl+Backspace` が `Ctrl+H` になる | 直接接続の対応端末では厳密なプロトコルをネゴシエートし、レガシ/マルチプレクサでは既定バインド中に `^H` を安全な単語削除へ予約します（[詳細](docs/terminal-compatibility.md#keyboard-input-modes)）。 |
| **ターミナル** | 裸の Linux TTY / 古い SSH で崩れる | **設定 → グラフィック → レトロモード** で CP437 + ASCII アートになります。 |
| **動画** | SSH / 裸の TTY で `v` が反応しない | MV オーバーレイは `mpv` GUI ウィンドウのためデスクトップセッションが必要です。 |
| **Spotify** | HTTP 403 / 許可リスト未登録 | Spotify Dashboard の *User Management* に自分のアカウントを追加し Client ID を確認してください。 |
| **Spotify** | `INVALID_CLIENT` / リダイレクト不一致 | `http://127.0.0.1:9271/callback` と完全一致が必要です（`localhost` 不可、末尾スラッシュ不可）。 |
| **Spotify** | ポート `9271` 競合 / SSH でブラウザが開かない | `config.json` の `spotify.redirect_port` と Dashboard を合わせて変更。ヘッドレス環境は `spotify_auth_url.txt` の URL を利用。 |
| **Spotify** | 「YouTube Music Cookie が必要」エラー | YTM プレイリスト/高評価への書き込み時のみ必要です。`--to local:Name` は不要です。 |
| **アカウント** | スクロブルが反映されない | **設定 → アカウント** を確認し、`ytt daemon` を再起動してください。 |
| **OS 連携** | フライアウト未表示 / 二重表示 | **設定 → 再生 → OS メディアコントロール** を確認して 1 曲再生。`ytt register-media-identity` を実行（`mpv ≥ 0.39` は重複を自動抑止）。 |
| **DJ Gem** | 応答しない / モモリンが動かない | Gemini API キーと **DJ Gem チャット** を確認（`GEMINI_API_KEY` 優先）。モモリンは空チャット画面でキュー曲再生中かつアニメーション有効（`A`）時に動きます。 |
| **Atlas** | 開かない / パネルが出ない | 広めのターミナルでラジオモード（`Alt+Shift+R`）→ `a`、パネルは `Tab`。 |
| **キー** | バインドが崩れた | **設定 → 全般 → キー設定をリセット**。 |

</details>

</details>

---

## セキュリティ、謝辞 & ライセンス

- **セキュリティ**: 脆弱性は公開 issue ではなく [GitHub の非公開脆弱性報告](https://github.com/Ochichan/Yututui/security/advisories/new) からお知らせください。対応バージョンと検証手順は [SECURITY.md](SECURITY.md) にあります。
- **謝辞**: テストとバグ報告にご協力いただいた [@ZZNN75](https://github.com/ZZNN75) さんに感謝します。
- **ライセンス & クレジット**: [MIT](LICENSE)。Atlas 地球儀の海岸線は [Natural Earth](https://www.naturalearthdata.com/)（パブリックドメイン）の [omarchy-radio-atlas](https://github.com/AksharP5/omarchy-radio-atlas)（MIT）ポリゴンを使用、局リストは [Radio Browser](https://www.radio-browser.info/) から取得しています。
