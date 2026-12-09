<p align="center">
  <img src="assets/icons/yututui-mark.svg" width="120" alt="YuTuTui! mark">
</p>

# YuTuTui!

[English](README.md) · **한국어** · [日本語](README.ja.md)

[![Release](https://img.shields.io/github/v/release/Ochichan/Yututui)](https://github.com/Ochichan/Yututui/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/Ochichan/Yututui/ci-pr.yml?branch=main&label=CI)](https://github.com/Ochichan/Yututui/actions/workflows/ci-pr.yml)
[![Downloads](https://img.shields.io/github/downloads/Ochichan/Yututui/total?color=f6c177)](https://github.com/Ochichan/Yututui/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-8aadf4.svg)](LICENSE)

YuTuTui!는 YouTube Music과 여러 카탈로그를 지원하는 터미널 음악 플레이어입니다. 키보드나 마우스로 곡을 검색하고 재생하며 큐를 관리할 수 있습니다. `ytt`로 실행합니다. Rust와 ratatui로 만들었으며 MIT 라이선스로 배포합니다.

[Atlas 지구본](#atlas-mode) · [DJ Gem과 모모링](#dj-gem) · [차근차근 사용 설명서](MANUAL.ko.md)

![가운데 앨범 아트와 하단 재생 컨트롤이 있는 플레이어](docs/media/hero.gif)

[플레이어 정지 화면 보기](docs/media/player.png)

### [라이브 데모와 기능 둘러보기](https://ochichan.github.io/Yututui/)

[사용 설명서](MANUAL.ko.md)에서 음악 재생, 라디오와 Atlas, DJ Gem, 로컬 파일, Spotify 가져오기 방법을 확인할 수 있습니다.

---

## 설치

패키지 매니저 명령(brew, scoop, nix, yay)은 `ytt`와 보조 프로그램(mpv, yt-dlp, ffmpeg)을
**한 번에** 함께 설치합니다. 직접 설치 스크립트와 소스 빌드는 `ytt`만 설치하며, 보조
프로그램은 점검해서 부족한 것을 알려줍니다.

| OS | 한 줄이면 끝 |
| --- | --- |
| **macOS** | `brew install Ochichan/tap/yututui` |
| **Windows** | `scoop bucket add extras; scoop bucket add yututui https://github.com/Ochichan/scoop-bucket; scoop install yututui` |
| **Linux**, 아무 배포판, [Nix](https://nixos.org/download) | `nix run github:Ochichan/Yututui` |
| **Linux**, Arch | `yay -S yututui-bin` |
| **Linux**, 그 외 | 아래 설치 스크립트 실행 |
| **소스에서 빌드** | `./install.sh --build` ([Rust](https://rustup.rs) 필요) |

```sh
curl -fsSL https://raw.githubusercontent.com/Ochichan/Yututui/main/install.sh | bash
```

Windows 직접 설치:

```powershell
irm https://raw.githubusercontent.com/Ochichan/Yututui/main/install.ps1 | iex
```

<details>
<summary><b>다운로드 검증하기</b> <i>(선택)</i></summary>

모든 릴리스에는 `checksums.txt`(SHA-256)와 GitHub 빌드 provenance attestation이 포함됩니다.
움직이는 브랜치(main) 대신 최신 릴리스에 고정된 설치 스크립트를 쓸 수도 있어요:

```sh
curl -fsSL https://github.com/Ochichan/Yututui/releases/latest/download/install.sh | bash

# 체크섬 (산출물과 checksums.txt를 같은 폴더에 두고):
sha256sum -c --ignore-missing checksums.txt        # macOS: shasum -a 256 -c

# Provenance: 이 저장소의 릴리스 워크플로가 만든 산출물인지 확인 (GitHub CLI):
gh attestation verify yututui-linux-x64.tar.gz --repo Ochichan/Yututui
```

</details>

Windows에서는 시작 메뉴의 **YuTuTui!** 를 누르세요. Tray 보조 앱이 Windows Terminal을
열고 `ytt`를 실행하며, tray 아이콘 우클릭 메뉴에도 **플레이어 열기(Open Player)** 가
있습니다. `ytt.exe`를 직접 더블클릭해도 되고, 종료 뒤 콘솔이 남아 오류를 읽을 수
있습니다. macOS 메뉴바 앱도 같은 **Open Player** 동작을 제공합니다. Linux에는 tray 보조
앱이 없습니다. 터미널에서 `ytt`를 실행하거나 그 명령으로 데스크톱 런처를 만드세요.

`ytt`로 플레이어를 실행하세요. 필요한 도구나 설정에 문제가 있으면 `ytt doctor`로 점검할 수 있습니다. 자세한 내용은 [문제 해결](#문제-해결)을 참고하세요.

<details>
<summary><b>Tray 보조 앱 (macOS / Windows)</b></summary>

macOS와 Windows 릴리스에는 메뉴바/알림 영역 미니 플레이어인 `yututray`이 들어갑니다.

| 채널 | 설치되는 것 | Tray 시작 |
| --- | --- | --- |
| macOS Homebrew | `ytt`, `yututray`, 런타임 도구 | `yututray --background` |
| Windows Scoop | `ytt.exe`, `yututray.exe`, 런타임 도구, 시작 메뉴 바로가기 | `yututray --background` 또는 **YuTuTray!** |
| 직접 설치 / 소스 빌드 스크립트 | `ytt`; macOS/Windows는 `yututray`도 함께 설치 | `yututray --background` |
| Linux | MPRIS 미디어 연동이 들어간 `ytt` | 별도 tray 앱 없음 |

로그인 시 자동 실행은 선택 사항입니다: `yututray --install-startup`.

`yututray`와 `yututray --background`는 tray 전용으로 시작하고, `--mini`는 네이티브 미니 플레이어를 엽니다. 이미 실행 중일 때 `yututray`를 다시 실행하면 두 번째 tray 아이콘을 만들지 않고 기존 인스턴스의 미니 플레이어를 엽니다. Windows에서는 좌클릭이 미니 플레이어를 토글하고 우클릭이 메뉴를 엽니다. macOS에서는 메뉴바 아이콘을 누르면 메뉴가 열리고, **Show Mini Player**가 미니 플레이어를 엽니다.

고정하지 않은 미니 플레이어는 popover처럼 동작하며 포커스가 떠나면 숨습니다. 고정하면 항상 보이고 맨 위에 유지되며 모니터 기준 위치를 복원합니다. tray 전용·미니 전용 모드는 작업 표시줄/Dock과 앱 전환기에 나타나지 않습니다.

</details>

### 재생 도구

YuTuTui!는 재생에 **mpv**, 검색·스트림 해석에 **yt-dlp**, 다운로드 후처리에
**ffmpeg**를 씁니다. 패키지 설치에는 모두 포함됩니다. 직접 설치나 소스 빌드에서
도구가 빠졌다면 OS에 맞는 설치 명령 복사, 설치 안내, **다시 확인** 버튼이 있는
카드가 나타납니다. 자세한 진단은 `ytt doctor`로 하세요. macOS와 Linux에서는
**mpv 0.33 이상**이 필요합니다.

`ytt`는 비공개 guardian 프로세스를 거쳐 mpv를 실행하고, guardian은 `ytt`가 끝나면 mpv도
종료합니다. guardian은 모든 OS에서 `ytt`의 heartbeat를 확인합니다. macOS와 Linux는 mpv에
상속 `fd://` IPC lease를 더 넘기고, Linux는 `PR_SET_PDEATHSIG`를 추가하며, Windows는 닫히면
종료하는 Job Object를 씁니다. 대화형 TUI는 첫 재생이 바로 시작되도록 시작 시 guardian과 mpv를
미리 띄워 두었다가 유휴 상태가 5분 이어지면 종료하고 필요할 때 다시 띄웁니다. 반면 headless
데몬은 재생이 요청될 때까지 mpv를 띄우지 않습니다.

Unix TUI는 터미널이 사라지면 종료합니다. 대상은 직접/conmon PTY와 지원하는 tmux, screen,
Zellij 클라이언트입니다. multiplexer 조회가 실패하거나 응답이 모호하면 두 번째 실패에서만
종료합니다. Windows에서는 일반적인 console control event를 처리합니다. 유지된 ConPTY나
tmux-control broker 뒤의 detach, 그리고 tmux·screen·Zellij가 같은 종류의 세션 안에 중첩된
경우의 detach는 클라이언트 안에서 감지할 수 없습니다. 이런 경우에는 `ytt daemon`이나 호스트
측 supervisor를 쓰세요. 자세한 내용은
[터미널 호환성](docs/terminal-compatibility.md#terminal-lifetime-detection)을 참고하세요.

## 빠른 시작

```sh
ytt
```

새 프로필의 첫 실행에는 10초 동안 **검색** 위치를 알려줍니다. 화면에 표시된 검색 키
(기본 `s`)를 누르거나 **검색**을 클릭하세요. 한 번 따라 하면 다음 실행부터는 나오지
않습니다.

1. **`s`** 를 누르고, 곡 제목을 입력한 뒤 **`Enter`**.
2. **`↑`/`↓`** 로 이동하고 **`Enter`** 로 재생.
3. 언제든 **`?`** 를 누르면 항상 최신인 전체 키 목록이 나옵니다.

설정 → 일반에서 **비기너 모드**를 켜면 다음 실행에 9단계 안내가 시작됩니다. 첫 단계에서 English, 한국어, 日本語 중 UI 언어를 고릅니다. 각 모드의 사용법은 [사용 설명서](MANUAL.ko.md)에 있습니다.

<details>
<summary>비기너 모드 안내 미리 보기</summary>

![비기너 모드 첫 단계에서 UI 언어를 고르는 모습](docs/media/onboarding.png)

</details>

## 리소스 사용량

### 로컬 재생 (1.8.1 이후 최적화)

100×30 tmux 터미널에서 빈 큐 대기 상태와 20분 로컬 WAV 무음 재생 상태의 프로세스 트리(`ytt`·guardian·mpv 합계)를 상태마다 8초 안정화 뒤 측정했습니다. CPU 100%는 논리 코어 하나이며, dirty 메모리는 macOS `vmmap` TOTAL DIRTY(2026년 12월 9일 측정)와 Linux `smaps_rollup`의 `Private_Dirty + Shared_Dirty`(2026년 12월 5일 측정) 기준입니다.

| 장비 | 대기 CPU (%) | 재생 CPU (%) | 대기 dirty (MiB) | 재생 dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.165 | 2.815 | 4.45 | 39.47 |
| NixOS · Ryzen 5 7530U | 0.150 | 1.249 | 5.66 | 24.84 |
| NixOS · i5-1340P | 0.150 | 1.498 | 5.68 | 24.78 |

`ytt`가 첫 재생 시점에 guardian과 mpv를 지연 기동하고 재생 해제 후 30초 유휴 시 자동 종료하므로 대기 중에는 TUI 프로세스만 상주합니다(macOS dirty 4.45 MiB, Ryzen 5 7530U RSS 34.57 MiB, i5-1340P RSS 31.70 MiB). 헤드리스 오디오 플래그, `--cache=auto`, 네트워크 스트림 `--cache-secs=120` 상한, macOS 할당자 메모리 반환으로 Mac 재생 dirty RAM이 300~500 MiB대로 늘지 않고 로컬 WAV 39 MiB 부근, HTTP WAV 32.04 MiB(정지 후 23.86 MiB)로 유지됩니다. macOS arm64 릴리스 `ytt` 바이너리 크기도 기능 축소 없이 10.05 MiB(10,541,744바이트)로 1.8.1(14.59 MiB) 대비 31.1%, 최적화 직전 `opt-level = 3` 빌드(19.26 MiB) 대비 47.8% 줄었습니다.

<details>
<summary>시작·탐색·렌더링 세부 수치</summary>

시작 시간 중앙값(조건별 macOS 30회 · NixOS 10회, tmux 실행부터 첫 화면 / 첫 키 응답까지, ms):

| 장비 | 새 프로필 (ms) | 데이터 있음 · 빈 앱 캐시 (ms) | 데이터 있음 · 재실행 (ms) |
| --- | ---: | ---: | ---: |
| macOS · M5 Pro | 44.0 / 60.8 (p95: 52.5 / 70.0) | 22.1 / 37.1 (p95: 26.1 / 41.6) | 22.7 / 37.2 (p95: 26.7 / 42.3) |
| NixOS · Ryzen 5 7530U | 16.5 / 22.2 | 12.7 / 18.9 | 12.8 / 19.0 |
| NixOS · i5-1340P | 48.7 / 59.0 | 37.6 / 48.7 | 37.9 / 48.2 |

macOS 내부 시작 추적에서 `first_draw`는 새 프로필 5.21 ms, 데이터 있는 프로필 6.60 ms입니다(1.8.1의 227.1 / 152.8 ms와 12월 5일 측정의 14.2~20.5 ms에서 단축되었으며, tmux 활성 확인 사전 병렬화·halfblocks 전용 터미널 즉시 단락·초기 기본 설정 `fsync`의 첫 화면 이후 비동기화로 연결된 tmux 새 프로필 첫 화면 표시도 `main` 기준 294.0 ms에서 44.0 ms로 줄었습니다).

로컬 재생·탐색 중앙값(무음 출력, 탐색·일시정지는 12월 5일 15회 반복, macOS 유휴 후 첫 재생은 12월 9일 재측정):

| 장비 | 첫 탐색 (ms) | 재탐색 (ms) | 일시정지 (ms) | 유휴 후 첫 재생 (ms) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 1.55 | 32.94 | 1.81 | 295.1 (HTTP 274.9) |
| NixOS · Ryzen 5 7530U | 1.18 | 32.84 | 0.73 | 509.2 |
| NixOS · i5-1340P | 2.56 | 34.12 | 2.31 | 889.7 |

유휴 상태에서 처음 재생할 때는 guardian과 mpv를 한 번 띄우는 비용이 듭니다(30초 유휴 종료 후 다시 재생할 때도 동일). mpv가 준비된 상태에서는 새 트랙이 중앙값 112~126 ms 안에 100 ms 재생 지점에 도달합니다.

`tui_render_perf`(macOS M5 Pro, 21개 장면 × 4,000회)에서 플레이어·검색·라이브러리·DJ Gem·리듀서 입력·캔버스·반애니메이션 4종·빈 로컬 덱 등 21개 중 17개 장면이 프레임당 힙 할당 `0`건(`0 B`)을 달성했습니다. 전체 21개 장면 합산 할당 횟수는 90.7%(1,339,144 → 124,467), 할당 바이트는 97.8%(222.74 MiB → 4.84 MiB) 줄었고, 모든 장면의 p95 갱신~그리기 시간이 24.0~44.2% 빨라졌으며 버퍼·스타일·히트맵 다이제스트 21개는 모두 동일합니다.

</details>

<details>
<summary>1.8.1 최적화 이전 기준값 (2026년 12월 4일)</summary>

빈 큐 대기 상태와 로컬 WAV 무음 재생 상태의 실행 간 중앙값입니다(CPU 100%는 논리 코어 하나):

| 장비 | 대기 CPU (%) | 재생 CPU (%) | 대기 dirty (MiB) | 재생 dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.157 | 1.701 | 47.01 | 303.25 |
| NixOS · Ryzen 5 7530U | 0.533 | 2.111 | 31.27 | 67.54 |
| NixOS · i5-1340P | 0.367 | 1.778 | 31.08 | 67.06 |

시작·탐색 지연과 OS별 메모리 측정 기준은 [1.8.1 측정 보고서와 표본](docs/performance/1.8.1/README.md)에 있습니다.

</details>

<details>
<summary>1.7.7 YouTube 스트리밍 참고 측정값 (2026년 9월 30일)</summary>

공식 `ytt` 1.7.7 바이너리, 100×30 터미널 기준(앨범 아트·애니메이션 꺼짐, 30초 안정화 후 약 60초간 1 Hz 수집 × 3회, YouTube Music 스트림 `8QPyFlJNmus` + Streaming ON, 무음 출력). 첫 표는 `ytt` TUI 단독, 두 번째 표는 guardian과 mpv 포함입니다. 메모리는 OS별 고유 지표(macOS `vmmap` DIRTY, Linux `Private_Dirty + Shared_Dirty`, Windows private working set)이며, 서로 다른 기기의 측정값으로 OS 효율 순위가 아닙니다.

| OS | 상태 | CPU % | RSS MiB | DIRTY / private WS MiB |
| --- | --- | ---: | ---: | ---: |
| macOS (M5 Pro) | Idle | 0.078 | 23.36 | 6.56 |
| macOS (M5 Pro) | 재생 + Streaming ON | 0.222 | 50.77 | 22.27 |
| Debian (Ryzen 5 7530U) | Idle | 0.267 | 30.67 | 10.12 |
| Debian (Ryzen 5 7530U) | 재생 + Streaming ON | 0.422 | 33.80 | 12.50 |
| Windows (i5-1340P) | Idle | 0.427 | 20.84 | 4.04 |
| Windows (i5-1340P) | 재생 + Streaming ON | 0.800 | 28.32 | 5.51 |

guardian과 mpv 포함:

| OS | 상태 | CPU % | RSS MiB | DIRTY / private WS MiB |
| --- | --- | ---: | ---: | ---: |
| macOS (M5 Pro) | Idle | 0.100 | 141.06 | 47.39 |
| macOS (M5 Pro) | 재생 + Streaming ON | 1.730 | 312.55 | 192.57 |
| Debian (Ryzen 5 7530U) | Idle | 0.372 | 93.74 | 26.96 |
| Debian (Ryzen 5 7530U) | 재생 + Streaming ON | 2.350 | 133.56 | 54.90 |
| Windows (i5-1340P) | Idle | 0.514 | 57.36 | 16.86 |
| Windows (i5-1340P) | 재생 + Streaming ON | 3.834 | 91.07 | 37.80 |

</details>

## 둘러보기

아래에서 주요 모드를 살펴보거나 **[대화형 기능 둘러보기](https://ochichan.github.io/Yututui/)** 를 체험해 보세요.

### 앨범 아트와 싱크 가사

플레이어는 Kitty, Sixel, iTerm2 이미지 프로토콜을 자동으로 감지해 앨범 아트를 그립니다. 설정에서 Standard, High, Original 화질을 선택할 수 있습니다.

**`Shift+L`**로 앨범 아트 아래에 싱크 가사를 표시합니다. 보이는 가사 행을 클릭하면 해당 시점으로 이동합니다. **`z`**와 **`Shift+Z`**로 가사를 0.1초씩 앞당기거나 늦출 수 있습니다. 가사를 불러오면 **`[ − 0.0s + ]`** 조절 버튼이 3초 동안 표시된 뒤 **`[±]`**로 접힙니다. 핸들을 클릭하면 조절 버튼이 다시 3초 동안 열립니다.

**설정 → 재생 → 음악이 아닌 구간 건너뛰기**는 [SponsorBlock](https://sponsor.ajay.app/) 데이터(CC BY-NC-SA 4.0)로 YouTube 곡의 말소리 등 음악이 아닌 구간을 건너뜁니다. 기본값은 꺼짐입니다. 무엇을 보내고 언제 건너뛰는지는 [매뉴얼](MANUAL.ko.md#skip-non-music)에 있습니다.

재생 컨트롤은 각 화면 하단에 표시되며 **`Shift+B`**로 접을 수 있습니다. 설정에서 클래식 상단 배치도 선택할 수 있습니다. 앨범 아트는 남은 공간 가운데에 표시됩니다. 창이 약 32×14보다 작아지면 미니플레이어로 바뀌고, 창을 키우면 전체 화면으로 돌아옵니다.

### 카탈로그 일곱, 검색창 하나

검색에서 **`Tab`** 을 누르면 YouTube Music, SoundCloud, Audius, Jamendo, Internet Archive, Radio Browser, OpenSubsonic 음악 서버를 오갑니다. 전부 한꺼번에도 가능하고, 결과마다 `[SRC]` 태그가 붙어요.

![카탈로그 선택 메뉴를 펼친 검색 결과](docs/media/sources.png)

### 라디오 모드

**`Alt+Shift+R`** 은 앱을 인터넷 라디오 튜너로 바꿉니다. 방송국 즐겨찾기와 청취 기록은 음악과 따로 관리됩니다. **`i`** 를 누르면 방송국이 보내는 곡 정보를 보여주며 Gemini 키는 필요 없습니다. 곡이 식별되면 카드 안의 **`f`** 로 음악 즐겨찾기에 저장할 수 있습니다. 방송국이 곡 정보를 보내지 않으면 제목을 표시할 수 없습니다.

<a id="atlas-mode"></a>

### Atlas 모드

라디오 모드에서 **`a`** 를 눌러 지구본 위의 방송국을 탐색하세요. 드래그로 돌리고, 휠로 확대하고, 방송국 표시를 눌러 바로 듣거나 나라를 골라 방송국 목록을 펼칠 수 있습니다. 옆 패널에서는 전 세계 방송국·즐겨찾기·최근 청취를 오갑니다.

![동아시아 쪽으로 회전하고 확대되는 Atlas 지구본과 옆의 방송국 패널](docs/media/atlas.gif)

*화면 녹화에서 가져온 8초 미리보기.* [27초 전체 영상 보기 (무음)](docs/media/atlas.mp4) · [Atlas 조작법과 설정](MANUAL.ko.md#atlas-mode)

점자 또는 ASCII 문자로 그리므로 터미널 이미지 프로토콜은 필요 없습니다. **`/`** 로 검색, **`Tab`** 으로 지구본·패널 전환, **`q`** 로 닫습니다. 터미널을 넓히면 지구본과 방송국 목록을 함께 보기 편합니다.

### DJ Gem 스트리밍

**`Ctrl+R`**은 지금 듣는 곡을 중심으로 끝없는 스테이션을 만듭니다. 추천 곡에는 큐와 Now Playing 옆에 클릭 가능한 **`?`**가 붙습니다. 큐를 연 상태에서 **`w`**를 누르면 선택한 행을 설명하고, 그 외에는 현재 곡을 설명합니다. 카드에는 추천 출처가 항상 표시되고, DJ Gem이 제공한 경우 역할·쉬운 말 이유·신뢰도가 함께 나옵니다. 모델 상세 정보 없이 고른 곡은 출처만 표시됩니다.

<a id="dj-gem"></a>

### DJ Gem 어시스턴트 *(선택)*

**`g`** 를 누르고 말로 부탁하세요: *"lo-fi 틀어줘", "비 오는 날 플레이리스트 만들어줘"*. **설정 → DJ Gem** 에 Gemini API 키를 넣고 **DJ Gem 채팅**을 켜면 됩니다. 음악 검색·재생, 라디오와 Atlas는 Gemini 키 없이도 사용할 수 있습니다.

모모링은 DJ Gem의 빈 채팅 화면에 표시되는 점자 마스코트입니다. 음악 재생 중에 움직이며 선택한 테마의 색을 사용합니다.

<p align="center">
  <img src="docs/media/dj-gem-momoring.gif" width="306" alt="DJ Gem 시작 화면에서 솥 옆의 모모링이 움직이는 모습을 확대한 장면">
</p>

*3초 마스코트 확대 녹화.* [설정, 채팅과 애니메이션 안내](MANUAL.ko.md#dj-gem).

### 뮤직비디오

**`v`** 를 누르면 작은 mpv 창에 뮤직비디오가 뜹니다. *영상 자동 이어재생*을 켜면 다음 곡의 영상으로 알아서 이어지고, mpv 창에서는 `Space`, `.`, `,`, `q`, `f`, `m`이 통합니다.

### 라이브러리, 큐 & 다운로드

라이브러리에서 플레이리스트를 만들거나 DJ Gem에게 만들게 하세요. **`c`** 는 큐를 엽니다. **`d`** 는 커버 아트와 태그가 들어간 m4a로 저장하고, **`Shift+D`** 는 목록 전체를 다운로드합니다.

### 로컬 덱

라이브러리에서 **`Alt+Shift+L`** 을 누르면 다운로드와 로컬 파일을 앨범, 아티스트, 장르, 스마트 리스트별로 탐색하는 플레이어가 열립니다. **찾기**를 고르거나 **`Ctrl+F`** 를 누르면 곡·앨범·아티스트·장르·폴더·로컬에서 재생 가능한 플레이리스트 항목을 찾습니다. 찾기는 온라인 검색을 하지 않습니다. **`/`** 는 지금 보고 있는 섹션만 거릅니다. 찾기 결과에서는 범위와 정렬을 바꾸고, 컬렉션을 열고, 결과 하나 또는 전체를 재생하거나 큐에 넣을 수 있습니다.

로컬 재생과 찾기는 컴퓨터에 이미 있는 파일만 사용합니다. 별도로 켠 연동 기능은 네트워크를 쓸 수 있습니다. **가져오기 세션**의 온라인 후보 검색은 로컬 덱 밖으로 나가기 전에 확인을 받습니다. 로컬 덱은 일반·라디오 모드와 별도로 자기 테마를 기억합니다. 처음에는 **Local Launch**로 시작하고, 이후에는 로컬 덱에서 마지막으로 저장한 테마로 돌아옵니다. 자세한 안내는 [사용 설명서](MANUAL.ko.md)에.

### 어디서든 제어

미디어 키, macOS Control Center, Windows SMTC + 트레이 미니 플레이어, Linux MPRIS, 아무 셸에서나 `ytt -r`. 아예 터미널 없는 headless 데몬까지.

### 화면과 오디오 설정

테마 프리셋 14종을 선택하거나 Custom에서 색 역할 34개의 hex 값을 편집할 수 있습니다. 애니메이션은 별똥별, ASCII 도넛, 불꽃놀이, 라이프 게임, 파이프, 플라즈마 등 40종입니다. 오디오 설정에는 프리셋을 지원하는 10밴드 EQ, 출력 장치 선택, 라우드니스 노멀라이즈가 있습니다. 설정 → 일반 → **언어**에서 English, 한국어, 日本語를 선택할 수 있습니다.

![비기너 모드 안내가 열린 플레이어 주변의 수족관 애니메이션](docs/media/animations.gif)

<details>
<summary>재생·오디오 출력·EQ 설정 보기</summary>

<a href="docs/media/audio-output.png"><img src="docs/media/audio-output.png" width="620" alt="오디오 출력, EQ 프리셋과 주파수 슬라이더가 보이는 재생 설정"></a>

</details>

### 레트로 모드

레트로 모드는 Linux 콘솔과 구형 SSH 터미널에서 사용할 수 있는 CP437 문자로 화면을 표시합니다. 앨범 아트는 ASCII로 그리며, CP437에 CJK 글리프가 없어 UI 언어를 영어로 고정합니다.

### Spotify 가져오기

`ytt transfer import <url>`로 Spotify 플레이리스트를 가져옵니다. 진행 상황을 저장해 중단 후 이어갈 수 있고, 매칭이 애매한 곡은 보고서에 남깁니다. 설정 방법은 [참고 자료](#참고-자료), 단계별 안내는 [사용 설명서](MANUAL.ko.md)를 참고하세요.

### 단축키와 마우스 조작

**`?`** 를 누르면 *내가 바꾼* 키 그대로 반영된 라이브 치트시트가 뜹니다. 앱 동작 키는 재설정할 수 있고, UI 전체가 마우스를 지원하며, 안전·모달 키는 고정되어 있습니다.

<details>
<summary>트랙 우클릭 메뉴 보기</summary>

<a href="docs/media/context-menu.png"><img src="docs/media/context-menu.png" width="620" alt="재생, 큐 추가, 즐겨찾기, 플레이리스트 추가, 다운로드가 있는 검색 결과 우클릭 메뉴"></a>

</details>

## 필수 키

텍스트 입력 중이 아닐 때의 플레이어 기본 키입니다. [Atlas에서는 전용 조작표](MANUAL.ko.md#atlas-mode)를 참고하세요.

앱에서 **`?`** 를 누르면 완전한 라이브 치트시트가 나옵니다. *내가 바꾼* 키 그대로 반영되고, 앱 동작 키는 설정 → 핫키에서 바꿀 수 있어요(안전·모달 키는 고정). 핵심만:

| 키 | 동작 |
| --- | --- |
| `Space` | 재생 / 일시정지 |
| `,` / `.` | 이전 / 다음 (mpv 영상 창에서도) |
| `←` / `→` · `↑` / `↓` | 탐색 · 볼륨 |
| `s` | 검색 (`Tab` 으로 카탈로그 선택) |
| `l` / `c` | 라이브러리 / 큐 |
| `x` / `r` | 셔플 / 반복 모드 전환 |
| `↑`/`↓` 꾹 · `Shift`+`↑`/`↓` | 목록 빠르게 스크롤(가속) · 범위 선택 |
| `f` / `d` | 좋아요/싫어요 평가(라이브러리에서는 선택 곡 즐겨찾기) / 다운로드 |
| `Shift+D` | 목록 / 플레이리스트 전체 다운로드 |
| `Shift+L` | 싱크 가사; 보이는 행 클릭으로 해당 시점 탐색 |
| `z` / `Shift+Z` | 가사를 0.1초 앞당김 / 늦춤 (`[±]` 로 `−/+` 를 3초간 다시 열기) |
| `v` | 뮤직비디오 오버레이 |
| `!` / `@` | 이전 / 다음 챕터로 이동 (mpv 방식) |
| `Shift+S` | 수면 타이머. 분 입력(또는 `off`), 볼륨 페이드아웃 후 일시정지 |
| `Shift+B` | 도킹된 컨트롤 박스 접기 / 펼치기 |
| `←` / `→` · `Ctrl+←` / `Ctrl+→` | 텍스트 입력칸에서 한 글자씩 · 단어씩 커서 이동 |
| `Backspace` / `Ctrl+Backspace` | 텍스트 입력칸에서 한 글자 / 이전 단어 삭제 |
| `Ctrl+H` | 플레이어로 복귀 (레거시 모호 터미널에서는 안전한 텍스트 편집 fallback이 우선) |
| `Alt+Shift+R` | 라디오 모드 들어가기 / 나오기 |
| `a` | 라디오 플레이어에서 Atlas 열기 / 닫기 |
| `Ctrl+R` | DJ Gem 스트리밍 |
| `w` | 선택한 큐 추천 곡 또는 현재 곡 설명 |
| `g` | DJ Gem 어시스턴트 |
| `o` | 설정 |
| `Ctrl+Q` | 종료 |

> **한글 자판이세요?** 단축키가 두벌식 자모를 알아듣습니다(`ㅂ` 은 `q` 처럼). 입력기를 바꿀 필요가 없어요. 마우스가 편하면 화면의 모든 것이 클릭되고, 휠로 볼륨을 조절할 수 있습니다. 행을 드래그하면 범위 선택이 되고(검색 결과에서도 라이브러리와 똑같이), `Ctrl`+클릭(macOS는 `⌘`+클릭)으로 떨어져 있는 행을 하나씩 선택/해제할 수 있어요. 행을 우클릭하면 컨텍스트 메뉴가 열리고, 제스처는 `config.json`의 `mouse_bindings`에서 재설정할 수 있습니다. 전체 목록은 하단 **mouse** 버튼의 마우스 치트시트에서 볼 수 있습니다.

## 문제 해결

`ytt doctor`로 mpv, yt-dlp, ffmpeg를 점검합니다. 자세한 진단은 `ytt doctor --verbose`, 터미널 기능 확인은 `ytt doctor terminal --json`을 사용하세요.

### 재생

| 증상 | 해결 |
| --- | --- |
| 아무것도 재생되지 않거나 재생 시 오류 | mpv 또는 yt-dlp가 없습니다. `ytt doctor` 실행. |
| 소리가 엉뚱한 장치로 나감 | 설정 → 재생 → **오디오 출력** 에서 감지된 로컬 출력 중 선택; **오디오 백엔드** 는 mpv 옵션을 노출합니다. |
| 어제는 됐는데 오늘은 안 됨 | YouTube가 뭔가 바꿨어요. `ytt tools update` 후 `ytt tools status --why`; 관리형 업데이트가 문제면 `ytt tools use system`. |
| 여러 곡이 403/429 또는 "YouTube rejected the stream"으로 실패 | YouTube 봇 확인 또는 요청 제한일 수 있습니다. `ytt doctor --verbose`를 실행하고 [참고 자료](#참고-자료)의 쿠키 항목과 JS 런타임을 확인하세요. 활성 yt-dlp는 `ytt tools status --why`로 확인합니다. 토큰이 필요하면 공식 [PO 토큰 안내](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide)를 따르세요. |
| 특정 곡만 재생 안 됨 | 로그인이 필요할 수 있어요. [참고 자료](#참고-자료)의 쿠키 항목 참고. |
| 앱이 셸과 다른 yt-dlp를 실행함 | 의도된 동작입니다(관리형 복사본 vs `PATH`). [참고 자료](#참고-자료)의 *yt-dlp 선택* 참고. |

### 설치 & 시작

| 증상 | 해결 |
| --- | --- |
| `ytt: command not found` | 새 터미널을 여세요. 그래도 안 되면 설치기가 출력한 `PATH` 줄을 추가. |
| 직접 설치 / 소스 빌드 후 보조 프로그램이 없음 | 한 줄 설치 스크립트는 `ytt`만 설치합니다. `ytt doctor`가 뭘 어떻게 설치할지 알려줘요. |

### 화면 & 터미널

터미널 지원은 에뮬레이터마다 다릅니다. YuTuTui!는 가능한 기능을 감지하고, 안 되면 fallback으로 내려갑니다. 환경 확인은 `ytt doctor terminal --json`, 자세한 표는 [terminal compatibility matrix](docs/terminal-compatibility.md).

| 증상 | 해결 |
| --- | --- |
| 앨범 아트가 안 보임 | 기본은 꺼짐: 설정 → 일반 → **앨범 아트** 켜고 재시작. |
| 터미널마다 앨범 아트/확대 동작이 다름 | `ytt doctor terminal --json`을 실행하고 [terminal matrix](docs/terminal-compatibility.md)와 비교하세요. |
| 터미널 liveness 오류로 TUI가 종료됨 | `ytt doctor terminal --json`을 실행하고 오류의 failure class와 stage를 기록하세요. EOF/HUP과 확인된 multiplexer detach는 TUI를 즉시 종료합니다. 모호한 cursor 응답과 owner-layer 조회는 독립된 관측이 두 번 있어야 종료합니다. 자세한 내용: [터미널 수명 감지](docs/terminal-compatibility.md#terminal-lifetime-detection). 터미널을 닫은 뒤에도 재생하려면 `ytt daemon`을 쓰세요. |
| `Ctrl+Backspace`이 `Ctrl+H`처럼 동작하거나 플레이어 이동이 억제됨 | [키보드 입력 모드](docs/terminal-compatibility.md#keyboard-input-modes) 참고. 직접 연결된 최신 터미널은 지원 시 정확한 프로토콜을 협상하고, 레거시/multiplexer 세션은 해당 바인딩이 기본값인 동안 모호한 `^H`를 안전한 단어 삭제용으로 예약합니다. |
| VS Code / Apple Terminal에서 앨범 아트가 각져 보임 | 그 터미널들엔 이미지 프로토콜이 없어요. halfblock이 의도된 fallback입니다. |
| 맨몸 리눅스 콘솔·오래된 SSH에서 화면이 깨짐 | 레트로 모드를 켜세요(설정 → 그래픽): 모든 것이 CP437 안전으로 다시 그려지고, 앨범 아트는 ASCII 아트가 됩니다. |
| SSH / 맨몸 TTY에서 `v`(뮤직비디오)가 반응 없음 | 영상 오버레이는 mpv GUI 창입니다. 데스크톱 세션이 필요해요. |

### Spotify 가져오기

| 증상 | 해결 |
| --- | --- |
| Spotify 403 / "허용 목록 없음" | Spotify 개발자 대시보드의 *User Management*에 본인 계정을 추가하고, Client ID 오타를 확인하세요. |
| 브라우저에 INVALID_CLIENT / 리디렉트 불일치 | 리디렉트 URI가 **정확히** 일치해야 합니다: `http://127.0.0.1:9271/callback`. `localhost` 아닌 IP, 올바른 포트, 끝에 슬래시 없음. |
| "could not listen on 127.0.0.1:9271" | 포트가 사용 중입니다. `config.json`의 `spotify.redirect_port`를 바꾸고 대시보드 리디렉트 URI도 맞추세요. |
| Connect를 눌렀는데 브라우저가 안 열림 | 헤드리스/SSH에서는 인증 URL이 클립보드에 복사되고 `spotify_auth_url.txt`에 저장됩니다. 아무 브라우저에 붙여넣어 승인하세요. |
| Spotify 가져오기가 "YouTube Music 쿠키 필요"라고 함 | YTM 플레이리스트/좋아요로 가져오려면 로그인이 필요하지만, 로컬 라이브러리 플레이리스트로 가져오는 건 쿠키 없이 됩니다. [참고 자료](#참고-자료)의 쿠키 항목 참고. |

### 계정, 스크로블 & OS 연동

| 증상 | 해결 |
| --- | --- |
| 스크로블이 안 올라감 | 설정 → 계정 확인; 데몬은 시작할 때 계정을 읽으니 연결 후 재시작하세요. |
| Control Center / SMTC / MPRIS에 안 나옴 | 설정 → 재생 → **OS 미디어 컨트롤** 확인; 뭔가 한 번 재생된 뒤부터 표시됩니다. |
| 플라이아웃에 "알 수 없는 앱" / 항목 2개 | `ytt register-media-identity`를 한 번 실행 (항목 2개 = mpv 자체 미디어 세션; mpv ≥ 0.39에서는 자동으로 꺼줍니다). |
| 데스크톱 업데이트 알림이 안 보임 | 업데이트 안내는 About/상태줄에도 남습니다; 데스크톱 알림은 터미널, tmux, OS 알림 지원에 따라 best-effort로 동작합니다. |

### 그 외 전부

| 증상 | 해결 |
| --- | --- |
| DJ Gem이 응답 안 함 | 설정 → DJ Gem에 Gemini API 키를 넣고 **DJ Gem 채팅**을 켜세요. `GEMINI_API_KEY`가 지정되어 있으면 저장된 키보다 우선합니다. |
| 모모링이 멈춰 있거나 안 보임 | 터미널을 넓히고 빈 DJ Gem 대화를 여세요. 큐의 곡을 재생 중이고 애니메이션이 켜져 있어야 움직입니다(플레이어에서 `A`). |
| Atlas가 안 열리거나 패널이 안 보임 | 먼저 라디오 모드로 들어가고(`Alt+Shift+R`), 터미널을 넓힌 뒤 `a` 를 누르세요. 폭이 충분하면 `Tab` 으로 패널을 볼 수 있습니다. |
| 키를 잘못 바꿔서 엉망이 됨 | 설정 → 일반 → **단축키 초기화**. |

그래도 막히면? [이슈를 열고](https://github.com/Ochichan/Yututui/issues) OS를 알려주세요.

## 참고 자료

<details>
<summary><b>원격 제어 & 데몬</b></summary>

`ytt` 가 재생 중이면 아무 셸에서나 제어할 수 있습니다:

```sh
ytt -r pp                  # 재생 / 일시정지   (별칭: toggle, play, pause)
ytt -r next / prev         # 곡 이동
ytt -r volume 40           # 볼륨 지정; up / down 도 가능
ytt -r seek-to 90          # 1:30 지점으로 점프
ytt -r chapter next        # 긴 믹스의 다음 챕터로 이동; prev도 가능
ytt -r streaming on        # 무한 스트리밍: on / off / toggle
ytt -r play "lofi"         # 데몬: 검색해서 첫 결과 재생
ytt -r status              # 한 줄 "지금 재생 중" (--json 스크립트용)
ytt -r info                # owner 종류, 프로토콜, capability (토큰은 표시 안 함)
ytt -r queue-list          # 번호가 붙은 큐; 현재 곡은 >로 표시
ytt -r queue-play 2        # 2번 곡 재생 (큐 번호는 1부터)
ytt -r settings-show       # 비밀값 없는 간단한 설정 요약
ytt -r watch --json        # 기본 player/queue/system 이벤트를 NDJSON으로 구독
ytt -r watch all           # 제공 중인 전체: player, queue, settings, system
```

i3 / sway 미디어 키 연결: `bindsym XF86AudioPlay exec ytt -r pp`.

원격 제어는 같은 컴퓨터의 현재 OS 사용자에게만 열리는 비공개 Unix 소켓 또는 Windows
named pipe를 사용합니다. LAN/HTTP remote가 아니므로 runtime 디렉터리를 공유하거나 외부에
노출하지 마세요. `queue-list`에 표시되는 큐 번호는 1부터 시작합니다.

터미널 없는 재생은 headless 데몬으로:

```sh
ytt daemon start --resume   # 저장된 큐/세션을 복원해 재생
ytt daemon stop             # 데몬 중지 + mpv 정리
```

데몬에서도 스트리밍, 스크로블링, OS 미디어 컨트롤이 그대로 동작합니다. `ytt` 를 두 번 실행해도 두 번째 플레이어가 생기지 않아요(정말 필요하면 `ytt --new-instance`). 전체 명령: `ytt -r --help`, `ytt daemon --help`.

</details>

<details>
<summary><b>스크로블링 설정 (Last.fm / ListenBrainz)</b></summary>

`ytt`는 표준 하프트랙/4분 규칙으로 스크로블하며 좋아요를 Last.fm love와 동기화합니다. 전송 전에 미전송 기록을 디스크에 저장해 앱이 중단된 뒤에도 다시 전송할 수 있습니다. TUI와 데몬 모두에서 동작합니다.

- **Last.fm**. 설정 → **계정** → 브라우저에서 승인, 또는 `ytt auth lastfm`. 자가 빌드 바이너리는 `config.json`의 `scrobble.lastfm.api_key` / `api_secret`으로 직접 설정 가능([API 계정 만들기](https://www.last.fm/api/account/create)).
- **ListenBrainz**. [사용자 토큰](https://listenbrainz.org/settings/)을 설정 → 계정에 붙여넣거나 `ytt auth listenbrainz <token>`. 셀프 호스팅은 `scrobble.listenbrainz.api_url` 설정.
- 아직 배달 안 된 감상 기록은 설정 파일 옆 `scrobble-queue.jsonl`에서 대기하다가 자동으로 배달됩니다.

</details>

<details>
<summary><b>Spotify 가져오기 / 내보내기</b></summary>

```sh
ytt auth spotify --client-id <YOUR-CLIENT-ID>   # 최초 1회 PKCE 브라우저 연결
ytt transfer import <spotify-url-or-id>          # → 새 YTM 플레이리스트
ytt transfer import liked --to likes             # Spotify 좋아요 → YTM 좋아요 (순서 유지)
ytt transfer import <url> --media music-video    # → 별도의 공식 계열 MV 플레이리스트
ytt transfer import liked --media music-video    # Spotify 좋아요도 같은 MV 모드로
ytt transfer import <url> --policy strict        # 더 보수적인 리뷰 중심 매칭
ytt transfer export ytm:<id> --to spotify        # Spotify에 생성/추가 (실시간 동기화 아님)
ytt transfer export ytm:<id> --to spotify:<22-character-playlist-id> --sync --dry-run
                                                  # 기존 플리를 정확히 미러링할 내용 미리보기
ytt transfer backup --dir ~/music-backup --csv   # 모든 YTM 플레이리스트 → JSON (+CSV)
ytt transfer resume <job-id>                     # 레이트 리밋/중단 후 이어하기
```

TUI에서는 설정 → **계정** → *Import from Spotify…*로 가져옵니다. 가져오는 동안 음악 재생을 계속할 수 있습니다. 네 번째 **Music video playlist** 모드는 Library → Playlists에 별도의 뮤직비디오 플레이리스트를 씁니다.

**최초 1회 설정 (~5분).** Development Mode의 Spotify 앱은 직접 허용 목록에 넣은 계정만 받아주므로, 각자 개인용 앱을 하나 만듭니다. [Spotify의 2026 Dev Mode 정책](https://developer.spotify.com/documentation/web-api/tutorials/february-2026-migration-guide)에서는 앱 소유자에게 Premium이 필요하고, 신규 앱은 Client ID 1개와 허용 사용자 최대 5명을 지원합니다. 클라이언트 *시크릿*은 없습니다. PKCE는 시크릿을 안 써요.

1. [developer.spotify.com/dashboard](https://developer.spotify.com/dashboard)에 로그인하고 **Create app**을 누릅니다.
2. **App name**과 **App description**은 아무거나 (예: `yututui`).
3. **Redirect URIs**에 `http://127.0.0.1:9271/callback`을 **정확히** 추가하고 **Add**를 누릅니다. 루프백 IP 리터럴 `127.0.0.1`이어야 하며 **`localhost`는 안 됩니다**(Spotify가 거부). 포트를 바꾸려면 `config.json`의 `spotify.redirect_port`를 설정하고 여기에도 맞추세요.
4. **Which API/SDKs are you planning to use?**에서 **Web API**를 체크합니다.
5. 약관에 동의하고 **Save**.
6. 앱 → **Settings**에서 **Client ID**를 복사합니다 (Client secret은 필요 없음).
7. **User Management**(앱 설정 안)를 열고 이름과 Spotify 계정 이메일로 본인 계정을 추가합니다. 신규 Dev Mode 앱은 이렇게 허용된 사용자를 최대 5명까지 받습니다.
8. ytt에서 **설정 → 계정 → Spotify**로 가서 Client ID를 붙여넣고 **Connect**를 누릅니다 (또는 `ytt auth spotify --client-id <ID>`). 브라우저에 Spotify 승인 페이지가 열리면 승인하면 끝. 브라우저가 안 열리는 헤드리스/SSH 환경에서는 URL이 클립보드에 복사되고 `spotify_auth_url.txt`에도 저장되니 아무 기기에서나 여세요.

매칭은 곡 메타데이터를 쓰며, CJK 제목도 바르게 비교하도록 NFKC로 정규화합니다. 가져오기는 로컬 캐시를 먼저 확인하고, 앨범 정보를 반영하며, YTM 카탈로그를 우선합니다. 공개 YouTube 영상은 마지막 대안입니다. CLI 기본값은 `--policy balanced`입니다. 리뷰할 행이 많아지더라도 보수적으로 매칭하려면 `--policy strict`, 리뷰 행을 줄이려면 `--policy aggressive`, 일반 공개 업로드도 괜찮을 때만 `--allow-user-videos`를 쓰세요. 애매한 곡은 추측하지 않고 작업 리포트에 남깁니다. `--take-best` / `--min-score`로 다시 돌리거나, 큰 플레이리스트는 `--dry-run`으로 확인한 뒤 `ytt transfer resume <job-id>`로 쓰세요.

`--media music-video`는 Spotify 플레이리스트와 `liked`에서 쓸 수 있고, 이름을 따로 주지 않으면 `<원본 이름> (Music Videos)` 플레이리스트를 별도로 만듭니다. YouTube Music의 OMV / OfficialSourceMusic 분류와 다른 신호로 확인된 공식 채널을 우선합니다. 공개 API에 확정적인 "공식 뮤직비디오" 플래그가 없으므로 이 판정은 보증이 아닌 best-effort입니다. 명백히 탈락한 사용자 영상은 리뷰에서도 강제 수락할 수 없고, 미해결 후보는 리포트에 남습니다.

일반 `--to spotify` 내보내기는 의도적으로 비파괴적입니다. 대상을 찾거나 Spotify의 현재 `POST /me/playlists` API로 만든 뒤 없는 곡을 추가합니다. Spotify에만 있는 곡을 지우거나, 중복 위치와 순서를 재현하거나, 이후 수정을 계속 감시하지는 않습니다.

파괴적인 1회성 정확 미러링은 `--to spotify:<22-character-playlist-id> --sync`로 플레이리스트 ID를 명시하세요. 연결된 계정이 소유한 플레이리스트만 허용됩니다. 먼저 `--dry-run`을 실행하면 추가·삭제·재정렬을 미리 볼 수 있고, source 행이 하나라도 미해결이거나 source가 잘렸으면 아무것도 바꾸지 않고 전체 중단합니다. 실행하면 source 순서와 중복 출현을 그대로 보존하고 대상에만 있는 곡을 지웁니다. `--yes`가 없으면 교체 전에 다시 예고하고 묻습니다. `ytt transfer resume <job-id>`도 새 미리보기를 만들고 다시 물으며, `resume <job-id> --yes`만 그 확인을 의도적으로 건너뜁니다.

</details>

<details>
<summary><b>로그인 쿠키 & 파일 위치</b></summary>

**YouTube 접근 설정.** 토큰 요구사항과 공급자 설정은 yt-dlp의 [PO 토큰 안내](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide)를 참고하세요. yt-dlp의 YouTube OAuth 로그인은 더 이상 동작하지 않습니다. 계정 접근이 필요하면 공식 [쿠키 내보내기 안내](https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies)를 따르세요. `ytt doctor --verbose`는 yt-dlp가 불러오는 플러그인 디렉터리를 보여 줍니다. PO 토큰 공급자는 yt-dlp 플러그인이라 그 목록에 있어야 동작합니다.

**쿠키 (선택).** 계정이 필요한 콘텐츠는 YouTube Music 쿠키를 **Netscape 형식**으로 `~/Music/yututui/cookies.txt`(Windows: `%USERPROFILE%\Music\yututui\cookies.txt`)에 내보내고 재시작하세요. **파일은 비밀번호처럼 다루세요.** 위의 내보내기 안내를 따르되, 쿠키도 만료될 수 있으며 지역 제한 콘텐츠 접근을 보장하지는 않습니다.

**설정 & 데이터.**

- 설정: `~/Library/Application Support/yututui/config.json` (macOS) · `~/.config/yututui/config.json` (Linux) · `%APPDATA%\yututui\config.json` (Windows). 그 옆에 `playlists.json`, `scrobble-queue.jsonl`, `transfers/`.
- 다운로드: `~/Music/yututui`. **Download dir** 설정이나 `YTM_DOWNLOAD_DIR`로 변경.
- `GEMINI_API_KEY`와 `YTM_DOWNLOAD_DIR` 환경 변수는 실행 시 저장된 설정보다 우선합니다.

**이식 가능한 개인 데이터 내보내기.** 앱에서 **설정(`o`) → 일반 → 개인 데이터 내보내기**를 선택하거나 다음 명령을 실행하세요:

```sh
ytt data export                         # OS의 다운로드 폴더에 저장
ytt data export --to ~/existing-folder  # 이미 있는 다른 폴더를 선택
ytt data export --schema 1              # 이식 가능한 설정까지 포함한 레거시 스냅샷
```

`--to`에는 파일명이 아닌 **이미 존재하는 폴더**를 지정해야 하며, YuTuTui!가 폴더를 새로 만들지는 않습니다. 다른 로컬 계정이 완성 파일을 바꿔치기할 수 있는 폴더는 거부합니다. 결과는 기존 파일을 덮어쓰지 않는 현재 사용자 전용의 새 버전 JSON 파일 하나입니다. 기본값은 이식 가능한 개인 상태 원장(스키마 2, 청취 기록 활성화 후에는 스키마 3)을 내보내며 곡·라디오 즐겨찾기, 감상 기록, 안전한 곡 메타데이터와 공개 카탈로그 ID를 담은 플레이리스트, 추천 신호·아티스트 선호도·스테이션 취향, 그리고 스키마 3에서는 북마크·이어듣기 위치·DJ 프리셋·Atlas 청취 여권이 포함됩니다. 비밀값을 제거한 이식 가능한 설정까지 함께 내보내려면 레거시 `--schema 1`을 사용하세요.

기본 앱이나 데몬이 실행 중이면 CLI는 그 소유자의 최신 메모리 상태를 내보냅니다. `--new-instance` 플레이어가 함께 실행 중이어도 CLI 대상은 기본 소유자 하나뿐이므로, 각 보조 세션의 최신 상태는 해당 설정 화면에서 따로 내보내세요. 현재 버전의 ytt 소유자가 하나라도 실행 중이면 오프라인 export는 디스크 저장소를 읽지 않습니다.

인증 쿠키, API 키, OAuth 토큰과 계정 식별값; 모든 파일시스템 경로와 기기별 오디오 설정; 재생·원본·아트워크·라디오 스트림 URL; 다운로드·녹음한 미디어와 manifest·sidecar; 전송 대기 중인 스크로블, 전송 작업·리포트와 세션 큐; AI 사용 데이터, 생성 캐시·아트워크 캐시·로그; 관리형 도구의 바이너리·경로, 데스크톱 창 배치와 복구 백업은 제외됩니다.

이 JSON은 **암호화되지 않으며**, 비밀번호나 토큰은 없어도 개인적인 감상 기록은 들어 있습니다. 보관하거나 공유할 때 개인 파일로 다루세요. 다시 가져오는 방법은 아래 내보내기·가져오기 항목에 있습니다.

</details>

<details>
<summary><b>yt-dlp 선택</b></summary>

`ytt`는 관리형 yt-dlp 복사본을 유지하고 다운로드를 SHA-256으로 검증합니다. 관리형과 시스템 버전 중 더 최신인 쪽을 선택합니다. 그래서 셸에서 `yt-dlp --version`으로 보이는 것과 다른 yt-dlp를 실행할 수 있어요. 실제 선택과 후보를 보려면:

```sh
ytt tools status --why
```

복구용 명령:

```sh
ytt tools update              # 관리형 복사본을 지금 갱신
ytt tools use system          # 관리형 yt-dlp를 무시하고 PATH 사용
ytt tools use managed         # 설치된 관리형 복사본에 고정
ytt tools use /path/to/yt-dlp # 특정 실행 파일에 고정
ytt tools unpin               # 기본 managed/system 선택 정책으로 복귀
```

`YTM_YTDLP`는 여전히 가장 강한 override입니다. OS 설정에서 값을 바꿨다면 새 터미널을 열거나 해당 환경 변수를 해제해야 `ytt tools use ...` 설정이 기대대로 적용됩니다.

앱 자체의 yt-dlp 호출은 기본적으로 여러분의 yt-dlp 설정 파일을 무시하므로, 셸 다운로드용 옵션이 파싱 출력을 깨지 않습니다. 앱 파싱 호출에도 yt-dlp 설정을 쓰려면 `YTM_YTDLP_USER_CONFIG=1`. mpv의 `ytdl_hook`을 통한 재생은 여전히 yt-dlp 설정을 따르고, 검색·플레이리스트 조회·메타데이터·프리페치 해석·다운로드만 기본적으로 무시합니다.

</details>

<details>
<summary><b>기기 간 암호화 동기화</b></summary>

즐겨찾기·감상 기록·플레이리스트·취향 신호를 WebDAV 폴더(Nextcloud, ownCloud, 대부분의 NAS)를 통해 여러 기기에서 같은 상태로 유지합니다. 업로드 전에 로컬에서 전부 암호화되므로 서버에는 암호문만 남고, 파일 크기와 시각 외에는 아무것도 알 수 없습니다. 직접 켜기 전까지는 꺼져 있습니다.

```sh
ytt sync setup                        # vault 생성. 복구 키트를 반드시 저장
ytt sync status [--json]              # Off / Up to date / Syncing / Offline — will retry / Needs attention
ytt sync now                          # 지금 로컬과 원격 상태를 병합

ytt sync pair create                  # 10분짜리 일회용 연결 코드 출력
ytt sync pair join <CODE>             # 새 기기에서 실행, 기존 기기에서 승인
ytt sync pair join --resume           # 중단된 연결을 코드 없이 이어서
ytt sync pair cancel                  # 끝내지 않은 로컬 연결 폐기

ytt sync devices [--json]             # 활성/제거된 기기 목록
ytt sync revoke <DEVICE_ID>           # 기기 제거 후 암호화 체크포인트 재잠금
ytt sync recovery export --to <DIR>   # 복구 키트를 검증하고 복사
ytt sync audit [--json]               # 개인 정보를 제거한 동기화 감사 로그
```

WebDAV 자격증명은 화면 표시 없이 입력받으며 명령 인자로는 받지 않습니다. 엔드포인트는 loopback이 아닌 한 HTTPS여야 합니다. status와 audit 출력에서는 엔드포인트·경로·비밀값을 의도적으로 제외합니다.

자체 서명 인증서나 사설 PKI 엔드포인트는 연결별로 사용자 지정 CA(PEM)를 고정할 수 있으며, PEM은 기기 밖으로 전송되거나 로그에 남지 않습니다.

**복구 키트는 이 컴퓨터가 아닌 곳에 보관하세요.** 누구도 대신 재발급할 수 없습니다. 다만 키트만으로 vault를 다시 세우는 명령은 아직 없으니, 키트를 복원 수단으로 믿기보다 승인된 기기를 최소 한 대 남겨 두세요. 기기를 제거하면 그 이후 올라간 모든 것이 다시 잠기지만, 그 기기가 이미 받아 간 내용까지 되돌리지는 못합니다.

앱에서는 **설정(`o`) → 동기화**에 같은 흐름이 있습니다.

</details>

<details>
<summary><b>내 음악 서버 (OpenSubsonic / Navidrome)</b></summary>

```sh
ytt server setup                                   # 서버 연결을 시험하고 저장
ytt server status [--json]                         # 비밀값을 제거한 연결 상태
ytt server remove                                  # 프로필 삭제 (로컬 데이터는 유지)

ytt server scrobbles list [--json]                 # 결정이 필요한 재생 리포트
ytt server scrobbles retry <OPAQUE_ID>             # 미전송으로 간주하고 재시도
ytt server scrobbles mark-sent <OPAQUE_ID>         # 재시도 없이 전송됨으로 처리

ytt server playlists pending [--json]              # 결정이 필요한 플레이리스트 생성
ytt server playlists abandon <LOCAL_PLAYLIST_ID>   # 가드만 잊기 (양쪽 모두 삭제 안 함)

ytt server history enable --experimental           # Navidrome 상세 기록 (기본 꺼짐)
ytt server history disable                         # 저장된 전용 비밀번호도 함께 삭제
```

비밀번호와 API 키는 화면 표시 없이 입력받으며 명령 인자로는 받지 않습니다. 비밀번호 인증은 요청마다 새로 만든 salt 토큰을 쓰므로 평문 비밀번호는 전송되지 않습니다. 실험적 상세 기록은 전용 비밀번호를 따로 요구하며, 꺼도 일반 서버 접속에는 영향이 없습니다.

앱에서는 **설정(`o`) → 음악 서버**.

</details>

<details>
<summary><b>개인 데이터 내보내기 · 가져오기</b></summary>

```sh
ytt data export [--to DIR] [--schema 1|2|3]   # 버전이 붙은 JSON (기본값: 개인 상태 원장, --schema 1은 레거시 설정 포함)
ytt data import <FILE>                        # 병합 미리보기 (기본값)
ytt data import <FILE> --apply                # 원자적으로 적용
```

내보낸 파일은 암호화되지 않으며 감상 기록이 들어 있으므로 개인 파일로 취급하세요. 외부 데이터셋은 아무것도 지우지 않고 병합되고, 같은 데이터셋에서 나온 번들은 인과 순서로 병합되므로 예전 내보내기를 다시 가져와도 최신 감상 기록이 되돌아가지 않습니다.

</details>

## 보안

취약점을 찾으셨나요? 공개 이슈 대신
[GitHub 비공개 취약점 신고](https://github.com/Ochichan/Yututui/security/advisories/new)를
이용해 주세요. 지원 버전과 산출물 검증 방법은 [SECURITY.md](SECURITY.md)에 있습니다.

## 감사 & 라이선스

테스트와 버그 보고에 도움을 주신 [@ZZNN75](https://github.com/ZZNN75) 님께 감사합니다.

[MIT 라이선스](LICENSE)로 배포합니다.

아틀라스 지구본의 해안선은 [Natural Earth](https://www.naturalearthdata.com/)(퍼블릭 도메인) 데이터를 [omarchy-radio-atlas](https://github.com/AksharP5/omarchy-radio-atlas)(MIT)가 정리한 폴리곤으로 사용하며, 지구본 조작 방식도 그 프로젝트를 따랐습니다. 방송국 목록은 커뮤니티가 운영하는 [Radio Browser](https://www.radio-browser.info/)에서 가져옵니다.
