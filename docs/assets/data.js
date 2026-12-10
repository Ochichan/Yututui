/* YuTuTui! Interactive Experience — authentic app data (themes, EQ, catalog, radio, Atlas world) */
(function (global) {
  "use strict";

  /* Exact 14 built-in themes derived from src/theme.rs */
  var THEMES = [
    {
      id: "rose_pine",
      label: "Rosé Pine",
      bg: "#191724",
      surface: "#1f1d2e",
      fg: "#E0DEF4",
      subtle: "#908CAA",
      muted: "#6E6A86",
      border: "#C4A7E7",
      borderMuted: "#403D52",
      accent: "#9CCFD8",
      accentAlt: "#C4A7E7",
      selBg: "#C4A7E7",
      selFg: "#191724",
      ok: "#31748F",
      warn: "#F6C177",
      err: "#EB6F92",
      light: false
    },
    {
      id: "default",
      label: "Default",
      bg: "#1E1E2E",
      surface: "#252538",
      fg: "#CDD6F4",
      subtle: "#A6ADC8",
      muted: "#82879E",
      border: "#CBA6F7",
      borderMuted: "#45475A",
      accent: "#89DCEB",
      accentAlt: "#CBA6F7",
      selBg: "#CBA6F7",
      selFg: "#1E1E2E",
      ok: "#A6E3A1",
      warn: "#F9E2AF",
      err: "#F38BA8",
      light: false
    },
    {
      id: "tokyo_night",
      label: "Tokyo Night",
      bg: "#1A1B26",
      surface: "#222436",
      fg: "#C0CAF5",
      subtle: "#A9B1D6",
      muted: "#565F89",
      border: "#BB9AF7",
      borderMuted: "#3B4261",
      accent: "#7DCFFF",
      accentAlt: "#BB9AF7",
      selBg: "#BB9AF7",
      selFg: "#1A1B26",
      ok: "#9ECE6A",
      warn: "#E0AF68",
      err: "#F7768E",
      light: false
    },
    {
      id: "dracula",
      label: "Dracula",
      bg: "#282A36",
      surface: "#303341",
      fg: "#F8F8F2",
      subtle: "#9EA2C9",
      muted: "#6272A4",
      border: "#FF79C6",
      borderMuted: "#44475A",
      accent: "#8BE9FD",
      accentAlt: "#FF79C6",
      selBg: "#FF79C6",
      selFg: "#282A36",
      ok: "#50FA7B",
      warn: "#F1FA8C",
      err: "#FF5555",
      light: false
    },
    {
      id: "nord",
      label: "Nord",
      bg: "#2E3440",
      surface: "#363D4C",
      fg: "#ECEFF4",
      subtle: "#D8DEE9",
      muted: "#7B88A1",
      border: "#B48EAD",
      borderMuted: "#434C5E",
      accent: "#88C0D0",
      accentAlt: "#B48EAD",
      selBg: "#B48EAD",
      selFg: "#2E3440",
      ok: "#A3BE8C",
      warn: "#EBCB8B",
      err: "#BF616A",
      light: false
    },
    {
      id: "gruvbox",
      label: "Gruvbox",
      bg: "#282828",
      surface: "#32302F",
      fg: "#EBDBB2",
      subtle: "#A89984",
      muted: "#928374",
      border: "#D3869B",
      borderMuted: "#504945",
      accent: "#8EC07C",
      accentAlt: "#D3869B",
      selBg: "#D3869B",
      selFg: "#282828",
      ok: "#B8BB26",
      warn: "#FABD2F",
      err: "#FB4934",
      light: false
    },
    {
      id: "solarized_dark",
      label: "Solarized Dark",
      bg: "#002B36",
      surface: "#073642",
      fg: "#93A1A1",
      subtle: "#839496",
      muted: "#657B83",
      border: "#D33682",
      borderMuted: "#0B4654",
      accent: "#2AA198",
      accentAlt: "#D33682",
      selBg: "#D33682",
      selFg: "#002B36",
      ok: "#859900",
      warn: "#B58900",
      err: "#DC322F",
      light: false
    },
    {
      id: "midnight",
      label: "Midnight",
      bg: "#0B1020",
      surface: "#121A30",
      fg: "#E6EDF7",
      subtle: "#94A3B8",
      muted: "#7689A3",
      border: "#F472B6",
      borderMuted: "#243044",
      accent: "#38BDF8",
      accentAlt: "#F472B6",
      selBg: "#F472B6",
      selFg: "#0B1020",
      ok: "#22C55E",
      warn: "#FACC15",
      err: "#FB7185",
      light: false
    },
    {
      id: "local_launch",
      label: "Local Launch",
      bg: "#061827",
      surface: "#0C2438",
      fg: "#D8ECFF",
      subtle: "#9BB6D7",
      muted: "#6C86A5",
      border: "#5CC8FF",
      borderMuted: "#24415F",
      accent: "#5CC8FF",
      accentAlt: "#A8B5FF",
      selBg: "#A8B5FF",
      selFg: "#061827",
      ok: "#5DE4A3",
      warn: "#FFD166",
      err: "#FF6B8A",
      light: false
    },
    {
      id: "terminal_green",
      label: "Terminal Green",
      bg: "#001A10",
      surface: "#042619",
      fg: "#D7FFE4",
      subtle: "#78B88F",
      muted: "#4E8F68",
      border: "#00FF66",
      borderMuted: "#134A2C",
      accent: "#7CFF9B",
      accentAlt: "#00FF66",
      selBg: "#00FF66",
      selFg: "#001A10",
      ok: "#00FF66",
      warn: "#D6FF5C",
      err: "#FF5C7A",
      light: false
    },
    {
      id: "light",
      label: "Light",
      bg: "#F7F7F2",
      surface: "#FFFFFF",
      fg: "#16181D",
      subtle: "#4B5563",
      muted: "#69707E",
      border: "#BA25CD",
      borderMuted: "#D1D5DB",
      accent: "#0276B2",
      accentAlt: "#BA25CD",
      selBg: "#BA25CD",
      selFg: "#FFFFFF",
      ok: "#116932",
      warn: "#A16207",
      err: "#DA2323",
      light: true
    },
    {
      id: "high_contrast",
      label: "High Contrast",
      bg: "#000000",
      surface: "#0D0D0D",
      fg: "#FFFFFF",
      subtle: "#E0E0E0",
      muted: "#BDBDBD",
      border: "#FFFF00",
      borderMuted: "#404040",
      accent: "#00FFFF",
      accentAlt: "#FFFF00",
      selBg: "#FFFF00",
      selFg: "#000000",
      ok: "#00FF00",
      warn: "#FFFF00",
      err: "#FF4040",
      light: false
    },
    {
      id: "dario",
      label: "Radio",
      bg: "#101012",
      surface: "#18181B",
      fg: "#F2F2F2",
      subtle: "#BDBDBD",
      muted: "#7A7A7A",
      border: "#F2F2F2",
      borderMuted: "#404040",
      accent: "#F2F2F2",
      accentAlt: "#D4D4D8",
      selBg: "#F2F2F2",
      selFg: "#000000",
      ok: "#F2F2F2",
      warn: "#BDBDBD",
      err: "#FFFFFF",
      light: false
    },
    {
      id: "retro",
      label: "Retro CP437",
      bg: "#060B07",
      surface: "#0A120C",
      fg: "#C0C0C0",
      subtle: "#92C89D",
      muted: "#5A8A65",
      border: "#00C853",
      borderMuted: "#1E4D2B",
      accent: "#00E676",
      accentAlt: "#B8F0C0",
      selBg: "#00C853",
      selFg: "#060B07",
      ok: "#00E676",
      warn: "#E0A800",
      err: "#E53935",
      light: false,
      retro: true
    }
  ];

  /* Exact 10-band frequencies and 6 presets from src/eq.rs */
  var EQ_FREQS = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
  var EQ_LABELS = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
  var EQ_PRESETS = {
    flat:   { id: "flat",   label: "Flat",   gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
    bass:   { id: "bass",   label: "Bass",   gains: [6, 5, 4, 2, 0, 0, 0, 0, 0, 0] },
    treble: { id: "treble", label: "Treble", gains: [0, 0, 0, 0, 0, 1, 2, 4, 5, 6] },
    vocal:  { id: "vocal",  label: "Vocal",  gains: [-2, -1, 0, 1, 3, 3, 2, 1, 0, -1] },
    rock:   { id: "rock",   label: "Rock",   gains: [4, 3, 1, 0, -1, 0, 1, 2, 3, 3] },
    jazz:   { id: "jazz",   label: "Jazz",   gains: [3, 2, 1, 2, -1, -1, 0, 1, 2, 3] }
  };

  /* Seven search catalogs + ALL */
  var SOURCES = [
    { id: "YT",  name: "YouTube Music" },
    { id: "SC",  name: "SoundCloud" },
    { id: "AU",  name: "Audius" },
    { id: "JA",  name: "Jamendo" },
    { id: "IA",  name: "Internet Archive" },
    { id: "RAD", name: "Radio Browser" },
    { id: "SUB", name: "OpenSubsonic" },
    { id: "ALL", name: "All enabled" }
  ];

  /* Curated interactive demo library spanning all 7 catalogs */
  var TRACKS = [
    {
      id: "t1",
      title: "Midnight Boulevard",
      roman: "Midnight Boulevard",
      artist: "Natsumi & The Bays",
      album: "Shibuya After Hours",
      duration: 214,
      source: "YT",
      fav: true,
      downloaded: true,
      tags: ["city pop", "tokyo", "night", "drive", "jp", "groove"],
      art: { kind: "sunset", c1: "#2a1b3d", c2: "#eb6f92", c3: "#f6c177", c4: "#9ccfd8" },
      synth: { bpm: 108, root: 220, mode: "citypop", chords: [[220, 261.63, 329.63, 392], [174.61, 220, 261.63, 329.63], [196, 246.94, 293.66, 392], [164.81, 196, 246.94, 329.63]] },
      why: { role: "core", en: "Anchors the 108 BPM city-pop pocket with warm electric piano.", ko: "따뜻한 일렉트릭 피아노와 108 BPM 시티팝 그루브로 세트의 중심을 잡습니다.", ja: "温かなエレピと 108 BPM のシティポップ・グルーヴでセットの軸を作ります。" },
      lyrics: [
        { t: 0,   text: "Neon puddles shimmer on the avenue" },
        { t: 18,  text: "Last express pulls gently out of view" },
        { t: 38,  text: "Headphones humming in the midnight rain" },
        { t: 58,  text: "Every skyline signal calls your name" },
        { t: 82,  text: "Tape hiss fading into stereo gold" },
        { t: 108, text: "City lights keep every chord we hold" },
        { t: 138, text: "Turn the dial until the static clears" },
        { t: 170, text: "Dancing softly past the terminal glow" }
      ]
    },
    {
      id: "t2",
      title: "Late Night Study",
      roman: "Late Night Study",
      artist: "Mello",
      album: "Paper Lamps Vol. 2",
      duration: 168,
      source: "YT",
      fav: true,
      downloaded: true,
      tags: ["lofi", "study", "coding", "calm", "rain", "piano"],
      art: { kind: "rings", c1: "#191724", c2: "#c4a7e7", c3: "#9ccfd8", c4: "#f6c177" },
      synth: { bpm: 78, root: 174.61, mode: "lofi", chords: [[174.61, 220, 261.63, 329.63], [146.83, 174.61, 220, 261.63], [196, 246.94, 293.66, 349.23], [130.81, 164.81, 196, 246.94]] },
      why: { role: "bridge", en: "Lowers the drum transient while keeping the same Maj7 harmony.", ko: "같은 Maj7 화성을 유지하면서 드럼 어택을 부드럽게 낮춰 흐름을 잇습니다.", ja: "同じ Maj7 の響きを保ちつつ、ドラムのアタックを落として自然につなぎます。" },
      lyrics: [
        { t: 0,   text: "[instrumental · vinyl crackle & Rhodes]" },
        { t: 24,  text: "Coffee cooling by the blinking prompt" },
        { t: 52,  text: "Raindrops tapping on the window frame" },
        { t: 84,  text: "Compiling quiet thoughts in monochrome" },
        { t: 118, text: "Soft chord drifting till the morning light" }
      ]
    },
    {
      id: "t3",
      title: "새벽의 빗소리 (Rain at 3AM)",
      roman: "Saebyeog-ui Bitsori (Rain at 3AM)",
      artist: "이서윤 (Seo-yun)",
      album: "서울의 밤",
      duration: 242,
      source: "YT",
      fav: true,
      downloaded: false,
      tags: ["korean", "rain", "piano", "indie", "k-indie", "ballad", "night"],
      art: { kind: "rain", c1: "#0f172a", c2: "#38bdf8", c3: "#c4a7e7", c4: "#e2e8f0" },
      synth: { bpm: 72, root: 196, mode: "piano", chords: [[196, 246.94, 293.66, 369.99], [164.81, 196, 246.94, 293.66], [130.81, 164.81, 196, 246.94], [146.83, 185, 220, 293.66]] },
      why: { role: "discovery", en: "New Korean indie piano track adjacent to two artists you favorite.", ko: "즐겨찾는 두 아티스트의 결을 잇는 새로운 한국 인디 피아노 트랙입니다.", ja: "お気に入りの2組と地続きの、新しい韓国インディ・ピアノトラックです。" },
      lyrics: [
        { t: 0,   text: "창밖으로 흐르는 작은 불빛들" },
        { t: 26,  text: "젖은 골목 끝에서 멈춘 발걸음" },
        { t: 56,  text: "아무 말도 없이 피아노만 울리고" },
        { t: 92,  text: "새벽 세 시의 비는 천천히 잦아들어" },
        { t: 135, text: "이어폰 너머로 번지는 따뜻한 숨결" },
        { t: 180, text: "내일의 멜로디를 조용히 남겨둬" }
      ]
    },
    {
      id: "t4",
      title: "Foxtrot",
      roman: "Foxtrot",
      artist: "Holo Beats",
      album: "Signal / Noise",
      duration: 195,
      source: "SC",
      fav: false,
      downloaded: true,
      tags: ["electronic", "beats", "coding", "synth", "soundcloud"],
      art: { kind: "grid", c1: "#141923", c2: "#50fa7b", c3: "#8be9fd", c4: "#ff79c6" },
      synth: { bpm: 118, root: 146.83, mode: "synth", chords: [[146.83, 174.61, 220, 261.63], [174.61, 220, 261.63, 329.63], [130.81, 164.81, 196, 246.94], [164.81, 196, 246.94, 293.66]] },
      why: { role: "bridge", en: "Keeps the key, swaps acoustic drums for crisp modular percussion.", ko: "키는 유지하고 드럼을 모듈러 퍼커션으로 바꿔 에너지를 올립니다.", ja: "キーを保ったままモジュラー・パーカッションへ切り替え、推進力を加えます。" },
      lyrics: [
        { t: 0,   text: "[modular synth intro · 118 BPM]" },
        { t: 32,  text: "Pulse locked tight to the clock line" },
        { t: 74,  text: "Filter sweeping across the phosphor sky" },
        { t: 120, text: "Zero latency in the midnight loop" }
      ]
    },
    {
      id: "t5",
      title: "Amber",
      roman: "Amber",
      artist: "Sundial",
      album: "Warm Tape",
      duration: 251,
      source: "AU",
      fav: false,
      downloaded: false,
      tags: ["ambient", "chill", "study", "audius", "guitar"],
      art: { kind: "orb", c1: "#281c14", c2: "#fabd2f", c3: "#fe8019", c4: "#ebdbb2" },
      synth: { bpm: 86, root: 164.81, mode: "lofi", chords: [[164.81, 207.65, 246.94, 329.63], [146.83, 185, 220, 277.18], [130.81, 164.81, 196, 246.94], [123.47, 155.56, 185, 246.94]] },
      why: { role: "discovery", en: "Warm tape-saturated guitar discovered on Audius.", ko: "Audius에서 찾아낸 따뜻한 테이프 질감의 기타 트랙입니다.", ja: "Audius から発掘した、温かなテープ質感のギタートラックです。" },
      lyrics: [
        { t: 0,   text: "Golden dust suspended in the afternoon" },
        { t: 45,  text: "Analog delay repeats a quiet tune" },
        { t: 105, text: "Shadows stretching past the wooden floor" },
        { t: 165, text: "Hold the amber frequency a little more" }
      ]
    },
    {
      id: "t6",
      title: "星屑のターミナル (Stardust Terminal)",
      roman: "Hoshikuzu no Terminal",
      artist: "Yoru no Kaze",
      album: "Tokyo Cassette",
      duration: 228,
      source: "YT",
      fav: true,
      downloaded: true,
      tags: ["j-pop", "city pop", "tokyo", "drive", "jp", "nostalgic"],
      art: { kind: "stars", c1: "#111326", c2: "#7dcfff", c3: "#bb9af7", c4: "#f7768e" },
      synth: { bpm: 114, root: 246.94, mode: "citypop", chords: [[246.94, 293.66, 369.99, 440], [196, 246.94, 293.66, 369.99], [220, 277.18, 329.63, 415.3], [185, 220, 277.18, 329.63]] },
      why: { role: "core", en: "High-energy Japanese chorus that lifts the second half of the set.", ko: "세트 후반부의 분위기를 끌어올리는 산뜻한 일본 시티팝 트랙입니다.", ja: "セット後半の空気を引き上げる、爽やかな日本語シティポップです。" },
      lyrics: [
        { t: 0,   text: "星屑がこぼれる最終ホーム" },
        { t: 30,  text: "風が運ぶ懐かしいメロディ" },
        { t: 64,  text: "画面の向こうで光るコード" },
        { t: 102, text: "夜空の周波数にチューニングして" },
        { t: 148, text: "朝焼けまで止まらないプレイリスト" }
      ]
    },
    {
      id: "t7",
      title: "Blue Note 1964 (Live Tape)",
      roman: "Blue Note 1964 (Live Tape)",
      artist: "Harbor Quartet",
      album: "Archive Sessions",
      duration: 286,
      source: "IA",
      fav: false,
      downloaded: false,
      tags: ["jazz", "live", "archive", "saxophone", "night", "study"],
      art: { kind: "vinyl", c1: "#181d26", c2: "#88c0d0", c3: "#ebcb8b", c4: "#eceff4" },
      synth: { bpm: 94, root: 155.56, mode: "jazz", chords: [[155.56, 196, 233.08, 293.66], [138.59, 174.61, 207.65, 261.63], [174.61, 207.65, 261.63, 311.13], [155.56, 196, 233.08, 277.18]] },
      why: { role: "discovery", en: "Public-domain live jazz recording from Internet Archive.", ko: "Internet Archive의 퍼블릭 도메인 라이브 재즈 녹음입니다.", ja: "Internet Archive のパブリックドメイン・ライブジャズ音源です。" },
      lyrics: [
        { t: 0,   text: "[upright bass walk · brush snare]" },
        { t: 60,  text: "[warm tenor Rhodes solo]" },
        { t: 150, text: "[quartet trading fours · room reverb]" }
      ]
    },
    {
      id: "t8",
      title: "Glass Skyline (FLAC)",
      roman: "Glass Skyline (FLAC)",
      artist: "Kaito Waves",
      album: "Self-Hosted Vault",
      duration: 204,
      source: "SUB",
      fav: true,
      downloaded: true,
      tags: ["flac", "opensubsonic", "synthwave", "coding", "drive"],
      art: { kind: "wave", c1: "#061827", c2: "#5cc8ff", c3: "#5de4a3", c4: "#ffd166" },
      synth: { bpm: 122, root: 130.81, mode: "synth", chords: [[130.81, 164.81, 196, 246.94], [174.61, 220, 261.63, 329.63], [146.83, 174.61, 220, 261.63], [196, 246.94, 293.66, 392]] },
      why: { role: "core", en: "Lossless track streamed directly from your OpenSubsonic server.", ko: "개인 OpenSubsonic 서버에서 무손실로 재생되는 트랙입니다.", ja: "自宅の OpenSubsonic サーバーから直接届くロスレス音源です。" },
      lyrics: [
        { t: 0,   text: "Reflections shimmer across glass towers" },
        { t: 40,  text: "Direct stream from the home rack" },
        { t: 92,  text: "Lossless shimmer in a 10 MiB binary" },
        { t: 145, text: "No browser tab, just pure signal" }
      ]
    },
    {
      id: "t9",
      title: "Sunlit Courtyard",
      roman: "Sunlit Courtyard",
      artist: "Clara & Strings",
      album: "CC-BY Acoustic",
      duration: 183,
      source: "JA",
      fav: false,
      downloaded: false,
      tags: ["acoustic", "jamendo", "calm", "morning", "indie"],
      art: { kind: "rings", c1: "#24201a", c2: "#a3be8c", c3: "#ebcb8b", c4: "#d8dee9" },
      synth: { bpm: 92, root: 220, mode: "piano", chords: [[220, 277.18, 329.63, 440], [185, 220, 277.18, 369.99], [146.83, 185, 220, 293.66], [164.81, 207.65, 246.94, 329.63]] },
      why: { role: "bridge", en: "Acoustic Creative Commons pick from Jamendo to brighten the mood.", ko: "Jamendo의 어쿠스틱 트랙으로 분위기를 산뜻하게 전환합니다.", ja: "Jamendo のアコースティック曲で雰囲気を明るく切り替えます。" },
      lyrics: [
        { t: 0,   text: "Morning breeze across the courtyard stone" },
        { t: 44,  text: "Open windows hum an easy tone" },
        { t: 96,  text: "Light guitars ringing bright and clear" }
      ]
    }
  ];

  var PLAYLISTS = [
    { id: "pl-city",  name: "City Pop Nights",       trackIds: ["t1", "t6", "t4", "t8"] },
    { id: "pl-study", name: "Study Lo-fi",           trackIds: ["t2", "t3", "t5", "t7"] },
    { id: "pl-rain",  name: "Rainy Day Drive",       trackIds: ["t3", "t2", "t9", "t1"] },
    { id: "pl-sp",    name: "Liked Songs (Spotify)", trackIds: ["t1", "t2", "t3", "t6", "t8"] }
  ];

  /* Live internet radio stations positioned across the Atlas 3D Braille globe */
  var RADIO_STATIONS = [
    {
      id: "rad-tokyo",
      name: "Night Wave FM — Tokyo",
      city: "Tokyo",
      country: "JP",
      lat: 35.68,
      lon: 139.69,
      genre: "City Pop · 24/7",
      bitrate: "192 kbps",
      nowPlaying: "プラスチック・ラブ — 竹内まりや",
      nowSub: "Plastic Love — Mariya Takeuchi",
      synth: { bpm: 106, root: 207.65, mode: "citypop", chords: [[207.65, 246.94, 311.13, 392], [174.61, 207.65, 261.63, 311.13], [155.56, 196, 233.08, 311.13], [196, 233.08, 293.66, 349.23]] }
    },
    {
      id: "rad-seoul",
      name: "Han River Lo-fi Radio",
      city: "Seoul",
      country: "KR",
      lat: 37.56,
      lon: 126.97,
      genre: "K-Indie · Chill",
      bitrate: "128 kbps",
      nowPlaying: "한강 야경 — 새벽 라디오",
      nowSub: "Han River Nightscape — Dawn Radio",
      synth: { bpm: 80, root: 174.61, mode: "lofi", chords: [[174.61, 220, 261.63, 329.63], [164.81, 196, 246.94, 293.66], [146.83, 174.61, 220, 261.63], [196, 246.94, 293.66, 349.23]] }
    },
    {
      id: "rad-london",
      name: "Thames Vinyl Club",
      city: "London",
      country: "GB",
      lat: 51.51,
      lon: -0.12,
      genre: "Nu-Jazz · Breaks",
      bitrate: "256 kbps",
      nowPlaying: "Soho Rain — Midnight Quartet",
      nowSub: "Live from East London",
      synth: { bpm: 96, root: 164.81, mode: "jazz", chords: [[164.81, 196, 246.94, 293.66], [146.83, 174.61, 220, 261.63], [130.81, 164.81, 196, 246.94], [123.47, 146.83, 185, 220]] }
    },
    {
      id: "rad-berlin",
      name: "Spree Modular FM",
      city: "Berlin",
      country: "DE",
      lat: 52.52,
      lon: 13.40,
      genre: "Dub Techno · Ambient",
      bitrate: "320 kbps",
      nowPlaying: "Subway Echo 09 — Kraftwerkstatt",
      nowSub: "Berlin Underground Stream",
      synth: { bpm: 120, root: 130.81, mode: "synth", chords: [[130.81, 155.56, 196, 233.08], [130.81, 155.56, 196, 261.63], [116.54, 146.83, 174.61, 233.08], [130.81, 155.56, 196, 233.08]] }
    },
    {
      id: "rad-nyc",
      name: "WNYT Late Jazz",
      city: "New York",
      country: "US",
      lat: 40.71,
      lon: -74.00,
      genre: "Bebop · Cool Jazz",
      bitrate: "192 kbps",
      nowPlaying: "52nd Street Walk — Miles & Trio",
      nowSub: "Manhattan Broadcast",
      synth: { bpm: 92, root: 146.83, mode: "jazz", chords: [[146.83, 174.61, 220, 261.63], [196, 246.94, 293.66, 349.23], [130.81, 164.81, 196, 246.94], [220, 261.63, 329.63, 392]] }
    },
    {
      id: "rad-sf",
      name: "Bay Area Soma Drone",
      city: "San Francisco",
      country: "US",
      lat: 37.77,
      lon: -122.42,
      genre: "Space Ambient",
      bitrate: "128 kbps",
      nowPlaying: "Pacific Fog — Deep Horizon",
      nowSub: "Listener-supported stream",
      synth: { bpm: 68, root: 196, mode: "piano", chords: [[196, 246.94, 293.66, 392], [174.61, 220, 261.63, 349.23], [164.81, 196, 246.94, 329.63], [146.83, 196, 220, 293.66]] }
    },
    {
      id: "rad-paris",
      name: "Radio Montmartre",
      city: "Paris",
      country: "FR",
      lat: 48.86,
      lon: 2.35,
      genre: "French Touch · Electro",
      bitrate: "192 kbps",
      nowPlaying: "Soleil de Minuit — L'Atelier",
      nowSub: "Paris 18e · Live",
      synth: { bpm: 112, root: 220, mode: "citypop", chords: [[220, 261.63, 329.63, 392], [196, 246.94, 293.66, 392], [174.61, 220, 261.63, 329.63], [164.81, 207.65, 246.94, 329.63]] }
    },
    {
      id: "rad-sp",
      name: "Bossa Paulista FM",
      city: "São Paulo",
      country: "BR",
      lat: -23.55,
      lon: -46.63,
      genre: "Bossa Nova · MPB",
      bitrate: "160 kbps",
      nowPlaying: "Brisa da Tarde — Rio Trio",
      nowSub: "São Paulo · FM 94.7",
      synth: { bpm: 88, root: 174.61, mode: "jazz", chords: [[174.61, 220, 261.63, 329.63], [185, 220, 277.18, 329.63], [196, 233.08, 293.66, 349.23], [130.81, 164.81, 196, 233.08]] }
    },
    {
      id: "rad-reykjavik",
      name: "Nordur Ambient 101",
      city: "Reykjavík",
      country: "IS",
      lat: 64.14,
      lon: -21.94,
      genre: "Nordic Piano · Post-Rock",
      bitrate: "192 kbps",
      nowPlaying: "Glacier Drift — Sólrún",
      nowSub: "Iceland · Live Broadcast",
      synth: { bpm: 70, root: 164.81, mode: "piano", chords: [[164.81, 196, 246.94, 329.63], [130.81, 164.81, 196, 246.94], [196, 246.94, 293.66, 392], [146.83, 185, 220, 293.66]] }
    },
    {
      id: "rad-sydney",
      name: "Harbour Synth 99",
      city: "Sydney",
      country: "AU",
      lat: -33.87,
      lon: 151.21,
      genre: "Indie · Dream Pop",
      bitrate: "192 kbps",
      nowPlaying: "Tidepool Glow — Coastal FM",
      nowSub: "Sydney Harbour · Live",
      synth: { bpm: 102, root: 196, mode: "citypop", chords: [[196, 246.94, 293.66, 392], [164.81, 196, 246.94, 329.63], [174.61, 220, 261.63, 349.23], [146.83, 185, 220, 293.66]] }
    },
    {
      id: "rad-nairobi",
      name: "Rift Groove Radio",
      city: "Nairobi",
      country: "KE",
      lat: -1.29,
      lon: 36.82,
      genre: "Afro-Jazz · Soul",
      bitrate: "128 kbps",
      nowPlaying: "Highland Pulse — Kora Collective",
      nowSub: "Nairobi · Live Stream",
      synth: { bpm: 100, root: 146.83, mode: "lofi", chords: [[146.83, 174.61, 220, 261.63], [164.81, 196, 246.94, 293.66], [174.61, 220, 261.63, 329.63], [196, 246.94, 293.66, 392]] }
    }
  ];

  /* Simplified world coastline polygons [lon, lat] for the 3D Braille Atlas globe */
  var WORLD_POLYS = [
    /* North America */
    [[-166,60],[-150,70],[-125,70],[-95,68],[-80,62],[-62,52],[-55,47],[-68,44],[-75,35],[-81,25],[-88,21],[-97,22],[-105,20],[-112,28],[-118,34],[-124,42],[-125,49],[-138,58],[-154,58],[-166,60]],
    /* Greenland */
    [[-52,60],[-42,60],[-20,70],[-24,81],[-54,81],[-68,76],[-54,66],[-52,60]],
    /* South America */
    [[-80,9],[-62,10],[-50,1],[-35,-6],[-38,-15],[-42,-23],[-54,-34],[-65,-42],[-68,-54],[-74,-52],[-72,-36],[-71,-18],[-81,-5],[-80,9]],
    /* Europe */
    [[-9,37],[-9,43],[-2,43],[-4,48],[2,51],[8,54],[10,58],[5,61],[14,68],[28,71],[32,68],[28,60],[20,55],[14,54],[10,49],[14,45],[18,40],[23,37],[28,41],[38,45],[42,56],[36,64],[28,71],[12,64],[5,59],[1,51],[-9,37]],
    /* UK & Ireland */
    [[-6,50],[1,51],[0,55],[-3,58],[-6,57],[-5,52],[-6,50]],
    /* Africa */
    [[-17,15],[-13,28],[-6,36],[10,37],[25,32],[33,31],[40,15],[51,12],[42,2],[40,-10],[35,-24],[28,-33],[18,-34],[14,-22],[12,-6],[9,4],[0,5],[-8,5],[-15,11],[-17,15]],
    /* Madagascar */
    [[44,-25],[47,-25],[50,-13],[48,-13],[44,-20],[44,-25]],
    /* Eurasia / Asia */
    [[35,41],[42,37],[56,26],[66,25],[73,19],[77,8],[82,16],[89,22],[98,16],[101,3],[104,2],[105,11],[109,13],[108,21],[116,23],[121,29],[122,37],[126,35],[129,35],[129,40],[135,44],[141,52],[140,60],[162,60],[174,66],[160,70],[125,73],[95,75],[68,72],[50,68],[42,56],[38,45],[35,41]],
    /* Japan */
    [[130,31],[135,34],[140,36],[141,41],[145,44],[141,45],[139,39],[136,36],[131,33],[130,31]],
    /* Indonesia / Maritime SE Asia */
    [[96,5],[105,-6],[115,-8],[120,-8],[115,-4],[106,-2],[98,3],[96,5]],
    [[110,1],[118,5],[118,-3],[110,-3],[110,1]],
    /* Australia */
    [[114,-22],[122,-17],[131,-12],[136,-12],[142,-11],[149,-20],[153,-28],[150,-37],[140,-38],[135,-34],[125,-34],[115,-34],[113,-26],[114,-22]],
    /* New Zealand */
    [[167,-46],[172,-43],[178,-37],[174,-35],[172,-40],[167,-46]]
  ];

  /* Animations showcased in the interactive player canvas */
  var ANIMATIONS = [
    { id: "off",      label: "Off" },
    { id: "aquarium", label: "Aquarium" },
    { id: "donut",    label: "ASCII Donut" },
    { id: "fireworks",label: "Fireworks" },
    { id: "plasma",   label: "Plasma" },
    { id: "life",     label: "Game of Life" },
    { id: "pipes",    label: "Pipes" }
  ];

  /* Spotify migration demo batch */
  var TRANSFER_BATCH = [
    { name: "Plastic Love — Mariya Takeuchi", status: "matched", target: "YT · 99%" },
    { name: "새벽의 빗소리 — 이서윤", status: "matched", target: "YT · CJK exact" },
    { name: "Late Night Study — Mello", status: "matched", target: "YT · 98%" },
    { name: "星屑のターミナル — Yoru no Kaze", status: "matched", target: "YT · CJK exact" },
    { name: "Blue Note 1964 (Live) — Harbor Quartet", status: "ambig", target: "2 versions → report" },
    { name: "Midnight Boulevard — Natsumi", status: "matched", target: "YT · 97%" },
    { name: "Unreleased Demo #04 — Tape Club", status: "nf", target: "not found → report" },
    { name: "Foxtrot — Holo Beats", status: "matched", target: "YT · 95%" }
  ];

  /* Korean 두벌식 key map so shortcuts work without switching IME */
  var KO_IME_MAP = {
    "ㅂ": "q", "ㅈ": "w", "ㄷ": "e", "ㄱ": "r", "ㅅ": "t",
    "ㅛ": "y", "ㅕ": "u", "ㅑ": "i", "ㅐ": "o", "ㅔ": "p",
    "ㅁ": "a", "ㄴ": "s", "ㅇ": "d", "ㄹ": "f", "ㅎ": "g",
    "ㅗ": "h", "ㅓ": "j", "ㅏ": "k", "ㅣ": "l",
    "ㅋ": "z", "ㅌ": "x", "ㅊ": "c", "ㅍ": "v", "ㅠ": "b", "ㅜ": "n", "ㅡ": "m"
  };

  global.YTT_DATA = {
    THEMES: THEMES,
    EQ_FREQS: EQ_FREQS,
    EQ_LABELS: EQ_LABELS,
    EQ_PRESETS: EQ_PRESETS,
    SOURCES: SOURCES,
    TRACKS: TRACKS,
    PLAYLISTS: PLAYLISTS,
    RADIO_STATIONS: RADIO_STATIONS,
    WORLD_POLYS: WORLD_POLYS,
    ANIMATIONS: ANIMATIONS,
    TRANSFER_BATCH: TRANSFER_BATCH,
    KO_IME_MAP: KO_IME_MAP
  };
})(window);
