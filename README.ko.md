<p align="center">
  <img src="assets/icons/yututui-mark.svg" width="120" alt="YuTuTui! mark">
</p>

# YuTuTui!

[English](README.md) · **한국어** · [日本語](README.ja.md)

[![Release](https://img.shields.io/github/v/release/Ochichan/Yututui)](https://github.com/Ochichan/Yututui/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/Ochichan/Yututui/ci-pr.yml?branch=main&label=CI)](https://github.com/Ochichan/Yututui/actions/workflows/ci-pr.yml)
[![Downloads](https://img.shields.io/github/downloads/Ochichan/Yututui/total?color=f6c177)](https://github.com/Ochichan/Yututui/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-8aadf4.svg)](LICENSE)

터미널을 떠나지 않고 즐기는 YouTube Music 중심 음악 플레이어입니다. 7개 음악 카탈로그, 클릭해서 점프하는 싱크 가사, 점자로 돌아가는 3D 라디오 지구본, 코드 옆 분할 창에 붙여 두는 미니 데크까지 한 번에 담았습니다. `ytt`로 실행하고 키보드·마우스 편한 쪽으로 조작하세요. Rust와 ratatui로 만든 MIT 오픈소스입니다.

[설치](#설치) · [주요 기능](#무엇이-재미있나요) · [사이드 덱](#side-pane-deck) · [Atlas 지구본](#atlas-mode) · [사용 설명서](MANUAL.ko.md) · [Deep dive](#deep-dive-for-technical-minds)

![가운데 앨범 아트와 하단 재생 컨트롤이 있는 플레이어](docs/media/hero.gif)

[정지 화면 보기](docs/media/player.png) · **[대화형 웹 기능 둘러보기](https://ochichan.github.io/Yututui/)** · [전체 사용 설명서](MANUAL.ko.md) ([English](MANUAL.md) · [日本語](MANUAL.ja.md))

---

## 설치

패키지 매니저(`brew`, `scoop`, `nix`, `yay`)는 `ytt`와 재생 보조 도구(`mpv`, `yt-dlp`, `ffmpeg`)를 함께 설치합니다. 직접 설치 스크립트와 소스 빌드는 `ytt`만 설치하고, 빠진 도구가 있으면 바로 복사해 넣을 설치 명령을 안내해 줍니다.

| OS | 한 줄 설치 |
| --- | --- |
| **macOS** | `brew install Ochichan/tap/yututui` |
| **Windows** | `scoop bucket add extras; scoop bucket add yututui https://github.com/Ochichan/scoop-bucket; scoop install yututui` |
| **Linux (Nix)** | `nix run github:Ochichan/Yututui` |
| **Linux (Arch)** | `yay -S yututui-bin` |
| **Linux (그 외)** | 아래 직접 설치 스크립트 실행 |
| **소스 빌드** | `./install.sh --build` ([Rust](https://rustup.rs) 필요) |

```sh
# macOS / Linux 직접 설치
curl -fsSL https://raw.githubusercontent.com/Ochichan/Yututui/main/install.sh | bash
```

```powershell
# Windows 직접 설치
irm https://raw.githubusercontent.com/Ochichan/Yututui/main/install.ps1 | iex
```

터미널에서 `ytt`를 입력하거나 Windows 시작 메뉴의 **YuTuTui!** 를 열면 바로 시작됩니다. 필요한 도구가 빠졌으면 첫 화면 카드에서 안내하고, 언제든 `ytt doctor`로 점검할 수 있습니다.

---

## 빠른 시작

```sh
ytt
```

1. **`s`** 를 누르고 곡이나 아티스트 이름을 입력한 뒤 **`Enter`**.
2. **`↑`/`↓`** 로 고르고 **`Enter`** 로 바로 재생.
3. **`Ctrl+K`** 로 **커맨드 팔레트**를 열어 플레이리스트·챕터·북마크·설정으로 바로 점프하거나 테마를 실시간 미리 보기하세요.
4. 언제든 **`?`** 를 누르면 내가 바꾼 키까지 반영된 라이브 치트시트가 열립니다.

차근차근 안내를 받고 싶다면 **설정 → 일반 → 비기너 모드**를 켜세요. 다음 실행 때 English / 한국어 / 日本語 선택부터 9단계 투어가 시작됩니다.

<details>
<summary>비기너 모드 미리 보기</summary>

![비기너 모드 첫 단계에서 UI 언어를 고르는 모습](docs/media/onboarding.png)

</details>

---

## 무엇이 재미있나요?

### 선명한 앨범 아트, 클릭하는 싱크 가사, A-B 구간 반복

Kitty, Sixel, iTerm2 이미지 프로토콜을 자동 감지해 커버 아트를 그려 줍니다(미지원 터미널은 halfblock으로 자연스럽게 대체). **`Shift+L`** 을 누르면 싱크 가사가 뜨고, 보이는 가사 줄을 클릭하면 그 시점으로 바로 점프합니다. 타이밍이 살짝 어긋나면 **`z`** / **`Shift+Z`** 로 0.1초씩 밀고 당기세요.

좋아하는 후렴이나 기타 솔로만 반복하고 싶을 땐 **`b`** 로 **A-B 구간 반복**(`Off → A → A-B → Off`)을 걸 수 있고, **설정 → 재생 → 음악이 아닌 구간 건너뛰기**를 켜면 [SponsorBlock](https://sponsor.ajay.app/) 데이터로 YouTube 곡의 말소리·인트로를 건너뜁니다.

<a id="side-pane-deck"></a>

### 코드 옆에 붙여 두는 사이드 덱 (`ytt deck`)

tmux, `masil`, Zellij 옆 분할 창에 아담한 음악 카드만 띄워 두고 코딩할 수 있습니다:

```sh
tmux split-window -h -l 34 "ytt deck"
```

실행 중인 `ytt`에 바로 붙거나, 플레이어가 꺼져 있으면 백그라운드 `ytt daemon`을 자동으로 띄워 줍니다. 앨범 썸네일, 클릭 시크바, 움직이는 이퀄라이저 막대, 재생/볼륨 컨트롤은 물론 세로가 넉넉하면 **`Tab`** 으로 **Up Next / 가사** 서랍까지 오갈 수 있습니다. `q`로 덱만 닫아도 음악은 계속 흘러갑니다.

### 카탈로그 일곱 개, 검색창은 하나

검색에서 **`Tab`** 을 누르면 **YouTube Music**, **SoundCloud**, **Audius**, **Jamendo**, **Internet Archive**, **Radio Browser**, 그리고 내 **OpenSubsonic / Navidrome** 서버를 오가거나 한꺼번에 검색할 수 있습니다. 결과마다 `[SRC]` 태그가 붙어 출처가 한눈에 보입니다.

![카탈로그 선택 메뉴를 펼친 검색 결과](docs/media/sources.png)

<a id="atlas-mode"></a>

### 라디오 모드 & 3D Atlas 지구본

**`Alt+Shift+R`** 로 전용 라디오 모드로 전환한 뒤 **`a`** 를 누르면 **Atlas**가 열립니다. 전 세계 인터넷 라디오 방송국을 점자/ASCII 3D 지구본 위에서 마우스로 돌리고 확대해 클릭 한 번으로 들어 보세요. 이미지 프로토콜이 없어도 잘 보이며, **`r`** 을 누르면 지구 어딘가의 낯선 방송국으로 바로 여행을 떠납니다.

![동아시아 쪽으로 회전하고 확대되는 Atlas 지구본과 옆의 방송국 패널](docs/media/atlas.gif)

*8초 미리 보기.* [27초 전체 영상 (무음)](docs/media/atlas.mp4) · [Atlas 사용법](MANUAL.ko.md#atlas-mode)

<a id="dj-gem"></a>

### DJ Gem & 마스코트 모모링

**`Ctrl+R`** 을 누르면 지금 듣는 곡의 분위기에 맞춰 끝없이 이어지는 스테이션이 시작됩니다. 왜 이 곡이 골라졌는지 궁금하면 **`w`** 를 눌러 보세요.

*"비 오는 날 듣기 좋은 피아노 틀어줘"*, *"새벽 코딩용 플레이리스트 만들어줘"* 처럼 말로 부탁하고 싶다면 **설정 → DJ Gem**에 Gemini API 키를 넣고 **`g`** 를 누르세요. 빈 채팅 화면에서는 점자 마스코트 **모모링**이 내 테마 색깔로 솥 옆에서 음악에 맞춰 움직입니다(API 키 없이도 구경할 수 있어요).

<p align="center">
  <img src="docs/media/dj-gem-momoring.gif" width="306" alt="DJ Gem 시작 화면에서 솥 옆의 모모링이 움직이는 모습을 확대한 장면">
</p>

[DJ Gem과 모모링 안내](MANUAL.ko.md#dj-gem)

### 내 취향대로 꾸미기: 테마·애니메이션·EQ·로컬 덱

- **테마 14종 + 터미널 애니메이션 40종**: `Ctrl+K`에서 테마를 실시간 미리 보기로 고르거나 34개 색 역할을 직접 커스텀할 수 있고, 수족관·ASCII 도넛·불꽃놀이·플라즈마·파이프 같은 배경 애니메이션 40종을 켤 수 있습니다.
- **오디오 & 뮤직비디오**: 프리셋을 지원하는 10밴드 EQ, 출력 장치 선택, 라우드니스 노멀라이즈, 그리고 **`v`** 로 작은 mpv 창에 띄우는 뮤직비디오 오버레이까지 갖췄습니다.
- **다운로드 & 오프라인 로컬 덱**: **`d`**(목록 전체는 `Shift+D`)로 커버 아트·태그가 들어간 `.m4a` 파일을 저장하고, 라이브러리에서 **`Alt+Shift+L`** 을 누르면 오프라인 전용 **로컬 덱**과 빠른 `Ctrl+F` 검색을 쓸 수 있습니다.
- **어디서든 제어**: 미디어 키, macOS Control Center + `yututray` 메뉴바 미니 플레이어, Windows SMTC + 트레이 미니 플레이어, Linux MPRIS, 셸 원격 제어 `ytt -r`, 터미널 없이 도는 `ytt daemon`까지 지원합니다.
- **가볍고 빠름**: 수십 밀리초 안에 열리고, 대기 시 약 ~5 MiB(재생 중 ~25–39 MiB), 바이너리 ~10 MiB 수준을 유지합니다. 맨몸 Linux 콘솔이나 오래된 SSH에서는 CP437 **레트로 모드**로 깔끔하게 전환됩니다. *(상세 측정치는 [Deep dive for technical minds](#deep-dive-for-technical-minds)에 있습니다.)*

![비기너 모드 안내가 열린 플레이어 주변의 수족관 애니메이션](docs/media/animations.gif)

<details>
<summary>추가 스크린샷: 오디오·EQ 설정 및 트랙 우클릭 메뉴</summary>

<a href="docs/media/audio-output.png"><img src="docs/media/audio-output.png" width="620" alt="오디오 출력, EQ 프리셋과 주파수 슬라이더가 보이는 재생 설정"></a>

<a href="docs/media/context-menu.png"><img src="docs/media/context-menu.png" width="620" alt="재생, 큐 추가, 즐겨찾기, 플레이리스트 추가, 다운로드가 있는 검색 결과 우클릭 메뉴"></a>

</details>

---

## 자주 쓰는 키

앱에서 **`?`** 를 누르면 전체 키 목록이 표시됩니다(**설정 → 핫키**에서 자유롭게 변경 가능).

| 키 | 동작 |
| --- | --- |
| `Space` · `,` / `.` | 재생 / 일시정지 · 이전 곡 / 다음 곡 |
| `←` / `→` · `↑` / `↓` | 탐색 · 볼륨 |
| `Ctrl+K` | 커맨드 팔레트 (퍼지 명령·점프·실시간 테마 미리 보기) |
| `s` · `l` · `c` | 검색 (`Tab`으로 카탈로그 전환) · 라이브러리 · 큐 |
| `x` · `r` · `b` | 셔플 · 반복 · A-B 구간 반복 (`Alt+Shift+B`로 해제) |
| `f` · `d` / `Shift+D` | 좋아요/싫어요 · 곡 다운로드 / 목록 전체 다운로드 |
| `Shift+L` · `z` / `Shift+Z` | 싱크 가사 (줄 클릭 시 점프) · 타이밍 ±0.1초 조절 |
| `v` · `!` / `@` | 뮤직비디오 창 · 이전 / 다음 챕터 |
| `Ctrl+B` · `Shift+S` | 북마크·청취 기록 · 수면 타이머 |
| `Shift+B` | 하단 플레이어 바 접기 / 펼치기 |
| `Alt+Shift+R` · `a` | 라디오 모드 · Atlas 3D 지구본 (라디오 안에서) |
| `Alt+Shift+L` | 로컬 덱 (라이브러리에서) |
| `Ctrl+R` · `w` · `g` | 무한 스트리밍 · 추천 이유 보기 · DJ Gem 채팅 |
| `o` · `?` · `Ctrl+Q` | 설정 · 키 도움말 · 종료 |

> **팁:** 한글 두벌식 자판 그대로 단축키가 동작합니다(`ㅂ` = `q` 등) — 한/영 키를 바꿀 필요가 없어요. 마우스 클릭, 우클릭 메뉴, 휠 볼륨 조절, 드래그 범위 선택도 전부 지원합니다.

---

<a id="문제-해결"></a>

## 빠른 문제 해결

문제가 생기면 먼저 `ytt doctor`를 실행해 보세요(YouTube 스트림 오류는 `ytt doctor --verbose`, 터미널 기능 확인은 `ytt doctor terminal --json`).

<a id="재생"></a>

| 증상 | 빠른 해결 |
| --- | --- |
| 아무것도 재생되지 않음 | `ytt doctor`로 `mpv`(macOS/Linux 0.33 이상)와 `yt-dlp` 설치 상태를 확인하세요. |
| 어제는 됐는데 오늘 안 됨 | YouTube 변경 영향일 수 있습니다. `ytt tools update`(문제 시 `ytt tools use system`)를 실행하세요. |
| 403 / 429 또는 스트림 거부 오류 | `ytt doctor --verbose`로 쿠키·JS 런타임을 점검하고 [PO 토큰 안내](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide)를 확인하세요. |
| 앨범 아트가 안 보임 | 기본값은 꺼짐입니다. **설정 → 일반 → 앨범 아트**를 켜고 재시작하세요. |
| Apple Terminal / VS Code에서 아트가 각져 보임 | 해당 터미널은 네이티브 이미지 프로토콜이 없어 halfblock이 정상 동작입니다. |
| 소리가 다른 장치로 나감 | **설정 → 재생 → 오디오 출력**에서 원하는 장치를 선택하세요. |

터미널·Spotify·스크로블링·OS 미디어 연동·DJ Gem·Atlas 관련 상세 표는 아래 Deep Dive와 [사용 설명서 9장](MANUAL.ko.md#chapter-9)에 있습니다. 그래도 해결되지 않으면 OS 정보와 함께 [이슈](https://github.com/Ochichan/Yututui/issues)를 열어 주세요.

---

<a id="deep-dive-for-technical-minds"></a>
<a id="참고-자료"></a>

<details>
<summary><b>Deep dive for technical minds</b> — 벤치마크, 아키텍처, CLI 레퍼런스 &amp; 고급 설정</summary>

<br>

### 벤치마크 & 리소스 사용량

100×30 tmux 터미널에서 빈 큐 대기 상태와 20분 로컬 WAV 무음 재생 상태의 전체 프로세스 트리(`ytt`·guardian·`mpv`)를 8초 안정화 뒤 측정했습니다. CPU 100%는 논리 코어 하나 기준이며, dirty 메모리는 macOS `vmmap` TOTAL DIRTY(2026-12-09)와 Linux `smaps_rollup` `Private_Dirty + Shared_Dirty`(2026-12-05)입니다.

| 장비 | 대기 CPU (%) | 재생 CPU (%) | 대기 dirty (MiB) | 재생 dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.165 | 2.815 | 4.45 | 39.47 |
| NixOS · Ryzen 5 7530U | 0.150 | 1.249 | 5.66 | 24.84 |
| NixOS · i5-1340P | 0.150 | 1.498 | 5.68 | 24.78 |

`ytt`가 첫 재생 시점에 guardian과 `mpv`를 지연 기동하고 미디어 해제 후 30초 유휴 시 자동 종료하므로 대기 중에는 TUI 프로세스만 상주합니다(macOS dirty 4.45 MiB, Ryzen 5 7530U RSS 34.57 MiB, i5-1340P RSS 31.70 MiB). 헤드리스 오디오 플래그, `--cache=auto`, 네트워크 스트림 `--cache-secs=120` 상한, macOS 할당자 메모리 반환으로 Mac 재생 dirty RAM이 로컬 WAV 39 MiB 부근, HTTP WAV 32.04 MiB(정지 후 23.86 MiB)로 유지됩니다. macOS arm64 릴리스 `ytt` 바이너리는 기능 축소 없이 10.05 MiB(1.8.1 14.59 MiB 대비 -31.1%, 최적화 전 `opt-level = 3` 19.26 MiB 대비 -47.8%)입니다.

<details>
<summary>시작·탐색·렌더링 세부 수치</summary>

시작 시간 중앙값(조건별 macOS 30회 · NixOS 10회, tmux 실행부터 첫 화면 / 첫 키 응답까지, ms):

| 장비 | 새 프로필 (ms) | 데이터 있음 · 빈 앱 캐시 (ms) | 데이터 있음 · 재실행 (ms) |
| --- | ---: | ---: | ---: |
| macOS · M5 Pro | 44.0 / 60.8 (p95: 52.5 / 70.0) | 22.1 / 37.1 (p95: 26.1 / 41.6) | 22.7 / 37.2 (p95: 26.7 / 42.3) |
| NixOS · Ryzen 5 7530U | 16.5 / 22.2 | 12.7 / 18.9 | 12.8 / 19.0 |
| NixOS · i5-1340P | 48.7 / 59.0 | 37.6 / 48.7 | 37.9 / 48.2 |

macOS 내부 시작 추적 `first_draw`는 새 프로필 5.21 ms, 데이터 있는 프로필 6.60 ms이며, 멀티플렉서 활성 확인 사전 병렬화·halfblock 전용 터미널 단락·초기 설정 `fsync` 지연으로 연결된 tmux 새 프로필 첫 화면 표시를 294.0 ms에서 44.0 ms로 줄였습니다.

로컬 재생·탐색 중앙값(무음 출력, 탐색·일시정지 12-05 15회 반복, macOS 유휴 후 첫 재생 12-09 재측정):

| 장비 | 첫 탐색 (ms) | 재탐색 (ms) | 일시정지 (ms) | 유휴 후 첫 재생 (ms) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 1.55 | 32.94 | 1.81 | 295.1 (HTTP 274.9) |
| NixOS · Ryzen 5 7530U | 1.18 | 32.84 | 0.73 | 509.2 |
| NixOS · i5-1340P | 2.56 | 34.12 | 2.31 | 889.7 |

`mpv`가 준비된 상태에서는 새 트랙이 중앙값 112–126 ms 안에 100 ms 재생 지점에 도달합니다. `tui_render_perf`(macOS M5 Pro, 21장면 × 4,000회)에서는 21개 중 17개 장면이 프레임당 힙 할당 `0`건(`0 B`)을 달성해 총 할당 횟수 -90.7%(1,339,144 → 124,467), 할당 바이트 -97.8%(222.74 MiB → 4.84 MiB), p95 갱신~그리기 시간 24.0–44.2% 단축을 기록했습니다.

</details>

<details>
<summary>1.8.1 최적화 이전 기준값 &amp; 1.7.7 YouTube 스트리밍 참고값</summary>

1.8.1 기준값(2026-12-04, 로컬 WAV 무음 출력):

| 장비 | 대기 CPU (%) | 재생 CPU (%) | 대기 dirty (MiB) | 재생 dirty (MiB) |
| --- | ---: | ---: | ---: | ---: |
| macOS · M5 Pro | 0.157 | 1.701 | 47.01 | 303.25 |
| NixOS · Ryzen 5 7530U | 0.533 | 2.111 | 31.27 | 67.54 |
| NixOS · i5-1340P | 0.367 | 1.778 | 31.08 | 67.06 |

방법론과 원시 CSV는 [1.8.1 측정 보고서와 표본](docs/performance/1.8.1/README.md)에 있습니다.

1.7.7 YouTube 스트리밍 참고값(2026-09-30, 100×30 터미널, 아트·애니메이션 꺼짐, `8QPyFlJNmus` + Streaming ON, 무음 출력; 서로 다른 기기·OS 고유 지표이므로 OS 효율 순위가 아님):

| OS | 상태 | TUI CPU % | TUI DIRTY / WS MiB | 트리 CPU % | 트리 DIRTY / WS MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| macOS (M5 Pro) | Idle | 0.078 | 6.56 | 0.100 | 47.39 |
| macOS (M5 Pro) | 재생 + Streaming | 0.222 | 22.27 | 1.730 | 192.57 |
| Debian (Ryzen 5 7530U) | Idle | 0.267 | 10.12 | 0.372 | 26.96 |
| Debian (Ryzen 5 7530U) | 재생 + Streaming | 0.422 | 12.50 | 2.350 | 54.90 |
| Windows (i5-1340P) | Idle | 0.427 | 4.04 | 0.514 | 16.86 |
| Windows (i5-1340P) | 재생 + Streaming | 0.800 | 5.51 | 3.834 | 37.80 |

</details>

---

### 프로세스 안전, InnerTube & 터미널 수명 관리

- **빠른 스트림 해석**: 익명 YouTube Music/영상 검색 및 스트림 해석은 직접 InnerTube 클라이언트를 먼저 시도하고(인메모리 스트림 캐시·실패 쿨다운 포함), 쿠키·PO 토큰·명시적 `--ytdl-format` 옵션이 필요할 때 `yt-dlp`로 자동 전환합니다.
- **고아 `mpv` 방지**: `ytt`는 모든 OS에서 heartbeat를 감시하는 비공개 guardian을 통해 `mpv`를 실행합니다. macOS·Linux는 상속 `fd://` IPC lease(`mpv ≥ 0.33` 필요), Linux는 `PR_SET_PDEATHSIG`, Windows는 kill-on-close Job Object를 추가합니다. 대화형 TUI는 첫 재생 때 `mpv`를 지연 기동하고 미디어 해제 후 30초 유휴 시 종료하며, `ytt daemon` 역시 재생 요청 전까지 유휴 `mpv`를 띄우지 않습니다.
- **터미널 수명 감지**: Unix TUI는 직접/conmon PTY와 지원하는 `tmux`, `masil`, GNU `screen`, `Zellij` 클라이언트가 사라지면 깔끔하게 종료합니다(모호한 멀티플렉서 조회는 독립된 2회 실패 시 종료). 유지된 ConPTY / tmux-control broker나 같은 멀티플렉서 중첩 환경에서는 `ytt daemon`이나 호스트 측 supervisor를 쓰세요. 자세한 표: [docs/terminal-compatibility.md](docs/terminal-compatibility.md).
- **공유 코어**: `PositionClock`, SponsorBlock 건너뛰기 정책, 크로스페이드 게이트, A-B 루프 상태는 `crates/yututui-core`에 통합되어 TUI와 데몬이 동일한 규칙을 사용합니다.

---

### 다운로드 검증 (체크섬 & provenance)

모든 릴리스에는 `checksums.txt`(SHA-256)와 GitHub 빌드 provenance attestation이 포함됩니다:

```sh
# main 대신 최신 릴리스에 고정된 설치 스크립트 실행:
curl -fsSL https://github.com/Ochichan/Yututui/releases/latest/download/install.sh | bash

# 체크섬 검증 (산출물과 checksums.txt를 같은 폴더에 두고):
sha256sum -c --ignore-missing checksums.txt        # macOS: shasum -a 256 -c

# GitHub 빌드 provenance 검증 (GitHub CLI):
gh attestation verify yututui-linux-x64.tar.gz --repo Ochichan/Yututui
```

---

### 트레이 보조 앱 (`yututray`, macOS / Windows)

macOS와 Windows 릴리스에는 네이티브 메뉴바/알림 영역 미니 플레이어 `yututray`가 함께 들어갑니다.

| 채널 | 설치되는 항목 | 트레이 시작 |
| --- | --- | --- |
| macOS Homebrew | `ytt`, `yututray`, 런타임 도구 | `yututray --background` |
| Windows Scoop | `ytt.exe`, `yututray.exe`, 런타임 도구, 시작 메뉴 바로가기 | `yututray --background` 또는 **YuTuTray!** |
| 직접 설치 / 소스 스크립트 | `ytt` (macOS/Windows는 `yututray` 포함) | `yututray --background` |
| Linux | MPRIS 연동이 포함된 `ytt` | 별도 트레이 앱 없음 |

로그인 시 자동 실행은 선택 사항입니다(`yututray --install-startup`). `yututray --background`는 트레이 전용, `--mini`는 미니 플레이어를 바로 엽니다(실행 중 재실행 시 기존 미니 플레이어에 포커스). 고정하지 않으면 popover처럼 포커스 이탈 시 숨고, 고정하면 항상 위 + 모니터 기준 위치를 기억합니다.

---

### 원격 제어 (`ytt -r`), 헤드리스 데몬 & `ytt deck`

같은 컴퓨터의 현재 OS 사용자 전용 Unix 소켓 / Windows named pipe로 실행 중인 `ytt`나 `ytt daemon`을 제어합니다(LAN/HTTP 원격 아님):

```sh
ytt -r pp                         # 재생 / 일시정지 (별칭: toggle, play, pause)
ytt -r next / prev                # 곡 이동
ytt -r volume 40                  # 볼륨 지정 (up / down 가능)
ytt -r seek-to 90                 # 1:30 지점으로 점프
ytt -r ab-loop [cycle|a|b|clear]  # A-B 구간 반복
ytt -r chapter next               # 다음 챕터 (prev 가능)
ytt -r streaming on               # 무한 스트리밍: on / off / toggle
ytt -r play "lofi"                # 데몬: 검색 후 첫 결과 재생
ytt -r status [--json]            # 현재 재생 상태
ytt -r info                       # owner 종류, 프로토콜, capability
ytt -r queue-list / queue-play 2  # 1부터 시작하는 큐 목록 및 이동
ytt -r settings-show              # 비밀값 없는 설정 요약
ytt -r watch [--json] [all]       # 실시간 Protocol v8 NDJSON 이벤트 구독

ytt daemon start [--resume]       # 터미널 없는 백그라운드 플레이어
ytt daemon stop                   # 데몬 중지 및 mpv 정리

ytt deck [--no-art] [--no-visualizer] [--no-auto-start] [--resume] [--theme <preset>]
```

`ytt`를 두 번 실행해도 새 플레이어를 중복 실행하지 않습니다(`ytt --new-instance`로 강제 가능). i3/sway 미디어 키 예시: `bindsym XF86AudioPlay exec ytt -r pp`. 전체 옵션: `ytt -r --help`, `ytt daemon --help`, `ytt deck --help`.

---

### 스크로블링, Spotify 전송, 쿠키, `yt-dlp`, 동기화 & 음악 서버

<details>
<summary><b>스크로블링 (Last.fm / ListenBrainz)</b></summary>

표준 하프트랙/4분 규칙을 따르고 좋아요를 Last.fm love와 동기화합니다. 미전송 기록은 `scrobble-queue.jsonl`에 먼저 저장해 중단 뒤에도 재전송하며, TUI와 데몬 모두에서 동작합니다.

- **Last.fm**: **설정 → 계정** 또는 `ytt auth lastfm` (자가 빌드는 `config.json`의 `scrobble.lastfm.api_key` / `api_secret` 사용 가능).
- **ListenBrainz**: **설정 → 계정**에 [사용자 토큰](https://listenbrainz.org/settings/) 입력 또는 `ytt auth listenbrainz <token>` (셀프 호스팅: `scrobble.listenbrainz.api_url`).

</details>

<details>
<summary><b>Spotify 가져오기 / 내보내기</b></summary>

```sh
ytt auth spotify --client-id <YOUR-CLIENT-ID>   # 최초 1회 PKCE 연결 (시크릿 불필요)
ytt transfer import <spotify-url-or-id>          # → 새 YTM 플레이리스트
ytt transfer import liked --to likes             # Spotify 좋아요 → YTM 좋아요 (순서 유지)
ytt transfer import <url> --to local:Name        # → 로컬 라이브러리 플레이리스트 (YTM 쿠키 불필요)
ytt transfer import <url> --media music-video    # → 공식 계열 MV 플레이리스트
ytt transfer import <url> --policy strict        # 보수적인 리뷰 중심 매칭
ytt transfer export ytm:<id> --to spotify        # 생성/추가 (비파괴적)
ytt transfer export ytm:<id> --to spotify:<22-char-id> --sync --dry-run
                                                  # 파괴적 정확 미러링 미리 보기
ytt transfer backup --dir ~/music-backup --csv   # 모든 YTM 플레이리스트 백업
ytt transfer resume <job-id>                     # 중단/제한 후 이어하기
```

앱 안에서는 **설정 → 계정 → Spotify에서 가져오기…** 로 실행할 수 있습니다. Spotify 개발자 대시보드 설정(`http://127.0.0.1:9271/callback`, Web API, [2026 Dev Mode 규칙](https://developer.spotify.com/documentation/web-api/tutorials/february-2026-migration-guide)에 따른 User Management 허용 목록)은 [사용 설명서 5장](MANUAL.ko.md#chapter-5)을 참고하세요.

</details>

<details>
<summary><b>로그인 쿠키 &amp; 파일 위치</b></summary>

- **YouTube 접근 & 쿠키(선택)**: PO 토큰 플러그인은 yt-dlp [PO 토큰 안내](https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide)를 따르세요(`ytt doctor --verbose`가 플러그인 디렉터리를 표시하며, yt-dlp YouTube OAuth 로그인은 더 이상 동작하지 않습니다). 계정 필요 콘텐츠는 Netscape 형식 쿠키를 `~/Music/yututui/cookies.txt`(Windows: `%USERPROFILE%\Music\yututui\cookies.txt`)에 저장하고 비밀번호처럼 관리하세요.
- **설정 & 데이터**: `~/Library/Application Support/yututui/config.json` (macOS) · `~/.config/yututui/config.json` (Linux) · `%APPDATA%\yututui\config.json` (Windows). 같은 폴더에 `playlists.json`, `scrobble-queue.jsonl`, `transfers/`가 저장됩니다.
- **다운로드**: `~/Music/yututui` (**Download dir** 또는 `YTM_DOWNLOAD_DIR`로 변경). `GEMINI_API_KEY`와 `YTM_DOWNLOAD_DIR`은 실행 시 저장된 설정보다 우선합니다.

</details>

<details>
<summary><b>yt-dlp 선택 (<code>ytt tools</code>)</b></summary>

`ytt`는 SHA-256 검증된 관리형 `yt-dlp` 복사본을 유지하며 관리형과 시스템 `PATH` 중 더 최신 버전을 자동 선택합니다.

```sh
ytt tools status --why        # 현재 선택과 후보 확인
ytt tools update              # 관리형 복사본 갱신
ytt tools use system          # 관리형 무시하고 PATH 사용
ytt tools use managed         # 관리형 복사본에 고정
ytt tools use /path/to/yt-dlp # 특정 바이너리에 고정
ytt tools unpin               # 자동 선택 정책으로 복귀
```

`YTM_YTDLP`가 최우선입니다. 앱 파싱용 `yt-dlp` 호출은 사용자 설정 파일을 기본 무시합니다(`YTM_YTDLP_USER_CONFIG=1`로 재활성화 가능, mpv `ytdl_hook`은 항상 사용자 설정 반영).

</details>

<details>
<summary><b>WebDAV 암호화 동기화 (<code>ytt sync</code>)</b></summary>

즐겨찾기·감상 기록·플레이리스트·취향 신호·청취 기록을 WebDAV(Nextcloud, ownCloud, NAS)로 종단간 암호화 동기화합니다. 기본 꺼짐이며 loopback 외에는 HTTPS 필수, 커스텀 CA(PEM) 고정을 지원합니다.

```sh
ytt sync setup | status [--json] | now
ytt sync pair create | pair join <CODE> | pair join --resume | pair cancel
ytt sync devices [--json] | revoke <DEVICE_ID> | recovery export --to <DIR> | audit [--json]
```

복구 키트는 다른 기기에 보관하고 승인된 기기를 최소 1대 유지하세요. 앱에서는 **설정(`o`) → 동기화**, 상세 안내는 [사용 설명서 7장](MANUAL.ko.md#chapter-7).

</details>

<details>
<summary><b>개인 음악 서버 — OpenSubsonic / Navidrome (<code>ytt server</code>)</b></summary>

```sh
ytt server setup | status [--json] | remove
ytt server scrobbles list [--json] | retry <OPAQUE_ID> | mark-sent <OPAQUE_ID>
ytt server playlists pending [--json] | abandon <LOCAL_PLAYLIST_ID>
ytt server history enable --experimental | disable
```

비밀번호·API 키는 화면 표시 없이 입력받으며 요청별 salted 토큰으로 인증합니다. 앱에서는 **설정(`o`) → 음악 서버**([사용 설명서 8장](MANUAL.ko.md#chapter-8)).

</details>

<details>
<summary><b>개인 데이터 내보내기 · 가져오기 (<code>ytt data</code>)</b></summary>

```sh
ytt data export [--to DIR] [--schema 1|2|3]   # 소유자 전용 버전 JSON (비암호화; 비밀값·경로·미디어 제외)
ytt data import <FILE> [--apply]              # 기본은 미리 보기; --apply 시 인과 순서 병합
```

스키마 차이와 실행 중인 소유자 잠금 규칙은 [사용 설명서 6장](MANUAL.ko.md#chapter-6)을 참고하세요.

</details>

---

### 상세 문제 해결

<details>
<summary><b>화면, 터미널, Spotify, 계정 및 기타 증상</b></summary>

| 영역 | 증상 | 해결 |
| --- | --- | --- |
| **설치** | `ytt: command not found` | 새 터미널을 열거나 설치 스크립트가 출력한 `PATH` 줄을 추가하세요. |
| **터미널** | 터미널 liveness 오류로 TUI 종료 | `ytt doctor terminal --json`으로 failure class/stage를 확인하세요. 터미널 종료 후에도 재생하려면 `ytt daemon`을 쓰세요([상세](docs/terminal-compatibility.md#terminal-lifetime-detection)). |
| **터미널** | `Ctrl+Backspace`가 `Ctrl+H`처럼 동작 | 직접 연결 최신 터미널은 정확한 프로토콜을 협상하고, 레거시/멀티플렉서에서는 기본 바인딩 동안 `^H`를 안전한 단어 삭제용으로 예약합니다([상세](docs/terminal-compatibility.md#keyboard-input-modes)). |
| **터미널** | 맨몸 Linux TTY·구형 SSH 화면 깨짐 | **설정 → 그래픽 → 레트로 모드**를 켜면 CP437 + ASCII 아트로 전환됩니다. |
| **영상** | SSH / 맨몸 TTY에서 `v` 무반응 | 뮤직비디오 오버레이는 `mpv` GUI 창이라 데스크톱 세션이 필요합니다. |
| **Spotify** | HTTP 403 / 허용 목록 없음 | Spotify 개발자 대시보드 *User Management*에 본인 계정을 추가하고 Client ID를 확인하세요. |
| **Spotify** | `INVALID_CLIENT` / 리디렉트 불일치 | 정확히 `http://127.0.0.1:9271/callback` 이어야 합니다(`localhost` 불가, 끝 슬래시 불가). |
| **Spotify** | `9271` 포트 충돌 / SSH에서 브라우저 안 열림 | `config.json`의 `spotify.redirect_port`와 대시보드를 함께 변경하세요. 헤드리스/SSH에서는 `spotify_auth_url.txt`에 저장된 URL을 쓰세요. |
| **Spotify** | "YouTube Music 쿠키 필요" 오류 | YTM 플레이리스트/좋아요로 가져올 때만 쿠키가 필요하며, `--to local:Name`은 쿠키 없이 됩니다. |
| **계정** | 스크로블이 안 올라감 | **설정 → 계정** 확인 후 `ytt daemon`을 재시작하세요. |
| **OS 미디어** | 플라이아웃 미표시 / 항목 2개 | **설정 → 재생 → OS 미디어 컨트롤** 확인 후 1곡 재생; `ytt register-media-identity` 실행(`mpv ≥ 0.39`는 중복 세션 자동 비활성화). |
| **DJ Gem** | 응답 없음 / 모모링 정지 | Gemini API 키 + **DJ Gem 채팅** 확인(`GEMINI_API_KEY` 우선). 모모링은 빈 채팅 화면에서 큐 곡 재생 + 애니메이션 켜짐(`A`) 상태일 때 움직입니다. |
| **Atlas** | 안 열리거나 패널 없음 | 넓은 터미널에서 라디오 모드(`Alt+Shift+R`) → `a`, 패널은 `Tab`. |
| **단축키** | 키 설정이 꼬임 | **설정 → 일반 → 단축키 초기화**. |

</details>

</details>

---

## 보안, 감사 & 라이선스

- **보안**: 취약점은 공개 이슈 대신 [GitHub 비공개 취약점 신고](https://github.com/Ochichan/Yututui/security/advisories/new)로 알려 주세요. 지원 버전과 검증 절차는 [SECURITY.md](SECURITY.md)에 있습니다.
- **감사**: 테스트와 버그 보고에 도움을 주신 [@ZZNN75](https://github.com/ZZNN75) 님께 감사드립니다.
- **라이선스 & 출처**: [MIT](LICENSE). Atlas 지구본 해안선은 [Natural Earth](https://www.naturalearthdata.com/)(퍼블릭 도메인) 데이터를 [omarchy-radio-atlas](https://github.com/AksharP5/omarchy-radio-atlas)(MIT) 폴리곤으로 사용하며, 방송국 목록은 [Radio Browser](https://www.radio-browser.info/)에서 가져옵니다.
