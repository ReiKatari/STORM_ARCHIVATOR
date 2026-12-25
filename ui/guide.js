/* STORM ARCHIVATOR - Canonical Interactive 16-Language Guide (Laws 46 & 59, STORM READER / STORM LIMITS parity) */
(function () {
  "use strict";

  const CHAPTERS = [
    {
      id: "explorer",
      titleKey: "guide_ch_explorer",
      img: "/assets/guide/explorer.png",
      jumpView: "explorer",
      jumpKey: "guide_jump_explorer",
      pins: [
        { n: 1, x: 38, y: 15,   bx: 18, by: 10.5, bw: 80.5, bh: 11,  tKey: "guide_e1_t", dKey: "guide_e1_d" },
        { n: 2, x: 64, y: 26.5, bx: 18, by: 22,   bw: 80.5, bh: 10,  tKey: "guide_e2_t", dKey: "guide_e2_d" },
        { n: 3, x: 48, y: 35.8, bx: 18, by: 32.5, bw: 80.5, bh: 6.5, tKey: "guide_e3_t", dKey: "guide_e3_d" },
        { n: 4, x: 46, y: 68,   bx: 18, by: 39.5, bw: 56,   bh: 55.5, tKey: "guide_e4_t", dKey: "guide_e4_d" },
        { n: 5, x: 86.7, y: 68, bx: 75, by: 39.5, bw: 23.5, bh: 55.5, tKey: "guide_e5_t", dKey: "guide_e5_d" }
      ]
    },
    {
      id: "tasks",
      titleKey: "guide_ch_tasks",
      img: "/assets/guide/pack.png",
      jumpView: "tasks",
      jumpKey: "guide_jump_tasks",
      pins: [
        { n: 1, x: 58, y: 26, bx: 18, by: 12,   bw: 80.5, bh: 28, tKey: "guide_t1_t", dKey: "guide_t1_d" },
        { n: 2, x: 79, y: 8,  bx: 60, by: 5,    bw: 38.5, bh: 6,  tKey: "guide_t2_t", dKey: "guide_t2_d" },
        { n: 3, x: 58, y: 47, bx: 18, by: 41.5, bw: 80.5, bh: 11, tKey: "guide_t3_t", dKey: "guide_t3_d" },
        { n: 4, x: 58, y: 59, bx: 18, by: 53.5, bw: 80.5, bh: 11, tKey: "guide_t4_t", dKey: "guide_t4_d" }
      ]
    },
    {
      id: "bench",
      titleKey: "guide_ch_bench",
      img: "/assets/guide/tools.png",
      jumpView: "benchmark",
      jumpKey: "guide_jump_bench",
      pins: [
        { n: 1, x: 93.7, y: 8.5, bx: 89,  by: 5.5,  bw: 9.5,  bh: 6,  tKey: "guide_b1_t", dKey: "guide_b1_d" },
        { n: 2, x: 58,   y: 30,  bx: 18,  by: 13,   bw: 80.5, bh: 34, tKey: "guide_b2_t", dKey: "guide_b2_d" },
        { n: 3, x: 58,   y: 70,  bx: 18,  by: 48.5, bw: 80.5, bh: 44, tKey: "guide_b3_t", dKey: "guide_b3_d" },
        { n: 4, x: 8.8,  y: 46,  bx: 0.5, by: 35,   bw: 16.5, bh: 22, tKey: "guide_b4_t", dKey: "guide_b4_d" }
      ]
    },
    {
      id: "settings",
      titleKey: "guide_ch_settings",
      img: "/assets/guide/settings.png",
      jumpAction: "settings",
      jumpKey: "guide_jump_settings",
      pins: [
        { n: 1, x: 50, y: 22,   bx: 18.5, by: 19, bw: 63, bh: 6,  tKey: "guide_s1_t", dKey: "guide_s1_d" },
        { n: 2, x: 50, y: 30,   bx: 18.5, by: 26, bw: 63, bh: 8,  tKey: "guide_s2_t", dKey: "guide_s2_d" },
        { n: 3, x: 50, y: 43.5, bx: 18.5, by: 35, bw: 63, bh: 17, tKey: "guide_s3_t", dKey: "guide_s3_d" },
        { n: 4, x: 50, y: 61,   bx: 18.5, by: 53, bw: 63, bh: 16, tKey: "guide_s4_t", dKey: "guide_s4_d" }
      ]
    }
  ];

  const Guide = {
    chapterIdx: 0,
    pinIdx: 0,

    render(root, app) {
      if (!root || !app) return;
      const ch = CHAPTERS[this.chapterIdx] || CHAPTERS[0];
      const activePin = ch.pins[this.pinIdx] || ch.pins[0];
      const isRtl = document.documentElement.dir === "rtl";

      root.innerHTML = `<div class="guide-shell">
        <div class="page-head">
          <div>
            <h1 class="page-title">${app.esc(app.t("guide_title"))}</h1>
            <p class="page-sub">${app.esc(app.t("guide_sub"))}</p>
          </div>
          <button class="btn-3d primary" id="btnGuideJump" type="button">${app.esc(app.t(ch.jumpKey))}</button>
        </div>

        <div class="guide-tabs">
          ${CHAPTERS.map((c, i) => `<button class="guide-tab ${i === this.chapterIdx ? "active" : ""}" data-gch="${i}" type="button">${app.esc(app.t(c.titleKey))}</button>`).join("")}
        </div>

        <div class="guide-grid">
          <div class="guide-shot-wrap">
            <img src="${ch.img}" alt="${app.esc(app.t(ch.titleKey))}" draggable="false" />
            ${ch.pins.map((p, i) => {
              const bx = isRtl ? 100 - p.bx - p.bw : p.bx;
              const px = isRtl ? 100 - p.x : p.x;
              return `<div class="guide-box ${i === this.pinIdx ? "active" : ""}" style="left:${bx}%;top:${p.by}%;width:${p.bw}%;height:${p.bh}%"></div>
                <button class="guide-pin ${i === this.pinIdx ? "active" : ""}" data-gpin="${i}" type="button" style="left:${px}%;top:${p.y}%" aria-label="${app.esc(app.t(p.tKey))}">${p.n}</button>`;
            }).join("")}
          </div>

          <div class="guide-steps">
            ${ch.pins.map((p, i) => `<div class="guide-step-card ${i === this.pinIdx ? "active" : ""}" data-gpin="${i}">
              <div class="guide-card-num">${p.n}</div>
              <div>
                <h4>${app.esc(app.t(p.tKey))}</h4>
                <p>${app.esc(app.t(p.dKey))}</p>
              </div>
            </div>`).join("")}
            <div class="guide-nav-row">
              <button class="btn-3d sm" id="btnGuidePrev" type="button">${app.esc(app.t("guide_prev"))}</button>
              <span class="guide-counter tabular">${activePin.n} / ${ch.pins.length}</span>
              <button class="btn-3d sm primary" id="btnGuideNext" type="button">${app.esc(app.t("guide_next"))}</button>
            </div>
          </div>
        </div>
      </div>`;

      root.querySelectorAll("[data-gch]").forEach((b) => {
        b.onclick = () => {
          this.chapterIdx = Number(b.dataset.gch);
          this.pinIdx = 0;
          this.render(root, app);
        };
      });
      root.querySelectorAll("[data-gpin]").forEach((el) => {
        el.onclick = () => {
          this.pinIdx = Number(el.dataset.gpin);
          this.render(root, app);
        };
      });
      const prev = document.getElementById("btnGuidePrev");
      if (prev) prev.onclick = () => {
        this.pinIdx = (this.pinIdx - 1 + ch.pins.length) % ch.pins.length;
        this.render(root, app);
      };
      const next = document.getElementById("btnGuideNext");
      if (next) next.onclick = () => {
        this.pinIdx = (this.pinIdx + 1) % ch.pins.length;
        this.render(root, app);
      };
      const jump = document.getElementById("btnGuideJump");
      if (jump) jump.onclick = () => {
        if (ch.jumpAction === "settings") {
          app.openSettings();
        } else {
          app.switchView(ch.jumpView || "explorer");
        }
      };
    },

    step(delta, app) {
      const ch = CHAPTERS[this.chapterIdx] || CHAPTERS[0];
      this.pinIdx = (this.pinIdx + delta + ch.pins.length) % ch.pins.length;
      const root = document.getElementById("guideViewRoot");
      if (root) this.render(root, app);
    }
  };

  window.STORM_GUIDE = Guide;
})();
