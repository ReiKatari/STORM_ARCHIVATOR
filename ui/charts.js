/* STORM ARCHIVATOR - Real-Time Dynamic Charts & Live Storm Plasma Canvas */
(function () {
  "use strict";

  function cssVar(name, fallback) {
    const v = getComputedStyle(document.body).getPropertyValue(name).trim();
    return v || fallback;
  }

  function unitMbs() {
    return (window.STORM_I18N && window.STORM_I18N.t("unit_mbs")) || "MB/s";
  }

  window.StormCharts = {
    drawThroughputChart(canvas, samples) {
      if (!canvas) return;
      const dpr = window.devicePixelRatio || 1;
      const rect = canvas.getBoundingClientRect();
      const w = Math.max(200, Math.floor(rect.width));
      const h = Math.max(120, Math.floor(rect.height));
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
      const padL = 54, padR = 16, padT = 14, padB = 24;
      const pw = w - padL - padR;
      const ph = h - padT - padB;

      ctx.strokeStyle = "rgba(148, 163, 184, 0.16)";
      ctx.lineWidth = 1;
      ctx.font = "11px JetBrains Mono, Consolas, monospace";
      ctx.fillStyle = muted;
      const vals = (samples && samples.length ? samples : [{ mb_s: 0 }]).map((s) => Number(s.mb_s || 0));
      const maxV = Math.max(100, Math.ceil((Math.max(...vals, 50) * 1.2) / 50) * 50);

      for (let i = 0; i <= 4; i++) {
        const y = padT + (ph * i) / 4;
        ctx.beginPath();
        ctx.moveTo(padL, y);
        ctx.lineTo(padL + pw, y);
        ctx.stroke();
        ctx.fillText(`${Math.round(maxV * (1 - i / 4))}`, 8, y + 4);
      }

      if (vals.length >= 2) {
        const grad = ctx.createLinearGradient(0, padT, 0, padT + ph);
        grad.addColorStop(0, `rgba(${accentRgb}, 0.45)`);
        grad.addColorStop(1, `rgba(${accentRgb}, 0.02)`);

        const pts = vals.map((v, i) => ({
          x: padL + (pw * i) / (vals.length - 1),
          y: padT + ph - (Math.min(v, maxV) / maxV) * ph,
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
        ctx.lineWidth = 2.5;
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
        ctx.fillText(unit, padL + 8, padT + ph / 2);
      }

      ctx.fillStyle = muted;
      ctx.fillText(unit, padL, h - 6);
      ctx.restore();
    },

    drawBenchmarkBars(canvas, rows) {
      if (!canvas) return;
      const dpr = window.devicePixelRatio || 1;
      const rect = canvas.getBoundingClientRect();
      const w = Math.max(300, Math.floor(rect.width));
      const h = Math.max(200, Math.floor(rect.height));
      if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
        canvas.width = w * dpr;
        canvas.height = h * dpr;
      }
      const ctx = canvas.getContext("2d");
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, w, h);

      if (!rows || !rows.length) {
        ctx.restore();
        return;
      }
      const text = cssVar("--text", "#f8fafc");
      const muted = cssVar("--muted", "#94a3b8");
      const accent = cssVar("--accent", "#8b5cf6");
      const unit = unitMbs();
      const padL = 205, padR = 82, padT = 6, padB = 6;
      const pw = Math.max(80, w - padL - padR);
      const availH = Math.max(80, h - padT - padB);
      const rowH = Math.max(24, Math.floor(availH / rows.length));
      const barH = Math.max(7, Math.floor((rowH - 8) / 2));
      const maxSpeed = Math.max(100, ...rows.map((r) => Math.max(r.pack_mb_s || 0, r.unpack_mb_s || 0))) * 1.12;

      rows.forEach((r, i) => {
        const y = padT + i * rowH;
        const label = `${r.tool} ${r.format}`;
        ctx.fillStyle = text;
        ctx.font = "600 11px Inter, Segoe UI, sans-serif";
        ctx.textBaseline = "top";
        ctx.fillText(label.slice(0, 26), 10, y + 2);
        ctx.fillStyle = muted;
        ctx.font = "10px Inter, Segoe UI, sans-serif";
        ctx.fillText(String(r.profile || "").slice(0, 28), 10, y + 14);

        const isStorm = String(r.tool).toUpperCase().includes("STORM");
        const pW = Math.max(4, (pw * (r.pack_mb_s || 0)) / maxSpeed);
        const uW = Math.max(4, (pw * (r.unpack_mb_s || 0)) / maxSpeed);

        const by1 = y + 3;
        const by2 = by1 + barH + 2;
        ctx.fillStyle = isStorm ? accent : "rgba(148,163,184,0.55)";
        ctx.fillRect(padL, by1, pW, barH);
        ctx.fillStyle = text;
        ctx.font = "600 10px JetBrains Mono, Consolas, monospace";
        ctx.fillText(`${Math.round(r.pack_mb_s || 0)} ${unit}`, padL + pW + 6, by1);

        ctx.fillStyle = isStorm ? "#10b981" : "rgba(56,189,248,0.50)";
        ctx.fillRect(padL, by2, uW, barH);
        ctx.fillStyle = muted;
        ctx.fillText(`${Math.round(r.unpack_mb_s || 0)} ${unit}`, padL + uW + 6, by2);
      });
      ctx.restore();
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
      function frame() {
        if (document.body.classList.contains("theme-storm")) {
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
        }
        requestAnimationFrame(frame);
      }
      requestAnimationFrame(frame);
    },
  };
})();
