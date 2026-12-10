/* YuTuTui! Interactive Experience — Optional Procedural Web Audio Synth + Real 10-Band Biquad EQ */
(function (global) {
  "use strict";

  var EQ_FREQS = global.YTT_DATA.EQ_FREQS;

  function SynthEngine() {
    this.ctx = null;
    this.masterGain = null;
    this.filters = [];
    this.analyser = null;
    this.freqData = null;
    this.enabled = false;
    this.playing = false;
    this.volume = 0.78;
    this.gains = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    this.pattern = null;
    this.step = 0;
    this.timer = null;
  }

  SynthEngine.prototype.ensureContext = function () {
    if (this.ctx) {
      if (this.ctx.state === "suspended") this.ctx.resume().catch(function () {});
      return true;
    }
    var AudioCtx = global.AudioContext || global.webkitAudioContext;
    if (!AudioCtx) return false;
    try {
      this.ctx = new AudioCtx();
      this.masterGain = this.ctx.createGain();
      this.masterGain.gain.value = this.volume * 0.24;

      this.analyser = this.ctx.createAnalyser();
      this.analyser.fftSize = 64;
      this.analyser.smoothingTimeConstant = 0.76;
      this.freqData = new Uint8Array(this.analyser.frequencyBinCount);

      var prev = null;
      this.filters = [];
      for (var i = 0; i < EQ_FREQS.length; i++) {
        var f = this.ctx.createBiquadFilter();
        f.type = i === 0 ? "lowshelf" : (i === EQ_FREQS.length - 1 ? "highshelf" : "peaking");
        f.frequency.value = EQ_FREQS[i];
        f.Q.value = 1.4;
        f.gain.value = this.gains[i] || 0;
        if (prev) prev.connect(f);
        prev = f;
        this.filters.push(f);
      }
      prev.connect(this.masterGain);
      this.masterGain.connect(this.analyser);
      this.analyser.connect(this.ctx.destination);
      return true;
    } catch (e) {
      return false;
    }
  };

  SynthEngine.prototype.inputNode = function () {
    return this.filters[0] || this.masterGain;
  };

  SynthEngine.prototype.setEnabled = function (on) {
    this.enabled = !!on;
    if (this.enabled) {
      this.ensureContext();
      if (this.playing) this.startLoop();
    } else {
      this.stopLoop();
    }
  };

  SynthEngine.prototype.setVolume = function (pct) {
    this.volume = Math.max(0, Math.min(1, pct / 100));
    if (this.masterGain && this.ctx) {
      this.masterGain.gain.setTargetAtTime(this.volume * 0.24, this.ctx.currentTime, 0.03);
    }
  };

  SynthEngine.prototype.setEqBands = function (gains) {
    this.gains = gains.slice(0, EQ_FREQS.length);
    if (!this.ctx) return;
    var now = this.ctx.currentTime;
    for (var i = 0; i < this.filters.length; i++) {
      this.filters[i].gain.setTargetAtTime(this.gains[i] || 0, now, 0.04);
    }
  };

  SynthEngine.prototype.setPattern = function (pattern) {
    this.pattern = pattern;
    this.step = 0;
    if (this.enabled && this.playing) {
      this.stopLoop();
      this.startLoop();
    }
  };

  SynthEngine.prototype.setPlaying = function (playing) {
    this.playing = !!playing;
    if (this.enabled && this.playing) {
      this.ensureContext();
      this.startLoop();
    } else {
      this.stopLoop();
    }
  };

  SynthEngine.prototype.startLoop = function () {
    this.stopLoop();
    if (!this.enabled || !this.playing || !this.pattern || !this.ensureContext()) return;
    var self = this;
    var bpm = this.pattern.bpm || 96;
    var stepMs = Math.round((60000 / bpm) / 2); // eighth-note grid
    this.triggerStep();
    this.timer = setInterval(function () {
      self.triggerStep();
    }, stepMs);
  };

  SynthEngine.prototype.stopLoop = function () {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
  };

  SynthEngine.prototype.playTone = function (freq, dur, type, amp, detune, delay) {
    if (!this.ctx || !this.enabled) return;
    var now = this.ctx.currentTime + (delay || 0);
    var osc = this.ctx.createOscillator();
    var gain = this.ctx.createGain();
    osc.type = type || "triangle";
    osc.frequency.setValueAtTime(freq, now);
    if (detune) osc.detune.setValueAtTime(detune, now);
    gain.gain.setValueAtTime(0.0001, now);
    gain.gain.exponentialRampToValueAtTime(amp, now + 0.018);
    gain.gain.exponentialRampToValueAtTime(0.0001, now + dur);
    osc.connect(gain);
    gain.connect(this.inputNode());
    osc.start(now);
    osc.stop(now + dur + 0.03);
  };

  SynthEngine.prototype.playKick = function () {
    if (!this.ctx || !this.enabled) return;
    var now = this.ctx.currentTime;
    var osc = this.ctx.createOscillator();
    var gain = this.ctx.createGain();
    osc.type = "sine";
    osc.frequency.setValueAtTime(125, now);
    osc.frequency.exponentialRampToValueAtTime(42, now + 0.14);
    gain.gain.setValueAtTime(0.45, now);
    gain.gain.exponentialRampToValueAtTime(0.001, now + 0.18);
    osc.connect(gain);
    gain.connect(this.inputNode());
    osc.start(now);
    osc.stop(now + 0.2);
  };

  SynthEngine.prototype.playHat = function (amp) {
    if (!this.ctx || !this.enabled) return;
    var now = this.ctx.currentTime;
    var len = Math.floor(this.ctx.sampleRate * 0.045);
    var buf = this.ctx.createBuffer(1, len, this.ctx.sampleRate);
    var data = buf.getChannelData(0);
    for (var i = 0; i < len; i++) data[i] = (Math.random() * 2 - 1) * (1 - i / len);
    var src = this.ctx.createBufferSource();
    src.buffer = buf;
    var hp = this.ctx.createBiquadFilter();
    hp.type = "highpass";
    hp.frequency.value = 6500;
    var gain = this.ctx.createGain();
    gain.gain.setValueAtTime(amp || 0.07, now);
    gain.gain.exponentialRampToValueAtTime(0.0001, now + 0.042);
    src.connect(hp);
    hp.connect(gain);
    gain.connect(this.inputNode());
    src.start(now);
  };

  SynthEngine.prototype.triggerStep = function () {
    if (!this.pattern || !this.ctx || this.ctx.state !== "running") return;
    var p = this.pattern;
    var s = this.step % 32;
    var bar = Math.floor(s / 8);
    var beat = s % 8;
    var chord = p.chords[bar % p.chords.length];
    var mode = p.mode || "lofi";

    /* Warm electric piano / pad chord on downbeat */
    if (beat === 0 || (mode === "citypop" && beat === 5)) {
      var dur = beat === 0 ? 1.55 : 0.65;
      for (var i = 0; i < chord.length; i++) {
        this.playTone(chord[i], dur, mode === "synth" ? "sawtooth" : "triangle", mode === "synth" ? 0.055 : 0.095, (i % 2 ? 4 : -4), i * 0.012);
      }
    }

    /* Bass groove */
    if (beat === 0 || beat === 3 || (mode !== "piano" && beat === 6)) {
      this.playTone(chord[0] * 0.5, 0.38, "sine", 0.24, 0, 0);
    }

    /* Melodic sparkle arpeggio */
    if ((mode === "citypop" || mode === "synth") && (beat === 2 || beat === 4 || beat === 7)) {
      var note = chord[(beat + bar) % chord.length] * 2;
      this.playTone(note, 0.24, mode === "synth" ? "square" : "sine", 0.055, 0, 0);
    } else if ((mode === "piano" || mode === "jazz" || mode === "lofi") && (beat === 3 || beat === 6)) {
      var mnote = chord[(beat + bar) % chord.length] * (beat === 6 ? 2 : 1);
      this.playTone(mnote, 0.45, "sine", 0.06, 0, 0);
    }

    /* Subtle drums (none for quiet piano) */
    if (mode !== "piano") {
      if (beat === 0 || (mode === "citypop" && beat === 4) || (mode === "synth" && (beat === 2 || beat === 4 || beat === 6))) {
        this.playKick();
      }
      if (beat % 2 === 1) {
        this.playHat(mode === "jazz" ? 0.045 : 0.06);
      }
    }

    this.step++;
  };

  /* Returns 16 normalized spectrum bars (0..1) — real FFT when audio is live, smooth musical fallback when muted */
  SynthEngine.prototype.getBars = function (count, playing, nowSec) {
    var out = [];
    if (this.enabled && this.playing && this.analyser && this.freqData && this.ctx && this.ctx.state === "running") {
      this.analyser.getByteFrequencyData(this.freqData);
      for (var i = 0; i < count; i++) {
        var idx = Math.min(this.freqData.length - 1, Math.floor((i * this.freqData.length) / count));
        out.push(this.freqData[idx] / 255);
      }
      return out;
    }
    for (var j = 0; j < count; j++) {
      if (!playing) {
        out.push(0.08);
      } else {
        var eqBoost = ((this.gains[Math.min(9, Math.floor((j / count) * 10))] || 0) + 12) / 24;
        var v = 0.24 + 0.52 * Math.abs(Math.sin(nowSec * (2.6 + j * 0.31) + j * 0.85)) * (0.65 + eqBoost * 0.55);
        out.push(Math.max(0.08, Math.min(0.98, v)));
      }
    }
    return out;
  };

  global.YTT_AUDIO = new SynthEngine();
})(window);
