/* YuTuTui! Interactive Experience — Full Live Playground Runtime */
(function (global) {
  "use strict";

  var DATA = global.YTT_DATA;
  var I18N = global.YTT_I18N;
  var AUDIO = global.YTT_AUDIO;
  var FX = global.YTT_FX;

  var UNICODE_BARS = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
  var RETRO_BARS = [".", ":", "-", "=", "+", "*", "#", "@"];

  /* ---- Core Application State ---- */
  var state = {
    lang: document.documentElement.getAttribute("data-lang") || "en",
    shellTheme: document.documentElement.getAttribute("data-theme") || "dark",
    screen: "player",          // player | search | library | atlas | ai | settings
    termThemeId: "rose_pine",
    previewThemeId: null,
    retroMode: false,
    artMode: "kitty",          // kitty | half | ascii
    animMode: "off",           // off | aquarium | donut | fireworks | plasma | life | pipes

    /* Playback */
    mode: "track",             // track | radio
    playing: true,
    soundEnabled: false,
    volume: 78,
    shuffle: false,
    repeat: "off",             // off | all | one
    streaming: "balanced",     // off | focused | balanced | discovery
    abMode: "off",             // off | a | ab
    abA: 0,
    abB: 0,
    lyricOpen: true,
    lyricOffset: 0,

    tracks: DATA.TRACKS.map(function (tr) { return Object.assign({}, tr); }),
    playlists: DATA.PLAYLISTS.map(function (pl) { return { id: pl.id, name: pl.name, trackIds: pl.trackIds.slice() }; }),
    queueIds: ["t1", "t2", "t3", "t4", "t6"],
    queueIndex: 0,
    historyIds: ["t1"],
    elapsed: 42,
    scrobbledTrackKey: "",

    /* Radio & Atlas */
    stationId: "rad-tokyo",
    atlasLon: 134,
    atlasLat: 32,
    atlasZoom: 1.12,
    atlasShowId: true,

    /* Search & Library & Settings UI state */
    searchSource: "ALL",
    searchQuery: "",
    libTab: "all",             // all | fav | hist | dl | pl
    localDeck: false,
    localFilter: "",
    settingsTab: "themes",     // themes | eq | fx | about
    eqPreset: "bass",
    eqGains: DATA.EQ_PRESETS.bass.gains.slice(),
    accScrobble: true,
    accSyncLoves: true,
    accSponsor: true,
    accGapless: true,

    /* DJ Gem */
    aiMessages: [],
    deckDrawer: "upnext",      // upnext | lyrics

    /* Modal & Context Menu */
    modal: null,               // null | palette | queue | why | help
    paletteQuery: "",
    paletteIdx: 0,
    ctxTrackId: null,

    /* Tour progress */
    explored: {},

    /* Transfer & Scrobble engines */
    xferIndex: 0,
    xferStatus: "idle",        // idle | running | paused | done
    xferTimer: null,
    scrobOffline: false,
    scrobLog: []
  };

  var fxEngine = new FX.TerminalFxEngine();
  var reducedMotion = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var toastTimer = null;
  var lastTickTs = performance.now();

  var ICON_PAUSE = '<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><rect x="3.5" y="2.8" width="3.2" height="10.4" rx="0.9"/><rect x="9.3" y="2.8" width="3.2" height="10.4" rx="0.9"/></svg>';
  var ICON_PLAY  = '<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M4.2 3.1a.75.75 0 0 1 1.14-.64l7.8 4.9a.75.75 0 0 1 0 1.28l-7.8 4.9A.75.75 0 0 1 4.2 12.9V3.1z"/></svg>';

  function syncShellThemeIcons() {
    var isLight = state.shellTheme === "light";
    var moon = $("icon-moon");
    var sun = $("icon-sun");
    if (moon) moon.hidden = isLight;
    if (sun) sun.hidden = !isLight;
  }
  function t(key) { return I18N.t(state.lang, key); }
  function $(id) { return document.getElementById(id); }
  function fmtTime(sec) {
    sec = Math.max(0, Math.floor(sec));
    var m = Math.floor(sec / 60);
    var s = sec % 60;
    return m + ":" + (s < 10 ? "0" : "") + s;
  }
  function nowClock() {
    var d = new Date();
    return (d.getHours() < 10 ? "0" : "") + d.getHours() + ":" + (d.getMinutes() < 10 ? "0" : "") + d.getMinutes();
  }
  function getTrack(id) {
    for (var i = 0; i < state.tracks.length; i++) if (state.tracks[i].id === id) return state.tracks[i];
    return state.tracks[0];
  }
  function currentTrack() {
    return getTrack(state.queueIds[state.queueIndex] || "t1");
  }
  function currentStation() {
    for (var i = 0; i < DATA.RADIO_STATIONS.length; i++) {
      if (DATA.RADIO_STATIONS[i].id === state.stationId) return DATA.RADIO_STATIONS[i];
    }
    return DATA.RADIO_STATIONS[0];
  }
  function trackDisplayTitle(tr) {
    return state.retroMode && tr.roman ? tr.roman : tr.title;
  }
  function getThemeObj(id) {
    for (var i = 0; i < DATA.THEMES.length; i++) if (DATA.THEMES[i].id === id) return DATA.THEMES[i];
    return DATA.THEMES[0];
  }
  function escHtml(str) {
    return String(str).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  }

  function markExplored(key) {
    if (!state.explored[key]) {
      state.explored[key] = true;
      renderTourProgress();
    }
  }

  function showToast(msg) {
    var el = $("term-toast");
    if (!el) return;
    el.innerHTML = '<span class="ok">✓</span> ' + escHtml(msg);
    el.hidden = false;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(function () { el.hidden = true; }, 2600);
  }

  /* ---- Scrobble Ledger ---- */
  function pushScrobble(kind, detail) {
    if (!state.accScrobble && kind !== "info") return;
    var entry = {
      time: nowClock(),
      kind: kind,
      detail: detail,
      queued: state.scrobOffline
    };
    state.scrobLog.unshift(entry);
    if (state.scrobLog.length > 14) state.scrobLog.pop();
    renderScrobbleLedger();
  }

  function flushScrobbleQueue() {
    var flushed = 0;
    for (var i = 0; i < state.scrobLog.length; i++) {
      if (state.scrobLog[i].queued) {
        state.scrobLog[i].queued = false;
        flushed++;
      }
    }
    if (flushed > 0) {
      state.scrobLog.unshift({
        time: nowClock(),
        kind: "flush",
        detail: "Back online — " + flushed + "/" + flushed + " delivered from scrobble-queue.jsonl",
        queued: false
      });
      showToast("Delivered " + flushed + " queued scrobbles");
    }
    renderScrobbleLedger();
  }

  /* ---- Audio Sync ---- */
  function syncAudioEngine() {
    var pattern = state.mode === "radio" ? currentStation().synth : currentTrack().synth;
    AUDIO.setVolume(state.volume);
    AUDIO.setEqBands(state.eqGains);
    AUDIO.setPattern(pattern);
    AUDIO.setEnabled(state.soundEnabled);
    AUDIO.setPlaying(state.playing);
  }

  function toggleSound(forceOn) {
    state.soundEnabled = forceOn !== undefined ? !!forceOn : !state.soundEnabled;
    if (state.soundEnabled && !state.playing) state.playing = true;
    syncAudioEngine();
    renderSoundButtons();
    if (state.soundEnabled) {
      markExplored("eq");
      showToast(state.lang === "ko" ? "Web Audio 신스 오디오 활성화" : (state.lang === "ja" ? "Web Audio シンセ音声をオンにしました" : "Web Audio synth enabled"));
    }
  }

  /* ---- Apply Terminal Theme (All 14 real YuTuTui! themes) ---- */
  function applyTerminalTheme(id) {
    var th = getThemeObj(id);
    var wb = $("workbench");
    if (!wb) return;
    wb.style.setProperty("--t-bg", th.bg);
    wb.style.setProperty("--t-surface", th.surface);
    wb.style.setProperty("--t-fg", th.fg);
    wb.style.setProperty("--t-subtle", th.subtle);
    wb.style.setProperty("--t-muted", th.muted);
    wb.style.setProperty("--t-border", th.border);
    wb.style.setProperty("--t-border-muted", th.borderMuted);
    wb.style.setProperty("--t-accent", th.accent);
    wb.style.setProperty("--t-accent-alt", th.accentAlt);
    wb.style.setProperty("--t-sel-bg", th.selBg);
    wb.style.setProperty("--t-sel-fg", th.selFg);
    wb.style.setProperty("--t-ok", th.ok);
    wb.style.setProperty("--t-warn", th.warn);
    wb.style.setProperty("--t-err", th.err);
    wb.classList.toggle("retro-mode", !!state.retroMode || !!th.retro);

    var badge = $("term-theme-label");
    if (badge) badge.textContent = "Theme: " + th.label;
  }

  function setTerminalTheme(id, isPreview) {
    if (isPreview) {
      state.previewThemeId = id;
      applyTerminalTheme(id);
      return;
    }
    state.previewThemeId = null;
    state.termThemeId = id;
    if (id === "retro") {
      state.retroMode = true;
      state.artMode = "ascii";
      markExplored("retro");
    } else if (state.retroMode && id !== "retro") {
      state.retroMode = false;
      if (state.artMode === "ascii") state.artMode = "kitty";
    }
    applyTerminalTheme(id);
    markExplored("palette");
    renderAll();
  }

  function setRetroMode(on) {
    state.retroMode = !!on;
    if (state.retroMode) {
      state.termThemeId = "retro";
      state.artMode = "ascii";
      markExplored("retro");
    } else {
      if (state.termThemeId === "retro") state.termThemeId = "rose_pine";
      if (state.artMode === "ascii") state.artMode = "kitty";
    }
    applyTerminalTheme(state.termThemeId);
    renderAll();
  }

  /* ---- Playback Actions ---- */
  function playTrackById(id, pushToQueue) {
    state.mode = "track";
    var idx = state.queueIds.indexOf(id);
    if (idx === -1) {
      if (pushToQueue) {
        state.queueIds.push(id);
        idx = state.queueIds.length - 1;
      } else {
        state.queueIds.splice(state.queueIndex + 1, 0, id);
        idx = state.queueIndex + 1;
      }
    }
    state.queueIndex = idx;
    state.elapsed = 0;
    state.abMode = "off";
    state.playing = true;
    state.scrobbledTrackKey = "";
    if (state.historyIds[0] !== id) state.historyIds.unshift(id);
    var tr = currentTrack();
    pushScrobble("np", "Now playing → " + tr.title + " — " + tr.artist);
    syncAudioEngine();
    renderAll();
  }

  function queueTrackById(id) {
    if (state.queueIds.indexOf(id) === -1) state.queueIds.push(id);
    var tr = getTrack(id);
    showToast("Queued: " + tr.title);
    renderAll();
  }

  function togglePlayPause() {
    state.playing = !state.playing;
    syncAudioEngine();
    renderPlayerDynamic();
    renderDeck();
  }

  function nextTrack() {
    if (state.mode === "radio") {
      var list = DATA.RADIO_STATIONS;
      var cur = 0;
      for (var i = 0; i < list.length; i++) if (list[i].id === state.stationId) cur = i;
      tuneStation(list[(cur + 1) % list.length].id);
      return;
    }
    if (state.shuffle && state.queueIds.length > 1) {
      var pick = state.queueIndex;
      while (pick === state.queueIndex) pick = Math.floor(Math.random() * state.queueIds.length);
      state.queueIndex = pick;
    } else {
      state.queueIndex = (state.queueIndex + 1) % state.queueIds.length;
    }
    state.elapsed = 0;
    state.abMode = "off";
    state.playing = true;
    state.scrobbledTrackKey = "";
    var tr = currentTrack();
    if (state.historyIds[0] !== tr.id) state.historyIds.unshift(tr.id);
    pushScrobble("np", "Now playing → " + tr.title);
    syncAudioEngine();
    renderAll();
  }

  function prevTrack() {
    if (state.mode === "radio") {
      var list = DATA.RADIO_STATIONS;
      var cur = 0;
      for (var i = 0; i < list.length; i++) if (list[i].id === state.stationId) cur = i;
      tuneStation(list[(cur - 1 + list.length) % list.length].id);
      return;
    }
    if (state.elapsed > 4) {
      state.elapsed = 0;
    } else {
      state.queueIndex = (state.queueIndex - 1 + state.queueIds.length) % state.queueIds.length;
      state.elapsed = 0;
      state.scrobbledTrackKey = "";
    }
    state.playing = true;
    syncAudioEngine();
    renderAll();
  }

  function seekTo(sec) {
    if (state.mode === "radio") return;
    var tr = currentTrack();
    state.elapsed = Math.max(0, Math.min(tr.duration - 1, sec));
    renderPlayerDynamic();
    renderDeck();
  }

  function setVolume(pct) {
    state.volume = Math.max(0, Math.min(100, Math.round(pct)));
    AUDIO.setVolume(state.volume);
    renderPlayerDynamic();
    renderDeck();
  }

  function toggleLike(trackId) {
    var tr = trackId ? getTrack(trackId) : currentTrack();
    tr.fav = !tr.fav;
    if (tr.fav && state.accSyncLoves) {
      pushScrobble("love", "♥ Loved on Last.fm → " + tr.title);
    }
    showToast((tr.fav ? "♥ Favorited: " : "Removed favorite: ") + tr.title);
    renderAll();
  }

  function toggleDownload(trackId) {
    var tr = trackId ? getTrack(trackId) : currentTrack();
    tr.downloaded = !tr.downloaded;
    showToast(tr.downloaded ? ("↓ Saved tagged .m4a: " + tr.title) : ("Removed download: " + tr.title));
    renderAll();
  }

  function cycleABLoop() {
    if (state.mode === "radio") return;
    var tr = currentTrack();
    if (state.abMode === "off") {
      state.abMode = "a";
      state.abA = state.elapsed;
      state.abB = Math.min(tr.duration, state.elapsed + 24);
      showToast("A-B loop point A set at " + fmtTime(state.abA));
    } else if (state.abMode === "a") {
      state.abMode = "ab";
      state.abB = state.elapsed > state.abA + 3 ? state.elapsed : Math.min(tr.duration, state.abA + 22);
      showToast("A-B loop active: " + fmtTime(state.abA) + " ↔ " + fmtTime(state.abB));
    } else {
      state.abMode = "off";
      showToast("A-B loop cleared");
    }
    renderPlayerDynamic();
  }

  function cycleStreaming() {
    var order = ["off", "focused", "balanced", "discovery"];
    var idx = (order.indexOf(state.streaming) + 1) % order.length;
    state.streaming = order[idx];
    if (state.streaming !== "off") {
      markExplored("gem");
      showToast("DJ Gem streaming: " + state.streaming + " (press w for reasons)");
    } else {
      showToast("DJ Gem streaming: off");
    }
    renderAll();
  }

  function tuneStation(stationId) {
    state.stationId = stationId;
    state.mode = "radio";
    state.playing = true;
    var st = currentStation();
    state.atlasLon = st.lon;
    state.atlasLat = Math.max(-55, Math.min(55, st.lat));
    state.atlasShowId = true;
    markExplored("atlas");
    pushScrobble("np", "LIVE Radio → " + st.name);
    syncAudioEngine();
    showToast("Tuned: " + st.name + " (" + st.city + ")");
    renderAll();
  }

  function tuneRandomStation() {
    var list = DATA.RADIO_STATIONS;
    var pick = list[Math.floor(Math.random() * list.length)];
    if (pick.id === state.stationId) pick = list[(list.indexOf(pick) + 1) % list.length];
    tuneStation(pick.id);
  }

  function setEqPreset(presetId) {
    var p = DATA.EQ_PRESETS[presetId];
    if (!p) return;
    state.eqPreset = presetId;
    state.eqGains = p.gains.slice();
    AUDIO.setEqBands(state.eqGains);
    markExplored("eq");
    renderSettingsView();
    renderPlayerDynamic();
  }

  function setEqBand(idx, db) {
    state.eqPreset = "custom";
    state.eqGains[idx] = Math.max(-12, Math.min(12, Number(db) || 0));
    AUDIO.setEqBands(state.eqGains);
    markExplored("eq");
    renderSettingsView();
    renderPlayerDynamic();
  }

  function setAnimMode(mode) {
    state.animMode = mode;
    fxEngine.setMode(mode);
    if (mode !== "off") markExplored("fx");
    var pre = $("term-fx-backdrop");
    if (pre && mode === "off") pre.textContent = "";
    renderSettingsView();
    renderPlayerDynamic();
  }

  function switchScreen(screen) {
    state.screen = screen;
    closeContextMenu();
    if (screen === "atlas") markExplored("atlas");
    if (screen === "ai") markExplored("gem");
    renderAll();
  }

  /* ---- DJ Gem Conversational Assistant ---- */
  function sendAiPrompt(rawText) {
    var text = (rawText || "").trim();
    if (!text) return;
    state.aiMessages.push({ role: "user", text: text });
    markExplored("gem");

    var q = text.toLowerCase();
    var reply = "";
    var picks = [];

    if (q.indexOf("why") !== -1 || q.indexOf("이유") !== -1 || q.indexOf("理由") !== -1) {
      openModal("why");
      reply = state.lang === "ko"
        ? "현재 대기열의 선곡 이유(중심 · 연결 · 발견)를 오버레이로 열었습니다."
        : (state.lang === "ja" ? "現在のセットの選曲理由（軸・つなぎ・発見）を開きました。" : "Opened the Queue Director reasoning card for the active set.");
    } else if (q.indexOf("playlist") !== -1 || q.indexOf("플레이리스트") !== -1 || q.indexOf("プレイリスト") !== -1 || q.indexOf("coding") !== -1 || q.indexOf("코딩") !== -1) {
      picks = ["t2", "t4", "t8", "t5"];
      var plName = state.lang === "ko" ? "DJ Gem · 심야 코딩" : (state.lang === "ja" ? "DJ Gem · 深夜コーディング" : "DJ Gem · Late-Night Coding");
      state.playlists.unshift({ id: "pl-gem-" + Date.now(), name: plName, trackIds: picks.slice() });
      state.queueIds = picks.slice();
      state.queueIndex = 0;
      state.mode = "track";
      state.elapsed = 0;
      state.playing = true;
      syncAudioEngine();
      reply = state.lang === "ko"
        ? "라이브러리에 '" + plName + "' 플레이리스트(4곡)를 만들고 첫 곡 재생을 시작했습니다."
        : (state.lang === "ja" ? "ライブラリに「" + plName + "」（4曲）を作成して再生を開始しました。" : "Created playlist '" + plName + "' (4 tracks) in your Library and queued it up.");
    } else if (q.indexOf("rain") !== -1 || q.indexOf("piano") !== -1 || q.indexOf("비") !== -1 || q.indexOf("피아노") !== -1 || q.indexOf("雨") !== -1) {
      picks = ["t3", "t2", "t9", "t7"];
      state.queueIds = picks.slice();
      state.queueIndex = 0;
      state.mode = "track";
      state.elapsed = 0;
      state.playing = true;
      syncAudioEngine();
      reply = state.lang === "ko"
        ? "비 오는 밤에 어울리는 피아노·어쿠스틱 4곡으로 셋리스트를 구성했습니다."
        : (state.lang === "ja" ? "雨の夜に合うピアノ・アコースティック4曲でセットを組みました。" : "Built a 4-track rainy-day piano set starting with Rain at 3AM.");
    } else {
      picks = ["t1", "t6", "t4", "t8"];
      state.queueIds = picks.slice();
      state.queueIndex = 0;
      state.mode = "track";
      state.elapsed = 0;
      state.playing = true;
      syncAudioEngine();
      reply = state.lang === "ko"
        ? "시티팝과 야간 드라이브 무드로 4곡을 대기열에 올렸습니다. w 키로 선곡 이유도 볼 수 있어요."
        : (state.lang === "ja" ? "シティポップ＆ナイトドライブの4曲をキューに並べました。w キーで理由も見られます。" : "Queued 4 city-pop & midnight drive tracks. Press w anytime to inspect why each track fits.");
    }

    state.aiMessages.push({ role: "gem", text: reply });
    renderAll();
    var box = $("ai-transcript");
    if (box) box.scrollTop = box.scrollHeight;
  }

  /* ---- Command Palette ---- */
  function buildPaletteItems(query) {
    var items = [];
    DATA.THEMES.forEach(function (th) {
      items.push({
        cat: "theme",
        label: "Theme: " + th.label,
        hint: th.id,
        themeId: th.id,
        run: function () { setTerminalTheme(th.id, false); showToast("Theme → " + th.label); }
      });
    });
    DATA.ANIMATIONS.forEach(function (a) {
      items.push({
        cat: "fx",
        label: "Animation: " + a.label,
        hint: "canvas",
        run: function () { setAnimMode(a.id); switchScreen("player"); showToast("FX → " + a.label); }
      });
    });
    Object.keys(DATA.EQ_PRESETS).forEach(function (k) {
      var p = DATA.EQ_PRESETS[k];
      items.push({
        cat: "eq",
        label: "EQ Preset: " + p.label,
        hint: "10-band",
        run: function () { setEqPreset(p.id); showToast("EQ → " + p.label); }
      });
    });
    items.push({ cat: "mode", label: "Open Atlas 3D Braille Globe", hint: "a", run: function () { switchScreen("atlas"); } });
    items.push({ cat: "mode", label: "Toggle Retro CP437 Mode", hint: "TTY", run: function () { setRetroMode(!state.retroMode); switchScreen("player"); } });
    items.push({ cat: "mode", label: "Open Local Deck (Offline Downloads)", hint: "Alt+Shift+L", run: function () { state.localDeck = true; state.libTab = "dl"; switchScreen("library"); } });
    items.push({ cat: "mode", label: "Why these DJ Gem picks", hint: "w", run: function () { openModal("why"); } });
    items.push({ cat: "audio", label: state.soundEnabled ? "Mute Synth Audio" : "Enable Live Web Audio Synth", hint: "audio", run: function () { toggleSound(); } });
    state.tracks.forEach(function (tr) {
      items.push({
        cat: "track",
        label: tr.title + " — " + tr.artist,
        hint: "[" + tr.source + "]",
        run: function () { playTrackById(tr.id); switchScreen("player"); }
      });
    });

    var q = (query || "").trim().toLowerCase();
    if (!q) return items.slice(0, 14);
    return items.filter(function (it) {
      return (it.label + " " + it.cat + " " + it.hint).toLowerCase().indexOf(q) !== -1;
    }).slice(0, 14);
  }

  function openModal(kind) {
    state.modal = kind;
    state.paletteQuery = "";
    state.paletteIdx = 0;
    if (kind === "palette") markExplored("palette");
    if (kind === "why") markExplored("gem");
    renderModal();
    if (kind === "palette") {
      setTimeout(function () {
        var inp = $("palette-input");
        if (inp) inp.focus();
      }, 20);
    }
  }

  function closeModal() {
    if (state.previewThemeId) {
      state.previewThemeId = null;
      applyTerminalTheme(state.termThemeId);
    }
    state.modal = null;
    renderModal();
  }

  /* ---- Right-Click Context Menu ---- */
  function openContextMenu(trackId, clientX, clientY) {
    var wb = $("workbench");
    var menu = $("term-ctx-menu");
    if (!wb || !menu) return;
    state.ctxTrackId = trackId;
    var tr = getTrack(trackId);
    var rect = wb.getBoundingClientRect();
    var x = Math.min(rect.width - 205, Math.max(8, clientX - rect.left));
    var y = Math.min(rect.height - 170, Math.max(48, clientY - rect.top));
    menu.style.left = x + "px";
    menu.style.top = y + "px";
    menu.innerHTML =
      '<button type="button" data-ctx="play">▶ Play now</button>' +
      '<button type="button" data-ctx="queue">+ Add to Up Next</button>' +
      '<button type="button" data-ctx="like">' + (tr.fav ? "♥ Remove favorite" : "♡ Add to favorites") + '</button>' +
      '<button type="button" data-ctx="dl">' + (tr.downloaded ? "✗ Remove offline .m4a" : "↓ Download tagged .m4a") + '</button>' +
      '<button type="button" data-ctx="pl">♪ Add to first playlist</button>';
    menu.hidden = false;
  }

  function closeContextMenu() {
    var menu = $("term-ctx-menu");
    if (menu) menu.hidden = true;
    state.ctxTrackId = null;
  }

  /* ==========================================================================
     RENDERING
     ========================================================================== */
  function renderI18n() {
    document.querySelectorAll("[data-i18n]").forEach(function (el) {
      var key = el.getAttribute("data-i18n");
      el.textContent = t(key);
    });
    document.querySelectorAll("[data-i18n-ph]").forEach(function (el) {
      el.setAttribute("placeholder", t(el.getAttribute("data-i18n-ph")));
    });
    document.querySelectorAll("[data-lang-btn]").forEach(function (btn) {
      btn.setAttribute("aria-pressed", String(btn.getAttribute("data-lang-btn") === state.lang));
    });
    renderSoundButtons();
  }

  function renderSoundButtons() {
    var topBtn = $("topbar-sound");
    if (topBtn) {
      topBtn.setAttribute("aria-pressed", String(state.soundEnabled));
      var lbl = topBtn.querySelector(".sound-pill__label");
      if (lbl) lbl.textContent = state.soundEnabled ? t("sound.on") : t("sound.off");
    }
    var heroSound = $("hero-sound-btn");
    if (heroSound) {
      heroSound.setAttribute("aria-pressed", String(state.soundEnabled));
      var sl = heroSound.querySelector("[data-sound-lbl]");
      if (sl) sl.textContent = state.soundEnabled ? t("hero.cta.soundOn") : t("hero.cta.sound");
    }
    var termSound = $("term-sound-btn");
    if (termSound) {
      termSound.classList.toggle("is-on", state.soundEnabled);
      termSound.textContent = state.soundEnabled ? "♫ ON" : "♫ OFF";
    }
  }

  function renderTabs() {
    document.querySelectorAll(".term-tab").forEach(function (btn) {
      var on = btn.getAttribute("data-screen") === state.screen;
      btn.classList.toggle("active", on);
      btn.setAttribute("aria-selected", String(on));
    });
    document.querySelectorAll(".term-view").forEach(function (view) {
      view.hidden = view.getAttribute("data-view") !== state.screen;
    });
  }

  function renderPlayerDynamic() {
    var isRadio = state.mode === "radio";
    var tr = currentTrack();
    var st = currentStation();

    var srcEl = $("np-source");
    if (srcEl) {
      srcEl.innerHTML = isRadio
        ? '<span class="live-pill">LIVE</span> 📻 ' + escHtml(st.city + " · " + st.bitrate)
        : "[" + escHtml(tr.source) + "] " + escHtml(tr.album) + (state.retroMode ? " · CP437" : "");
    }
    var titleEl = $("np-title");
    if (titleEl) titleEl.textContent = isRadio ? st.name : trackDisplayTitle(tr);
    var artSubEl = $("np-artist");
    if (artSubEl) artSubEl.textContent = isRadio ? st.nowPlaying : tr.artist;

    var likeBtn = $("np-like");
    if (likeBtn) {
      likeBtn.classList.toggle("liked", !isRadio && tr.fav);
      likeBtn.textContent = (!isRadio && tr.fav) ? "♥" : "♡";
    }

    var pct = isRadio ? 100 : Math.min(100, (state.elapsed / Math.max(1, tr.duration)) * 100);
    var fill = $("seek-fill");
    var thumb = $("seek-thumb");
    if (fill) fill.style.width = pct + "%";
    if (thumb) thumb.style.left = pct + "%";

    var abEl = $("seek-ab");
    if (abEl) {
      if (!isRadio && state.abMode !== "off") {
        abEl.hidden = false;
        var aPct = (state.abA / tr.duration) * 100;
        var bPct = (state.abB / tr.duration) * 100;
        abEl.style.left = aPct + "%";
        abEl.style.width = Math.max(2, bPct - aPct) + "%";
      } else {
        abEl.hidden = true;
      }
    }

    var elapEl = $("seek-elapsed");
    var totEl = $("seek-total");
    if (elapEl) elapEl.textContent = isRadio ? "LIVE · 0ms drift" : fmtTime(state.elapsed);
    if (totEl) totEl.textContent = isRadio ? st.genre : fmtTime(tr.duration);

    var playBtn = $("btn-play");
    if (playBtn) playBtn.innerHTML = state.playing ? ICON_PAUSE : ICON_PLAY;

    var volSlider = $("vol-slider");
    var volVal = $("vol-val");
    if (volSlider) volSlider.value = String(state.volume);
    if (volVal) volVal.textContent = state.volume + "%";

    /* Status chips */
    var chShuf = $("chip-shuffle");
    if (chShuf) {
      chShuf.classList.toggle("on", state.shuffle);
      chShuf.textContent = "x:" + (state.shuffle ? "✓" : "✗");
    }
    var chRep = $("chip-repeat");
    if (chRep) {
      chRep.classList.toggle("on", state.repeat !== "off");
      chRep.textContent = "r:" + (state.repeat === "off" ? "✗" : state.repeat);
    }
    var chAb = $("chip-ab");
    if (chAb) {
      chAb.classList.toggle("warn", state.abMode !== "off");
      chAb.textContent = state.abMode === "ab" ? t("player.abLoop") : (state.abMode === "a" ? t("player.abSetA") : t("player.abOff"));
    }
    var chEq = $("chip-eq");
    if (chEq) {
      var eqLabel = DATA.EQ_PRESETS[state.eqPreset] ? DATA.EQ_PRESETS[state.eqPreset].label : "Custom";
      chEq.classList.toggle("on", state.eqPreset !== "flat");
      chEq.textContent = "eq:" + eqLabel;
    }
    var chStream = $("chip-stream");
    if (chStream) {
      chStream.classList.toggle("on", state.streaming !== "off");
      chStream.textContent = "stream:" + (state.streaming === "off" ? "✗" : state.streaming);
    }
    var chPos = $("chip-queue");
    if (chPos) {
      chPos.textContent = t("player.queueBtn") + " " + (state.queueIndex + 1) + "/" + state.queueIds.length;
    }

    /* Art protocol buttons */
    document.querySelectorAll("[data-art-mode]").forEach(function (b) {
      b.classList.toggle("active", b.getAttribute("data-art-mode") === state.artMode);
    });

    /* Album Art Canvas */
    var artSpec = isRadio
      ? { kind: "radio", c1: "#121726", c2: "#2a1f3d", c3: "#eb6f92", c4: "#f6c177" }
      : tr.art;
    FX.renderAlbumArt($("player-art-canvas"), artSpec, state.artMode, isRadio, performance.now() * 0.001);

    /* Lyrics panel */
    var lyrBox = $("lyrics-box");
    if (lyrBox) {
      lyrBox.hidden = !state.lyricOpen;
      if (state.lyricOpen) renderLyrics();
    }
  }

  function renderLyrics() {
    var listEl = $("lyrics-lines");
    var offEl = $("lyrics-offset");
    if (!listEl) return;
    if (offEl) {
      var sign = state.lyricOffset > 0 ? "+" : "";
      offEl.textContent = sign + state.lyricOffset.toFixed(1) + "s";
    }
    if (state.mode === "radio") {
      var st = currentStation();
      listEl.innerHTML =
        '<div class="lyric-line active"><span class="ts">LIVE</span><span>♪ ' + escHtml(st.nowPlaying) + '</span></div>' +
        '<div class="lyric-line"><span class="ts">META</span><span>' + escHtml(st.nowSub) + '</span></div>';
      return;
    }
    var tr = currentTrack();
    var eff = state.elapsed + state.lyricOffset;
    var activeIdx = 0;
    for (var i = 0; i < tr.lyrics.length; i++) {
      if (eff >= tr.lyrics[i].t) activeIdx = i;
    }
    var html = "";
    for (var j = 0; j < tr.lyrics.length; j++) {
      var line = tr.lyrics[j];
      html += '<button type="button" class="lyric-line' + (j === activeIdx ? " active" : "") + '" data-seek-sec="' + line.t + '">' +
        '<span class="ts tnum">' + fmtTime(line.t) + '</span>' +
        '<span>' + escHtml(line.text) + '</span></button>';
    }
    listEl.innerHTML = html;
  }

  function renderTrackRows(container, tracks) {
    if (!container) return;
    if (!tracks.length) {
      container.innerHTML = '<div style="padding:1rem;color:var(--t-muted);font-size:12.5px">' + escHtml(t(state.screen === "search" ? "search.empty" : "lib.empty")) + '</div>';
      return;
    }
    var curId = state.mode === "track" ? currentTrack().id : "";
    var out = "";
    for (var i = 0; i < tracks.length; i++) {
      var tr = tracks[i];
      var isCur = tr.id === curId;
      out += '<div class="t-row' + (isCur ? " playing" : "") + '" data-track-id="' + tr.id + '">' +
        '<span class="mk">' + (isCur ? "▶" : "") + '</span>' +
        '<span class="src">[' + escHtml(tr.source) + ']</span>' +
        '<span class="meta">' + escHtml(trackDisplayTitle(tr)) + ' <span class="artist">— ' + escHtml(tr.artist) + '</span></span>' +
        '<span class="row-acts">' +
          '<span class="dur tnum">' + fmtTime(tr.duration) + '</span>' +
          '<button type="button" class="row-act' + (tr.fav ? " on" : "") + '" data-act="like" data-id="' + tr.id + '" title="Favorite (f)">' + (tr.fav ? "♥" : "♡") + '</button>' +
          '<button type="button" class="row-act' + (tr.downloaded ? " dl-on" : "") + '" data-act="dl" data-id="' + tr.id + '" title="Download (d)">↓</button>' +
          '<button type="button" class="row-act" data-act="queue" data-id="' + tr.id + '" title="Queue">+</button>' +
        '</span>' +
      '</div>';
    }
    container.innerHTML = out;
  }

  function renderSearchView() {
    var pills = $("search-src-pills");
    if (pills) {
      var phtml = "";
      DATA.SOURCES.forEach(function (s) {
        phtml += '<button type="button" class="src-pill' + (s.id === state.searchSource ? " active" : "") + '" data-src="' + s.id + '">' +
          s.id + " · " + escHtml(s.name) + '</button>';
      });
      pills.innerHTML = phtml;
    }
    var srcBtn = $("search-src-btn");
    if (srcBtn) srcBtn.textContent = state.searchSource + "▾";

    var q = state.searchQuery.trim().toLowerCase();
    var list = state.tracks.filter(function (tr) {
      if (state.searchSource !== "ALL" && state.searchSource !== "RAD" && tr.source !== state.searchSource) return false;
      if (!q) return true;
      var hay = (tr.title + " " + tr.artist + " " + tr.album + " " + tr.source + " " + tr.tags.join(" ")).toLowerCase();
      return hay.indexOf(q) !== -1;
    });

    if (state.searchSource === "RAD") {
      var listEl = $("search-results");
      if (listEl) {
        var rhtml = "";
        DATA.RADIO_STATIONS.forEach(function (st) {
          if (q && (st.name + " " + st.city + " " + st.genre).toLowerCase().indexOf(q) === -1) return;
          rhtml += '<div class="t-row" data-radio-id="' + st.id + '">' +
            '<span class="mk">' + (state.mode === "radio" && state.stationId === st.id ? "▶" : "📻") + '</span>' +
            '<span class="src">[RAD]</span>' +
            '<span class="meta">' + escHtml(st.name) + ' <span class="artist">— ' + escHtml(st.genre) + '</span></span>' +
            '<span class="dur">' + escHtml(st.city) + '</span></div>';
        });
        listEl.innerHTML = rhtml || '<div style="padding:1rem;color:var(--t-muted)">' + escHtml(t("search.empty")) + '</div>';
      }
      return;
    }
    renderTrackRows($("search-results"), list);
  }

  function renderLibraryView() {
    var favs = state.tracks.filter(function (x) { return x.fav; });
    var dls = state.tracks.filter(function (x) { return x.downloaded; });
    var hist = state.historyIds.map(getTrack);

    var counts = { all: state.tracks.length, fav: favs.length, hist: hist.length, dl: dls.length, pl: state.playlists.length };
    document.querySelectorAll("[data-lib-tab]").forEach(function (b) {
      var k = b.getAttribute("data-lib-tab");
      b.classList.toggle("active", !state.localDeck && state.libTab === k);
      var cnt = b.querySelector(".n");
      if (cnt) cnt.textContent = "(" + counts[k] + ")";
    });

    var deckBtn = $("btn-local-deck");
    if (deckBtn) deckBtn.classList.toggle("active", state.localDeck);
    var banner = $("local-deck-banner");
    if (banner) banner.hidden = !state.localDeck;

    var container = $("lib-list");
    if (!container) return;

    if (state.localDeck) {
      var fq = state.localFilter.trim().toLowerCase();
      var localList = dls.filter(function (tr) {
        return !fq || (tr.title + " " + tr.artist + " " + tr.album).toLowerCase().indexOf(fq) !== -1;
      });
      renderTrackRows(container, localList);
      return;
    }

    if (state.libTab === "pl") {
      var out = "";
      state.playlists.forEach(function (pl) {
        out += '<div class="t-row" data-pl-id="' + pl.id + '">' +
          '<span class="mk">♪</span>' +
          '<span class="src">[PL]</span>' +
          '<span class="meta">' + escHtml(pl.name) + ' <span class="artist">— ' + pl.trackIds.length + ' tracks</span></span>' +
          '<span class="row-acts"><button type="button" class="row-act" data-play-pl="' + pl.id + '">▶ ' + escHtml(t("lib.playAll")) + '</button></span>' +
        '</div>';
      });
      container.innerHTML = out;
      return;
    }

    var map = { all: state.tracks, fav: favs, hist: hist, dl: dls };
    renderTrackRows(container, map[state.libTab] || state.tracks);
  }

  function renderAtlasView() {
    var pre = $("atlas-pre");
    var pinsEl = $("atlas-pins");
    var coords = $("atlas-coords");
    if (pre && pinsEl) {
      var cols = window.innerWidth < 560 ? 34 : 52;
      var rows = window.innerWidth < 560 ? 16 : 22;
      var res = FX.renderAtlasGlobe(cols, rows, state.atlasLon, state.atlasLat, state.atlasZoom, DATA.RADIO_STATIONS, state.stationId);
      pre.textContent = res.text;
      var phtml = "";
      res.pins.forEach(function (p) {
        var leftSide = p.station.id === "rad-seoul" || p.station.id === "rad-berlin" || p.station.id === "rad-london" || p.xPct > 64;
        var sideCls = leftSide ? " atlas-pin--left" : " atlas-pin--right";
        phtml += '<button type="button" class="atlas-pin' + sideCls + (p.active ? " active" : "") + '" data-station="' + p.station.id + '" style="left:' + p.xPct.toFixed(1) + '%;top:' + p.yPct.toFixed(1) + '%">' +
          '<span>' + (p.active ? "◉" : "●") + '</span><span class="pin-lbl">' + escHtml(p.station.city) + '</span></button>';
      });
      pinsEl.innerHTML = phtml;
    }
    if (coords) {
      var latS = Math.abs(state.atlasLat).toFixed(0) + (state.atlasLat >= 0 ? "°N" : "°S");
      var lonS = Math.abs(state.atlasLon).toFixed(0) + (state.atlasLon >= 0 ? "°E" : "°W");
      coords.textContent = latS + " · " + lonS + " · " + state.atlasZoom.toFixed(1) + "x";
    }

    var st = currentStation();
    var idCard = $("radio-id-card");
    if (idCard) {
      idCard.hidden = !state.atlasShowId;
      var idSong = $("radio-id-song");
      var idSub = $("radio-id-sub");
      var idMeta = $("radio-id-meta");
      if (idSong) idSong.textContent = "♪ " + st.nowPlaying;
      if (idSub) idSub.textContent = st.nowSub;
      if (idMeta) idMeta.textContent = st.city + " · " + st.bitrate;
    }

    var list = $("station-list");
    if (list) {
      var shtml = "";
      DATA.RADIO_STATIONS.forEach(function (s) {
        shtml += '<button type="button" class="st-row' + (s.id === state.stationId ? " active" : "") + '" data-station="' + s.id + '">' +
          '<span>' + (s.id === state.stationId ? "▶ " : "") + escHtml(s.name) + '</span>' +
          '<span class="st-meta">' + escHtml(s.country) + ' · ' + escHtml(s.bitrate) + '</span></button>';
      });
      list.innerHTML = shtml;
    }
  }

  function renderAiView() {
    var box = $("ai-transcript");
    if (box) {
      var html = '<div class="ai-msg ai-msg--gem"><span class="ai-msg__who">✦ DJ GEM</span><span class="ai-msg__text">' + escHtml(t("ai.welcome")) + '</span></div>';
      state.aiMessages.forEach(function (m) {
        html += '<div class="ai-msg ai-msg--' + m.role + '"><span class="ai-msg__who">' + (m.role === "user" ? "YOU" : "✦ DJ GEM") + '</span><span class="ai-msg__text">' + escHtml(m.text) + '</span></div>';
      });
      box.innerHTML = html;
    }
    var chips = $("ai-chips");
    if (chips) {
      var arr = t("ai.chips");
      if (Array.isArray(arr)) {
        chips.innerHTML = arr.map(function (c) {
          return '<button type="button" class="ai-chip" data-ai-prompt="' + escHtml(c) + '">' + escHtml(c) + '</button>';
        }).join("");
      }
    }
    var streamBtn = $("ai-stream-btn");
    if (streamBtn) {
      streamBtn.textContent = t("ai.streamBtn") + " [" + state.streaming + "]";
    }
  }

  function renderSettingsView() {
    document.querySelectorAll("[data-set-tab]").forEach(function (b) {
      b.classList.toggle("active", b.getAttribute("data-set-tab") === state.settingsTab);
    });
    document.querySelectorAll("[data-set-pane]").forEach(function (p) {
      p.hidden = p.getAttribute("data-set-pane") !== state.settingsTab;
    });

    /* 14 Themes grid */
    var tgrid = $("theme-grid");
    if (tgrid) {
      tgrid.innerHTML = DATA.THEMES.map(function (th) {
        return '<button type="button" class="theme-card' + (th.id === state.termThemeId ? " active" : "") + '" data-theme-id="' + th.id + '">' +
          '<span>' + (th.id === state.termThemeId ? "▶ " : "") + escHtml(th.label) + '</span>' +
          '<span class="theme-swatches">' +
            '<i style="background:' + th.bg + '"></i>' +
            '<i style="background:' + th.accent + '"></i>' +
            '<i style="background:' + th.selBg + '"></i>' +
            '<i style="background:' + th.ok + '"></i>' +
            '<i style="background:' + th.err + '"></i>' +
          '</span></button>';
      }).join("");
    }

    /* 10-band EQ */
    var eqPresetsEl = $("eq-presets");
    if (eqPresetsEl) {
      eqPresetsEl.innerHTML = Object.keys(DATA.EQ_PRESETS).map(function (k) {
        var p = DATA.EQ_PRESETS[k];
        return '<button type="button" class="src-pill' + (state.eqPreset === p.id ? " active" : "") + '" data-eq-preset="' + p.id + '">' + escHtml(p.label) + '</button>';
      }).join("") + (state.eqPreset === "custom" ? '<span class="src-pill active">Custom</span>' : "");
    }
    var eqBank = $("eq-bank");
    if (eqBank) {
      eqBank.innerHTML = DATA.EQ_LABELS.map(function (lbl, idx) {
        var g = state.eqGains[idx] || 0;
        return '<div class="eq-col">' +
          '<span class="eq-db tnum">' + (g > 0 ? "+" : "") + g + '</span>' +
          '<div class="eq-slider-box"><input class="eq-slider" type="range" min="-12" max="12" step="1" value="' + g + '" data-eq-band="' + idx + '" aria-label="' + lbl + ' Hz"></div>' +
          '<span class="eq-hz">' + lbl + '</span>' +
        '</div>';
      }).join("");
    }

    /* Graphics & FX */
    var artPills = $("fx-art-pills");
    if (artPills) {
      var modes = [
        { id: "kitty", lbl: "Kitty / iTerm2" },
        { id: "half",  lbl: "Halfblock (▀▄)" },
        { id: "ascii", lbl: "CP437 (░▒▓█)" }
      ];
      artPills.innerHTML = modes.map(function (m) {
        return '<button type="button" class="src-pill' + (state.artMode === m.id ? " active" : "") + '" data-art-mode="' + m.id + '">' + m.lbl + '</button>';
      }).join("");
    }
    var animPills = $("fx-anim-pills");
    if (animPills) {
      animPills.innerHTML = DATA.ANIMATIONS.map(function (a) {
        return '<button type="button" class="src-pill' + (state.animMode === a.id ? " active" : "") + '" data-anim-mode="' + a.id + '">' + escHtml(a.label) + '</button>';
      }).join("");
    }
    var retroBtn = $("toggle-retro");
    if (retroBtn) {
      retroBtn.setAttribute("aria-pressed", String(state.retroMode));
      retroBtn.textContent = state.retroMode ? "[x] ON" : "[ ] OFF";
    }

    /* Account toggles */
    [["toggle-scrobble", "accScrobble"], ["toggle-loves", "accSyncLoves"], ["toggle-sponsor", "accSponsor"], ["toggle-gapless", "accGapless"]].forEach(function (pair) {
      var b = $(pair[0]);
      if (b) {
        var on = !!state[pair[1]];
        b.setAttribute("aria-pressed", String(on));
        b.textContent = on ? "[x]" : "[ ]";
      }
    });
  }

  function renderModal() {
    var bd = $("term-modal-backdrop");
    var titleEl = $("term-modal-title");
    var bodyEl = $("term-modal-body");
    if (!bd || !titleEl || !bodyEl) return;
    if (!state.modal) {
      bd.hidden = true;
      return;
    }
    bd.hidden = false;

    if (state.modal === "palette") {
      titleEl.textContent = "⌘ " + t("modal.palette.title");
      var items = buildPaletteItems(state.paletteQuery);
      state.paletteIdx = Math.max(0, Math.min(state.paletteIdx, items.length - 1));
      var existingInput = $("palette-input");
      if (!existingInput) {
        bodyEl.innerHTML =
          '<input id="palette-input" class="term-input" type="text" placeholder="' + escHtml(t("modal.palette.ph")) + '" value="' + escHtml(state.paletteQuery) + '">' +
          '<div id="palette-list" class="palette-list"></div>' +
          '<div style="font-size:11px;color:var(--t-muted)">' + escHtml(t("modal.palette.hint")) + '</div>';
      }
      var listEl = $("palette-list");
      if (listEl) {
        listEl.innerHTML = items.map(function (it, idx) {
          return '<button type="button" class="pal-item' + (idx === state.paletteIdx ? " selected" : "") + '" data-pal-idx="' + idx + '">' +
            '<span>' + escHtml(it.label) + '</span><span class="cat">' + escHtml(it.cat) + ' · ' + escHtml(it.hint) + '</span></button>';
        }).join("") || '<div style="padding:0.6rem;color:var(--t-muted)">No matches</div>';
      }
      return;
    }

    if (state.modal === "queue") {
      titleEl.textContent = "[c] " + t("modal.queue.title") + " (" + state.queueIds.length + ")";
      bodyEl.innerHTML = state.queueIds.map(function (id, idx) {
        var tr = getTrack(id);
        var cur = state.mode === "track" && idx === state.queueIndex;
        return '<button type="button" class="pal-item' + (cur ? " selected" : "") + '" data-q-jump="' + idx + '">' +
          '<span>' + (cur ? "▶ " : (idx + 1) + ". ") + escHtml(tr.title) + ' — ' + escHtml(tr.artist) + '</span>' +
          '<span class="cat tnum">' + fmtTime(tr.duration) + '</span></button>';
      }).join("");
      return;
    }

    if (state.modal === "why") {
      titleEl.textContent = "✦ " + t("modal.why.title");
      bodyEl.innerHTML = state.queueIds.slice(0, 4).map(function (id, idx) {
        var tr = getTrack(id);
        var reason = tr.why[state.lang] || tr.why.en;
        return '<div class="why-row">' +
          '<div><strong>' + (idx + 1) + '. ' + escHtml(tr.title) + '</strong> — ' + escHtml(tr.artist) +
          '<span class="why-role">' + escHtml(tr.why.role) + '</span></div>' +
          '<div class="why-reason">' + escHtml(reason) + '</div></div>';
      }).join("");
      return;
    }

    if (state.modal === "help") {
      titleEl.textContent = "[?] " + t("modal.help.title");
      var keys = [
        ["Space", "Play / Pause", "pp"],
        [", / .", "Previous / Next", "next"],
        ["← / →", "Seek ±10s", "seek"],
        ["↑ / ↓", "Volume ±5%", "vol"],
        ["Ctrl+K", "Command Palette", "palette"],
        ["s", "Search (7 catalogs)", "search"],
        ["l", "Library", "library"],
        ["Alt+Shift+L", "Local Deck", "localdeck"],
        ["Alt+Shift+R / a", "Radio & Atlas Globe", "atlas"],
        ["g", "DJ Gem & Momoring", "ai"],
        ["Ctrl+R", "Endless Streaming", "stream"],
        ["w", "Why these picks", "why"],
        ["c", "Up Next Queue", "queue"],
        ["f", "Like / Love track", "like"],
        ["b", "Cycle A-B loop", "ab"],
        ["o", "Settings (Themes & EQ)", "settings"]
      ];
      bodyEl.innerHTML =
        '<div style="font-size:12px;color:var(--t-subtle)">' + escHtml(t("modal.help.sub")) + '</div>' +
        '<div class="help-grid">' +
        keys.map(function (k) {
          return '<button type="button" class="help-btn" data-help-act="' + k[2] + '"><span>' + escHtml(k[1]) + '</span><kbd>' + escHtml(k[0]) + '</kbd></button>';
        }).join("") + '</div>';
    }
  }

  /* ---- Live Synced Side-pane Deck ---- */
  function renderDeck() {
    var isRadio = state.mode === "radio";
    var tr = currentTrack();
    var st = currentStation();

    var dt = $("deck-title");
    var da = $("deck-artist");
    var dpp = $("deck-pp");
    var dtime = $("deck-time");
    if (dt) dt.textContent = isRadio ? st.name : trackDisplayTitle(tr);
    if (da) da.textContent = isRadio ? st.nowPlaying : tr.artist;
    if (dpp) dpp.innerHTML = state.playing ? ICON_PAUSE : ICON_PLAY;
    if (dtime) dtime.textContent = isRadio ? "LIVE" : (fmtTime(state.elapsed) + " / " + fmtTime(tr.duration));

    var artSpec = isRadio
      ? { kind: "radio", c1: "#121726", c2: "#2a1f3d", c3: "#eb6f92", c4: "#f6c177" }
      : tr.art;
    FX.renderAlbumArt($("deck-art-canvas"), artSpec, state.retroMode ? "ascii" : "kitty", isRadio, performance.now() * 0.001);

    document.querySelectorAll("[data-deck-drawer]").forEach(function (b) {
      b.classList.toggle("active", b.getAttribute("data-deck-drawer") === state.deckDrawer);
    });
    var drawerEl = $("deck-drawer-list");
    if (drawerEl) {
      if (state.deckDrawer === "upnext") {
        drawerEl.innerHTML = state.queueIds.slice(0, 4).map(function (id, idx) {
          var qtr = getTrack(id);
          var cur = !isRadio && idx === state.queueIndex;
          return '<div class="' + (cur ? "cur" : "") + '">' + (cur ? "▸ " : (idx + 1) + ". ") + escHtml(qtr.title) + '</div>';
        }).join("");
      } else if (isRadio) {
        drawerEl.innerHTML = '<div class="cur">♪ ' + escHtml(st.nowPlaying) + '</div><div>' + escHtml(st.nowSub) + '</div>';
      } else {
        var eff = state.elapsed + state.lyricOffset;
        var act = 0;
        for (var i = 0; i < tr.lyrics.length; i++) if (eff >= tr.lyrics[i].t) act = i;
        drawerEl.innerHTML = tr.lyrics.slice(Math.max(0, act - 1), act + 3).map(function (l, idx) {
          var realIdx = Math.max(0, act - 1) + idx;
          return '<div class="' + (realIdx === act ? "cur" : "") + '">' + escHtml(l.text) + '</div>';
        }).join("");
      }
    }
  }

  /* ---- Interactive Remote Shell (ytt -r ...) ---- */
  function appendShell(cmd, out, isErr) {
    var log = $("shell-log");
    if (!log) return;
    var row = document.createElement("div");
    row.innerHTML = '<div class="cmd">$ ' + escHtml(cmd) + '</div><div class="' + (isErr ? "err" : "out") + '">' + escHtml(out) + '</div>';
    log.appendChild(row);
    log.scrollTop = log.scrollHeight;
  }

  function runRemoteCommand(raw) {
    var cmd = (raw || "").trim();
    if (!cmd) return;
    var cleaned = cmd.replace(/^ytt\s+(-r|--remote)\s+/, "").replace(/^ytt\s+/, "").trim();
    var parts = cleaned.split(/\s+/);
    var verb = (parts[0] || "").toLowerCase();
    var arg = parts.slice(1).join(" ");

    if (verb === "pp" || verb === "toggle") {
      togglePlayPause();
      appendShell(cmd, "ok · state=" + (state.playing ? "playing" : "paused"));
    } else if (verb === "next") {
      nextTrack();
      var trN = currentTrack();
      appendShell(cmd, "ok · now=" + (state.mode === "radio" ? currentStation().name : trN.title + " — " + trN.artist));
    } else if (verb === "prev" || verb === "previous") {
      prevTrack();
      appendShell(cmd, "ok · now=" + currentTrack().title);
    } else if (verb === "volume" && arg !== "") {
      setVolume(parseInt(arg, 10));
      appendShell(cmd, "ok · volume=" + state.volume + "%");
    } else if (verb === "seek-to" && arg !== "") {
      seekTo(parseInt(arg, 10));
      appendShell(cmd, "ok · position=" + fmtTime(state.elapsed));
    } else if (verb === "streaming") {
      if (arg === "off") state.streaming = "off";
      else if (arg === "focused" || arg === "balanced" || arg === "discovery") state.streaming = arg;
      else state.streaming = "balanced";
      renderAll();
      appendShell(cmd, "ok · streaming=" + state.streaming);
    } else if (verb === "eq" && DATA.EQ_PRESETS[arg.toLowerCase()]) {
      setEqPreset(arg.toLowerCase());
      appendShell(cmd, "ok · eq_preset=" + arg.toLowerCase());
    } else if (verb === "theme" && arg) {
      var found = DATA.THEMES.filter(function (th) { return th.id === arg.toLowerCase() || th.label.toLowerCase() === arg.toLowerCase(); })[0];
      if (found) {
        setTerminalTheme(found.id, false);
        appendShell(cmd, "ok · theme=" + found.id);
      } else {
        appendShell(cmd, "error: unknown theme '" + arg + "' (try rose_pine, tokyo_night, gruvbox, nord, retro)", true);
      }
    } else if (verb === "status") {
      var trS = currentTrack();
      if (arg.indexOf("--json") !== -1) {
        appendShell(cmd, JSON.stringify({
          owner: "tui",
          state: state.playing ? "playing" : "paused",
          mode: state.mode,
          title: state.mode === "radio" ? currentStation().name : trS.title,
          artist: state.mode === "radio" ? currentStation().city : trS.artist,
          position_s: Math.floor(state.elapsed),
          volume: state.volume,
          eq: state.eqPreset,
          streaming: state.streaming
        }, null, 2));
      } else {
        appendShell(cmd, "[" + (state.playing ? "playing" : "paused") + "] " + trS.title + " — " + trS.artist + " • vol " + state.volume + "% • " + (state.queueIndex + 1) + "/" + state.queueIds.length + " • streaming " + state.streaming);
      }
    } else if (verb === "queue-list") {
      appendShell(cmd, state.queueIds.map(function (id, idx) {
        var qtr = getTrack(id);
        return (idx === state.queueIndex ? "▸ " : "  ") + (idx + 1) + ". " + qtr.title + " — " + qtr.artist + " (" + fmtTime(qtr.duration) + ")";
      }).join("\n"));
    } else if (verb === "queue-play") {
      var qn = parseInt(arg, 10) - 1;
      if (qn >= 0 && qn < state.queueIds.length) {
        state.queueIndex = qn;
        state.mode = "track";
        state.elapsed = 0;
        state.playing = true;
        syncAudioEngine();
        renderAll();
        appendShell(cmd, "ok · playing #" + (qn + 1) + " " + currentTrack().title);
      } else {
        appendShell(cmd, "error: queue index out of range (1.." + state.queueIds.length + ")", true);
      }
    } else if (verb === "radio") {
      tuneStation(state.stationId);
      appendShell(cmd, "ok · mode=radio · " + currentStation().name);
    } else {
      appendShell(cmd, "try: ytt -r pp | next | volume 60 | seek-to 90 | eq jazz | theme gruvbox | status --json | queue-list", true);
    }
  }

  /* ---- Transfer Simulator ---- */
  function renderTransfer() {
    var list = $("xfer-list");
    var fill = $("xfer-fill");
    var meta = $("xfer-meta");
    if (!list) return;
    var total = DATA.TRANSFER_BATCH.length;
    var pct = Math.round((state.xferIndex / total) * 100);
    if (fill) fill.style.width = pct + "%";

    var matched = 0, ambig = 0, nf = 0;
    var html = '<div class="xfer-row"><span>$ ytt transfer import liked --to likes</span><span class="badge-ok">' + state.xferStatus.toUpperCase() + '</span></div>';
    for (var i = 0; i < state.xferIndex; i++) {
      var item = DATA.TRANSFER_BATCH[i];
      if (item.status === "matched") matched++;
      else if (item.status === "ambig") ambig++;
      else nf++;
      var cls = item.status === "matched" ? "badge-ok" : (item.status === "ambig" ? "badge-warn" : "badge-err");
      var ic = item.status === "matched" ? "✓" : (item.status === "ambig" ? "!" : "✗");
      html += '<div class="xfer-row"><span>' + escHtml(item.name) + '</span><span class="' + cls + '">' + ic + " " + escHtml(item.target) + '</span></div>';
    }
    if (state.xferStatus === "paused") {
      html += '<div class="xfer-row"><span class="badge-warn">^C checkpoint saved: sp2yt-2026-a3f1 (' + state.xferIndex + '/' + total + ')</span><span>resumable</span></div>';
    } else if (state.xferStatus === "done") {
      html += '<div class="xfer-row"><span class="badge-ok">✓ Complete: ' + matched + ' matched · ' + ambig + ' ambiguous · ' + nf + ' not found</span><span>report.json</span></div>';
    }
    list.innerHTML = html;
    list.scrollTop = list.scrollHeight;
    if (meta) meta.textContent = state.xferIndex + "/" + total + " tracks";

    var bStart = $("xfer-start"), bPause = $("xfer-pause"), bResume = $("xfer-resume");
    if (bStart) bStart.hidden = state.xferStatus !== "idle";
    if (bPause) bPause.hidden = state.xferStatus !== "running";
    if (bResume) bResume.hidden = state.xferStatus !== "paused";
  }

  function stepTransfer() {
    if (state.xferStatus !== "running") return;
    if (state.xferIndex >= DATA.TRANSFER_BATCH.length) {
      state.xferStatus = "done";
      clearInterval(state.xferTimer);
      state.xferTimer = null;
      renderTransfer();
      return;
    }
    state.xferIndex++;
    renderTransfer();
    if (state.xferIndex >= DATA.TRANSFER_BATCH.length) {
      state.xferStatus = "done";
      clearInterval(state.xferTimer);
      state.xferTimer = null;
      renderTransfer();
    }
  }

  function startTransfer() {
    if (state.xferTimer) clearInterval(state.xferTimer);
    if (state.xferStatus === "done") state.xferIndex = 0;
    state.xferStatus = "running";
    renderTransfer();
    state.xferTimer = setInterval(stepTransfer, 550);
  }

  /* ---- Scrobble Ledger Render ---- */
  function renderScrobbleLedger() {
    var list = $("scrob-list");
    var modeBtn = $("scrob-mode-btn");
    if (modeBtn) {
      modeBtn.textContent = state.scrobOffline ? ("✈ " + t("sync.scrob.offline")) : ("● " + t("sync.scrob.online"));
      modeBtn.classList.toggle("btn--primary", state.scrobOffline);
      modeBtn.classList.toggle("btn--secondary", !state.scrobOffline);
    }
    if (!list) return;
    list.innerHTML = state.scrobLog.map(function (ev) {
      var badge = ev.queued ? '<span class="badge-warn">✈ queued</span>' : '<span class="badge-ok">✓ delivered</span>';
      return '<div class="scrob-row"><span><span style="opacity:.6;margin-right:.45rem">' + ev.time + '</span>' + escHtml(ev.detail) + '</span>' + badge + '</div>';
    }).join("");
  }

  /* ---- Guided Tour Progress ---- */
  function renderTourProgress() {
    var ids = ["atlas", "palette", "eq", "fx", "retro", "gem"];
    var done = 0;
    ids.forEach(function (id) {
      var ok = !!state.explored[id];
      if (ok) done++;
      var card = document.querySelector('[data-tour="' + id + '"]');
      if (card) card.classList.toggle("done", ok);
    });
    var el = $("tour-progress-count");
    if (el) el.textContent = done + " / " + ids.length;
  }

  function renderAll() {
    renderTabs();
    renderPlayerDynamic();
    renderSearchView();
    renderLibraryView();
    renderAtlasView();
    renderAiView();
    renderSettingsView();
    renderModal();
    renderDeck();
    renderTourProgress();
  }

  /* ---- Animation & Clock Loop ---- */
  var lastFxMs = 0;
  function frameLoop(now) {
    var dt = Math.min(0.25, (now - lastTickTs) / 1000);
    lastTickTs = now;

    if (state.playing && state.mode === "track") {
      var tr = currentTrack();
      state.elapsed += dt;
      if (state.abMode === "ab" && state.elapsed >= state.abB) {
        state.elapsed = state.abA;
      }
      /* Classic Last.fm half-track rule */
      var key = tr.id + "@" + state.queueIndex;
      if (state.elapsed >= Math.min(240, tr.duration * 0.5) && state.scrobbledTrackKey !== key) {
        state.scrobbledTrackKey = key;
        pushScrobble("scrob", "Scrobbled (half-track) → " + tr.title);
        showToast("scrobbled — Last.fm · ListenBrainz");
      }
      if (state.elapsed >= tr.duration) {
        if (state.repeat === "one") {
          state.elapsed = 0;
        } else {
          nextTrack();
        }
      } else {
        /* Lightweight seek & lyric update */
        var pct = Math.min(100, (state.elapsed / tr.duration) * 100);
        var fill = $("seek-fill");
        var thumb = $("seek-thumb");
        var elap = $("seek-elapsed");
        if (fill) fill.style.width = pct + "%";
        if (thumb) thumb.style.left = pct + "%";
        if (elap) elap.textContent = fmtTime(state.elapsed);
        var dtime = $("deck-time");
        if (dtime) dtime.textContent = fmtTime(state.elapsed) + " / " + fmtTime(tr.duration);
      }
    }

    /* Update Deck EQ visualizer & Player canvas FX at ~12 fps */
    if (!reducedMotion && now - lastFxMs > 85) {
      lastFxMs = now;
      var viz = $("deck-viz");
      if (viz) {
        var bars = AUDIO.getBars(14, state.playing, now * 0.001);
        var glyphs = state.retroMode ? RETRO_BARS : UNICODE_BARS;
        var str = "";
        for (var i = 0; i < bars.length; i++) {
          str += glyphs[Math.min(glyphs.length - 1, Math.floor(bars[i] * glyphs.length))];
        }
        viz.textContent = str;
      }
      if (state.screen === "player" && state.animMode !== "off") {
        var pre = $("term-fx-backdrop");
        if (pre) {
          var c = window.innerWidth < 640 ? 44 : 84;
          var r = window.innerWidth < 640 ? 22 : 26;
          pre.textContent = fxEngine.renderFrame(c, r);
        }
      }
      if (state.screen === "player" && state.lyricOpen && state.mode === "track") {
        renderLyrics();
      }
      if (state.screen === "ai") {
        var m = $("momoring-spark");
        if (m) m.textContent = state.playing ? (Math.floor(now / 450) % 2 ? "✦ ♪ ♫ ✦" : "✧ ♫ ♪ ✧") : "· · ·";
      }
    }

    requestAnimationFrame(frameLoop);
  }

  /* ==========================================================================
     EVENT WIRING
     ========================================================================== */
  function bindEvents() {
    /* Language switch */
    document.querySelectorAll("[data-lang-btn]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        state.lang = btn.getAttribute("data-lang-btn");
        document.documentElement.setAttribute("data-lang", state.lang);
        document.documentElement.setAttribute("lang", state.lang);
        try { localStorage.setItem("ytt-lang", state.lang); } catch (e) {}
        renderI18n();
        renderAll();
        renderTransfer();
        renderScrobbleLedger();
      });
    });

    /* Shell Light/Dark switch */
    var themeBtn = $("shell-theme-toggle");
    if (themeBtn) {
      themeBtn.addEventListener("click", function () {
        state.shellTheme = state.shellTheme === "light" ? "dark" : "light";
        document.documentElement.setAttribute("data-theme", state.shellTheme);
        syncShellThemeIcons();
        try { localStorage.setItem("ytt-theme", state.shellTheme); } catch (e) {}
      });
    }

    /* Sound toggles */
    [$("topbar-sound"), $("hero-sound-btn"), $("term-sound-btn")].forEach(function (el) {
      if (el) el.addEventListener("click", function () { toggleSound(); });
    });

    /* Hero Command Palette trigger */
    var heroPal = $("hero-palette-btn");
    if (heroPal) heroPal.addEventListener("click", function () {
      var wb = $("workbench");
      if (wb) wb.scrollIntoView({ behavior: "smooth", block: "center" });
      openModal("palette");
    });

    /* Terminal Top Tabs */
    document.querySelectorAll(".term-tab").forEach(function (btn) {
      btn.addEventListener("click", function () {
        switchScreen(btn.getAttribute("data-screen"));
      });
    });

    var palBtn = $("term-palette-btn");
    if (palBtn) palBtn.addEventListener("click", function () { openModal("palette"); });
    var tThemeBtn = $("term-theme-btn");
    if (tThemeBtn) tThemeBtn.addEventListener("click", function () {
      state.settingsTab = "themes";
      switchScreen("settings");
    });

    /* Player Controls */
    $("btn-play").addEventListener("click", togglePlayPause);
    $("btn-prev").addEventListener("click", prevTrack);
    $("btn-next").addEventListener("click", nextTrack);
    $("np-like").addEventListener("click", function () { toggleLike(); });
    $("vol-slider").addEventListener("input", function (e) { setVolume(e.target.value); });
    $("chip-shuffle").addEventListener("click", function () { state.shuffle = !state.shuffle; renderPlayerDynamic(); });
    $("chip-repeat").addEventListener("click", function () {
      var order = ["off", "all", "one"];
      state.repeat = order[(order.indexOf(state.repeat) + 1) % order.length];
      renderPlayerDynamic();
    });
    $("chip-ab").addEventListener("click", cycleABLoop);
    $("chip-eq").addEventListener("click", function () { state.settingsTab = "eq"; switchScreen("settings"); });
    $("chip-stream").addEventListener("click", cycleStreaming);
    $("chip-queue").addEventListener("click", function () { openModal("queue"); });
    $("chip-why").addEventListener("click", function () { openModal("why"); });
    $("chip-lyrics").addEventListener("click", function () { state.lyricOpen = !state.lyricOpen; renderPlayerDynamic(); });
    $("lyric-minus").addEventListener("click", function () { state.lyricOffset -= 0.1; renderLyrics(); });
    $("lyric-plus").addEventListener("click", function () { state.lyricOffset += 0.1; renderLyrics(); });

    /* Seekbar click & drag */
    var seekBar = $("seek-bar");
    var seeking = false;
    function seekFromEvent(e) {
      if (state.mode === "radio") return;
      var r = seekBar.getBoundingClientRect();
      var pct = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
      seekTo(pct * currentTrack().duration);
    }
    seekBar.addEventListener("pointerdown", function (e) { seeking = true; seekBar.setPointerCapture(e.pointerId); seekFromEvent(e); });
    seekBar.addEventListener("pointermove", function (e) { if (seeking) seekFromEvent(e); });
    seekBar.addEventListener("pointerup", function () { seeking = false; });

    /* Clickable Lyrics seek */
    $("lyrics-lines").addEventListener("click", function (e) {
      var btn = e.target.closest("[data-seek-sec]");
      if (btn) {
        seekTo(Number(btn.getAttribute("data-seek-sec")));
        showToast("Seeked to lyric · " + fmtTime(state.elapsed));
      }
    });

    /* Album Art mode buttons (Player + Settings) */
    document.getElementById("workbench").addEventListener("click", function (e) {
      var artBtn = e.target.closest("[data-art-mode]");
      if (artBtn) {
        state.artMode = artBtn.getAttribute("data-art-mode");
        if (state.artMode === "ascii") markExplored("retro");
        renderPlayerDynamic();
        renderSettingsView();
        return;
      }

      /* Track row actions */
      var actBtn = e.target.closest("[data-act]");
      if (actBtn) {
        e.stopPropagation();
        var act = actBtn.getAttribute("data-act");
        var id = actBtn.getAttribute("data-id");
        if (act === "like") toggleLike(id);
        else if (act === "dl") toggleDownload(id);
        else if (act === "queue") queueTrackById(id);
        return;
      }

      var plBtn = e.target.closest("[data-play-pl]");
      if (plBtn) {
        e.stopPropagation();
        var pid = plBtn.getAttribute("data-play-pl");
        var pl = state.playlists.filter(function (p) { return p.id === pid; })[0];
        if (pl && pl.trackIds.length) {
          state.queueIds = pl.trackIds.slice();
          state.queueIndex = 0;
          state.mode = "track";
          state.elapsed = 0;
          state.playing = true;
          syncAudioEngine();
          switchScreen("player");
          showToast("Playing playlist: " + pl.name);
        }
        return;
      }

      var trackRow = e.target.closest("[data-track-id]");
      if (trackRow) {
        playTrackById(trackRow.getAttribute("data-track-id"));
        switchScreen("player");
        return;
      }

      var radioRow = e.target.closest("[data-radio-id]");
      if (radioRow) {
        tuneStation(radioRow.getAttribute("data-radio-id"));
        switchScreen("atlas");
        return;
      }

      var stBtn = e.target.closest("[data-station]");
      if (stBtn) {
        tuneStation(stBtn.getAttribute("data-station"));
        return;
      }

      var srcPill = e.target.closest("[data-src]");
      if (srcPill) {
        state.searchSource = srcPill.getAttribute("data-src");
        renderSearchView();
        return;
      }

      var libTab = e.target.closest("[data-lib-tab]");
      if (libTab) {
        state.localDeck = false;
        state.libTab = libTab.getAttribute("data-lib-tab");
        renderLibraryView();
        return;
      }

      var setTab = e.target.closest("[data-set-tab]");
      if (setTab) {
        state.settingsTab = setTab.getAttribute("data-set-tab");
        renderSettingsView();
        return;
      }

      var themeCard = e.target.closest("[data-theme-id]");
      if (themeCard) {
        setTerminalTheme(themeCard.getAttribute("data-theme-id"), false);
        return;
      }

      var eqPreset = e.target.closest("[data-eq-preset]");
      if (eqPreset) {
        setEqPreset(eqPreset.getAttribute("data-eq-preset"));
        return;
      }

      var animBtn = e.target.closest("[data-anim-mode]");
      if (animBtn) {
        setAnimMode(animBtn.getAttribute("data-anim-mode"));
        return;
      }

      var aiChip = e.target.closest("[data-ai-prompt]");
      if (aiChip) {
        sendAiPrompt(aiChip.getAttribute("data-ai-prompt"));
        return;
      }

      var keyTrig = e.target.closest("[data-k-trigger]");
      if (keyTrig) {
        triggerShortcutAction(keyTrig.getAttribute("data-k-trigger"));
        return;
      }

      var palItem = e.target.closest("[data-pal-idx]");
      if (palItem) {
        var items = buildPaletteItems(state.paletteQuery);
        var chosen = items[Number(palItem.getAttribute("data-pal-idx"))];
        closeModal();
        if (chosen) chosen.run();
        return;
      }

      var qJump = e.target.closest("[data-q-jump]");
      if (qJump) {
        state.queueIndex = Number(qJump.getAttribute("data-q-jump"));
        state.mode = "track";
        state.elapsed = 0;
        state.playing = true;
        syncAudioEngine();
        closeModal();
        renderAll();
        return;
      }

      var helpAct = e.target.closest("[data-help-act]");
      if (helpAct) {
        closeModal();
        triggerShortcutAction(helpAct.getAttribute("data-help-act"));
        return;
      }

      var ctxAct = e.target.closest("[data-ctx]");
      if (ctxAct && state.ctxTrackId) {
        var cid = state.ctxTrackId;
        var ca = ctxAct.getAttribute("data-ctx");
        closeContextMenu();
        if (ca === "play") { playTrackById(cid); switchScreen("player"); }
        else if (ca === "queue") queueTrackById(cid);
        else if (ca === "like") toggleLike(cid);
        else if (ca === "dl") toggleDownload(cid);
        else if (ca === "pl") {
          if (state.playlists[0].trackIds.indexOf(cid) === -1) state.playlists[0].trackIds.push(cid);
          showToast("Added to " + state.playlists[0].name);
          renderLibraryView();
        }
        return;
      }

      if (!e.target.closest("#term-ctx-menu")) closeContextMenu();
    });

    /* Right-click context menu on track rows */
    $("workbench").addEventListener("contextmenu", function (e) {
      var row = e.target.closest("[data-track-id]");
      if (row) {
        e.preventDefault();
        openContextMenu(row.getAttribute("data-track-id"), e.clientX, e.clientY);
      }
    });

    /* Live Theme preview on hover inside Command Palette */
    $("term-modal-body").addEventListener("mouseover", function (e) {
      if (state.modal !== "palette") return;
      var item = e.target.closest("[data-pal-idx]");
      if (!item) return;
      var idx = Number(item.getAttribute("data-pal-idx"));
      var items = buildPaletteItems(state.paletteQuery);
      if (items[idx] && items[idx].themeId) {
        setTerminalTheme(items[idx].themeId, true);
      }
    });

    /* Palette input typing + arrow navigation */
    $("term-modal-body").addEventListener("input", function (e) {
      if (e.target.id === "palette-input") {
        state.paletteQuery = e.target.value;
        state.paletteIdx = 0;
        renderModal();
      }
    });
    $("term-modal-body").addEventListener("keydown", function (e) {
      if (state.modal !== "palette") return;
      var items = buildPaletteItems(state.paletteQuery);
      if (e.key === "ArrowDown") {
        e.preventDefault();
        state.paletteIdx = (state.paletteIdx + 1) % Math.max(1, items.length);
        if (items[state.paletteIdx] && items[state.paletteIdx].themeId) setTerminalTheme(items[state.paletteIdx].themeId, true);
        renderModal();
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        state.paletteIdx = (state.paletteIdx - 1 + Math.max(1, items.length)) % Math.max(1, items.length);
        if (items[state.paletteIdx] && items[state.paletteIdx].themeId) setTerminalTheme(items[state.paletteIdx].themeId, true);
        renderModal();
      } else if (e.key === "Enter") {
        e.preventDefault();
        var sel = items[state.paletteIdx];
        closeModal();
        if (sel) sel.run();
      }
    });

    /* Modal close */
    $("term-modal-close").addEventListener("click", closeModal);
    $("term-modal-backdrop").addEventListener("click", function (e) {
      if (e.target === $("term-modal-backdrop")) closeModal();
    });

    /* Search inputs */
    $("search-input").addEventListener("input", function (e) {
      state.searchQuery = e.target.value;
      renderSearchView();
    });
    $("search-input").addEventListener("keydown", function (e) {
      if (e.key === "Tab") {
        e.preventDefault();
        cycleSearchSource();
      } else if (e.key === "Enter") {
        var first = $("search-results").querySelector("[data-track-id], [data-radio-id]");
        if (first) first.click();
      }
    });
    $("search-src-btn").addEventListener("click", cycleSearchSource);

    /* Library Local Deck & New Playlist */
    $("btn-local-deck").addEventListener("click", function () {
      state.localDeck = !state.localDeck;
      renderLibraryView();
    });
    $("local-filter-input").addEventListener("input", function (e) {
      state.localFilter = e.target.value;
      renderLibraryView();
    });
    $("btn-new-pl").addEventListener("click", function () {
      var n = state.playlists.length + 1;
      state.playlists.unshift({ id: "pl-u-" + Date.now(), name: "Custom Mix #" + n, trackIds: [currentTrack().id, "t2"] });
      state.localDeck = false;
      state.libTab = "pl";
      showToast("Created playlist: Custom Mix #" + n);
      renderLibraryView();
    });

    /* Atlas Globe Drag & Zoom & Controls */
    var atlasBox = $("atlas-canvas-wrap");
    var dragging = false, lastX = 0, lastY = 0;
    atlasBox.addEventListener("pointerdown", function (e) {
      if (e.target.closest("button")) return;
      dragging = true;
      lastX = e.clientX;
      lastY = e.clientY;
      atlasBox.setPointerCapture(e.pointerId);
    });
    atlasBox.addEventListener("pointermove", function (e) {
      if (!dragging) return;
      var dx = e.clientX - lastX;
      var dy = e.clientY - lastY;
      lastX = e.clientX;
      lastY = e.clientY;
      state.atlasLon = ((state.atlasLon - dx * 0.55 + 540) % 360) - 180;
      state.atlasLat = Math.max(-65, Math.min(65, state.atlasLat + dy * 0.45));
      renderAtlasView();
    });
    atlasBox.addEventListener("pointerup", function () { dragging = false; });
    $("atlas-zoom-in").addEventListener("click", function () { state.atlasZoom = Math.min(1.6, state.atlasZoom + 0.15); renderAtlasView(); });
    $("atlas-zoom-out").addEventListener("click", function () { state.atlasZoom = Math.max(0.75, state.atlasZoom - 0.15); renderAtlasView(); });
    $("atlas-random").addEventListener("click", tuneRandomStation);
    $("atlas-id-btn").addEventListener("click", function () { state.atlasShowId = !state.atlasShowId; renderAtlasView(); });
    $("radio-id-fav").addEventListener("click", function () {
      var st = currentStation();
      pushScrobble("love", "♥ Radio favorite → " + st.nowPlaying);
      showToast("♥ Saved radio track: " + st.nowPlaying);
    });
    $("radio-id-gem").addEventListener("click", function () {
      switchScreen("ai");
      sendAiPrompt("Play more like " + currentStation().nowSub);
    });

    /* DJ Gem chat form */
    $("ai-form").addEventListener("submit", function (e) {
      e.preventDefault();
      var inp = $("ai-input");
      sendAiPrompt(inp.value);
      inp.value = "";
    });
    $("ai-stream-btn").addEventListener("click", cycleStreaming);

    /* Settings EQ sliders & toggles */
    $("eq-bank").addEventListener("input", function (e) {
      var sl = e.target.closest("[data-eq-band]");
      if (sl) setEqBand(Number(sl.getAttribute("data-eq-band")), sl.value);
    });
    $("toggle-retro").addEventListener("click", function () { setRetroMode(!state.retroMode); });
    [["toggle-scrobble", "accScrobble"], ["toggle-loves", "accSyncLoves"], ["toggle-sponsor", "accSponsor"], ["toggle-gapless", "accGapless"]].forEach(function (pair) {
      $(pair[0]).addEventListener("click", function () {
        state[pair[1]] = !state[pair[1]];
        renderSettingsView();
      });
    });

    /* Guided Tour Cards */
    document.querySelectorAll("[data-tour]").forEach(function (card) {
      card.addEventListener("click", function () {
        var which = card.getAttribute("data-tour");
        var wb = $("workbench");
        if (wb) wb.scrollIntoView({ behavior: "smooth", block: "center" });
        if (which === "atlas") {
          switchScreen("atlas");
          tuneStation("rad-tokyo");
        } else if (which === "palette") {
          openModal("palette");
        } else if (which === "eq") {
          state.settingsTab = "eq";
          switchScreen("settings");
          if (!state.soundEnabled) toggleSound(true);
        } else if (which === "fx") {
          setAnimMode("donut");
          switchScreen("player");
          showToast("ASCII Donut FX active — try Aquarium & Plasma in Settings");
        } else if (which === "retro") {
          setRetroMode(true);
          switchScreen("player");
          showToast("Retro CP437 TTY mode enabled");
        } else if (which === "gem") {
          switchScreen("ai");
          openModal("why");
        }
      });
    });

    /* Side-pane Deck Controls */
    $("deck-prev").addEventListener("click", prevTrack);
    $("deck-pp").addEventListener("click", togglePlayPause);
    $("deck-next").addEventListener("click", nextTrack);
    document.querySelectorAll("[data-deck-drawer]").forEach(function (b) {
      b.addEventListener("click", function () {
        state.deckDrawer = b.getAttribute("data-deck-drawer");
        renderDeck();
      });
    });

    /* Remote Shell */
    document.querySelectorAll("[data-shell-cmd]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        runRemoteCommand(btn.getAttribute("data-shell-cmd"));
      });
    });
    $("shell-form").addEventListener("submit", function (e) {
      e.preventDefault();
      var inp = $("shell-input");
      runRemoteCommand(inp.value);
      inp.value = "";
    });

    /* Transfer Simulator */
    $("xfer-start").addEventListener("click", startTransfer);
    $("xfer-pause").addEventListener("click", function () {
      if (state.xferTimer) clearInterval(state.xferTimer);
      state.xferTimer = null;
      state.xferStatus = "paused";
      renderTransfer();
    });
    $("xfer-resume").addEventListener("click", startTransfer);
    $("xfer-reset").addEventListener("click", function () {
      if (state.xferTimer) clearInterval(state.xferTimer);
      state.xferTimer = null;
      state.xferIndex = 0;
      state.xferStatus = "idle";
      renderTransfer();
    });

    /* Scrobble Offline Simulator */
    $("scrob-mode-btn").addEventListener("click", function () {
      state.scrobOffline = !state.scrobOffline;
      if (!state.scrobOffline) flushScrobbleQueue();
      else renderScrobbleLedger();
    });
    $("scrob-sim-btn").addEventListener("click", function () {
      var tr = currentTrack();
      pushScrobble("scrob", "Scrobbled → " + tr.title + " — " + tr.artist);
    });

    /* Install Tabs */
    document.querySelectorAll(".install-tab").forEach(function (tab) {
      tab.addEventListener("click", function () {
        var id = tab.getAttribute("data-inst-tab");
        document.querySelectorAll(".install-tab").forEach(function (x) { x.setAttribute("aria-selected", String(x === tab)); });
        document.querySelectorAll(".install-panel").forEach(function (p) { p.classList.toggle("active", p.getAttribute("data-inst-panel") === id); });
      });
    });

    /* Copy Buttons */
    document.querySelectorAll("[data-copy]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var text = btn.getAttribute("data-copy");
        function flash() {
          btn.textContent = t("copied") + " ✓";
          btn.classList.add("copied");
          setTimeout(function () { btn.textContent = t("copy"); btn.classList.remove("copied"); }, 1500);
        }
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(flash).catch(flash);
        } else {
          flash();
        }
      });
    });

    /* Global Keyboard Handler (including Korean 2-beolsik!) */
    document.addEventListener("keydown", function (e) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        if (state.modal === "palette") closeModal(); else openModal("palette");
        return;
      }
      if (e.key === "Escape") {
        if (state.modal) { closeModal(); return; }
        closeContextMenu();
        return;
      }
      if (e.altKey && e.shiftKey && e.key.toLowerCase() === "r") {
        e.preventDefault();
        switchScreen("atlas");
        tuneStation(state.stationId);
        return;
      }
      if (e.altKey && e.shiftKey && e.key.toLowerCase() === "l") {
        e.preventDefault();
        state.localDeck = true;
        state.libTab = "dl";
        switchScreen("library");
        return;
      }
      if (e.ctrlKey && e.key.toLowerCase() === "r" && !e.metaKey) {
        e.preventDefault();
        cycleStreaming();
        return;
      }

      /* Don't hijack single-letter shortcuts while typing inside an input */
      var tag = (e.target && e.target.tagName || "").toLowerCase();
      if (tag === "input" || tag === "textarea" || state.modal) return;

      var k = DATA.KO_IME_MAP[e.key] || e.key;
      if (k === " ") { e.preventDefault(); togglePlayPause(); }
      else if (k === ".") nextTrack();
      else if (k === ",") prevTrack();
      else if (e.key === "ArrowRight") { e.preventDefault(); seekTo(state.elapsed + 10); }
      else if (e.key === "ArrowLeft") { e.preventDefault(); seekTo(state.elapsed - 10); }
      else if (e.key === "ArrowUp") { e.preventDefault(); setVolume(state.volume + 5); }
      else if (e.key === "ArrowDown") { e.preventDefault(); setVolume(state.volume - 5); }
      else if (k === "s") { switchScreen("search"); setTimeout(function () { $("search-input").focus(); }, 20); }
      else if (k === "l") switchScreen("library");
      else if (k === "L") { state.lyricOpen = !state.lyricOpen; switchScreen("player"); }
      else if (k === "a") switchScreen("atlas");
      else if (k === "g") switchScreen("ai");
      else if (k === "o") switchScreen("settings");
      else if (k === "p") switchScreen("player");
      else if (k === "c") openModal("queue");
      else if (k === "w") openModal("why");
      else if (k === "?") openModal("help");
      else if (k === "f") toggleLike();
      else if (k === "d") toggleDownload();
      else if (k === "b") cycleABLoop();
      else if (k === "x") { state.shuffle = !state.shuffle; renderPlayerDynamic(); }
      else if (k === "r") {
        if (state.screen === "atlas") tuneRandomStation();
        else {
          var ro = ["off", "all", "one"];
          state.repeat = ro[(ro.indexOf(state.repeat) + 1) % ro.length];
          renderPlayerDynamic();
        }
      }
      else if (k === "i" && state.screen === "atlas") { state.atlasShowId = !state.atlasShowId; renderAtlasView(); }
      else if (k === "z") { state.lyricOffset -= 0.1; renderLyrics(); }
      else if (k === "Z") { state.lyricOffset += 0.1; renderLyrics(); }
    });
  }

  function cycleSearchSource() {
    var ids = DATA.SOURCES.map(function (s) { return s.id; });
    state.searchSource = ids[(ids.indexOf(state.searchSource) + 1) % ids.length];
    renderSearchView();
  }

  function triggerShortcutAction(act) {
    if (act === "pp") togglePlayPause();
    else if (act === "next") nextTrack();
    else if (act === "seek") seekTo(state.elapsed + 15);
    else if (act === "vol") setVolume(state.volume >= 95 ? 70 : state.volume + 5);
    else if (act === "palette") openModal("palette");
    else if (act === "search") { switchScreen("search"); setTimeout(function () { $("search-input").focus(); }, 20); }
    else if (act === "library") switchScreen("library");
    else if (act === "localdeck") { state.localDeck = true; switchScreen("library"); }
    else if (act === "atlas") switchScreen("atlas");
    else if (act === "ai") switchScreen("ai");
    else if (act === "stream") cycleStreaming();
    else if (act === "why") openModal("why");
    else if (act === "queue") openModal("queue");
    else if (act === "help") openModal("help");
    else if (act === "like") toggleLike();
    else if (act === "ab") cycleABLoop();
    else if (act === "settings") switchScreen("settings");
  }

  /* ---- Bootstrap ---- */
  function init() {
    syncShellThemeIcons();

    /* Seed initial realistic scrobble log */
    state.scrobLog = [
      { time: "21:07", kind: "scrob", detail: "Scrobbled at half-track → Midnight Boulevard", queued: false },
      { time: "21:05", kind: "love",  detail: "♥ Loved on Last.fm → Midnight Boulevard", queued: false },
      { time: "21:04", kind: "np",    detail: "Now playing → Midnight Boulevard — Natsumi & The Bays", queued: false }
    ];

    /* Seed initial remote shell line */
    appendShell("ytt -r status", "[playing] Midnight Boulevard — Natsumi & The Bays • vol 78% • 1/5 • streaming balanced");

    applyTerminalTheme(state.termThemeId);
    renderI18n();
    renderAll();
    renderTransfer();
    renderScrobbleLedger();
    bindEvents();
    requestAnimationFrame(frameLoop);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})(window);
