/* STORM ARCHIVATOR - Real-Time Dynamic Charts & Live Storm Plasma Canvas (Law 62) */
(function () {
  "use strict";

  function cssVar(name, fallback) {
    const v = getComputedStyle(document.body).getPropertyValue(name).trim();
    return v || fallback;
  }

  function tr(key, fallback) {
    const v = window.STORM_I18N && window.STORM_I18N.t(key);
    return (v && v !== key) ? v : (fallback || key);
  }

  function unitMbs() {
    return tr("unit_mbs", "MB/s");
  }

  function measureBox(canvas, minW, minH) {
    const host = canvas.parentElement || canvas;
    const rect = host.getBoundingClientRect();
    return {
      w: Math.max(minW, Math.floor(rect.width)),
      h: Math.max(minH, Math.floor(rect.height)),
    };
  }

  const observers = new WeakMap();

  window.StormCharts = {
    observeResize(canvas, redraw) {
      if (!canvas || typeof ResizeObserver === "undefined") return;
      const host = canvas.parentElement || canvas;
      const prev = observers.get(host);
      if (prev) prev.disconnect();
      let raf = 0;
      const ro = new ResizeObserver(() => {
        if (raf) cancelAnimationFrame(raf);
        raf = requestAnimationFrame(() => {
          raf = 0;
          redraw();
        });
      });
      ro.observe(host);
      observers.set(host, ro);
    },

    drawThroughputChart(canvas, samples) {
      if (!canvas) return;
      const dpr = window.devicePixelRatio || 1;
      const { w, h } = measureBox(canvas, 200, 120);
      if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
        canvas.width = w * dpr;
        canvas.height = h * dpr;
      }
      const ctx = canvas.getContext("2d");
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, w, h);

      const accent = cssVar("--accent", "#8b5cf6");
      const accentRgb = cssVar("--accent-rgb", "139, 92, 246");
      const muted = cssVar("--muted", "#94a3b8");
      const unit = unitMbs();
      const padL = 52, padR = 16, padT = 12, padB = 22;
      const pw = Math.max(40, w - padL - padR);
      const ph = Math.max(40, h - padT - padB);

      const vals = (samples && samples.length ? samples : []).map((s) => Number(s.mb_s || 0));
      const maxV = Math.max(100, Math.ceil((Math.max(...vals, 50) * 1.2) / 50) * 50);

      // Horizontal gridlines & right-aligned Y-axis ticks (zero duplicate unit labels!)
      ctx.font = "600 10.5px JetBrains Mono, Consolas, monospace";
      ctx.textAlign = "right";
      ctx.textBaseline = "middle";
      for (let i = 0; i <= 4; i++) {
        const y = Math.round(padT + (ph * i) / 4) + 0.5;
        ctx.save();
        ctx.strokeStyle = i === 4 ? "rgba(148, 163, 184, 0.28)" : "rgba(148, 163, 184, 0.14)";
        ctx.lineWidth = 1;
        if (i < 4) ctx.setLineDash([3, 4]);
        ctx.beginPath();
        ctx.moveTo(padL, y);
        ctx.lineTo(padL + pw, y);
        ctx.stroke();
        ctx.restore();
        ctx.fillStyle = muted;
        ctx.fillText(`${Math.round(maxV * (1 - i / 4))}`, padL - 9, y);
      }

      if (vals.length >= 2) {
        const grad = ctx.createLinearGradient(0, padT, 0, padT + ph);
        grad.addColorStop(0, `rgba(${accentRgb}, 0.44)`);
        grad.addColorStop(1, `rgba(${accentRgb}, 0.02)`);

        const pts = vals.map((v, i) => ({
          x: padL + (pw * i) / (vals.length - 1),
          y: padT + ph - (Math.min(Math.max(v, 0), maxV) / maxV) * ph,
        }));

        ctx.beginPath();
        ctx.moveTo(pts[0].x, padT + ph);
        ctx.lineTo(pts[0].x, pts[0].y);
        for (let i = 1; i < pts.length; i++) {
          const cx = (pts[i - 1].x + pts[i].x) * 0.5;
          ctx.bezierCurveTo(cx, pts[i - 1].y, cx, pts[i].y, pts[i].x, pts[i].y);
        }
        ctx.lineTo(pts[pts.length - 1].x, padT + ph);
        ctx.closePath();
        ctx.fillStyle = grad;
        ctx.fill();

        ctx.beginPath();
        ctx.moveTo(pts[0].x, pts[0].y);
        for (let i = 1; i < pts.length; i++) {
          const cx = (pts[i - 1].x + pts[i].x) * 0.5;
          ctx.bezierCurveTo(cx, pts[i - 1].y, cx, pts[i].y, pts[i].x, pts[i].y);
        }
        ctx.strokeStyle = accent;
        ctx.lineWidth = 2.4;
        ctx.stroke();

        const last = pts[pts.length - 1];
        ctx.beginPath();
        ctx.arc(last.x, last.y, 4.5, 0, Math.PI * 2);
        ctx.fillStyle = "#ffffff";
        ctx.fill();
        ctx.strokeStyle = accent;
        ctx.lineWidth = 2.2;
        ctx.stroke();
      } else {
        ctx.fillStyle = muted;
        ctx.font = "600 12px Inter, Segoe UI, sans-serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(tr("chart_idle", "Waiting for active tasks..."), padL + pw / 2, padT + ph / 2);
      }

      // Single crisp unit label bottom-left under axis
      ctx.fillStyle = muted;
      ctx.font = "600 10px JetBrains Mono, Consolas, monospace";
      ctx.textAlign = "left";
      ctx.textBaseline = "bottom";
      ctx.fillText(unit, padL, h - 3);
      ctx.restore();
    },

    drawBenchmarkBars(canvas, rows) {
      if (!canvas) return;
      const dpr = window.devicePixelRatio || 1;
      const { w, h } = measureBox(canvas, 280, 180);
      if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
        canvas.width = w * dpr;
        canvas.height = h * dpr;
      }
      const ctx = canvas.getContext("2d");
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, w, h);

      const text = cssVar("--text", "#f8fafc");
      const muted = cssVar("--muted", "#94a3b8");
      const accent = cssVar("--accent", "#8b5cf6");

      if (!rows || !rows.length) {
        ctx.fillStyle = muted;
        ctx.font = "600 12.5px Inter, Segoe UI, sans-serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(tr("bench_empty_hint", "Click Run Benchmark to compare speeds"), w / 2, h / 2);
        ctx.restore();
        return;
      }

      const unit = unitMbs();
      const padL = Math.min(210, Math.max(130, Math.floor(w * 0.27)));
      const padR = 82, padT = 2, padB = 2;
      const pw = Math.max(60, w - padL - padR);
      const availH = Math.max(120, h - padT - padB);
      const rowH = Math.max(24, Math.floor(availH / rows.length));
      const barH = Math.max(6, Math.min(11, Math.floor((rowH - 8) / 2)));
      const maxSpeed = Math.max(100, ...rows.map((r) => Math.max(r.pack_mb_s || 0, r.unpack_mb_s || 0))) * 1.12;
      const maxChars = Math.max(16, Math.floor((padL - 16) / 6.0));
      const compact = rowH < 27;

      rows.forEach((r, i) => {
        const y = padT + i * rowH;
        const label = `${r.tool} ${r.format}`;
        ctx.fillStyle = text;
        ctx.font = compact ? "600 10.2px Inter, Segoe UI, sans-serif" : "600 11px Inter, Segoe UI, sans-serif";
        ctx.textAlign = "left";
        ctx.textBaseline = "top";
        ctx.fillText(label.length > maxChars ? label.slice(0, maxChars - 1) + "." : label, 8, y + (compact ? 1 : 2));
        ctx.fillStyle = muted;
        ctx.font = compact ? "9.5px Inter, Segoe UI, sans-serif" : "10px Inter, Segoe UI, sans-serif";
        const prof = String(r.profile || "");
        ctx.fillText(prof.length > maxChars + 2 ? prof.slice(0, maxChars + 1) + "." : prof, 8, y + (compact ? 12 : 14));

        const isStorm = String(r.tool).toUpperCase().includes("STORM");
        const pW = Math.max(3, (pw * (r.pack_mb_s || 0)) / maxSpeed);
        const uW = Math.max(3, (pw * (r.unpack_mb_s || 0)) / maxSpeed);

        const by1 = y + (compact ? 2 : 3);
        const by2 = by1 + barH + 2;
        ctx.fillStyle = isStorm ? accent : "rgba(148,163,184,0.55)";
        ctx.fillRect(padL, by1, pW, barH);
        ctx.fillStyle = text;
        ctx.font = "600 9.5px JetBrains Mono, Consolas, monospace";
        ctx.textBaseline = "middle";
        ctx.fillText(`${Math.round(r.pack_mb_s || 0)} ${unit}`, padL + pW + 6, by1 + barH / 2);

        ctx.fillStyle = isStorm ? "#10b981" : "rgba(56,189,248,0.50)";
        ctx.fillRect(padL, by2, uW, barH);
        ctx.fillStyle = muted;
        ctx.fillText(`${Math.round(r.unpack_mb_s || 0)} ${unit}`, padL + uW + 6, by2 + barH / 2);
      });
      ctx.restore();
    },

    _stormRafId: null,
    _stormRunner: null,

    syncStormCanvas() {
      const reduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      const active = !reduced && document.body.classList.contains("theme-storm") && !document.hidden;
      if (active && !this._stormRafId && this._stormRunner) {
        this._stormRafId = requestAnimationFrame(this._stormRunner);
      } else if (!active && this._stormRafId) {
        cancelAnimationFrame(this._stormRafId);
        this._stormRafId = null;
      }
    },

    initStormCanvas() {
      const c = document.getElementById("storm-canvas");
      if (!c) return;
      const ctx = c.getContext("2d");
      let t = 0;
      const nodes = Array.from({ length: 24 }, (_, i) => ({
        x: Math.random(), y: Math.random(),
        vx: (Math.random() - 0.5) * 0.0004, vy: (Math.random() - 0.5) * 0.0004,
        r: 1.5 + (i % 3),
      }));
      const self = this;
      function frame() {
        const reduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
        if (reduced || !document.body.classList.contains("theme-storm") || document.hidden) {
          self._stormRafId = null;
          return;
        }
        if (c.width !== window.innerWidth || c.height !== window.innerHeight) {
          c.width = window.innerWidth; c.height = window.innerHeight;
        }
        t += 0.012;
        ctx.clearRect(0, 0, c.width, c.height);
        const g1 = ctx.createRadialGradient(
          c.width * (0.28 + Math.sin(t) * 0.08), c.height * (0.25 + Math.cos(t * 0.8) * 0.08), 10,
          c.width * 0.3, c.height * 0.3, c.width * 0.55
        );
        g1.addColorStop(0, "rgba(139, 92, 246, 0.22)");
        g1.addColorStop(0.5, "rgba(6, 182, 212, 0.12)");
        g1.addColorStop(1, "rgba(0, 0, 0, 0)");
        ctx.fillStyle = g1;
        ctx.fillRect(0, 0, c.width, c.height);
        nodes.forEach((n) => {
          n.x = (n.x + n.vx + 1) % 1;
          n.y = (n.y + n.vy + 1) % 1;
          ctx.beginPath();
          ctx.arc(n.x * c.width, n.y * c.height, n.r, 0, Math.PI * 2);
          ctx.fillStyle = "rgba(56, 189, 248, 0.55)";
          ctx.fill();
        });
        self._stormRafId = requestAnimationFrame(frame);
      }
      this._stormRunner = frame;
      this.syncStormCanvas();
    },
  };
})();
