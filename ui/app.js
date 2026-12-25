/* STORM ARCHIVATOR - Main UI Controller */
(function () {
  "use strict";

  const THEMES = [
    { id: "midnight", name: "MIDNIGHT" },
    { id: "night", name: "NIGHT OLED" },
    { id: "dark", name: "DARK" },
    { id: "day", name: "DAY" },
    { id: "fantasy", name: "FANTASY" },
    { id: "cyberpunk", name: "CYBERPUNK" },
    { id: "warhammer", name: "WARHAMMER 40K" },
    { id: "elemental", name: "ELEMENTAL" },
    { id: "storm", name: "STORM" },
  ];

  const ACCENTS = [
    "#8b5cf6", "#06b6d4", "#3b82f6", "#6366f1", "#14b8a6", "#10b981", "#84cc16",
    "#f59e0b", "#f97316", "#ef4444", "#f43f5e", "#ec4899", "#e2e8f0",
  ];

  const FONTS = [
    "Inter", "Plus Jakarta Sans", "Geist", "Manrope", "Outfit",
    "Montserrat", "Rubik", "Rajdhani", "JetBrains Mono", "Cascadia Code",
  ];

  const PACK_FORMATS = ["zip", "7z", "tar.zst", "tar.gz", "tar.xz", "tar.bz2", "tar.lz4", "tar.br", "tar", "cab", "ar", "cpio", "iso", "zst", "gz", "xz", "bz2", "lz4", "br"];
  const PROFILES = [
    { value: "turbo", label: "Turbo (Max Speed)" },
    { value: "balanced", label: "Balanced (Recommended)" },
    { value: "eco", label: "Eco (Low CPU / RAM)" },
    { value: "custom", label: "Custom" },
  ];
  const ENCODINGS = [
    { value: "auto", label: "Auto Detect" },
    { value: "utf-8", label: "UTF-8" },
    { value: "ibm866", label: "CP866 (Russian DOS)" },
    { value: "windows-1251", label: "Windows-1251" },
    { value: "shift_jis", label: "Shift-JIS (Japanese)" },
    { value: "gbk", label: "GBK (Chinese)" },
    { value: "euc-kr", label: "EUC-KR (Korean)" },
  ];
  const METHODS = [
    { value: "", label: "Auto (HyperZIP)" },
    { value: "store", label: "Store (No Compression)" },
    { value: "deflate", label: "Deflate (SIMD)" },
    { value: "zstd", label: "Zstandard (Zstd)" },
    { value: "bzip2", label: "BZip2" },
    { value: "lzma", label: "LZMA / LZMA2" },
    { value: "xz", label: "XZ" },
  ];

  const state = {
    token: "",
    settings: {},
    system: {},
    allExts: [],
    recExts: [],
    assocSelected: new Set(),
    archive: null,
    selectedEntries: new Set(),
    packSources: [],
    fsEntries: [],
    fsSelected: new Set(),
    fsPath: "",
    jobs: [],
    benchRows: [],
    updateInfo: null,
    updateMirror: "sgw",
    curEncoding: "auto",
    curPackFmt: "zip",
    curPackProfile: "balanced",
    curPackMethod: "",
    curConvFmt: "zip",
    curView: "explorer",
  };

  function $(id) { return document.getElementById(id); }

  function fmtBytes(n) {
    if (!n || n <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB", "TB"];
    let i = 0, v = Number(n);
    while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
    return `${v >= 100 || i === 0 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
  }

  function hexToRgb(hex) {
    const h = String(hex || "#8b5cf6").replace("#", "");
    if (h.length !== 6) return "139, 92, 246";
    return `${parseInt(h.slice(0, 2), 16)}, ${parseInt(h.slice(2, 4), 16)}, ${parseInt(h.slice(4, 6), 16)}`;
  }

  async function api(path, opts = {}) {
    const headers = Object.assign({ "Content-Type": "application/json" }, opts.headers || {});
    if (state.token) headers["X-Storm-Token"] = state.token;
    const res = await fetch(path, Object.assign({}, opts, { headers }));
    const data = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(data.error || `HTTP ${res.status}`);
    return data;
  }

  function toast(msg, kind = "ok") {
    const box = $("toast-box");
    const el = document.createElement("div");
    el.className = `toast ${kind}`;
    el.textContent = msg;
    box.appendChild(el);
    setTimeout(() => el.remove(), 3600);
  }

  // Custom Volumetric Dropdown Builder (zero native gray OS <select>)
  function mountDropdown(containerId, items, initialVal, onSelect) {
    const wrap = $(containerId);
    if (!wrap) return;
    let curVal = initialVal;
    const norm = items.map((it) => typeof it === "string" ? { value: it, label: it } : it);
    const getLabel = (v) => (norm.find((x) => x.value === v) || norm[0] || { label: v }).label;

    wrap.innerHTML = "";
    const trig = document.createElement("button");
    trig.type = "button";
    trig.className = "storm-dd-trigger";
    trig.innerHTML = `<span class="lbl">${getLabel(curVal)}</span><svg class="chev" width="12" height="12" viewBox="0 0 12 12"><path d="M2 4l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>`;
    const menu = document.createElement("div");
    menu.className = "storm-dd-menu hidden";

    const renderItems = () => {
      menu.innerHTML = "";
      norm.forEach((it) => {
        const row = document.createElement("div");
        row.className = `storm-dd-item${it.value === curVal ? " selected" : ""}`;
        row.textContent = it.label;
        row.addEventListener("click", (e) => {
          e.stopPropagation();
          curVal = it.value;
          trig.querySelector(".lbl").textContent = it.label;
          wrap.classList.remove("open");
          menu.classList.add("hidden");
          renderItems();
          onSelect(curVal);
        });
        menu.appendChild(row);
      });
    };
    renderItems();

    trig.addEventListener("click", (e) => {
      e.stopPropagation();
      document.querySelectorAll(".storm-dd.open").forEach((other) => {
        if (other !== wrap) {
          other.classList.remove("open");
          other.querySelector(".storm-dd-menu")?.classList.add("hidden");
        }
      });
      const open = menu.classList.contains("hidden");
      wrap.classList.toggle("open", open);
      menu.classList.toggle("hidden", !open);
    });
    wrap.appendChild(trig);
    wrap.appendChild(menu);
  }

  document.addEventListener("click", () => {
    document.querySelectorAll(".storm-dd.open").forEach((el) => {
      el.classList.remove("open");
      el.querySelector(".storm-dd-menu")?.classList.add("hidden");
    });
  });

  function updateRangeBg(el) {
    const min = Number(el.min || 0), max = Number(el.max || 100), val = Number(el.value || 0);
    const pct = ((val - min) / Math.max(1, max - min)) * 100;
    el.style.setProperty("--range-pct", `${pct}%`);
  }

  function applyAppearance() {
    const s = state.settings;
    document.body.className = `theme-${s.theme || "midnight"}`;
    const acc = s.accent || "#8b5cf6";
    document.documentElement.style.setProperty("--accent", acc);
    document.documentElement.style.setProperty("--accent-rgb", hexToRgb(acc));
    const font = s.font || "Inter";
    document.documentElement.style.setProperty("--font-family", `"${font}", "Inter", "Segoe UI", system-ui, sans-serif`);
    document.documentElement.style.setProperty("--ui-scale", String(s.ui_scale || 1));

    const lang = !s.language || s.language === "auto" ? (state.system.os_language || "en") : s.language;
    window.STORM_I18N.setLang(lang);
    renderGuide();
    renderThemeGrid();
    renderAccentGrid();
  }

  function saveSettingsPatch(patch) {
    Object.assign(state.settings, patch);
    api("/api/settings/save", { method: "POST", body: JSON.stringify(patch) }).catch(() => {});
  }

  function switchView(name) {
    state.curView = name;
    document.querySelectorAll(".nav-pill").forEach((b) => b.classList.toggle("active", b.dataset.view === name));
    document.querySelectorAll(".view-pane").forEach((p) => p.classList.toggle("hidden", p.id !== `view-${name}`));
    if (name === "tasks") {
      renderJobs();
    } else if (name === "benchmark") {
      window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows);
    }
  }
  window.__stormSwitchView = switchView;

  async function openArchive(path, encoding) {
    if (!path) return;
    try {
      const info = await api("/api/archive/open", {
        method: "POST",
        body: JSON.stringify({
          path,
          encoding: encoding || state.curEncoding || "auto",
          password: $("expPassword").value || "",
        }),
      });
      state.archive = info;
      state.selectedEntries.clear();
      $("expEmpty").classList.add("hidden");
      $("expLoaded").classList.remove("hidden");
      $("expLoaded").style.display = "flex";
      $("expTitle").textContent = info.file_name;
      $("expSub").textContent = info.path;
      $("archFmt").textContent = info.format_display;
      $("archLoadMs").textContent = `${info.load_ms.toFixed(1)} ms`;
      $("archFiles").textContent = String(info.file_count);
      $("archDirs").textContent = `${info.dir_count} dirs`;
      $("archUncomp").textContent = fmtBytes(info.total_uncompressed);
      $("archPacked").textContent = `${fmtBytes(info.total_packed)} packed`;
      $("archRatio").textContent = `${info.ratio.toFixed(1)}%`;
      $("archEnc").textContent = info.encoding_used.toUpperCase();

      ["btnExtractSmart", "btnExtractTo", "btnTestArch"].forEach((id) => $(id).classList.remove("hidden"));
      ["btnAddEntry", "btnDelEntry"].forEach((id) => $(id).classList.toggle("hidden", !info.supports_write));
      renderArchiveEntries();
      switchView("explorer");
      toast(`${info.file_name} (${info.entry_count} items, ${info.load_ms.toFixed(1)} ms)`);
    } catch (e) {
      toast(e.message, "err");
    }
  }
  window.__stormOpenArchive = openArchive;

  function renderArchiveEntries() {
    const body = $("expTableBody");
    body.innerHTML = "";
    if (!state.archive) return;
    const q = ($("expSearch").value || "").trim().toLowerCase();
    const list = state.archive.entries
      .filter((e) => !q || e.path.toLowerCase().includes(q))
      .slice(0, 1500);

    list.forEach((e) => {
      const tr = document.createElement("tr");
      if (state.selectedEntries.has(e.path)) tr.classList.add("selected");
      const iconSvg = e.is_dir
        ? `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#f59e0b" stroke-width="2"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>`
        : `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#38bdf8" stroke-width="2"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/></svg>`;
      const lock = e.encrypted ? " [AES]" : "";
      tr.innerHTML = `
        <td><span class="cell-name">${iconSvg}<span>${escapeHtml(e.path)}${lock}</span></span></td>
        <td class="mono">${e.is_dir ? "-" : fmtBytes(e.size)}</td>
        <td class="mono">${e.is_dir ? "-" : fmtBytes(e.packed_size)}</td>
        <td class="mono">${e.is_dir || !e.size ? "-" : e.ratio.toFixed(1) + "%"}</td>
        <td><span class="pill-tag">${escapeHtml(e.method)}</span></td>
        <td class="mono">${escapeHtml(e.modified || "-")}</td>
        <td class="mono">${e.crc32 ? e.crc32.toString(16).toUpperCase().padStart(8, "0") : "-"}</td>
      `;
      tr.addEventListener("click", (ev) => {
        if (ev.ctrlKey) {
          if (state.selectedEntries.has(e.path)) state.selectedEntries.delete(e.path);
          else state.selectedEntries.add(e.path);
        } else {
          state.selectedEntries.clear();
          state.selectedEntries.add(e.path);
        }
        renderArchiveEntries();
        if (!e.is_dir) loadPreview(e.path);
      });
      body.appendChild(tr);
    });
  }

  async function loadPreview(entryPath) {
    if (!state.archive) return;
    $("previewMeta").textContent = "Loading...";
    try {
      const p = await api("/api/archive/preview", {
        method: "POST",
        body: JSON.stringify({
          archive_path: state.archive.path,
          entry_path: entryPath,
          password: $("expPassword").value || "",
          encoding: state.curEncoding || "auto",
        }),
      });
      $("previewMeta").textContent = `${p.kind.toUpperCase()} | ${fmtBytes(p.size)}`;
      const box = $("previewBody");
      if (p.kind === "image") {
        box.innerHTML = `<img src="data:${p.mime};base64,${p.content}" alt="${escapeHtml(p.file_name)}" />`;
      } else {
        box.textContent = p.content + (p.truncated ? "\n\n... [truncated]" : "");
      }
    } catch (e) {
      $("previewMeta").textContent = "ERR";
      $("previewBody").textContent = e.message;
    }
  }

  function escapeHtml(s) {
    return String(s || "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  }

  function renderPackSources() {
    const list = $("packSourcesList");
    list.innerHTML = "";
    $("packCount").textContent = String(state.packSources.length);
    if (!state.packSources.length) {
      list.innerHTML = `<div style="color:var(--muted);padding:16px;text-align:center;">Drag files/folders here or select from browser below.</div>`;
      return;
    }
    state.packSources.forEach((p, idx) => {
      const row = document.createElement("div");
      row.className = "source-chip";
      row.innerHTML = `<span class="mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(p)}</span><button class="btn-3d sm danger icon-sq" style="width:26px;height:26px;">x</button>`;
      row.querySelector("button").addEventListener("click", () => {
        state.packSources.splice(idx, 1);
        renderPackSources();
      });
      list.appendChild(row);
    });
    if (!$("packOutPath").value && state.packSources[0]) {
      const first = state.packSources[0].replace(/[\\/]+$/, "");
      const base = first.split(/[\\/]/).pop() || "archive";
      const parent = first.slice(0, Math.max(0, first.length - base.length));
      $("packOutPath").value = `${parent}${base}.${state.curPackFmt}`;
    }
  }

  window.__stormAddPackSources = function (paths) {
    (paths || []).forEach((p) => {
      if (!state.packSources.includes(p)) state.packSources.push(p);
    });
    renderPackSources();
    switchView("pack");
  };

  window.__stormOnExtractDirPicked = async function (archPath, destDir) {
    try {
      await api("/api/extract", {
        method: "POST",
        body: JSON.stringify({
          archive_path: archPath,
          dest_dir: destDir,
          smart_extract: Boolean(state.settings.smart_extract),
          selected_entries: Array.from(state.selectedEntries),
          password: $("expPassword").value || "",
          encoding: state.curEncoding || "auto",
          overwrite: true,
          profile: state.settings.resource_profile || "balanced",
        }),
      });
      switchView("tasks");
      toast("Extraction started");
    } catch (e) { toast(e.message, "err"); }
  };

  window.__stormOnOutputPicked = function (outPath) {
    $("packOutPath").value = outPath;
  };

  window.__stormOnFilesDropped = function (paths) {
    if (!paths || !paths.length) return;
    const archExts = new Set(state.allExts || []);
    const first = paths[0];
    const ext = (first.split(".").pop() || "").toLowerCase();
    if (paths.length === 1 && archExts.has(ext) && state.curView !== "pack") {
      openArchive(first);
    } else {
      window.__stormAddPackSources(paths);
    }
  };

  async function loadFs(path) {
    try {
      const data = await api(`/api/fs/list?path=${encodeURIComponent(path || "")}`);
      state.fsPath = data.path;
      state.fsEntries = data.entries || [];
      state.fsSelected.clear();
      $("fsPathInput").value = data.path;
      const body = $("fsTableBody");
      body.innerHTML = "";
      state.fsEntries.slice(0, 500).forEach((e) => {
        const tr = document.createElement("tr");
        tr.innerHTML = `<td>${e.is_dir ? "[DIR] " : ""}${escapeHtml(e.name)}</td><td class="mono">${e.is_dir ? "-" : fmtBytes(e.size)}</td><td class="mono">${escapeHtml(e.modified)}</td>`;
        tr.addEventListener("click", (ev) => {
          if (ev.ctrlKey) {
            if (state.fsSelected.has(e.path)) { state.fsSelected.delete(e.path); tr.classList.remove("selected"); }
            else { state.fsSelected.add(e.path); tr.classList.add("selected"); }
          } else {
            body.querySelectorAll("tr").forEach((r) => r.classList.remove("selected"));
            state.fsSelected.clear();
            state.fsSelected.add(e.path);
            tr.classList.add("selected");
          }
        });
        tr.addEventListener("dblclick", () => {
          if (e.is_dir) loadFs(e.path);
          else if (e.is_archive) openArchive(e.path);
          else window.__stormAddPackSources([e.path]);
        });
        body.appendChild(tr);
      });
    } catch (e) { toast(e.message, "err"); }
  }

  function renderJobs() {
    const active = state.jobs.filter((j) => j.status === "running" || j.status === "paused");
    const badge = $("activeJobsBadge");
    badge.textContent = String(active.length);
    badge.classList.toggle("hidden", active.length === 0);
    $("liveDot").classList.toggle("busy", active.length > 0);
    $("liveStatusText").textContent = active.length > 0 ? window.STORM_I18N.t("status_busy") : window.STORM_I18N.t("status_ready");

    const chartSource = active[0] || state.jobs[0];
    const samples = chartSource ? chartSource.speed_history : [];
    const peak = samples.length ? Math.max(...samples.map((s) => s.mb_s || 0)) : 0;
    $("chartPeakLbl").textContent = `${peak.toFixed(0)} MB/s peak`;
    if (state.curView === "tasks") {
      window.StormCharts.drawThroughputChart($("speedChart"), samples);
    }

    const list = $("jobsList");
    list.innerHTML = "";
    if (!state.jobs.length) {
      list.innerHTML = `<div class="card" style="text-align:center;color:var(--muted);">No active or recent jobs yet.</div>`;
      return;
    }
    state.jobs.forEach((j) => {
      const card = document.createElement("div");
      card.className = "job-card";
      const pct = Math.max(0, Math.min(100, j.progress_pct || 0));
      const btns = [];
      if (j.status === "running") btns.push(`<button class="btn-3d sm" data-act="pause" data-id="${j.id}">Pause</button>`);
      if (j.status === "paused") btns.push(`<button class="btn-3d sm emerald" data-act="resume" data-id="${j.id}">Resume</button>`);
      if (j.status === "running" || j.status === "paused") btns.push(`<button class="btn-3d sm danger" data-act="cancel" data-id="${j.id}">Cancel</button>`);
      if (j.status === "completed" && j.target && j.target !== "CRC32") btns.push(`<button class="btn-3d sm" data-open="${escapeHtml(j.target)}">Open Folder</button>`);
      card.innerHTML = `
        <div class="job-top">
          <div>
            <strong>${escapeHtml(j.title)}</strong>
            <span class="pill-tag" style="margin-left:8px;">${j.kind.toUpperCase()} | ${j.status.toUpperCase()}</span>
          </div>
          <div style="display:flex;gap:6px;">${btns.join("")}</div>
        </div>
        <div class="job-bar"><div style="width:${pct.toFixed(1)}%;"></div></div>
        <div class="job-meta mono">
          <span><strong>${pct.toFixed(1)}%</strong></span>
          <span>Speed: <strong>${(j.avg_speed_mb_s || j.speed_mb_s || 0).toFixed(1)} MB/s</strong></span>
          <span>Done: <strong>${fmtBytes(j.bytes_done)} / ${fmtBytes(j.bytes_total)}</strong></span>
          <span>Out: <strong>${fmtBytes(j.output_size)}</strong></span>
          <span>Ratio: <strong>${(j.ratio_pct || 0).toFixed(1)}%</strong></span>
          <span>Time: <strong>${((j.elapsed_ms || 0) / 1000).toFixed(2)} s</strong></span>
          ${j.error ? `<span style="color:#f87171;">${escapeHtml(j.error)}</span>` : ""}
        </div>
      `;
      card.querySelectorAll("[data-act]").forEach((b) => {
        b.addEventListener("click", () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ id: b.dataset.id, action: b.dataset.act }) }));
      });
      card.querySelectorAll("[data-open]").forEach((b) => {
        b.addEventListener("click", () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "show_explorer", arg: b.dataset.open }) }));
      });
      list.appendChild(card);
    });
  }

  function renderBenchTable() {
    const body = $("benchTableBody");
    body.innerHTML = "";
    state.benchRows.forEach((r) => {
      const tr = document.createElement("tr");
      tr.innerHTML = `
        <td><strong>${escapeHtml(r.tool)}</strong></td>
        <td><span class="pill-tag">${escapeHtml(r.format)}</span></td>
        <td>${escapeHtml(r.profile)}</td>
        <td class="mono">${r.output_mb.toFixed(2)}</td>
        <td class="mono">${r.ratio_pct.toFixed(1)}%</td>
        <td class="mono" style="color:var(--emerald);font-weight:700;">${r.pack_mb_s.toFixed(1)}</td>
        <td class="mono" style="color:#38bdf8;font-weight:700;">${r.unpack_mb_s.toFixed(1)}</td>
        <td style="color:${(r.verified || r.ok) ? "var(--emerald)" : "#f87171"};font-weight:700;">${(r.verified || r.ok) ? "OK" : "ERR"}</td>
      `;
      body.appendChild(tr);
    });
    window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows);
  }

  function renderThemeGrid() {
    const grid = $("themeGrid");
    if (!grid) return;
    grid.innerHTML = "";
    THEMES.forEach((th) => {
      const b = document.createElement("button");
      b.className = `theme-chip${state.settings.theme === th.id ? " active" : ""}`;
      b.textContent = th.name;
      b.addEventListener("click", () => {
        saveSettingsPatch({ theme: th.id });
        applyAppearance();
      });
      grid.appendChild(b);
    });
  }

  function renderAccentGrid() {
    const grid = $("accentGrid");
    if (!grid) return;
    grid.innerHTML = "";
    ACCENTS.forEach((hex) => {
      const d = document.createElement("button");
      d.className = `accent-dot${(state.settings.accent || "").toLowerCase() === hex ? " active" : ""}`;
      d.style.background = hex;
      d.style.color = hex;
      d.title = hex;
      d.addEventListener("click", () => {
        saveSettingsPatch({ accent: hex });
        applyAppearance();
      });
      grid.appendChild(d);
    });
  }

  function renderAssocGrid() {
    const grid = $("assocGrid");
    if (!grid) return;
    grid.innerHTML = "";
    state.allExts.forEach((ext) => {
      const lbl = document.createElement("label");
      lbl.className = "storm-check";
      const checked = state.assocSelected.has(ext) ? "checked" : "";
      lbl.innerHTML = `<input type="checkbox" value="${ext}" ${checked} /><span class="box"></span><span class="mono">.${ext}</span>`;
      lbl.querySelector("input").addEventListener("change", (ev) => {
        if (ev.target.checked) state.assocSelected.add(ext);
        else state.assocSelected.delete(ext);
      });
      grid.appendChild(lbl);
    });
  }

  function renderVault(vault) {
    const box = $("vaultList");
    if (!box) return;
    box.innerHTML = "";
    (vault || []).forEach((v) => {
      const row = document.createElement("div");
      row.className = "source-chip";
      row.innerHTML = `<span>${escapeHtml(v.label)}</span><button class="btn-3d sm danger">Delete</button>`;
      row.querySelector("button").addEventListener("click", async () => {
        const res = await api("/api/vault/delete", { method: "POST", body: JSON.stringify({ id: v.id }) });
        renderVault(res.vault);
      });
      box.appendChild(row);
    });
  }

  function renderGuide() {
    const grid = $("guideGrid");
    if (!grid || !window.STORM_GUIDE_CARDS) return;
    grid.innerHTML = "";
    window.STORM_GUIDE_CARDS.forEach((c) => {
      const card = document.createElement("div");
      card.className = "guide-card";
      card.innerHTML = `<img src="${c.img}" alt="" onerror="this.style.display='none'" /><div class="g-body"><strong>${escapeHtml(window.STORM_I18N.t(c.titleKey))}</strong><p style="font-size:12px;color:var(--muted);line-height:1.5;">${escapeHtml(window.STORM_I18N.t(c.descKey))}</p></div>`;
      grid.appendChild(card);
    });
  }

  function showUpdateModal(info) {
    state.updateInfo = info;
    $("updCurVer").textContent = info.current_version;
    $("updNewVer").textContent = info.latest_version;
    $("updNotes").textContent = info.notes || info.title || "";
    $("updateBackdrop").classList.remove("hidden");
  }
  window.__stormOnUpdateAvailable = function (info) {
    if (info && info.has_update && info.latest_version !== state.settings.skipped_version) {
      showUpdateModal(info);
    }
  };
  window.__stormOnUpdateResult = function (info) {
    if (info && info.has_update) showUpdateModal(info);
    else toast(`Up to date (${state.system.version || "1.0.0"})`);
  };

  function openSettings() {
    const modal = $("settingsModal");
    modal.style.width = `${state.settings.settings_modal_w || 900}px`;
    modal.style.height = `${state.settings.settings_modal_h || 640}px`;
    $("settingsBackdrop").classList.remove("hidden");
    renderAssocGrid();
    renderThemeGrid();
    renderAccentGrid();
  }

  function closeTopModal() {
    if (!$("updateBackdrop").classList.contains("hidden")) {
      $("updateBackdrop").classList.add("hidden");
      return true;
    }
    if (!$("settingsBackdrop").classList.contains("hidden")) {
      persistSettingsModalSize();
      $("settingsBackdrop").classList.add("hidden");
      return true;
    }
    return false;
  }

  function persistSettingsModalSize() {
    const m = $("settingsModal");
    if (!m) return;
    const rect = m.getBoundingClientRect();
    if (rect.width >= 720 && rect.height >= 500) {
      saveSettingsPatch({ settings_modal_w: Math.round(rect.width), settings_modal_h: Math.round(rect.height) });
    }
  }

  function connectSse() {
    const q = state.token ? `?token=${encodeURIComponent(state.token)}` : "";
    const es = new EventSource(`/api/events${q}`);
    es.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data);
        if (msg.type === "jobs") {
          state.jobs = msg.jobs || [];
          renderJobs();
        }
      } catch {}
    };
  }

  async function init() {
    window.StormCharts.initStormCanvas();
    const boot = await api("/api/bootstrap");
    state.token = boot.token || "";
    state.settings = boot.settings || {};
    state.system = boot.system || {};
    state.allExts = boot.all_extensions || [];
    state.recExts = boot.recommended_extensions || [];
    state.assocSelected = new Set(state.settings.associated_extensions || state.recExts);
    state.jobs = boot.jobs || [];

    $("titlebarText").textContent = `STORM ARCHIVATOR ${state.system.version || "1.0.0"}`;
    $("aboutVersion").textContent = state.system.version || "1.0.0";
    $("aboutSys").textContent = `${state.system.cpu_brand || ""} | ${state.system.logical_cores || 0} threads | ${Math.round((state.system.total_ram_mb || 0) / 1024)} GB RAM`;
    $("statCores").textContent = String(state.system.logical_cores || "-");
    $("statFormats").textContent = `${state.allExts.length}+`;
    $("statProfile").textContent = String(state.settings.resource_profile || "balanced").toUpperCase();
    $("statusWinrar").textContent = `WinRAR: ${state.system.detected_winrar ? "OK" : "-"}`;
    $("status7z").textContent = `7-Zip: ${state.system.detected_7zip ? "OK" : "-"}`;
    $("statusPortable").textContent = state.system.portable ? "PORTABLE" : "";

    state.curPackFmt = state.settings.default_format || "zip";
    state.curPackProfile = state.settings.resource_profile || "balanced";

    // Dropdowns
    mountDropdown("ddEncoding", ENCODINGS, "auto", (v) => {
      state.curEncoding = v;
      if (state.archive) openArchive(state.archive.path, v);
    });
    mountDropdown("ddPackFormat", PACK_FORMATS, state.curPackFmt, (v) => {
      state.curPackFmt = v;
      if ($("packOutPath").value) {
        $("packOutPath").value = $("packOutPath").value.replace(/\.(tar\.\w+|\w+)$/i, `.${v}`);
      }
    });
    mountDropdown("ddPackProfile", PROFILES, state.curPackProfile, (v) => { state.curPackProfile = v; });
    mountDropdown("ddPackMethod", METHODS, "", (v) => { state.curPackMethod = v; });
    mountDropdown("ddConvFormat", PACK_FORMATS.slice(0, 8), "zip", (v) => { state.curConvFmt = v; });
    mountDropdown("ddDefFormat", PACK_FORMATS.slice(0, 9), state.curPackFmt, (v) => saveSettingsPatch({ default_format: v }));
    mountDropdown("ddDefProfile", PROFILES, state.curPackProfile, (v) => {
      saveSettingsPatch({ resource_profile: v });
      $("statProfile").textContent = v.toUpperCase();
    });
    const langItems = [{ value: "auto", label: "Auto (OS)" }].concat(window.STORM_LANGS.map((l) => ({ value: l.code, label: l.name })));
    mountDropdown("ddLang", langItems, state.settings.language || "auto", (v) => { saveSettingsPatch({ language: v }); applyAppearance(); });
    mountDropdown("ddFont", FONTS, state.settings.font || "Inter", (v) => { saveSettingsPatch({ font: v }); applyAppearance(); });
    const drives = boot.drives || ["C:\\"];
    mountDropdown("ddDrive", drives, drives[0], (v) => loadFs(v));

    // Recent chips
    const rc = $("recentChips");
    (state.settings.recent_archives || []).slice(0, 6).forEach((rp) => {
      const b = document.createElement("button");
      b.className = "btn-3d sm";
      b.textContent = rp.split(/[\\/]/).pop();
      b.addEventListener("click", () => openArchive(rp));
      rc.appendChild(b);
    });

    // Checkboxes & sliders sync
    $("chkCloseToTray").checked = state.settings.close_to_tray !== false;
    $("chkDefAutoStore").checked = state.settings.smart_auto_store !== false;
    $("chkDefSmartExt").checked = state.settings.smart_extract !== false;
    $("chkDefVerify").checked = state.settings.verify_after_pack !== false;
    $("chkCtxMenu").checked = Boolean(state.settings.context_menu_enabled);
    $("chkDefAes").checked = state.settings.aes256_default !== false;
    $("rngScale").value = Math.round((state.settings.ui_scale || 1) * 100);
    $("scaleLbl").textContent = `${$("rngScale").value}%`;
    $("rngThreads").max = String(state.system.logical_cores || 16);
    $("rngThreads").value = String(state.settings.custom_threads || 4);
    $("thrLbl").textContent = $("rngThreads").value;
    $("rngRam").value = String(state.settings.ram_limit_mb || 256);
    $("ramLbl").textContent = $("rngRam").value;
    ["packLevel", "rngScale", "rngThreads", "rngRam"].forEach((id) => updateRangeBg($(id)));

    renderVault(state.settings.password_vault || []);
    applyAppearance();
    renderPackSources();
    renderJobs();
    loadFs(drives[0]);
    connectSse();
    bindEvents();
  }

  function bindEvents() {
    // Window controls & drag
    $("btnWinMin").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "minimize" }) });
    $("btnWinMax").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "maximize" }) });
    $("btnWinClose").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "close" }) });
    $("titlebarDrag").addEventListener("mousedown", (e) => {
      if (e.button === 0) api("/api/window", { method: "POST", body: JSON.stringify({ action: "drag" }) });
    });
    document.querySelectorAll(".resize-grip").forEach((g) => {
      g.addEventListener("mousedown", (e) => {
        if (e.button === 0) api("/api/window", { method: "POST", body: JSON.stringify({ action: "resize", arg: g.dataset.resize }) });
      });
    });

    // Navigation
    document.querySelectorAll(".nav-pill").forEach((b) => b.onclick = () => switchView(b.dataset.view));
    $("btnTopOpen").onclick = $("btnOpenArch").onclick = $("btnEmptyOpen").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_archive" }) });
    $("btnEmptyPack").onclick = () => switchView("pack");
    $("btnTopSettings").onclick = openSettings;
    $("btnSettingsClose").onclick = () => { persistSettingsModalSize(); $("settingsBackdrop").classList.add("hidden"); };

    // Click outside to close modals
    ["settingsBackdrop", "updateBackdrop"].forEach((id) => {
      $(id).addEventListener("pointerdown", (e) => {
        if (e.target === $(id)) closeTopModal();
      });
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") closeTopModal();
    });

    // Settings tabs
    document.querySelectorAll("#settingsTabs .tab-btn").forEach((btn) => {
      btn.onclick = () => {
        document.querySelectorAll("#settingsTabs .tab-btn").forEach((x) => x.classList.toggle("active", x === btn));
        document.querySelectorAll(".stab-pane").forEach((p) => p.classList.toggle("hidden", p.id !== `stab-${btn.dataset.tab}`));
      };
    });

    // Explorer actions
    $("expSearch").addEventListener("input", renderArchiveEntries);
    $("btnExtractSmart").onclick = async () => {
      if (!state.archive) return;
      const parent = state.archive.path.replace(/[\\/][^\\/]+$/, "");
      await window.__stormOnExtractDirPicked(state.archive.path, parent);
    };
    $("btnExtractTo").onclick = () => state.archive && api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_extract_dir", arg: state.archive.path }) });
    $("btnTestArch").onclick = async () => {
      if (!state.archive) return;
      await api("/api/test", { method: "POST", body: JSON.stringify({ archive_path: state.archive.path, password: $("expPassword").value || "", profile: state.settings.resource_profile || "balanced" }) });
      switchView("tasks");
    };
    $("btnDelEntry").onclick = async () => {
      if (!state.archive || !state.selectedEntries.size) return;
      try {
        await api("/api/archive/delete", { method: "POST", body: JSON.stringify({ archive_path: state.archive.path, entries: Array.from(state.selectedEntries) }) });
        openArchive(state.archive.path);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnAddEntry").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_files" }) });

    // Pack actions
    $("btnPackAddFiles").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_files" }) });
    $("btnPackAddFolder").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_folder" }) });
    $("btnPackClear").onclick = () => { state.packSources = []; $("packOutPath").value = ""; renderPackSources(); };
    $("btnPickOut").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_output", arg: `archive.${state.curPackFmt}`, arg2: state.curPackFmt }) });
    $("packLevel").oninput = (e) => { $("packLevelLbl").textContent = e.target.value; updateRangeBg(e.target); };
    $("btnFsUp").onclick = () => {
      const p = state.fsPath.replace(/[\\/][^\\/]+[\\/]?$/, "");
      if (p) loadFs(p.length === 2 ? p + "\\" : p);
    };
    $("fsPathInput").onkeydown = (e) => { if (e.key === "Enter") loadFs($("fsPathInput").value); };
    $("btnFsAddSel").onclick = () => {
      if (state.fsSelected.size) window.__stormAddPackSources(Array.from(state.fsSelected));
    };
    $("btnStartPack").onclick = async () => {
      if (!state.packSources.length) return toast("Select files or folders first", "err");
      const outPath = $("packOutPath").value.trim();
      if (!outPath) return toast("Specify output archive path", "err");
      const excludes = ($("packExcludes").value || "").split(",").map((s) => s.trim()).filter(Boolean);
      try {
        await api("/api/pack", {
          method: "POST",
          body: JSON.stringify({
            sources: state.packSources,
            output_path: outPath,
            format: state.curPackFmt,
            level: Number($("packLevel").value),
            method: state.curPackMethod,
            profile: state.curPackProfile,
            custom_threads: Number(state.settings.custom_threads || 0),
            ram_limit_mb: Number(state.settings.ram_limit_mb || 256),
            smart_auto_store: $("chkAutoStore").checked,
            password: $("packPassword").value || "",
            aes256: $("chkAes256").checked,
            encrypt_headers: $("chkEncHdr").checked,
            split_mb: Number($("packSplitMb").value || 0),
            comment: $("packComment").value || "",
            excludes,
          }),
        });
        switchView("tasks");
        toast("Packing started");
      } catch (e) { toast(e.message, "err"); }
    };

    // Jobs actions
    $("btnPauseAll").onclick = () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ action: "pause_all" }) });
    $("btnResumeAll").onclick = () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ action: "resume_all" }) });
    $("btnClearJobs").onclick = () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ action: "clear" }) });

    // Converter & tools
    $("btnStartConvert").onclick = async () => {
      const archives = ($("convPaths").value || "").split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
      const outDir = ($("convOutDir").value || "").trim();
      if (!archives.length || !outDir) return toast("Provide archives and target folder", "err");
      await api("/api/batch/convert", { method: "POST", body: JSON.stringify({ archives, output_dir: outDir, target_format: state.curConvFmt, profile: state.settings.resource_profile || "balanced" }) });
      switchView("tasks");
      toast(`Queued ${archives.length} conversions`);
    };
    $("btnCalcHash").onclick = async () => {
      try {
        const rep = await api("/api/hash", { method: "POST", body: JSON.stringify({ path: $("hashFilePath").value.trim() }) });
        $("hashOutput").textContent = `SIZE:    ${fmtBytes(rep.size)} (${rep.speed_mb_s.toFixed(0)} MB/s)\nCRC32:   ${rep.crc32}\nMD5:     ${rep.md5}\nSHA-1:   ${rep.sha1}\nSHA-256: ${rep.sha256}\nSHA-512: ${rep.sha512}\nBLAKE3:  ${rep.blake3}`;
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnRepairZip").onclick = async () => {
      try {
        const r = await api("/api/repair", { method: "POST", body: JSON.stringify({ source_path: $("repSrcPath").value.trim(), output_path: $("repOutPath").value.trim() }) });
        toast(`Recovered ${r.recovered} entries (skipped ${r.skipped})`);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnSplitNow").onclick = async () => {
      try {
        const r = await api("/api/split", { method: "POST", body: JSON.stringify({ path: $("splitSrcPath").value.trim(), volume_mb: Number($("splitVolMb").value || 100) }) });
        toast(`Created ${r.volumes} volumes`);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnJoinNow").onclick = async () => {
      const p = $("splitSrcPath").value.trim();
      const out = p.replace(/\.001$/i, "");
      try {
        const r = await api("/api/join", { method: "POST", body: JSON.stringify({ path: p, output_path: out }) });
        toast(`Joined ${fmtBytes(r.bytes)}`);
      } catch (e) { toast(e.message, "err"); }
    };

    // Benchmark
    $("btnRunBench").onclick = async () => {
      $("btnRunBench").disabled = true;
      toast("Running live benchmark...");
      try {
        const res = await api("/api/bench", { method: "POST", body: JSON.stringify({ include_external: true }) });
        state.benchRows = res.rows || [];
        renderBenchTable();
        toast("Benchmark completed!");
      } catch (e) { toast(e.message, "err"); }
      $("btnRunBench").disabled = false;
    };

    // Settings controls
    $("rngScale").oninput = (e) => { $("scaleLbl").textContent = `${e.target.value}%`; updateRangeBg(e.target); saveSettingsPatch({ ui_scale: Number(e.target.value) / 100 }); applyAppearance(); };
    $("rngThreads").oninput = (e) => { $("thrLbl").textContent = e.target.value; updateRangeBg(e.target); saveSettingsPatch({ custom_threads: Number(e.target.value) }); };
    $("rngRam").oninput = (e) => { $("ramLbl").textContent = e.target.value; updateRangeBg(e.target); saveSettingsPatch({ ram_limit_mb: Number(e.target.value) }); };
    $("chkCloseToTray").onchange = (e) => saveSettingsPatch({ close_to_tray: e.target.checked });
    $("chkDefAutoStore").onchange = (e) => saveSettingsPatch({ smart_auto_store: e.target.checked });
    $("chkDefSmartExt").onchange = (e) => saveSettingsPatch({ smart_extract: e.target.checked });
    $("chkDefVerify").onchange = (e) => saveSettingsPatch({ verify_after_pack: e.target.checked });
    $("chkDefAes").onchange = (e) => saveSettingsPatch({ aes256_default: e.target.checked });

    $("chkCtxMenu").onchange = async (e) => {
      try {
        await api("/api/shell/context", { method: "POST", body: JSON.stringify({ enabled: e.target.checked }) });
        toast(e.target.checked ? "Explorer context menu enabled" : "Explorer context menu removed");
      } catch (err) { toast(err.message, "err"); }
    };
    $("btnAssocRec").onclick = () => { state.assocSelected = new Set(state.recExts); renderAssocGrid(); };
    $("btnAssocAll").onclick = () => { state.assocSelected = new Set(state.allExts); renderAssocGrid(); };
    $("btnAssocClear").onclick = async () => {
      state.assocSelected.clear();
      renderAssocGrid();
      await api("/api/shell/assoc", { method: "POST", body: JSON.stringify({ extensions: [], clear: true }) });
      toast("Associations cleared");
    };
    $("btnAssocApply").onclick = async () => {
      try {
        const res = await api("/api/shell/assoc", { method: "POST", body: JSON.stringify({ extensions: Array.from(state.assocSelected) }) });
        toast(`Associated ${res.count} formats`);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnVaultAdd").onclick = async () => {
      const label = $("vaultLabel").value.trim(), pw = $("vaultPass").value;
      if (!label || !pw) return;
      const res = await api("/api/vault/add", { method: "POST", body: JSON.stringify({ label, password: pw }) });
      $("vaultLabel").value = ""; $("vaultPass").value = "";
      renderVault(res.vault);
      toast("Password saved with DPAPI");
    };

    // Updates & links
    $("btnCheckUpdates").onclick = async () => {
      try {
        const info = await api("/api/update/check", { method: "POST" });
        window.__stormOnUpdateResult(info);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnLinkSgw").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_url", arg: "https://stormgamesworld.ru/programs?repo=STORM_ARCHIVATOR" }) });
    $("btnLinkGh").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_url", arg: "https://github.com/ReiKatari/STORM_ARCHIVATOR" }) });
    $("btnMirrorSgw").onclick = () => { state.updateMirror = "sgw"; $("btnMirrorSgw").classList.add("primary"); $("btnMirrorGh").classList.remove("primary"); };
    $("btnMirrorGh").onclick = () => { state.updateMirror = "gh"; $("btnMirrorGh").classList.add("primary"); $("btnMirrorSgw").classList.remove("primary"); };
    $("btnUpdLater").onclick = () => $("updateBackdrop").classList.add("hidden");
    $("btnUpdSkip").onclick = () => {
      if (state.updateInfo) saveSettingsPatch({ skipped_version: state.updateInfo.latest_version });
      $("updateBackdrop").classList.add("hidden");
    };
    $("btnUpdInstall").onclick = async () => {
      if (!state.updateInfo) return;
      const url = state.updateMirror === "gh" ? (state.updateInfo.github_download_url || state.updateInfo.download_url) : (state.updateInfo.sgw_download_url || state.updateInfo.download_url);
      const name = state.updateMirror === "gh" ? (state.updateInfo.github_asset_name || state.updateInfo.asset_name) : (state.updateInfo.sgw_asset_name || state.updateInfo.asset_name);
      try {
        toast("Downloading update...");
        await api("/api/update/install", { method: "POST", body: JSON.stringify({ url, asset_name: name, notes: state.updateInfo.notes || "" }) });
      } catch (e) { toast(e.message, "err"); }
    };

    // Expose hook for screenshot/demo seeding
    window.__stormSeedDemo = function (payload) {
      if (payload.benchRows) { state.benchRows = payload.benchRows; renderBenchTable(); }
      if (payload.jobs) { state.jobs = payload.jobs; renderJobs(); }
      if (payload.sources) { state.packSources = payload.sources; renderPackSources(); }
    };
  }

  window.addEventListener("DOMContentLoaded", init);
})();
