/* YuTuTui! Interactive Experience — Album Art Protocols, Atlas 3D Braille Globe & Terminal Canvas FX */
(function (global) {
  "use strict";

  var DATA = global.YTT_DATA;

  /* ============================================================
     1. Album Art Renderer (Kitty / Halfblock / CP437 ASCII)
     ============================================================ */
  function drawArtBase(ctx, w, h, art, isRadio, tSec) {
    var g = ctx.createLinearGradient(0, 0, w, h);
    g.addColorStop(0, art.c1);
    g.addColorStop(1, art.c2);
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, w, h);

    if (isRadio) {
      /* Broadcast tower waves */
      ctx.strokeStyle = art.c3;
      ctx.lineWidth = w * 0.028;
      for (var r = 1; r <= 4; r++) {
        ctx.globalAlpha = 0.85 - r * 0.16;
        ctx.beginPath();
        ctx.arc(w * 0.5, h * 0.52, w * (0.1 + r * 0.1 + ((tSec * 0.12) % 0.08)), 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.globalAlpha = 1;
      ctx.fillStyle = art.c4;
      ctx.beginPath();
      ctx.arc(w * 0.5, h * 0.52, w * 0.08, 0, Math.PI * 2);
      ctx.fill();
      return;
    }

    if (art.kind === "sunset") {
      /* City Pop sunset disk + horizon reflections */
      var sun = ctx.createLinearGradient(0, h * 0.18, 0, h * 0.68);
      sun.addColorStop(0, art.c3);
      sun.addColorStop(1, art.c2);
      ctx.fillStyle = sun;
      ctx.beginPath();
      ctx.arc(w * 0.5, h * 0.44, w * 0.28, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = art.c1;
      for (var s = 0; s < 5; s++) {
        ctx.fillRect(w * 0.18, h * (0.48 + s * 0.055), w * 0.64, h * (0.014 + s * 0.004));
      }
      ctx.fillStyle = art.c4;
      ctx.globalAlpha = 0.32;
      ctx.fillRect(0, h * 0.72, w, h * 0.28);
      ctx.globalAlpha = 1;
    } else if (art.kind === "rings") {
      ctx.strokeStyle = art.c3;
      for (var i = 0; i < 6; i++) {
        ctx.globalAlpha = 0.18 + i * 0.12;
        ctx.lineWidth = w * 0.025;
        ctx.beginPath();
        ctx.arc(w * 0.5, h * 0.5, w * (0.1 + i * 0.068), 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.globalAlpha = 1;
      ctx.fillStyle = art.c4;
      ctx.beginPath();
      ctx.arc(w * 0.5, h * 0.5, w * 0.075, 0, Math.PI * 2);
      ctx.fill();
    } else if (art.kind === "rain") {
      ctx.strokeStyle = art.c4;
      ctx.lineWidth = w * 0.016;
      for (var k = 0; k < 22; k++) {
        var rx = ((k * 37) % 100) / 100 * w;
        var ry = ((k * 53) % 100) / 100 * h;
        ctx.globalAlpha = 0.28 + (k % 4) * 0.16;
        ctx.beginPath();
        ctx.moveTo(rx, ry);
        ctx.lineTo(rx - w * 0.04, ry + h * 0.14);
        ctx.stroke();
      }
      ctx.globalAlpha = 0.9;
      ctx.fillStyle = art.c3;
      ctx.beginPath();
      ctx.arc(w * 0.7, h * 0.28, w * 0.14, 0, Math.PI * 2);
      ctx.fill();
      ctx.globalAlpha = 1;
    } else if (art.kind === "grid") {
      ctx.strokeStyle = art.c3;
      ctx.lineWidth = 1.5;
      ctx.globalAlpha = 0.35;
      for (var gx = 1; gx < 8; gx++) {
        ctx.beginPath(); ctx.moveTo((w / 8) * gx, 0); ctx.lineTo((w / 8) * gx, h); ctx.stroke();
        ctx.beginPath(); ctx.moveTo(0, (h / 8) * gx); ctx.lineTo(w, (h / 8) * gx); ctx.stroke();
      }
      ctx.globalAlpha = 1;
      ctx.fillStyle = art.c4;
      ctx.fillRect(w * 0.24, h * 0.28, w * 0.52, h * 0.16);
      ctx.fillStyle = art.c2;
      ctx.fillRect(w * 0.24, h * 0.52, w * 0.34, h * 0.16);
    } else if (art.kind === "orb") {
      var rg = ctx.createRadialGradient(w * 0.42, h * 0.38, w * 0.04, w * 0.5, h * 0.5, w * 0.44);
      rg.addColorStop(0, art.c4);
      rg.addColorStop(0.45, art.c2);
      rg.addColorStop(1, art.c1);
      ctx.fillStyle = rg;
      ctx.beginPath();
      ctx.arc(w * 0.5, h * 0.5, w * 0.36, 0, Math.PI * 2);
      ctx.fill();
    } else if (art.kind === "stars") {
      ctx.fillStyle = art.c4;
      for (var st = 0; st < 28; st++) {
        var sx = ((st * 41 + 13) % 94 + 3) / 100 * w;
        var sy = ((st * 67 + 7) % 92 + 4) / 100 * h;
        ctx.globalAlpha = 0.35 + (st % 5) * 0.14;
        ctx.fillRect(sx, sy, st % 3 === 0 ? 3 : 2, st % 3 === 0 ? 3 : 2);
      }
      ctx.globalAlpha = 1;
      ctx.strokeStyle = art.c3;
      ctx.lineWidth = w * 0.032;
      ctx.beginPath();
      ctx.moveTo(w * 0.18, h * 0.72);
      ctx.quadraticCurveTo(w * 0.5, h * 0.2, w * 0.84, h * 0.44);
      ctx.stroke();
    } else if (art.kind === "vinyl") {
      ctx.fillStyle = "#0e1116";
      ctx.beginPath();
      ctx.arc(w * 0.5, h * 0.5, w * 0.4, 0, Math.PI * 2);
      ctx.fill();
      ctx.strokeStyle = "rgba(255,255,255,0.12)";
      ctx.lineWidth = 1.2;
      for (var vr = 0.22; vr <= 0.37; vr += 0.04) {
        ctx.beginPath(); ctx.arc(w * 0.5, h * 0.5, w * vr, 0, Math.PI * 2); ctx.stroke();
      }
      ctx.fillStyle = art.c3;
      ctx.beginPath();
      ctx.arc(w * 0.5, h * 0.5, w * 0.15, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = art.c1;
      ctx.beginPath();
      ctx.arc(w * 0.5, h * 0.5, w * 0.035, 0, Math.PI * 2);
      ctx.fill();
    } else {
      /* Waveforms */
      ctx.strokeStyle = art.c3;
      ctx.lineWidth = w * 0.03;
      for (var wl = 0; wl < 4; wl++) {
        ctx.globalAlpha = 0.35 + wl * 0.18;
        ctx.beginPath();
        for (var wx = 0; wx <= w; wx += 4) {
          var wy = h * (0.28 + wl * 0.15) + Math.sin(wx * 0.045 + wl * 1.4) * h * 0.08;
          if (wx === 0) ctx.moveTo(wx, wy); else ctx.lineTo(wx, wy);
        }
        ctx.stroke();
      }
      ctx.globalAlpha = 1;
    }
  }

  function renderAlbumArt(canvas, art, mode, isRadio, tSec) {
    if (!canvas) return;
    var ctx = canvas.getContext("2d");
    var w = canvas.width;
    var h = canvas.height;
    ctx.clearRect(0, 0, w, h);

    if (mode === "kitty") {
      drawArtBase(ctx, w, h, art, isRadio, tSec || 0);
      return;
    }

    /* Render onto an offscreen mini buffer for Halfblock or CP437 quantization */
    var cols = mode === "half" ? 20 : 18;
    var rows = mode === "half" ? 20 : 12;
    var off = document.createElement("canvas");
    off.width = cols;
    off.height = rows;
    var octx = off.getContext("2d");
    drawArtBase(octx, cols, rows, art, isRadio, tSec || 0);
    var img = octx.getImageData(0, 0, cols, rows).data;

    if (mode === "half") {
      var cw = w / cols;
      var ch = h / rows;
      for (var y = 0; y < rows; y++) {
        for (var x = 0; x < cols; x++) {
          var idx = (y * cols + x) * 4;
          ctx.fillStyle = "rgb(" + img[idx] + "," + img[idx + 1] + "," + img[idx + 2] + ")";
          ctx.fillRect(Math.floor(x * cw), Math.floor(y * ch), Math.ceil(cw) - 0.5, Math.ceil(ch) - 0.5);
        }
      }
      /* Subtle terminal cell scanline */
      ctx.fillStyle = "rgba(0,0,0,0.16)";
      for (var sy = 0; sy < rows; sy += 2) {
        ctx.fillRect(0, Math.floor(sy * ch), w, 1);
      }
      return;
    }

    /* CP437 VGA ASCII shade artwork */
    var shades = [" ", "░", "▒", "▓", "█"];
    ctx.fillStyle = "#060b07";
    ctx.fillRect(0, 0, w, h);
    ctx.font = "bold " + Math.floor(h / rows) + "px 'JetBrains Mono', monospace";
    ctx.textBaseline = "top";
    var cellW = w / cols;
    var cellH = h / rows;
    for (var ay = 0; ay < rows; ay++) {
      for (var ax = 0; ax < cols; ax++) {
        var aidx = (ay * cols + ax) * 4;
        var lum = (0.299 * img[aidx] + 0.587 * img[aidx + 1] + 0.114 * img[aidx + 2]) / 255;
        var chGlyph = shades[Math.min(shades.length - 1, Math.floor(lum * shades.length))];
        ctx.fillStyle = lum > 0.65 ? "#b8f0c0" : (lum > 0.35 ? "#00c853" : "#2e6b3f");
        ctx.fillText(chGlyph, ax * cellW + 1, ay * cellH + 1);
      }
    }
  }

  /* ============================================================
     2. Atlas 3D Braille Globe Engine
     ============================================================ */
  /* Braille dot bit mapping for (dx in 0..1, dy in 0..3) */
  var BRAILLE_BITS = [
    [0x01, 0x08],
    [0x02, 0x10],
    [0x04, 0x20],
    [0x40, 0x80]
  ];

  function projectPoint(lonDeg, latDeg, rotLonDeg, rotLatDeg) {
    var d2r = Math.PI / 180;
    var lam = (lonDeg - rotLonDeg) * d2r;
    var phi = latDeg * d2r;
    var phi0 = rotLatDeg * d2r;

    var cosPhi = Math.cos(phi);
    var sinPhi = Math.sin(phi);
    var cosPhi0 = Math.cos(phi0);
    var sinPhi0 = Math.sin(phi0);
    var cosLam = Math.cos(lam);
    var sinLam = Math.sin(lam);

    var x = cosPhi * sinLam;
    var y = cosPhi0 * sinPhi - sinPhi0 * cosPhi * cosLam;
    var z = sinPhi0 * sinPhi + cosPhi0 * cosPhi * cosLam;
    return { x: x, y: y, z: z };
  }

  function renderAtlasGlobe(cols, rows, rotLon, rotLat, zoom, stations, activeStationId) {
    var subW = cols * 2;
    var subH = rows * 4;
    var grid = new Uint8Array(cols * rows);
    var cx = subW / 2;
    var cy = subH / 2;
    var radius = Math.min(subW * 0.44, subH * 0.45) * (zoom || 1);

    function setDot(px, py) {
      var ix = Math.round(px);
      var iy = Math.round(py);
      if (ix < 0 || ix >= subW || iy < 0 || iy >= subH) return;
      var c = ix >> 1;
      var r = iy >> 2;
      grid[r * cols + c] |= BRAILLE_BITS[iy & 3][ix & 1];
    }

    /* Draw subtle globe rim circle */
    var rimSteps = 120;
    for (var s = 0; s < rimSteps; s++) {
      var ang = (s / rimSteps) * Math.PI * 2;
      setDot(cx + Math.cos(ang) * radius, cy + Math.sin(ang) * radius);
    }

    /* Draw subtle equator + prime meridian graticule */
    for (var lon = -180; lon < 180; lon += 6) {
      var eq = projectPoint(lon, 0, rotLon, rotLat);
      if (eq.z > 0.05) setDot(cx + eq.x * radius, cy - eq.y * radius);
    }
    for (var lat = -84; lat <= 84; lat += 6) {
      var pm = projectPoint(0, lat, rotLon, rotLat);
      if (pm.z > 0.05) setDot(cx + pm.x * radius, cy - pm.y * radius);
    }

    /* Draw interpolated continental outlines + subtle interior stipple */
    for (var p = 0; p < DATA.WORLD_POLYS.length; p++) {
      var poly = DATA.WORLD_POLYS[p];
      for (var i = 0; i < poly.length - 1; i++) {
        var a = poly[i];
        var b = poly[i + 1];
        var dist = Math.hypot(b[0] - a[0], b[1] - a[1]);
        var steps = Math.max(2, Math.ceil(dist / 2.2));
        for (var k = 0; k <= steps; k++) {
          var t = k / steps;
          var plon = a[0] + (b[0] - a[0]) * t;
          var plat = a[1] + (b[1] - a[1]) * t;
          var pr = projectPoint(plon, plat, rotLon, rotLat);
          if (pr.z > -0.02) {
            setDot(cx + pr.x * radius, cy - pr.y * radius);
          }
        }
      }
    }

    /* Convert Braille buffer to lines */
    var lines = [];
    for (var r = 0; r < rows; r++) {
      var rowChars = "";
      for (var c = 0; c < cols; c++) {
        var bits = grid[r * cols + c];
        rowChars += bits ? String.fromCharCode(0x2800 + bits) : " ";
      }
      lines.push(rowChars);
    }

    /* Compute projected screen positions (in % of container) for visible radio stations */
    var pins = [];
    for (var si = 0; si < stations.length; si++) {
      var st = stations[si];
      var sp = projectPoint(st.lon, st.lat, rotLon, rotLat);
      if (sp.z > 0.06) {
        var sx = ((cx + sp.x * radius) / subW) * 100;
        var sy = ((cy - sp.y * radius) / subH) * 100;
        if (sx >= 2 && sx <= 98 && sy >= 3 && sy <= 97) {
          pins.push({
            station: st,
            xPct: sx,
            yPct: sy,
            depth: sp.z,
            active: st.id === activeStationId
          });
        }
      }
    }

    return { text: lines.join("\n"), pins: pins };
  }

  /* ============================================================
     3. Player Terminal Canvas Animations (ASCII Donut, Aquarium, etc.)
     ============================================================ */
  function TerminalFxEngine() {
    this.mode = "off";
    this.tick = 0;
    this.lifeGrid = null;
    this.lifeCols = 0;
    this.lifeRows = 0;
    this.pipes = [];
    this.pipeGrid = null;
    this.sparks = [];
  }

  TerminalFxEngine.prototype.setMode = function (mode) {
    this.mode = mode || "off";
    this.tick = 0;
    this.lifeGrid = null;
    this.pipeGrid = null;
    this.sparks = [];
  };

  TerminalFxEngine.prototype.renderFrame = function (cols, rows) {
    if (this.mode === "off" || cols < 10 || rows < 6) return "";
    this.tick++;
    switch (this.mode) {
      case "donut":     return this.renderDonut(cols, rows);
      case "aquarium":  return this.renderAquarium(cols, rows);
      case "plasma":    return this.renderPlasma(cols, rows);
      case "fireworks": return this.renderFireworks(cols, rows);
      case "life":      return this.renderLife(cols, rows);
      case "pipes":     return this.renderPipes(cols, rows);
      default:          return "";
    }
  };

  TerminalFxEngine.prototype.renderDonut = function (cols, rows) {
    var A = this.tick * 0.07;
    var B = this.tick * 0.04;
    var out = new Array(cols * rows);
    var zbuf = new Float32Array(cols * rows);
    for (var i = 0; i < out.length; i++) out[i] = " ";
    var chars = ".,-~:;=!*#$@";
    var cosA = Math.cos(A), sinA = Math.sin(A);
    var cosB = Math.cos(B), sinB = Math.sin(B);
    var scaleX = Math.min(cols * 0.38, rows * 0.92);
    var scaleY = scaleX * 0.52;

    for (var theta = 0; theta < 6.28; theta += 0.09) {
      var ct = Math.cos(theta), st = Math.sin(theta);
      for (var phi = 0; phi < 6.28; phi += 0.04) {
        var cp = Math.cos(phi), sp = Math.sin(phi);
        var h = ct + 2;
        var D = 1 / (sp * h * sinA + st * cosA + 5);
        var t = sp * h * cosA - st * sinA;
        var x = Math.floor(cols / 2 + scaleX * D * (cp * h * cosB - t * sinB));
        var y = Math.floor(rows / 2 + scaleY * D * (cp * h * sinB + t * cosB));
        var o = x + cols * y;
        var N = Math.floor(8 * ((st * sinA - sp * ct * cosA) * cosB - sp * ct * sinA - st * cosA - cp * ct * sinB));
        if (y >= 0 && y < rows && x >= 0 && x < cols && D > zbuf[o]) {
          zbuf[o] = D;
          out[o] = chars[N > 0 ? Math.min(chars.length - 1, N) : 0];
        }
      }
    }
    var lines = [];
    for (var r = 0; r < rows; r++) lines.push(out.slice(r * cols, (r + 1) * cols).join(""));
    return lines.join("\n");
  };

  TerminalFxEngine.prototype.renderAquarium = function (cols, rows) {
    var grid = [];
    for (var r = 0; r < rows; r++) {
      var arr = [];
      for (var c = 0; c < cols; c++) arr.push(" ");
      grid.push(arr);
    }
    function stamp(x, y, str) {
      if (y < 0 || y >= rows) return;
      for (var i = 0; i < str.length; i++) {
        var cx = Math.floor(x) + i;
        if (cx >= 0 && cx < cols) grid[y][cx] = str[i];
      }
    }
    /* Water surface ripples */
    var wave = "";
    for (var w = 0; w < cols; w++) wave += ((w + Math.floor(this.tick / 3)) % 4 < 2) ? "~" : "≈";
    stamp(0, 0, wave);

    /* Seaweed swaying along bottom */
    for (var sw = 4; sw < cols - 4; sw += 11) {
      var h = 2 + (sw % 3);
      for (var sh = 0; sh < h; sh++) {
        var sway = ((this.tick >> 3) + sh + sw) % 2 === 0 ? "(" : ")";
        stamp(sw, rows - 1 - sh, sway);
      }
    }
    /* Rising bubbles */
    for (var b = 0; b < 7; b++) {
      var bx = (b * 13 + 7) % (cols - 4) + 2;
      var by = rows - 2 - ((this.tick + b * 5) % Math.max(3, rows - 2));
      stamp(bx, by, b % 2 ? "°" : "o");
    }
    /* Swimming ASCII fish */
    var fishList = [
      { dir: 1,  y: Math.max(2, Math.floor(rows * 0.25)), speed: 0.45, sp: "><((('>" },
      { dir: -1, y: Math.max(3, Math.floor(rows * 0.55)), speed: 0.35, sp: "<')))><" },
      { dir: 1,  y: Math.max(4, Math.floor(rows * 0.78)), speed: 0.55, sp: "><>" },
      { dir: -1, y: Math.max(2, Math.floor(rows * 0.38)), speed: 0.28, sp: "<*)))><" }
    ];
    for (var fi = 0; fi < fishList.length; fi++) {
      var f = fishList[fi];
      var span = cols + 14;
      var raw = (this.tick * f.speed + fi * 19) % span;
      var fx = f.dir > 0 ? raw - 7 : cols + 7 - raw;
      stamp(fx, f.y, f.sp);
    }
    return grid.map(function (row) { return row.join(""); }).join("\n");
  };

  TerminalFxEngine.prototype.renderPlasma = function (cols, rows) {
    var t = this.tick * 0.1;
    var chars = "  .:-=+*#%@";
    var lines = [];
    for (var y = 0; y < rows; y++) {
      var row = "";
      for (var x = 0; x < cols; x++) {
        var v = Math.sin(x * 0.14 + t)
          + Math.sin(y * 0.24 - t * 0.8)
          + Math.sin((x * 0.11 + y * 0.16) + t * 0.6)
          + Math.sin(Math.hypot(x - cols / 2, (y - rows / 2) * 2) * 0.18 - t);
        var idx = Math.floor(((v + 4) / 8) * chars.length);
        row += chars[Math.max(0, Math.min(chars.length - 1, idx))];
      }
      lines.push(row);
    }
    return lines.join("\n");
  };

  TerminalFxEngine.prototype.renderFireworks = function (cols, rows) {
    if (this.tick % 18 === 1 || this.sparks.length === 0) {
      var bx = Math.floor(cols * (0.18 + Math.random() * 0.64));
      var by = Math.floor(rows * (0.2 + Math.random() * 0.45));
      for (var i = 0; i < 16; i++) {
        var a = (i / 16) * Math.PI * 2;
        var sp = 0.35 + Math.random() * 0.45;
        this.sparks.push({ x: bx, y: by, vx: Math.cos(a) * sp * 1.8, vy: Math.sin(a) * sp, life: 16 });
      }
    }
    var grid = [];
    for (var r = 0; r < rows; r++) {
      var arr = [];
      for (var c = 0; c < cols; c++) arr.push(" ");
      grid.push(arr);
    }
    var next = [];
    for (var s = 0; s < this.sparks.length; s++) {
      var p = this.sparks[s];
      p.x += p.vx;
      p.y += p.vy;
      p.vy += 0.04;
      p.life--;
      if (p.life > 0) {
        var ix = Math.round(p.x), iy = Math.round(p.y);
        if (iy >= 0 && iy < rows && ix >= 0 && ix < cols) {
          grid[iy][ix] = p.life > 11 ? "✦" : (p.life > 6 ? "*" : "·");
        }
        next.push(p);
      }
    }
    this.sparks = next;
    return grid.map(function (row) { return row.join(""); }).join("\n");
  };

  TerminalFxEngine.prototype.renderLife = function (cols, rows) {
    if (!this.lifeGrid || this.lifeCols !== cols || this.lifeRows !== rows) {
      this.lifeCols = cols;
      this.lifeRows = rows;
      this.lifeGrid = new Uint8Array(cols * rows);
      for (var i = 0; i < this.lifeGrid.length; i++) {
        this.lifeGrid[i] = Math.random() < 0.22 ? 1 : 0;
      }
    }
    if (this.tick % 2 === 0) {
      var next = new Uint8Array(cols * rows);
      var alive = 0;
      for (var y = 0; y < rows; y++) {
        for (var x = 0; x < cols; x++) {
          var n = 0;
          for (var dy = -1; dy <= 1; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
              if (!dx && !dy) continue;
              var nx = (x + dx + cols) % cols;
              var ny = (y + dy + rows) % rows;
              n += this.lifeGrid[ny * cols + nx];
            }
          }
          var cur = this.lifeGrid[y * cols + x];
          var val = (cur && (n === 2 || n === 3)) || (!cur && n === 3) ? 1 : 0;
          next[y * cols + x] = val;
          alive += val;
        }
      }
      if (alive < 12) {
        for (var j = 0; j < next.length; j++) next[j] = Math.random() < 0.22 ? 1 : 0;
      }
      this.lifeGrid = next;
    }
    var lines = [];
    for (var r = 0; r < rows; r++) {
      var s = "";
      for (var c = 0; c < cols; c++) s += this.lifeGrid[r * cols + c] ? "▪" : " ";
      lines.push(s);
    }
    return lines.join("\n");
  };

  TerminalFxEngine.prototype.renderPipes = function (cols, rows) {
    if (!this.pipeGrid || this.pipeGrid.length !== cols * rows || this.tick % 90 === 1) {
      this.pipeGrid = new Array(cols * rows);
      for (var i = 0; i < this.pipeGrid.length; i++) this.pipeGrid[i] = " ";
      this.pipes = [
        { x: Math.floor(cols * 0.2), y: Math.floor(rows * 0.3), d: 0 },
        { x: Math.floor(cols * 0.8), y: Math.floor(rows * 0.7), d: 2 }
      ];
    }
    var DIRS = [[1, 0], [0, 1], [-1, 0], [0, -1]];
    var CORNERS = {
      "0_1": "╗", "1_2": "╝", "2_3": "╚", "3_0": "╔",
      "1_0": "╚", "2_1": "╔", "3_2": "╗", "0_3": "╝"
    };
    for (var pi = 0; pi < this.pipes.length; pi++) {
      var p = this.pipes[pi];
      var nd = p.d;
      if (Math.random() < 0.24) {
        nd = (p.d + (Math.random() < 0.5 ? 1 : 3)) % 4;
      }
      var glyph = nd === p.d ? (nd % 2 === 0 ? "═" : "║") : (CORNERS[p.d + "_" + nd] || "╬");
      this.pipeGrid[p.y * cols + p.x] = glyph;
      p.d = nd;
      p.x = (p.x + DIRS[nd][0] + cols) % cols;
      p.y = (p.y + DIRS[nd][1] + rows) % rows;
    }
    var lines = [];
    for (var r = 0; r < rows; r++) lines.push(this.pipeGrid.slice(r * cols, (r + 1) * cols).join(""));
    return lines.join("\n");
  };

  global.YTT_FX = {
    renderAlbumArt: renderAlbumArt,
    renderAtlasGlobe: renderAtlasGlobe,
    TerminalFxEngine: TerminalFxEngine
  };
})(window);
