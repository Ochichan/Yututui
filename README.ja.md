<p align="center">
  <img src="assets/icons/yututui-mark.svg" width="120" alt="YuTuTui! mark">
</p>

# YuTuTui!

[English](README.md) · [한국어](README.ko.md) · **日本語**

[![Release](https://img.shields.io/github/v/release/Ochichan/Yututui)](https://github.com/Ochichan/Yututui/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/Ochichan/Yututui/ci-pr.yml?branch=main&label=CI)](https://github.com/Ochichan/Yututui/actions/workflows/ci-pr.yml)
[![Downloads](https://img.shields.io/github/downloads/Ochichan/Yututui/total?color=f6c177)](https://github.com/Ochichan/Yututui/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-8aadf4.svg)](LICENSE)

YuTuTui! は YouTube Music と複数のカタログに対応したターミナル音楽プレイヤーです。キーボードやマウスで曲の検索、再生、キューの管理ができます。`ytt` で起動します。Rust と ratatui で実装し、MIT ライセンスで公開しています。

[Atlas の地球儀](#atlas-mode) · [DJ Gem とモモリン](#dj-gem) · [やさしいマニュアル](MANUAL.ja.md)

![中央のアルバムアートと下部の再生コントロールを備えたプレイヤー](docs/media/hero.gif)

[プレイヤーの静止画を見る](docs/media/player.png)

### [ライブデモと機能ツアー](https://ochichan.github.io/Yututui/)

[マニュアル](MANUAL.ja.md)では、音楽再生、ラジオと Atlas、DJ Gem、ローカルファイル、Spotify インポートの使い方を説明しています。

---

## インストール

パッケージマネージャのコマンド（brew、scoop、nix、yay）は `ytt` と補助ツール（mpv、yt-dlp、ffmpeg）を
**一度に**まとめて入れます。直接インストーラとソースビルドは `ytt` のみを入れ、補助ツールは
確認して足りないものを案内します。

| OS | 一行でOK |
| --- | --- |
| **macOS** | `brew install Ochichan/tap/yututui` |
| **Windows** | `scoop bucket add extras; scoop bucket add yututui https://github.com/Ochichan/scoop-bucket; scoop install yututui` |
| **Linux**、任意のディストロ、[Nix](https://nixos.org/download) | `nix run github:Ochichan/Yututui` |
| **Linux**、Arch | `yay -S yututui-bin` |
| **Linux**、その他 | 下のインストーラを実行 |
| **ソースからビルド** | `./install.sh --build`（[Rust](https://rustup.rs) が必要） |

```sh
curl -fsSL https://raw.githubusercontent.com/Ochichan/Yututui/main/install.sh | bash
```

Windows 直接インストーラ:

```powershell
irm https://raw.githubusercontent.com/Ochichan/Yututui/main/install.ps1 | iex
```

<details>
<summary><b>ダウンロードを検証する</b> <i>（任意）</i></summary>

すべてのリリースに `checksums.txt`（SHA-256）と GitHub のビルド provenance attestation が付きます。
動いているブランチ（main）ではなく最新リリースに固定したインストーラも使えます:

```sh
curl -fsSL https://github.com/Ochichan/Yututui/releases/latest/download/install.sh | bash

# チェックサム（成果物と checksums.txt を同じフォルダに置いて）:
sha256sum -c --ignore-missing checksums.txt        # macOS: shasum -a 256 -c

# Provenance: このリポジトリのリリースワークフローが作った成果物か確認 (GitHub CLI):
gh attestation verify yututui-linux-x64.tar.gz --repo Ochichan/Yututui
```

</details>

Windows ではスタートメニューの **YuTuTui!** を選んでください。Tray 補助アプリが
Windows Terminal を開いて `ytt` を起動し、Tray アイコンの右クリックメニューにも
**Open Player** があります。`ytt.exe` の直接ダブルクリックにも対応し、終了後も
コンソールが残るためエラーを読めます。macOS のメニューバー版にも同じ
**Open Player** 操作があります。Linux には Tray 補助アプリがありません。ターミナルから
`ytt` を実行するか、そのコマンド用のデスクトップランチャーを作ってください。

`ytt` でプレイヤーを起動します。必要なツールや設定に問題がある場合は `ytt doctor` で確認してください。詳細は[トラブルシューティング](#トラブルシューティング)を参照してください。

<details>
<summary><b>Tray 補助アプリ (macOS / Windows)</b></summary>

macOS と Windows のリリースには、メニューバー / 通知領域のミニプレイヤー `yututray` が含まれます。

| チャンネル | インストールされるもの | Tray の起動 |
| --- | --- | --- |
| macOS Homebrew | `ytt`, `yututray`, ランタイムツール | `yututray --background` |
| Windows Scoop | `ytt.exe`, `yututray.exe`, ランタイムツール, スタートメニューショートカット | `yututray --background` または **YuTuTray!** |
| 直接インストーラ / ソースビルドスクリプト | `ytt`; macOS/Windows では `yututray` も同梱 | `yututray --background` |
| Linux | MPRIS メディア連携入りの `ytt` | 別の tray アプリはなし |

ログイン時の自動起動は任意です: `yututray --install-startup`。

`yututray` と `yututray --background` は Tray 専用で起動し、`--mini` はネイティブのミニプレイヤーを開きます。起動中にもう一度 `yututray` を実行すると、2 つ目の Tray アイコンを作らず、既存インスタンスのミニプレイヤーを開きます。Windows では左クリックがミニプレイヤーをトグルし、右クリックがメニューを開きます。macOS ではメニューバーのアイコンをクリックするとメニューが開き、**Show Mini Player** でミニプレイヤーを開きます。

固定していないミニプレイヤーはポップオーバーのように振る舞い、フォーカスが離れると隠れます。固定すると常に表示・常に最前面になり、モニター基準の位置も復元されます。Tray 専用とミニ専用のモードはタスクバー/Dock とアプリスイッチャーに出ません。

</details>

### 再生ツール

YuTuTui! は再生に **mpv**、検索とストリーム解決に **yt-dlp**、ダウンロードの
後処理に **ffmpeg** を使います。パッケージ版にはすべて含まれます。直接導入や
ソースビルドで不足している場合は、OS 向けコマンドのコピー、セットアップガイド、
**再確認**ボタンを備えた案内カードを表示します。詳しい診断には `ytt doctor` を
使ってください。macOS と Linux では **mpv 0.33 以降**が必要です。

`ytt` は非公開の guardian プロセス経由で mpv を起動し、guardian は `ytt` が終了すると
mpv も終了させます。guardian はすべての OS で `ytt` の heartbeat を監視します。macOS と
Linux はさらに mpv に継承 `fd://` IPC lease を渡し、Linux は `PR_SET_PDEATHSIG` を追加し、
Windows は close 時終了の Job Object を使います。対話型 TUI は初回再生をすぐ始められるよう
起動時に guardian と mpv をあらかじめ起動し、5 分間の待機後に終了して必要時に再起動します。
一方、headless デーモンは再生が要求されるまで mpv を起動しません。

Unix TUI はターミナルがなくなると終了します。対象は直接/conmon PTY と、対応する tmux、
screen、Zellij クライアントです。multiplexer 照会が失敗するか応答が曖昧な場合は、二回目の
失敗でのみ終了します。Windows では通常の console control event に対応します。維持された
ConPTY や tmux-control broker の背後での detach、そして tmux・screen・Zellij が同じ種類の
セッション内にネストされた場合の detach は、クライアント内部から検出できません。これらの
場合は `ytt daemon` またはホスト側の supervisor を使ってください。詳細は
[ターミナル互換性](docs/terminal-compatibility.md#terminal-lifetime-detection)を参照してください。

## クイックスタート

```sh
ytt
```

新しいプロファイルの初回起動では、10 秒間 **検索** の場所を案内します。表示された
検索キー（通常は `s`）を押すか **検索** をクリックしてください。一度完了すれば、
次回からは表示されません。

1. **`s`** を押して、曲名を入力し、**`Enter`**。
2. **`↑`/`↓`** で移動して **`Enter`** で再生。
3. いつでも **`?`** を押せば、常に最新の全キー一覧が出ます。

設定 → 全般で **ビギナーモード** を有効にすると、次回の起動で9ステップの案内が始まります。最初に English、한국어、日本語から UI 言語を選びます。各モードの操作は[マニュアル](MANUAL.ja.md)にあります。

<details>
<summary>ビギナーモードの案内を見る</summary>

![ビギナーモードの最初のステップで UI 言語を選ぶ画面](docs/media/onboarding.png)

</details>

## リソース使用量

### ローカル再生（1.8.1 以降の最適化後）

100×30 の tmux ターミナル上で空キュー待機時と20分のローカル WAV 無音再生時のプロセスツリー合計（`ytt`・guardian・mpv）を、各状態で8秒安定化した後に測定しました。CPU 使用率は論理コア1個を 100% とし、ダーティメモリは macOS `vmmap` の TOTAL DIRTY（2026年12月9日計測）と Linux `smaps_rollup` の `Private_Dirty + Shared_Dirty`（2026年12月5日計測）を使っています。

| マシン | 待機時 CPU (%) | 再生時 CPU (%) | 待機時ダーティメモリ (MiB) | 再生時ダーティメモリ (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.165 | 2.815 | 4.45 | 39.47 |
| NixOS · Ryzen 5 7530U | 0.150 | 1.249 | 5.66 | 24.84 |
| NixOS · i5-1340P | 0.150 | 1.498 | 5.68 | 24.78 |

`ytt` は初回再生時に guardian と mpv をオンデマンド起動し、メディア解放後 30 秒の待機で自動終了するため、待機中は TUI プロセスのみが常駐します（macOS ダーティ 4.45 MiB、Ryzen 5 7530U RSS 34.57 MiB、i5-1340P RSS 31.70 MiB）。ヘッドレスオーディオ設定、`--cache=auto`、ネットワークストリームの `--cache-secs=120` 上限、macOS アロケータ解放により、Mac 再生時のダーティメモリは 300〜500 MiB へ膨らまず、ローカル WAV で 39 MiB 前後、HTTP WAV で 32.04 MiB（停止後 23.86 MiB）に収まります。macOS arm64 リリース版 `ytt` バイナリも機能を削らず 10.05 MiB（10,541,744 バイト）となり、1.8.1（14.59 MiB）比 31.1%、最適化前の `opt-level = 3` ビルド（19.26 MiB）比 47.8% 縮小しました。

<details>
<summary>起動・シーク・描画の詳細</summary>

起動時間の中央値（各条件 macOS 30回・NixOS 10回、tmux 起動から初回描画 / 初回キー応答まで、ms）：

| マシン | 新規プロファイル (ms) | データあり・空キャッシュ (ms) | データあり・再起動 (ms) |
| --- | ---: | ---: | ---: |
| macOS · M5 Pro | 44.0 / 60.8 (p95: 52.5 / 70.0) | 22.1 / 37.1 (p95: 26.1 / 41.6) | 22.7 / 37.2 (p95: 26.7 / 42.3) |
| NixOS · Ryzen 5 7530U | 16.5 / 22.2 | 12.7 / 18.9 | 12.8 / 19.0 |
| NixOS · i5-1340P | 48.7 / 59.0 | 37.6 / 48.7 | 37.9 / 48.2 |

macOS の内部起動トレースでは、新規プロファイルで `first_draw` が 5.21 ms、データありプロファイルで 6.60 ms でした（1.8.1 の 227.1 / 152.8 ms および 12月5日計測の 14.2〜20.5 ms から短縮。tmux クライアント確認の先行並列化、halfblocks 専用ターミナルの即時短絡、初回デフォルト設定 `fsync` の初回描画後への遅延により、接続済み tmux での新規プロファイル初回描画も `main` の 294.0 ms から 44.0 ms へ短縮）。

ローカル再生とシークの中央値（無音出力。シーク・一時停止は12月5日の15サイクル計測、macOS の待機からの初回再生は12月9日に再計測）：

| マシン | 初回シーク (ms) | 再シーク (ms) | 一時停止 (ms) | 待機からの初回再生 (ms) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 1.55 | 32.94 | 1.81 | 295.1 (HTTP 274.9) |
| NixOS · Ryzen 5 7530U | 1.18 | 32.84 | 0.73 | 509.2 |
| NixOS · i5-1340P | 2.56 | 34.12 | 2.31 | 889.7 |

待機状態からの初回再生では、guardian と mpv の起動コストが1回かかります（30 秒間の待機終了後に再再生する場合も同様）。mpv が起動済みの状態では、新しい曲が中央値 112〜126 ms で 100 ms の再生位置に到達します。

`tui_render_perf`（macOS M5 Pro、21シーン × 4,000回描画）では、プレイヤー・検索・ライブラリ・DJ Gem・リデューサ入力・キャンバス各種・半アニメーション4種・空のローカルデッキの計 21 中 17 シーンで1フレームあたりのヒープ確保が `0` 回（`0 B`）になりました。全21シーン合計の確保回数は 90.7% 減（1,339,144 → 124,467）、確保バイト数は 97.8% 減（222.74 MiB → 4.84 MiB）、p95 更新〜描画時間は全ケースで 24.0〜44.2% 高速化し、バッファ・スタイル・ヒットマップのダイジェスト21件はすべて一致しています。

</details>

<details>
<summary>1.8.1 最適化前の基準値（2026年12月4日）</summary>

空のキューでの待機時とローカル WAV 無音再生時の各試行中央値です（CPU 使用率は論理コア1個を100%とします）：

| マシン | 待機時 CPU (%) | 再生時 CPU (%) | 待機時ダーティメモリ (MiB) | 再生時ダーティメモリ (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.157 | 1.701 | 47.01 | 303.25 |
| NixOS · Ryzen 5 7530U | 0.533 | 2.111 | 31.27 | 67.54 |
| NixOS · i5-1340P | 0.367 | 1.778 | 31.08 | 67.06 |

起動時間、シーク応答時間、OS ごとのメモリ測定方法は [1.8.1 測定レポートとサンプル](docs/performance/1.8.1/README.md) を参照してください。

</details>

<details>
<summary>1.7.7 YouTube ストリーミング参考測定（2026年9月30日）</summary>

公式 `ytt` 1.7.7 バイナリ、100×30 ターミナルで測定（アルバムアート・アニメーション無効、30 秒安定化後に約 60 秒間を 1 Hz で計測 × 3 回、YouTube Music ストリーム `8QPyFlJNmus` + Streaming ON、無音出力）。最初の表は `ytt` TUI 単体、次の表は guardian と mpv を含みます。メモリは OS 固有の指標（macOS `vmmap` DIRTY、Linux `Private_Dirty + Shared_Dirty`、Windows private working set）であり、異なる機器の比較は OS の効率順位を示すものではありません。

| OS | 状態 | CPU % | RSS MiB | DIRTY / private WS MiB |
| --- | --- | ---: | ---: | ---: |
| macOS (M5 Pro) | Idle | 0.078 | 23.36 | 6.56 |
| macOS (M5 Pro) | 再生 + Streaming ON | 0.222 | 50.77 | 22.27 |
| Debian (Ryzen 5 7530U) | Idle | 0.267 | 30.67 | 10.12 |
| Debian (Ryzen 5 7530U) | 再生 + Streaming ON | 0.422 | 33.80 | 12.50 |
| Windows (i5-1340P) | Idle | 0.427 | 20.84 | 4.04 |
| Windows (i5-1340P) | 再生 + Streaming ON | 0.800 | 28.32 | 5.51 |

guardian と mpv を含む値:

| OS | 状態 | CPU % | RSS MiB | DIRTY / private WS MiB |
| --- | --- | ---: | ---: | ---: |
| macOS (M5 Pro) | Idle | 0.100 | 141.06 | 47.39 |
| macOS (M5 Pro) | 再生 + Streaming ON | 1.730 | 312.55 | 192.57 |
| Debian (Ryzen 5 7530U) | Idle | 0.372 | 93.74 | 26.96 |
| Debian (Ryzen 5 7530U) | 再生 + Streaming ON | 2.350 | 133.56 | 54.90 |
| Windows (i5-1340P) | Idle | 0.514 | 57.36 | 16.86 |
| Windows (i5-1340P) | 再生 + Streaming ON | 3.834 | 91.07 | 37.80 |

</details>

## ツアー

以下で主なモードを見たり、**[インタラクティブな機能ツアー](https://ochichan.github.io/Yututui/)** を試したりできます。

### アルバムアートと同期歌詞

プレイヤーは Kitty、Sixel、iTerm2 の画像プロトコルを自動検出してアルバムアートを描きます。設定で Standard、High、Original の画質を選べます。

**`Shift+L`** でアートの下に同期歌詞を表示します。見えている歌詞の行をクリックすると、その時点へ移動します。**`z`** と **`Shift+Z`** で歌詞を0.1秒ずつ早めたり遅らせたりできます。歌詞を読み込むと **`[ − 0.0s + ]`** の調整ボタンが3秒間表示され、**`[±]`** に折りたたまれます。ハンドルをクリックすると、調整ボタンが再び3秒間開きます。

**設定 → 再生 → 音楽以外の区間をスキップ**は、[SponsorBlock](https://sponsor.ajay.app/) のデータ (CC BY-NC-SA 4.0) を使って YouTube の曲のトークなど音楽以外の区間をスキップします。既定ではオフです。送信する内容とスキップの条件は[マニュアル](MANUAL.ja.md#skip-non-music)にあります。

再生コントロールは各画面の下部に表示され、**`Shift+B`** で折りたためます。設定では従来の上部配置も選べます。アルバムアートは残りの空間の中央に表示されます。ウィンドウが約32×14より小さくなるとミニプレイヤーに切り替わり、広げると全体のレイアウトに戻ります。

### カタログは七つ、検索窓は一つ

検索で **`Tab`** を押すと YouTube Music、SoundCloud、Audius、Jamendo、Internet Archive、Radio Browser、そして OpenSubsonic 音楽サーバーを行き来できます。全部まとめても可、結果には `[SRC]` タグ付き。

![カタログ選択メニューを開いた検索結果](docs/media/sources.png)

### ラジオモード

**`Alt+Shift+R`** でアプリがインターネットラジオのチューナーになります。局のお気に入りと視聴履歴は音楽と別管理です。**`i`** は局が配信する曲情報を表示する機能で、Gemini キーは不要です。曲が識別されれば、カード内の **`f`** で音楽のお気に入りに保存できます。局が曲情報を送っていない場合、曲名は表示できません。

<a id="atlas-mode"></a>

### Atlas モード

ラジオモードで **`a`** を押すと、地球儀の上で局を探せます。ドラッグで回転、ホイールでズーム、局のマーカーをクリックして再生。国を選んで局の一覧を開くこともできます。横のパネルでは世界の局・お気に入り・最近の視聴を切り替えられます。

![東アジアへ回転・ズームする Atlas の地球儀と横のラジオ局パネル](docs/media/atlas.gif)

*画面録画からの8秒プレビュー。* [27秒の全編を見る（音声なし）](docs/media/atlas.mp4) · [Atlas の操作と設定](MANUAL.ja.md#atlas-mode)

点字または ASCII 文字で描くため、ターミナルの画像プロトコルは不要です。**`/`** で検索、**`Tab`** で地球儀とパネルを切り替え、**`q`** で閉じます。ウィンドウを広げると、地球儀と局の一覧を一緒に見やすくなります。

### DJ Gem ストリーミング

**`Ctrl+R`** は、いま聴いている曲を軸にした果てしないステーションを作ります。おすすめ曲にはキューと Now Playing の横にクリック可能な **`?`** が付きます。キューを開いた状態で **`w`** を押すと選択中の行を、それ以外の場所では現在の曲を説明します。カードにはおすすめの出典が常に表示され、DJ Gem が提供した場合はその役割・平易な理由・確信度も加わります。モデル詳細なしで選ばれた曲は出典のみ表示されます。

<a id="dj-gem"></a>

### DJ Gem アシスタント *（任意）*

**`g`** を押して言葉で頼むだけ: *「lo-fi をかけて」「雨の日プレイリストを作って」*。**設定 → DJ Gem** に Gemini API キーを入力し、**DJ Gemチャット** をオンにします。音楽の検索・再生、ラジオ、Atlas は Gemini キーなしで使えます。

モモリンは DJ Gem の空のチャット画面に表示される点字マスコットです。音楽の再生中に動き、選んだテーマの色を使います。

<p align="center">
  <img src="docs/media/dj-gem-momoring.gif" width="306" alt="DJ Gem の開始画面で釜の隣にいるモモリンが動く様子の拡大映像">
</p>

*マスコットの3秒間の拡大録画。* [設定・チャット・アニメーションの使い方](MANUAL.ja.md#dj-gem)。

### ミュージックビデオ

**`v`** で小さな mpv ウィンドウに MV が浮かびます。*動画の自動連続再生*をオンにすると次の曲の MV へ自動で続き、mpv ウィンドウでは `Space`, `.`, `,`, `q`, `f`, `m` が効きます。

### ライブラリ、キュー & ダウンロード

ライブラリでプレイリストを作るか、DJ Gem に作ってもらえます。**`c`** でキューを開きます。**`d`** はカバーアートとタグ入りの m4a に保存し、**`Shift+D`** はリスト全体をダウンロードします。

### ローカルデッキ

ライブラリで **`Alt+Shift+L`** を押すと、ダウンロードとローカルファイルを、アルバム、アーティスト、ジャンル、スマートリスト別に探せるプレイヤーが開きます。**Find（検索）**を選ぶか **`Ctrl+F`** を押すと、曲・アルバム・アーティスト・ジャンル・フォルダ・ローカルで再生できるプレイリスト項目を探せます。Find はオンライン検索をしません。**`/`** は今見ているセクションだけを絞り込みます。Find の結果では、範囲や並び順を変え、コレクションを開き、一件または結果全体を再生・キュー追加できます。

ローカル再生と Find が使うのは、すでにパソコンにあるファイルだけです。別途有効にした連携機能はネットワークを使う場合があります。**インポートセッション**のオンライン候補検索は、ローカルデッキの外へ出る前に確認を求めます。ローカルデッキは通常・ラジオモードとは別に独自のテーマを記憶します。最初は **Local Launch** で始まり、その後はローカルデッキで最後に保存したテーマに戻ります。詳しいツアーは[マニュアル](MANUAL.ja.md)へ。

### どこからでも操作

メディアキー、macOS コントロールセンター、Windows SMTC + トレイのミニプレイヤー、Linux MPRIS、どのシェルからでも `ytt -r`。さらにターミナル不要の headless デーモンも。

### 表示とオーディオ設定

14種類のテーマプリセットを選ぶか、Custom で34の色ロールの hex 値を編集できます。アニメーションは流れ星、ASCII ドーナツ、花火、ライフゲーム、パイプ、プラズマなど40種類です。オーディオ設定にはプリセット付き10バンド EQ、出力デバイスの選択、ラウドネスノーマライズがあります。設定 → 全般 → **言語** で English、한국어、日本語を選べます。

![ビギナーモードのヒントを表示したプレイヤーを囲む水槽アニメーション](docs/media/animations.gif)

<details>
<summary>再生・オーディオ出力・EQ の設定を見る</summary>

<a href="docs/media/audio-output.png"><img src="docs/media/audio-output.png" width="620" alt="オーディオ出力、EQ プリセットと周波数スライダーが見える再生設定"></a>

</details>

### レトロモード

レトロモードは Linux コンソールや古い SSH ターミナル向けに CP437 の文字を使います。アルバムアートは ASCII で描き、CP437 に CJK グリフがないため UI 言語を英語に固定します。

### Spotify インポート

`ytt transfer import <url>` で Spotify プレイリストを取り込みます。進行状況を保存して中断後に再開でき、あいまいな一致はレポートに残ります。設定は[リファレンス](#リファレンス)、手順は[マニュアル](MANUAL.ja.md)を参照してください。

### キーバインドとマウス操作

**`?`** を押すと、*あなたが変えた*キーがそのまま反映されたライブチートシートが出ます。アプリ操作は再設定でき、UI 全体がマウス対応。安全・モーダルキーは固定です。

<details>
<summary>曲の右クリックメニューを見る</summary>

<a href="docs/media/context-menu.png"><img src="docs/media/context-menu.png" width="620" alt="再生、キュー追加、お気に入り、プレイリスト追加、ダウンロードを選べる検索結果の右クリックメニュー"></a>

</details>

## 基本のキー

テキスト入力中を除くプレイヤーの既定キーです。[Atlas の専用操作表](MANUAL.ja.md#atlas-mode)も参照してください。

アプリで **`?`** を押すと完全なライブチートシートが出ます。*あなたが変えた*キーがそのまま反映され、アプリ操作は設定 → ホットキーで変更できます（安全・モーダルキーは固定）。基本だけ:

| キー | 動作 |
| --- | --- |
| `Space` | 再生 / 一時停止 |
| `,` / `.` | 前 / 次の曲（mpv 動画ウィンドウでも） |
| `←` / `→` · `↑` / `↓` | シーク · 音量 |
| `s` | 検索（`Tab` でカタログ選択） |
| `l` / `c` | ライブラリ / キュー |
| `x` / `r` | シャッフル / リピート切り替え |
| `↑`/`↓` 長押し · `Shift`+`↑`/`↓` | リストを高速スクロール（加速）· 範囲選択 |
| `f` / `d` | 高く評価/低く評価（ライブラリでは選択曲のお気に入り）/ ダウンロード |
| `Shift+D` | リスト / プレイリスト全体をダウンロード |
| `Shift+L` | 同期歌詞。表示中の行をクリックしてその時点へシーク |
| `z` / `Shift+Z` | 歌詞を 0.1 秒早く / 遅く（`[±]` で `−/+` を 3 秒間再表示） |
| `v` | MV オーバーレイ |
| `!` / `@` | 前 / 次のチャプターへジャンプ（mpv 準拠） |
| `Shift+S` | スリープタイマー。分数を入力（または `off`）、フェードアウト後に一時停止 |
| `Shift+B` | ドッキングされたコントロールボックスの折りたたみ / 展開 |
| `←` / `→` · `Ctrl+←` / `Ctrl+→` | テキスト欄で一文字ずつ · 単語単位でカーソル移動 |
| `Backspace` / `Ctrl+Backspace` | テキスト欄で一文字 / 前の単語を削除 |
| `Ctrl+H` | プレイヤーに戻る（レガシーな曖昧ターミナルでは安全なテキスト編集 fallback が優先） |
| `Alt+Shift+R` | ラジオモードに入る / 出る |
| `a` | ラジオプレイヤーで Atlas を開く / 閉じる |
| `Ctrl+R` | DJ Gem ストリーミング |
| `w` | 選択中のキューのおすすめ曲、または現在の曲を説明 |
| `g` | DJ Gem アシスタント |
| `o` | 設定 |
| `Ctrl+Q` | 終了 |

> **ハングル配列でも大丈夫。** ショートカットは 2ボル式の字母を理解します（`ㅂ` は `q` として効く）IME を切り替える必要はありません。マウス派なら画面のすべてがクリックでき、ホイールは音量に効きます。行をドラッグすると範囲選択（検索結果でもライブラリと同じ）、`Ctrl`+クリック（macOS は `⌘`+クリック）で離れた行を個別に選択/解除できます。行を右クリックするとコンテキストメニューが開き、ジェスチャーは `config.json` の `mouse_bindings` で再設定できます。全リストはフッターの **mouse** ボタンのマウスチートシートで。

## トラブルシューティング

`ytt doctor` で mpv、yt-dlp、ffmpeg を確認できます。詳細な診断には `ytt doctor --verbose`、ターミナルの機能確認には `ytt doctor terminal --json` を使ってください。

### 再生

| 症状 | 対処 |
| --- | --- |
| 何も再生されない、再生でエラー | mpv か yt-dlp がありません。`ytt doctor` を実行。 |
| 音が違うデバイスから出る | 設定 → 再生 → **オーディオ出力** で検出されたローカル出力から選択; **オーディオバックエンド** は mpv オプションを公開します。 |
| 昨日は動いたのに今日は動かない | YouTube が何か変えました。`ytt tools update` の後、`ytt tools status --why`; 管理版更新が原因なら `ytt tools use system`。 |
| 複数の曲が 403/429 や "YouTube rejected the stream" で失敗 | YouTube のボット確認やリクエスト制限の可能性があります。`ytt doctor --verbose` を実行し、[リファレンス](#リファレンス)の Cookie の項と JS ランタイムを確認してください。使用中の yt-dlp は `ytt tools status --why` で確認できます。トークンが必要なら公式の [PO Token Guide](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide) を参照してください。 |
| 特定の曲だけ再生できない | サインインが必要かも。[リファレンス](#リファレンス)の Cookie の項を参照。 |
| アプリがシェルと違う yt-dlp を実行する | 仕様です（管理版コピー vs `PATH`）[リファレンス](#リファレンス)の *yt-dlp の選択* を参照。 |

### インストール & 起動

| 症状 | 対処 |
| --- | --- |
| `ytt: command not found` | 新しいターミナルを開く。まだなら、インストーラが出力した `PATH` 行を追加。 |
| 直接インストーラ / ソースビルド後に補助ツールがない | 一行インストーラは `ytt` 本体だけを入れます。`ytt doctor` が何をどう入れるか教えてくれます。 |

### 表示 & ターミナル

ターミナル対応はエミュレータごとに違います。YuTuTui! は機能を検出し、可能な範囲で fallback します。環境確認は `ytt doctor terminal --json`、詳細は [terminal compatibility matrix](docs/terminal-compatibility.md)。

| 症状 | 対処 |
| --- | --- |
| アルバムアートが出ない | 初期設定はオフ: 設定 → 全般 → **アルバムアート**をオンにして再起動。 |
| ターミナルによってアルバムアート/拡大の挙動が違う | `ytt doctor terminal --json` を実行し、[terminal matrix](docs/terminal-compatibility.md) と照合してください。 |
| terminal liveness エラーで TUI が終了する | `ytt doctor terminal --json` を実行し、エラーの failure class と stage を記録してください。EOF/HUP と確認済みの multiplexer detach では TUI がすぐに終了します。曖昧な cursor 応答と owner-layer 照会では、独立した観測が二回そろったときだけ終了します。詳細: [ターミナル寿命の検出](docs/terminal-compatibility.md#terminal-lifetime-detection)。ターミナルを閉じても再生を続けたい場合は `ytt daemon` を使います。 |
| `Ctrl+Backspace` が `Ctrl+H` のように動く、またはプレイヤー内の移動が効かない | [キーボード入力モード](docs/terminal-compatibility.md#keyboard-input-modes) を参照。直接接続の最新ターミナルは対応していれば正確なプロトコルを交渉し、レガシー/マルチプレクサのセッションはそのバインディングが既定の間、曖昧な `^H` を安全な単語削除用に予約します。 |
| VS Code / Apple Terminal でアルバムアートがカクカク | それらのターミナルには画像プロトコルがありません。halfblock が意図された fallback です。 |
| 素の Linux コンソールや古い SSH で表示が崩れる | レトロモードをオンに（設定 → グラフィック）: すべてが CP437 安全に描き直され、アルバムアートは ASCII アートになります。 |
| SSH / 素の TTY で `v`（MV）が反応しない | 動画オーバーレイは mpv の GUI ウィンドウです。デスクトップセッションが必要です。 |

### Spotify インポート

| 症状 | 対処 |
| --- | --- |
| Spotify で 403 / 「許可リスト外」 | Spotify 開発者ダッシュボードの *User Management* に自分のアカウントを追加し、Client ID のタイプミスを確認。 |
| ブラウザに INVALID_CLIENT / リダイレクト不一致 | リダイレクト URI が**正確に**一致する必要があります: `http://127.0.0.1:9271/callback`。`localhost` ではなく IP、正しいポート、末尾スラッシュなし。 |
| "could not listen on 127.0.0.1:9271" | ポートが使用中です。`config.json` の `spotify.redirect_port` を変更し、ダッシュボードのリダイレクト URI も合わせてください。 |
| Connect を押したがブラウザが開かない | ヘッドレス/SSH では認証 URL がクリップボードにコピーされ `spotify_auth_url.txt` に保存されます。任意のブラウザに貼り付けて承認してください。 |
| Spotify インポートが「YouTube Music の Cookie が必要」と表示 | YTM のプレイリスト/いいねへのインポートはサインインが必要ですが、ローカルのライブラリプレイリストへのインポートは Cookie なしで動きます。[リファレンス](#リファレンス)の Cookie の項を参照。 |

### アカウント、スクロブル & OS 統合

| 症状 | 対処 |
| --- | --- |
| スクロブルが反映されない | 設定 → アカウントを確認。デーモンは起動時にアカウントを読むので、接続後は再起動を。 |
| コントロールセンター / SMTC / MPRIS に出ない | 設定 → 再生 → **OS メディアコントロール**を確認。何かが一度再生されてから表示されます。 |
| フライアウトに「不明なアプリ」/ 項目が 2 つ | `ytt register-media-identity` を一度実行（項目 2 つ = mpv 自身のメディアセッション。mpv ≥ 0.39 では自動で無効化されます）。 |
| デスクトップ更新通知が出ない | 更新案内は About/ステータスにも残ります。デスクトップ通知はターミナル、tmux、OS の通知対応に依存する best-effort 動作です。 |

### そのほか全部

| 症状 | 対処 |
| --- | --- |
| DJ Gem が反応しない | 設定 → DJ Gem に Gemini API キーを入れ、**DJ Gemチャット** をオンにします。`GEMINI_API_KEY` が設定されていれば保存済みのキーより優先されます。 |
| モモリンが静止している / 見えない | ターミナルを広げ、空の DJ Gem チャットを開きます。動くにはキューの曲を再生中でアニメーションが有効である必要があります（プレイヤーで `A`）。 |
| Atlas が開かない / パネルが見えない | 先にラジオモードに入り（`Alt+Shift+R`）、ターミナルを広げて `a` を押します。幅が足りれば `Tab` でパネルを表示できます。 |
| キーを変えすぎて混沌 | 設定 → 全般 → **ショートカットを初期化**。 |

まだ困っている？ [issue を立てて](https://github.com/Ochichan/Yututui/issues) OS を教えてください。

## リファレンス

<details>
<summary><b>リモート操作 & デーモン</b></summary>

`ytt` が再生中なら、どのシェルからでも操作できます:

```sh
ytt -r pp                  # 再生 / 一時停止   (別名: toggle, play, pause)
ytt -r next / prev         # 曲の移動
ytt -r volume 40           # 音量を直接指定; up / down も可
ytt -r seek-to 90          # 1:30 へジャンプ
ytt -r chapter next        # 長いミックスの次のチャプターへ; prev も可
ytt -r streaming on        # 無限ストリーミング: on / off / toggle
ytt -r play "lofi"         # デーモン: 検索して最初の結果を再生
ytt -r status              # 一行の「再生中」(--json はスクリプト用)
ytt -r info                # owner 種別、プロトコル、capability（トークンは非表示）
ytt -r queue-list          # 番号付きキュー; 現在の曲は > で表示
ytt -r queue-play 2        # 2番目を再生（キュー番号は1から）
ytt -r settings-show       # 秘密情報を含まない簡潔な設定一覧
ytt -r watch --json        # 既定の player/queue/system イベントを NDJSON で購読
ytt -r watch all           # 現在提供中の全て: player, queue, settings, system
```

i3 / sway のメディアキー割り当て: `bindsym XF86AudioPlay exec ytt -r pp`。

リモート操作は同じマシン上の現在の OS ユーザーだけが使える非公開 Unix ソケットまたは
Windows named pipe に限定されます。LAN/HTTP リモートではないため、runtime ディレクトリを
共有・公開しないでください。`queue-list` のキュー番号は1から始まります。

ターミナルなしの再生は headless デーモンで:

```sh
ytt daemon start --resume   # 保存済みキュー/セッションを復元して再生
ytt daemon stop             # デーモン停止 + mpv の後始末
```

デーモンでもストリーミング、スクロブル、OS メディアコントロールはそのまま動きます。`ytt` を二度起動しても二つ目のプレイヤーは生まれません（本当に欲しければ `ytt --new-instance`）。全コマンド: `ytt -r --help`、`ytt daemon --help`。

</details>

<details>
<summary><b>スクロブルの設定 (Last.fm / ListenBrainz)</b></summary>

`ytt` は標準のハーフトラック/4分ルールでスクロブルし、いいねを Last.fm の love と同期します。送信前に未送信の記録をディスクへ保存するので、アプリが終了しても再送できます。TUI とデーモンの両方で動作します。

- **Last.fm**。設定 → **アカウント** → ブラウザで承認、または `ytt auth lastfm`。自前ビルドは `config.json` の `scrobble.lastfm.api_key` / `api_secret` で設定できます（[API アカウントの作成](https://www.last.fm/api/account/create)）。
- **ListenBrainz**。[ユーザートークン](https://listenbrainz.org/settings/)を設定 → アカウントに貼るか、`ytt auth listenbrainz <token>`。セルフホストは `scrobble.listenbrainz.api_url` を設定。
- 未配達の再生記録は設定ファイルの隣の `scrobble-queue.jsonl` で待機し、自動で配達されます。

</details>

<details>
<summary><b>Spotify インポート / エクスポート</b></summary>

```sh
ytt auth spotify --client-id <YOUR-CLIENT-ID>   # 初回のみ PKCE ブラウザ接続
ytt transfer import <spotify-url-or-id>          # → 新しい YTM プレイリスト
ytt transfer import liked --to likes             # Spotify のいいね → YTM のいいね (順序保持)
ytt transfer import <url> --media music-video    # → 別の公式系 MV プレイリスト
ytt transfer import liked --media music-video    # Spotify のいいねも同じ MV モードで
ytt transfer import <url> --policy strict        # より保守的なレビュー中心マッチング
ytt transfer export ytm:<id> --to spotify        # Spotify に作成/追加（ライブ同期ではない）
ytt transfer export ytm:<id> --to spotify:<22-character-playlist-id> --sync --dry-run
                                                  # 既存プレイリストへの完全ミラーをプレビュー
ytt transfer backup --dir ~/music-backup --csv   # 全 YTM プレイリスト → JSON (+CSV)
ytt transfer resume <job-id>                     # レート制限/中断後の再開
```

TUI の中でも: 設定 → **アカウント** → *Spotify からインポート…*。音楽を流したままで。その 4 番目のモード **Music video playlist** は、Library → Playlists に別のミュージックビデオプレイリストを書き出します。

**初回のみの設定（約5分）。** Development Mode の Spotify アプリは自分で許可リストに入れたアカウントしか受け付けないので、各自が自分の個人用アプリを作ります。[Spotify の 2026 年 Dev-Mode ルール](https://developer.spotify.com/documentation/web-api/tutorials/february-2026-migration-guide)では、アプリ所有者に Premium が必要で、新規アプリは Client ID を 1 つだけ持ち、許可リストに入れたユーザーを最大 5 人まで扱えます。クライアント*シークレット*はありません。PKCE はシークレットを使いません。

1. [developer.spotify.com/dashboard](https://developer.spotify.com/dashboard) にログインして **Create app** を押します。
2. **App name** と **App description** は何でも（例: `yututui`）。
3. **Redirect URIs** に `http://127.0.0.1:9271/callback` を**正確に**追加して **Add** を押します。ループバック IP リテラル `127.0.0.1` である必要があり、**`localhost` は不可**（Spotify が拒否）。ポートを変える場合は `config.json` の `spotify.redirect_port` を設定し、ここも合わせます。
4. **Which API/SDKs are you planning to use?** で **Web API** にチェック。
5. 規約に同意して **Save**。
6. アプリ → **Settings** で **Client ID** をコピー（Client secret は不要）。
7. **User Management**（アプリ設定内）を開いて自分のアカウントを追加。名前 + Spotify アカウントのメール。新しい Dev Mode アプリはこの許可ユーザーを最大5人まで受け付けます。
8. ytt で **設定 → アカウント → Spotify** を開き、Client ID を貼り付けて **Connect** を押します（または `ytt auth spotify --client-id <ID>`）。ブラウザに Spotify の承認ページが開くので承認すれば完了。ブラウザが開かないヘッドレス/SSH 環境では、URL がクリップボードにコピーされ `spotify_auth_url.txt` にも保存されるので、どの端末でも開けます。

マッチングは曲のメタデータを使い、CJK のタイトルも正しく比較できるよう NFKC で正規化します。インポートはローカルキャッシュを先に確認し、アルバム情報を考慮し、YTM カタログを優先します。公開 YouTube 動画は最後の手段です。CLI の既定は `--policy balanced` です。レビュー行が増えても保守的にマッチさせるなら `--policy strict`、レビュー行を減らすなら `--policy aggressive`、一般の公開アップロードでも良い場合のみ `--allow-user-videos` を使います。あいまいな曲は推測せず、ジョブレポートに残します。`--take-best` / `--min-score` で再実行するか、大きなプレイリストは `--dry-run` で確認してから `ytt transfer resume <job-id>` で書き込みを。

`--media music-video` は Spotify プレイリストと `liked` で使え、保存先の名前を指定しないかぎり `<元の名前> (Music Videos)` プレイリストを別に作ります。YouTube Music の OMV / OfficialSourceMusic 分類と、ほかのシグナルで確認できた公式チャンネルを優先します。公開 API には決定的な「公式ミュージックビデオ」フラグがないため、この判定は保証ではなく best-effort です。明確に拒否されたユーザーアップロードはレビューでも強制できず、未解決の候補はレポートに残ります。

通常の `--to spotify` エクスポートは意図的に非破壊です。プレイリストを見つけるか Spotify の現行 `POST /me/playlists` API で作成し、足りない曲を追加します。Spotify にしかない曲の削除、重複位置の再現、並び替え、以降の編集の監視はしません。

破壊的な一回限りの完全ミラーは、`--to spotify:<22-character-playlist-id> --sync` でプレイリスト ID を明示してください。接続中のアカウントが所有するプレイリストのみ受け付けます。先に `--dry-run` を実行すると追加・削除・並び替えがプレビューされ、ソース行が 1 つでも未解決かソースが切り詰められていれば何も変更しません。実実行はソースの順序と重複を保持し、宛先にしかない曲を削除します。`--yes` がなければ置き換え前にプレビューして確認を求めます。`ytt transfer resume <job-id>` も新しいプレビューを作って再確認し、`resume <job-id> --yes` だけはその確認を意図的にスキップします。

</details>

<details>
<summary><b>サインイン Cookie & ファイルの場所</b></summary>

**YouTube のアクセス設定。** トークンの要件とプロバイダーの設定は yt-dlp の [PO Token Guide](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide) を参照してください。yt-dlp の YouTube OAuth ログインは現在動作しません。アカウントが必要なら公式の [Cookie 書き出し手順](https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies) に従ってください。`ytt doctor --verbose` は yt-dlp が読み込むプラグインディレクトリを表示します。PO トークンプロバイダーは yt-dlp のプラグインなので、そこに表示されている必要があります。

**Cookie（任意）。** アカウントが必要なコンテンツには、YouTube Music の Cookie を **Netscape 形式**で `~/Music/yututui/cookies.txt`（Windows: `%USERPROFILE%\Music\yututui\cookies.txt`）に書き出して再起動します。**ファイルはパスワードのように扱ってください。** 上の書き出し手順を参照してください。Cookie も期限切れになることがあり、地域制限コンテンツへのアクセスを保証するものではありません。

**設定 & データ。**

- 設定: `~/Library/Application Support/yututui/config.json`（macOS）· `~/.config/yututui/config.json`（Linux）· `%APPDATA%\yututui\config.json`（Windows）その隣に `playlists.json`、`scrobble-queue.jsonl`、`transfers/`。
- ダウンロード: `~/Music/yututui`。**Download dir** 設定か `YTM_DOWNLOAD_DIR` で変更。
- `GEMINI_API_KEY` と `YTM_DOWNLOAD_DIR` 環境変数は、起動時に保存済み設定より優先されます。

**ポータブルな個人データのエクスポート。** アプリで **設定（`o`）→ 全般 → 個人データをエクスポート** を選ぶか、次を実行します:

```sh
ytt data export                         # OS の Downloads フォルダに保存
ytt data export --to ~/existing-folder  # 既存のディレクトリを指定
ytt data export --schema 1              # ポータブル設定も含むレガシースナップショット
```

`--to` にはファイル名ではなくディレクトリを指定し、YuTuTui! がディレクトリを作ることはありません。他のローカルアカウントが完成ファイルを差し替えられる保存先は拒否します。結果は、既存ファイルを上書きしない所有者専用の新しいバージョン付き JSON ファイルです。既定ではポータブルな個人データ台帳（スキーマ 2、リスニング記録有効化後はスキーマ 3）をエクスポートし、曲とラジオのお気に入り、再生履歴、安全な曲メタデータと公開カタログ ID を含むプレイリスト、推薦シグナル・アーティスト親和度・ステーション設定に加え、スキーマ 3 ではブックマーク・再開位置・DJ プリセット・Atlas パスポートが含まれます。機密情報を除いたポータブル設定も含めたい場合はレガシーな `--schema 1` を指定してください。

メインのアプリまたはデーモンが起動中なら、CLI はそのオーナーの現在のメモリ状態をエクスポートします。`--new-instance` プレイヤーが同時に起動していても、CLI がエクスポートするのは広告されたプライマリだけです。各セカンダリの最新状態は、それぞれの設定画面から個別にエクスポートしてください。現行版の ytt オーナーが 1 つでも動作中なら、オフラインエクスポートはディスクストアを読みません。

認証 Cookie、API キー、OAuth トークンとアカウント識別子、すべてのファイルシステムパスとマシン固有のオーディオ設定、再生・取得元・アートワーク・ラジオストリームの URL、ダウンロード・録音メディアと manifest・sidecar、未送信スクロブル、転送ジョブ・レポートとセッションキュー、AI 使用ログ、生成キャッシュ・アートワークキャッシュ・アプリログ、管理対象ツールのバイナリとパス、デスクトップジオメトリと復旧バックアップは除外されます。

この JSON は**暗号化されず**、個人の再生履歴が含まれるため、保管や共有の際は個人ファイルとして扱ってください。取り込み方は下のエクスポート・インポートの項を参照してください。

</details>

<details>
<summary><b>yt-dlp の選択</b></summary>

`ytt` は管理版の yt-dlp を保持し、ダウンロードを SHA-256 で検証します。管理版とシステム版の新しい方を選びます。そのため、シェルで `yt-dlp --version` と打って見えるものと違う yt-dlp を実行する場合があります。実際の選択と候補を見るには:

```sh
ytt tools status --why
```

復旧用コマンド:

```sh
ytt tools update              # 管理版コピーを今すぐ更新
ytt tools use system          # 管理版 yt-dlp を無視して PATH を使う
ytt tools use managed         # インストール済みの管理版コピーに固定
ytt tools use /path/to/yt-dlp # 特定の実行ファイルに固定
ytt tools unpin               # 通常の managed/system 選択に戻す
```

`YTM_YTDLP` は引き続き最も強い override です。OS の設定で値を変えた場合は、新しいターミナルを開くか、その環境変数を解除してから `ytt tools use ...` の設定を反映させてください。

アプリ自身の yt-dlp 呼び出しは、既定であなたの yt-dlp 設定ファイルを無視するので、シェルのダウンロード用オプションがパース出力を壊しません。アプリのパース呼び出しにも yt-dlp 設定を使うなら `YTM_YTDLP_USER_CONFIG=1`。mpv の `ytdl_hook` 経由の再生は引き続き yt-dlp 設定に従い、検索・プレイリスト取得・メタデータ・プリフェッチ解決・ダウンロードだけが既定で無視します。

</details>

<details>
<summary><b>端末間の暗号化同期</b></summary>

お気に入り・再生履歴・プレイリスト・好みのシグナルを WebDAV フォルダー（Nextcloud、ownCloud、たいていの NAS）経由で複数台にそろえます。アップロード前にローカルですべて暗号化されるため、サーバーには暗号文しか残らず、分かるのはサイズと時刻だけです。自分でオンにするまで無効です。

```sh
ytt sync setup                        # vault を作成。リカバリーキットの保存が必須
ytt sync status [--json]              # Off / Up to date / Syncing / Offline — will retry / Needs attention
ytt sync now                          # ローカルとリモートの状態をいまマージ

ytt sync pair create                  # 10 分間有効な使い捨て接続コードを表示
ytt sync pair join <CODE>             # 新しい端末で実行し、既存の端末で承認
ytt sync pair join --resume           # 中断した参加をコードなしで再開
ytt sync pair cancel                  # 終わっていないローカルの参加を破棄

ytt sync devices [--json]             # 有効な端末と削除済み端末
ytt sync revoke <DEVICE_ID>           # 端末を削除し暗号化チェックポイントを鍵かけ直す
ytt sync recovery export --to <DIR>   # リカバリーキットを検証してコピー
ytt sync audit [--json]               # 個人情報を伏せた同期監査ログ
```

WebDAV の資格情報は画面に表示せずに入力し、コマンド引数としては受け取りません。エンドポイントは loopback でないかぎり HTTPS が必須です。status と audit の出力はエンドポイント・パス・秘密情報を意図的に除いています。

自己署名証明書やプライベート PKI のエンドポイントでは接続ごとにカスタム CA（PEM）を固定でき、PEM は端末外へ送信されずログにも残りません。

**リカバリーキットはこのパソコン以外に保管してください。** 誰も再発行できません。ただしキットだけから vault を建て直すコマンドはまだないので、キットを復元手段と考えず、承認済みの端末を最低 1 台は残してください。端末を削除すると以降アップロードされたものは鍵かけ直されますが、その端末が**すでに受け取った**ぶんは取り消せません。

アプリ内では **設定（`o`）→ 同期** に同じ流れがあります。

</details>

<details>
<summary><b>自分の音楽サーバー（OpenSubsonic / Navidrome）</b></summary>

```sh
ytt server setup                                   # サーバー接続を試して保存
ytt server status [--json]                         # 秘密情報を伏せた接続状態
ytt server remove                                  # プロフィールを削除（ローカルデータは維持）

ytt server scrobbles list [--json]                 # 判断待ちの再生レポート
ytt server scrobbles retry <OPAQUE_ID>             # 未送信として再試行
ytt server scrobbles mark-sent <OPAQUE_ID>         # 再試行せず送信済みとして扱う

ytt server playlists pending [--json]              # 判断待ちのプレイリスト作成
ytt server playlists abandon <LOCAL_PLAYLIST_ID>   # ガードを忘れるだけ（どちらも削除しない）

ytt server history enable --experimental           # Navidrome の詳細履歴（既定はオフ）
ytt server history disable                         # 保存した専用パスワードも削除
```

パスワードと API キーは画面に表示せずに入力し、コマンド引数としては受け取りません。パスワード認証はリクエストごとに新しい salt トークンを使うため、平文のパスワードは送信されません。実験的な詳細履歴は専用パスワードを別に要求し、オフにしても通常のサーバー接続には影響しません。

アプリ内では **設定（`o`）→ 音楽サーバー**。

</details>

<details>
<summary><b>個人データのエクスポート・インポート</b></summary>

```sh
ytt data export [--to DIR] [--schema 1|2|3]   # バージョン付き JSON（既定は個人データ台帳、--schema 1 はレガシー設定付き）
ytt data import <FILE>                        # マージのプレビュー（既定）
ytt data import <FILE> --apply                # 原子的に適用
```

エクスポートは暗号化されず再生履歴を含むため、個人ファイルとして扱ってください。別のデータセットは何も削除せずにマージされ、同じデータセットのバンドルは因果順にマージされるので、自分の古いエクスポートを取り込み直しても新しい再生履歴は巻き戻りません。

</details>

## セキュリティ

脆弱性を見つけたら、公開 issue ではなく
[GitHub の非公開脆弱性報告](https://github.com/Ochichan/Yututui/security/advisories/new)を
使ってください。サポート対象バージョンと成果物の検証方法は [SECURITY.md](SECURITY.md) にあります。

## 謝辞 & ライセンス

テストとバグ報告に協力してくださった [@ZZNN75](https://github.com/ZZNN75) さんに感謝します。

[MIT ライセンス](LICENSE)で公開しています。

アトラス地球儀の海岸線は [Natural Earth](https://www.naturalearthdata.com/)（パブリックドメイン）のデータを [omarchy-radio-atlas](https://github.com/AksharP5/omarchy-radio-atlas)（MIT）が整理したポリゴンとして使用し、地球儀の操作モデルもそのプロジェクトに倣っています。局のリストはコミュニティ運営の [Radio Browser](https://www.radio-browser.info/) から取得します。
