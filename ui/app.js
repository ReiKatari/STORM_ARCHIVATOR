/* STORM ARCHIVATOR - Canonical STORM AURORA FLUID UI Controller (Laws 1-60) */
(function () {
  "use strict";

  const THEMES = [
    { id: "midnight",  name: "MIDNIGHT",      swatch: "#141026" },
    { id: "night",     name: "NIGHT",         swatch: "#000000" },
    { id: "dark",      name: "DARK",          swatch: "#141416" },
    { id: "day",       name: "DAY",           swatch: "#F5F7FB" },
    { id: "fantasy",   name: "FANTASY",       swatch: "#281936" },
    { id: "cyberpunk", name: "CYBERPUNK",     swatch: "#171029" },
    { id: "warhammer", name: "WARHAMMER 40K", swatch: "#211E1D" },
    { id: "elemental", name: "ELEMENTAL",     swatch: "#14242B" },
    { id: "storm",     name: "STORM",         swatch: "#182342" },
  ];

  const ACCENTS = [
    "#8b5cf6", "#06b6d4", "#3b82f6", "#6366f1", "#14b8a6", "#10b981", "#84cc16",
    "#f59e0b", "#f97316", "#ef4444", "#f43f5e", "#ec4899", "#e2e8f0",
  ];

  const FONTS = [
    { id: "Inter", label: "Inter Variable" },
    { id: "Plus Jakarta Sans", label: "Plus Jakarta Sans" },
    { id: "Geist", label: "Geist Sans" },
    { id: "Manrope", label: "Manrope" },
    { id: "Outfit", label: "Outfit" },
    { id: "Montserrat", label: "Montserrat" },
    { id: "Rubik", label: "Rubik" },
    { id: "Rajdhani", label: "Rajdhani" },
    { id: "JetBrains Mono", label: "JetBrains Mono" },
    { id: "Cascadia Code", label: "Cascadia Code" },
  ];

  const PACK_FORMATS = ["zip", "7z", "tar.zst", "tar.gz", "tar.xz", "tar.bz2", "tar.lz4", "tar.br", "tar", "asar", "pak", "cab", "ar", "cpio", "iso", "wim", "sfx", "zst", "gz", "xz", "bz2", "lz4", "br"];

  const state = {
    token: "",
    settings: {},
    system: {},
    allExts: [],
    recExts: [],
    formatCatalog: [],
    assocSelected: new Set(),
    archive: null,
    treeMode: true,
    sortCol: "name",
    sortDir: 1,
    archiveDir: "",
    selectedEntries: new Set(),
    packSources: [],
    fsEntries: [],
    fsSelected: new Set(),
    fsPath: "",
    jobs: [],
    benchRows: [],
    telemetry: { cpu_pct: 0, ram_mb: 0 },
    updateInfo: null,
    updateMirror: "sgw",
    curEncoding: "auto",
    curPackFmt: "zip",
    curPackProfile: "balanced",
    curPackMethod: "",
    curConvFmt: "zip",
    curView: "explorer",
    drives: ["C:\\"],
    lastHashReport: null,
  };

  function $(id) { return document.getElementById(id); }
  function t(k) { return (window.STORM_I18N && window.STORM_I18N.t(k)) || k; }

  const LOCALE_MAP = {
    de: "de-DE", en: "en-US", es: "es-ES", fr: "fr-FR", it: "it-IT", "pt-BR": "pt-BR",
    vi: "vi-VN", be: "be-BY", ru: "ru-RU", uk: "uk-UA", ur: "ur-PK", ar: "ar-SA",
    hi: "hi-IN", bn: "bn-BD", ja: "ja-JP", zh: "zh-CN",
  };
  const DOT_DMY_LANGS = new Set(["ru", "be", "uk", "de"]);

  function getActiveLang() {
    const s = state.settings || {};
    if (s.language && s.language !== "auto") return s.language;
    const os = (state.system && state.system.os_language) || (navigator.language || "en").slice(0, 2);
    return LOCALE_MAP[os] ? os : "en";
  }

  function fmtDateTime(raw) {
    if (!raw || raw === "-") return "-";
    const str = String(raw).trim();
    if (!str) return "-";
    let dt = null;
    let m = str.match(/^(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{2}):(\d{2})(?::(\d{2}))?)?/);
    if (m && !str.includes("Z") && !str.includes("+")) {
      dt = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]), Number(m[4] || 0), Number(m[5] || 0), Number(m[6] || 0));
    } else {
      const parsed = new Date(str);
      if (!isNaN(parsed.getTime())) dt = parsed;
    }
    if (!dt || isNaN(dt.getTime())) return str;

    const lang = getActiveLang();
    const pad2 = (n) => String(n).padStart(2, "0");
    if (DOT_DMY_LANGS.has(lang)) {
      return `${pad2(dt.getDate())}.${pad2(dt.getMonth() + 1)}.${dt.getFullYear()} ${pad2(dt.getHours())}:${pad2(dt.getMinutes())}`;
    }
    try {
      const loc = LOCALE_MAP[lang] || navigator.language || "en-US";
      return new Intl.DateTimeFormat(loc, { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" }).format(dt);
    } catch {
      return `${pad2(dt.getDate())}.${pad2(dt.getMonth() + 1)}.${dt.getFullYear()} ${pad2(dt.getHours())}:${pad2(dt.getMinutes())}`;
    }
  }
  function escapeHtml(s) {
    return String(s || "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  }

  function fmtBytes(n) {
    if (!n || n <= 0) return `0 ${t("unit_b")}`;
    const units = [t("unit_b"), t("unit_kb"), t("unit_mb"), t("unit_gb"), t("unit_tb")];
    let i = 0, v = Number(n);
    while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
    return `${v >= 100 || i === 0 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
  }

  function fmtDuration(ms) {
    const s = Math.max(0, Number(ms || 0) / 1000);
    if (s < 60) return `${s.toFixed(s < 10 ? 2 : 1)} ${t("unit_s")}`;
    const m = Math.floor(s / 60);
    const rem = Math.round(s % 60);
    return `${m}:${String(rem).padStart(2, "0")}`;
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
    trig.innerHTML = `<span class="lbl">${escapeHtml(getLabel(curVal))}</span><svg class="chev" width="12" height="12" viewBox="0 0 12 12"><path d="M2 4l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>`;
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
    if (!el) return;
    const min = Number(el.min || 0), max = Number(el.max || 100), val = Number(el.value || 0);
    const pct = ((val - min) / Math.max(1, max - min)) * 100;
    el.style.setProperty("--range-pct", `${pct}%`);
  }

  function profileLabel(id) {
    const k = `prof_${String(id || "balanced").toLowerCase()}`;
    return t(k) !== k ? t(k) : id;
  }

  function rebuildLocalizedDropdowns() {
    const profiles = [
      { value: "turbo", label: t("prof_turbo") },
      { value: "balanced", label: t("prof_balanced") },
      { value: "eco", label: t("prof_eco") },
      { value: "custom", label: t("prof_custom") },
    ];
    const encodings = [
      { value: "auto", label: t("enc_auto") },
      { value: "utf-8", label: t("enc_utf8") },
      { value: "ibm866", label: t("enc_cp866") },
      { value: "windows-1251", label: t("enc_win1251") },
      { value: "shift_jis", label: t("enc_sjis") },
      { value: "gbk", label: t("enc_gbk") },
      { value: "euc-kr", label: t("enc_euckr") },
    ];
    const methods = [
      { value: "", label: t("meth_auto") },
      { value: "store", label: t("meth_store") },
      { value: "deflate", label: t("meth_deflate") },
      { value: "zstd", label: t("meth_zstd") },
      { value: "bzip2", label: t("meth_bzip2") },
      { value: "lzma", label: t("meth_lzma") },
      { value: "xz", label: t("meth_xz") },
    ];
    const postActions = [
      { value: "none", label: t("pq_none") },
      { value: "open_folder", label: t("pq_open_folder") },
      { value: "notify", label: t("pq_notify") },
    ];
    const scaleItems = [
      { value: "1", label: "100%" },
      { value: "0.75", label: "75%" },
      { value: "0.85", label: "85%" },
      { value: "1.15", label: "115%" },
      { value: "1.25", label: "125%" },
      { value: "1.5", label: "150%" },
      { value: "1.75", label: "175%" },
      { value: "2", label: "200%" },
    ];
    mountDropdown("ddEncoding", encodings, state.curEncoding, (v) => {
      state.curEncoding = v;
      if (state.archive) openArchive(state.archive.path, v);
    });
    mountDropdown("ddPackFormat", PACK_FORMATS, state.curPackFmt, (v) => {
      state.curPackFmt = v;
      if ($("packOutPath").value) {
        $("packOutPath").value = $("packOutPath").value.replace(/\.(tar\.\w+|\w+)$/i, `.${v}`);
      }
      renderFooter();
    });
    mountDropdown("ddPackProfile", profiles, state.curPackProfile, (v) => { state.curPackProfile = v; });
    mountDropdown("ddPackMethod", methods, state.curPackMethod, (v) => { state.curPackMethod = v; });
    mountDropdown("ddConvFormat", PACK_FORMATS.slice(0, 12), state.curConvFmt, (v) => { state.curConvFmt = v; });
    mountDropdown("ddDefFormat", PACK_FORMATS.slice(0, 12), state.settings.default_format || "zip", (v) => {
      saveSettingsPatch({ default_format: v });
      renderFooter();
    });
    mountDropdown("ddDefProfile", profiles, state.settings.resource_profile || "balanced", (v) => {
      saveSettingsPatch({ resource_profile: v });
      $("statProfile").textContent = profileLabel(v);
    });
    mountDropdown("ddPostQueue", postActions, state.settings.post_queue_action || "none", (v) => saveSettingsPatch({ post_queue_action: v }));
    const langItems = [{ value: "auto", label: t("lang_auto") }].concat(window.STORM_LANGS.map((l) => ({ value: l.code, label: l.name })));
    mountDropdown("ddLang", langItems, state.settings.language || "auto", (v) => {
      saveSettingsPatch({ language: v });
      applyAppearance();
    });
    const curScale = String(state.settings.ui_scale || 1);
    mountDropdown("ddScale", scaleItems, curScale, (v) => {
      saveSettingsPatch({ ui_scale: Number(v) });
      applyAppearance();
    });
    mountDropdown("ddDrive", state.drives, state.drives[0] || "C:\\", (v) => loadFs(v));
  }

  function renderLevelPresets() {
    const box = $("levelPresets");
    if (!box) return;
    const cur = Number($("packLevel").value);
    const items = [
      { v: 0, k: "preset_store" }, { v: 1, k: "preset_fastest" }, { v: 2, k: "preset_fast" },
      { v: 3, k: "preset_normal" }, { v: 5, k: "preset_max" }, { v: 6, k: "preset_ultra" },
    ];
    box.innerHTML = "";
    items.forEach((it) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = `preset-pill${cur === it.v ? " active" : ""}`;
      b.textContent = t(it.k);
      b.onclick = () => {
        $("packLevel").value = String(it.v);
        $("packLevelLbl").textContent = String(it.v);
        updateRangeBg($("packLevel"));
        renderLevelPresets();
      };
      box.appendChild(b);
    });
  }

  function renderFooter() {
    const active = state.jobs.filter((j) => j.status === "running" || j.status === "paused" || j.status === "queued");
    const busy = active.some((j) => j.status === "running");
    $("liveDot").classList.toggle("busy", busy);
    $("footDot").classList.toggle("busy", busy);
    const stText = busy ? t("status_busy") : t("status_ready");
    $("liveStatusText").textContent = stText;
    $("footState").textContent = stText;
    $("footApp").textContent = `STORM ARCHIVATOR ${state.system.version || "1.2.1"}`;

    let center = `${(state.settings.default_format || "zip").toUpperCase()} (${t("foot_zip_default")})`;
    if (active.length > 0) {
      center = `${t("foot_active_jobs")}: ${active.length}`;
    } else if (state.archive) {
      center = `${state.archive.file_name} | ${state.archive.entry_count} ${t("unit_items")}`;
    }
    $("footContext").textContent = center;

    const ramText = `${Math.round(state.telemetry.ram_mb || 0)} ${t("unit_mb")}`;
    const cpuText = `${(state.telemetry.cpu_pct || 0).toFixed(0)}%`;
    $("statRam").textContent = ramText;
    $("footRam").textContent = `${t("foot_ram")}: ${ramText}`;
    $("footCpu").textContent = `${t("foot_cpu")}: ${cpuText}`;
    $("footMode").textContent = state.system.portable ? t("foot_portable") : t("foot_installed");
    const wr = state.system.detected_winrar ? t("bridge_ok") : t("bridge_no");
    const z7 = state.system.detected_7zip ? t("bridge_ok") : t("bridge_no");
    $("footBridges").textContent = `WinRAR: ${wr} | 7-Zip: ${z7}`;
  }

  function applyAppearance() {
    const s = state.settings;
    document.body.className = `theme-${s.theme || "midnight"}${s.sidebar_collapsed ? " sidebar-collapsed" : ""}`;
    $("btnToggleSidebar")?.classList.toggle("active", Boolean(s.sidebar_collapsed));

    const acc = s.accent || "#8b5cf6";
    document.documentElement.style.setProperty("--accent", acc);
    document.documentElement.style.setProperty("--accent-rgb", hexToRgb(acc));
    const font = s.font || "Inter";
    document.documentElement.style.setProperty("--font-family", `"${font}", "Inter", "Segoe UI", system-ui, sans-serif`);
    document.documentElement.style.setProperty("--ui-scale", String(s.ui_scale || 1));

    const lang = !s.language || s.language === "auto" ? (state.system.os_language || "en") : s.language;
    window.STORM_I18N.setLang(lang);

    $("titlebarText").textContent = `STORM ARCHIVATOR ${state.system.version || "1.2.1"}`;
    $("aboutVersion").textContent = state.system.version || "1.2.1";
    $("aboutSys").textContent = `${state.system.cpu_brand || ""} | ${state.system.logical_cores || 0} ${t("unit_threads")} | ${Math.round((state.system.total_ram_mb || 0) / 1024)} ${t("unit_ram_gb")}`;
    $("statCores").textContent = String(state.system.logical_cores || "-");
    $("statFormats").textContent = `${state.allExts.length}+`;
    $("statProfile").textContent = profileLabel(s.resource_profile || "balanced");

    rebuildLocalizedDropdowns();
    renderLevelPresets();
    renderThemeChips();
    renderAccentDots();
    renderFontPills();
    renderGuide();
    renderArchiveHeaderStats();
    renderArchiveEntries();
    renderFsTable();
    renderPackSources();
    renderJobs();
    renderBenchTable();
    renderVault(state.settings.password_vault || []);
    renderFooter();
  }

  function saveSettingsPatch(patch) {
    Object.assign(state.settings, patch);
    api("/api/settings/save", { method: "POST", body: JSON.stringify(patch) }).catch(() => {});
  }

  function toggleSidebar() {
    const next = !state.settings.sidebar_collapsed;
    saveSettingsPatch({ sidebar_collapsed: next });
    document.body.classList.toggle("sidebar-collapsed", next);
    $("btnToggleSidebar")?.classList.toggle("active", next);
    setTimeout(() => {
      if (state.curView === "tasks") renderJobs();
      else if (state.curView === "benchmark") window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows);
    }, 240);
  }

  function switchView(name) {
    state.curView = name;
    document.querySelectorAll(".nav-pill").forEach((b) => b.classList.toggle("active", b.dataset.view === name));
    document.querySelectorAll(".view-pane").forEach((p) => p.classList.toggle("hidden", p.id !== `view-${name}`));
    if (name === "tasks") {
      renderJobs();
    } else if (name === "benchmark") {
      window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows);
    } else if (name === "guide") {
      renderGuide();
    }
  }
  window.__stormSwitchView = switchView;

  function renderArchiveHeaderStats() {
    if (!state.archive) return;
    const info = state.archive;
    $("expTitle").textContent = info.file_name;
    $("expSub").textContent = info.path;
    $("archFmt").textContent = info.format_display;
    $("archLoadMs").textContent = `${info.load_ms.toFixed(1)} ${t("unit_ms")}`;
    $("archFiles").textContent = String(info.file_count);
    $("archDirs").textContent = `${info.dir_count} ${t("unit_dirs")}`;
    $("archUncomp").textContent = fmtBytes(info.total_uncompressed);
    $("archPacked").textContent = `${fmtBytes(info.total_packed)} ${t("unit_packed")}`;
    $("archRatio").textContent = `${info.ratio.toFixed(1)}%`;
    $("archEnc").textContent = info.encoding_used.toUpperCase();
  }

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
      state.archiveDir = "";
      state.selectedEntries.clear();
      $("expEmpty").classList.add("hidden");
      $("expLoaded").classList.remove("hidden");
      $("expLoaded").style.display = "flex";
      renderArchiveHeaderStats();

      ["btnExtractSmart", "btnExtractTo", "btnTestArch", "btnAnalyzeArch", "btnScanArch", "btnSearchArch", "btnExportList"].forEach((id) => $(id).classList.remove("hidden"));
      ["btnCommentArch", "btnRenameEntry", "btnAddEntry", "btnDelEntry"].forEach((id) => $(id).classList.toggle("hidden", !info.supports_write || info.format !== "zip"));
      renderArchiveEntries();
      renderFooter();
      switchView("explorer");
      toast(`${info.file_name} (${info.entry_count} ${t("unit_items")}, ${info.load_ms.toFixed(1)} ${t("unit_ms")})`);
    } catch (e) {
      toast(e.message, "err");
    }
  }
  window.__stormOpenArchive = openArchive;

  function renderCrumbs() {
    const box = $("expCrumbs");
    if (!box) return;
    box.innerHTML = "";
    if (!state.archive) return;
    const rootBtn = document.createElement("button");
    rootBtn.type = "button";
    rootBtn.className = "crumb-btn";
    rootBtn.textContent = t("crumb_root");
    rootBtn.onclick = () => { state.archiveDir = ""; renderArchiveEntries(); };
    box.appendChild(rootBtn);
    if (!state.archiveDir) return;
    let acc = "";
    state.archiveDir.split("/").filter(Boolean).forEach((seg) => {
      acc += (acc ? "/" : "") + seg;
      const snap = acc;
      const b = document.createElement("button");
      b.type = "button";
      b.className = "crumb-btn";
      b.textContent = seg;
      b.onclick = () => { state.archiveDir = snap; renderArchiveEntries(); };
      box.appendChild(b);
    });
  }

  function renderArchiveEntries() {
    renderCrumbs();
    const body = $("expTableBody");
    if (!body) return;
    body.innerHTML = "";
    if (!state.archive) return;

    // Update sort header indicators
    document.querySelectorAll("#view-explorer th[data-sort]").forEach((th) => {
      const key = th.dataset.sort;
      const base = t(th.dataset.i18n || "") || key.toUpperCase();
      th.textContent = state.sortCol === key ? `${base} ${state.sortDir === 1 ? "▲" : "▼"}` : base;
    });
    const tb = $("btnToggleTree");
    if (tb) tb.textContent = t(state.treeMode ? "btn_flat_view" : "btn_tree_view");

    const q = ($("expSearch").value || "").trim().toLowerCase();
    const prefix = state.archiveDir ? state.archiveDir + "/" : "";
    let rows = [];

    if (!q && state.treeMode) {
      const dirsSeen = new Set();
      state.archive.entries.forEach((e) => {
        if (prefix && !e.path.startsWith(prefix)) return;
        const rest = (prefix ? e.path.slice(prefix.length) : e.path).replace(/^\/+/, "");
        if (!rest) return;
        const slash = rest.indexOf("/");
        if (slash >= 0) {
          const dName = rest.slice(0, slash);
          const dPath = prefix + dName;
          if (!dirsSeen.has(dPath)) {
            dirsSeen.add(dPath);
            rows.push({ is_dir: true, name: dName, path: dPath, size: 0, packed_size: 0, ratio: 0, method: "DIR", modified: "-", crc32: 0, encrypted: false, virtualDir: true });
          }
        } else if (e.is_dir) {
          const dName = rest.replace(/\/+$/, "");
          const dPath = prefix + dName;
          if (dName && !dirsSeen.has(dPath)) {
            dirsSeen.add(dPath);
            rows.push(Object.assign({}, e, { name: dName, path: dPath }));
          }
        } else {
          rows.push(e);
        }
      });
    } else {
      rows = state.archive.entries.filter((e) => {
        if (q) return e.path.toLowerCase().includes(q);
        if (!prefix) return true;
        return e.path.startsWith(prefix);
      });
    }

    const col = state.sortCol || "name";
    const dir = state.sortDir || 1;
    rows.sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      let cmp = 0;
      if (col === "size") cmp = (a.size || 0) - (b.size || 0);
      else if (col === "packed") cmp = (a.packed_size || 0) - (b.packed_size || 0);
      else if (col === "ratio") cmp = (a.ratio || 0) - (b.ratio || 0);
      else if (col === "crc32") cmp = (a.crc32 || 0) - (b.crc32 || 0);
      else if (col === "method") cmp = String(a.method || "").localeCompare(String(b.method || ""));
      else if (col === "modified") cmp = String(a.modified || "").localeCompare(String(b.modified || ""));
      else cmp = String(a.name || a.path || "").localeCompare(String(b.name || b.path || ""));
      return cmp * dir;
    });

    if (!q && state.treeMode && state.archiveDir) {
      const upTr = document.createElement("tr");
      upTr.innerHTML = `<td colspan="7"><span class="cell-name"><strong>..</strong></span></td>`;
      upTr.addEventListener("dblclick", () => {
        const parts = state.archiveDir.split("/").filter(Boolean);
        parts.pop();
        state.archiveDir = parts.join("/");
        renderArchiveEntries();
      });
      upTr.addEventListener("click", () => {
        const parts = state.archiveDir.split("/").filter(Boolean);
        parts.pop();
        state.archiveDir = parts.join("/");
        renderArchiveEntries();
      });
      body.appendChild(upTr);
    }

    const filtered = rows.slice(0, 1500);
    filtered.forEach((e) => {
      const tr = document.createElement("tr");
      if (state.selectedEntries.has(e.path)) tr.classList.add("selected");
      const iconSvg = e.is_dir
        ? `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#f59e0b" stroke-width="2"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>`
        : `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#38bdf8" stroke-width="2"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/></svg>`;
      const lock = e.encrypted ? ` [${t("tag_encrypted")}]` : "";
      tr.innerHTML = `
        <td><span class="cell-name">${iconSvg}<span>${escapeHtml((!q && state.treeMode) ? (e.name || e.path) : e.path)}${escapeHtml(lock)}</span></span></td>
        <td class="mono">${e.is_dir ? "-" : fmtBytes(e.size)}</td>
        <td class="mono">${e.is_dir ? "-" : fmtBytes(e.packed_size)}</td>
        <td class="mono">${e.is_dir || !e.size ? "-" : e.ratio.toFixed(1) + "%"}</td>
        <td><span class="pill-tag">${escapeHtml(e.method)}</span></td>
        <td class="mono tabular">${escapeHtml(fmtDateTime(e.modified))}</td>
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
      tr.addEventListener("dblclick", () => {
        if (e.is_dir) {
          state.archiveDir = e.path.replace(/\/+$/, "");
          renderArchiveEntries();
        }
      });
      body.appendChild(tr);
    });
  }

  async function loadPreview(entryPath) {
    if (!state.archive) return;
    $("previewMeta").textContent = t("preview_loading");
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
        box.textContent = p.content + (p.truncated ? `\n\n... [${t("preview_truncated")}]` : "");
      }
    } catch (e) {
      $("previewMeta").textContent = t("preview_err");
      $("previewBody").textContent = e.message;
    }
  }

  function renderPackSources() {
    const list = $("packSourcesList");
    if (!list) return;
    list.innerHTML = "";
    $("packCount").textContent = String(state.packSources.length);
    if (!state.packSources.length) {
      list.innerHTML = `<div style="color:var(--muted);padding:16px;text-align:center;">${escapeHtml(t("pack_empty_src"))}</div>`;
      return;
    }
    state.packSources.forEach((p, idx) => {
      const row = document.createElement("div");
      row.className = "source-chip";
      row.innerHTML = `<span class="mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(p)}</span><button class="btn-3d sm danger icon-sq" type="button" style="width:26px;height:26px;"><svg viewBox="0 0 12 12"><path d="M2.5 2.5L9.5 9.5M9.5 2.5L2.5 9.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg></button>`;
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

  window.__stormOnAddToArchivePicked = async function (archPath, files) {
    if (!files || !files.length) return;
    try {
      const res = await api("/api/archive/add", { method: "POST", body: JSON.stringify({ archive_path: archPath, entries: files, level: Number(state.settings.default_level || 3) }) });
      toast(`${t("msg_added_entries")}: ${res.added}`);
      openArchive(archPath);
    } catch (e) { toast(e.message, "err"); }
  };

  window.__stormOnFileInputPicked = function (inputId, value) {
    const el = $(inputId);
    if (el) el.value = value;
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
          preserve_timestamps: true,
        }),
      });
      switchView("tasks");
      toast(t("msg_extract_started"));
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

  function renderFsTable() {
    const body = $("fsTableBody");
    if (!body) return;
    body.innerHTML = "";
    (state.fsEntries || []).slice(0, 500).forEach((e) => {
      const tr = document.createElement("tr");
      const prefix = e.is_dir ? `[${t("dir_tag")}] ` : "";
      tr.innerHTML = `<td>${escapeHtml(prefix + e.name)}</td><td class="mono">${e.is_dir ? "-" : fmtBytes(e.size)}</td><td class="mono tabular">${escapeHtml(fmtDateTime(e.modified))}</td>`;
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
  }

  async function loadFs(path) {
    try {
      const data = await api(`/api/fs/list?path=${encodeURIComponent(path || "")}`);
      state.fsPath = data.path;
      state.fsEntries = data.entries || [];
      state.fsSelected.clear();
      $("fsPathInput").value = data.path;
      renderFsTable();
    } catch (e) { toast(e.message, "err"); }
  }

  function jobKindLabel(k) {
    const key = `job_kind_${String(k || "").toLowerCase()}`;
    return t(key) !== key ? t(key) : String(k || "").toUpperCase();
  }
  function jobStatusLabel(s) {
    const key = `job_status_${String(s || "").toLowerCase()}`;
    return t(key) !== key ? t(key) : String(s || "").toUpperCase();
  }

  function renderJobs() {
    const active = state.jobs.filter((j) => j.status === "running" || j.status === "paused" || j.status === "queued");
    const badge = $("activeJobsBadge");
    badge.textContent = String(active.length);
    badge.classList.toggle("hidden", active.length === 0);
    renderFooter();

    const chartSource = active[0] || state.jobs[0];
    const samples = chartSource ? chartSource.speed_history : [];
    const peak = samples.length ? Math.max(...samples.map((s) => s.mb_s || 0)) : 0;
    $("chartPeakLbl").textContent = `${peak.toFixed(0)} ${t("unit_mbs")} ${t("unit_peak")}`;
    if (state.curView === "tasks") {
      window.StormCharts.drawThroughputChart($("speedChart"), samples);
    }

    const list = $("jobsList");
    if (!list) return;
    list.innerHTML = "";
    if (!state.jobs.length) {
      list.innerHTML = `<div class="card" style="text-align:center;color:var(--muted);">${escapeHtml(t("jobs_empty"))}</div>`;
      return;
    }
    state.jobs.forEach((j) => {
      const card = document.createElement("div");
      card.className = "job-card";
      const pct = Math.max(0, Math.min(100, j.progress_pct || 0));
      const btns = [];
      if (j.status === "running") btns.push(`<button class="btn-3d sm" type="button" data-act="pause" data-id="${j.id}">${escapeHtml(t("btn_pause"))}</button>`);
      if (j.status === "paused") btns.push(`<button class="btn-3d sm emerald" type="button" data-act="resume" data-id="${j.id}">${escapeHtml(t("btn_resume"))}</button>`);
      if (j.status === "running" || j.status === "paused" || j.status === "queued") btns.push(`<button class="btn-3d sm danger" type="button" data-act="cancel" data-id="${j.id}">${escapeHtml(t("btn_cancel"))}</button>`);
      if (j.status === "completed" && j.target && j.target !== "CRC32") btns.push(`<button class="btn-3d sm" type="button" data-open="${escapeHtml(j.target)}">${escapeHtml(t("btn_open_folder"))}</button>`);

      const statusClass = j.status === "completed" ? " ok" : (j.status === "failed" ? " err" : (j.status === "paused" ? " warn" : ""));
      card.innerHTML = `
        <div class="job-top">
          <div style="display:flex;align-items:center;gap:8px;min-width:0;">
            <strong style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(j.title)}</strong>
            <span class="pill-tag${statusClass}">${escapeHtml(jobKindLabel(j.kind))} | ${escapeHtml(jobStatusLabel(j.status))}</span>
          </div>
          <div style="display:flex;gap:6px;flex-shrink:0;">${btns.join("")}</div>
        </div>
        <div class="job-bar"><div style="width:${pct.toFixed(1)}%;"></div></div>
        <div class="job-meta mono">
          <span><strong>${pct.toFixed(1)}%</strong></span>
          <span>${escapeHtml(t("job_speed"))}: <strong>${(j.avg_speed_mb_s || j.speed_mb_s || 0).toFixed(1)} ${escapeHtml(t("unit_mbs"))}</strong></span>
          <span>${escapeHtml(t("job_done"))}: <strong>${fmtBytes(j.bytes_done)} / ${fmtBytes(j.bytes_total)}</strong></span>
          <span>${escapeHtml(t("job_out"))}: <strong>${fmtBytes(j.output_size)}</strong></span>
          <span>${escapeHtml(t("job_ratio"))}: <strong>${(j.ratio_pct || 0).toFixed(1)}%</strong></span>
          <span>${escapeHtml(t("job_time"))}: <strong>${fmtDuration(j.elapsed_ms)}</strong></span>
          ${j.eta_ms > 0 ? `<span>${escapeHtml(t("job_eta"))}: <strong>${fmtDuration(j.eta_ms)}</strong></span>` : ""}
          ${j.current_file ? `<span style="max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(t("job_file"))}: ${escapeHtml(j.current_file)}</span>` : ""}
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
    if (!body) return;
    body.innerHTML = "";
    state.benchRows.forEach((r) => {
      const tr = document.createElement("tr");
      const ok = Boolean(r.verified || r.ok);
      tr.innerHTML = `
        <td><strong>${escapeHtml(r.tool)}</strong></td>
        <td><span class="pill-tag">${escapeHtml(r.format)}</span></td>
        <td>${escapeHtml(r.profile)}</td>
        <td class="mono">${Number(r.output_mb || 0).toFixed(2)} ${escapeHtml(t("unit_mb"))}</td>
        <td class="mono">${Number(r.ratio_pct || 0).toFixed(1)}%</td>
        <td class="mono" style="color:var(--emerald);font-weight:700;">${Number(r.pack_mb_s || 0).toFixed(1)} ${escapeHtml(t("unit_mbs"))}</td>
        <td class="mono" style="color:#38bdf8;font-weight:700;">${Number(r.unpack_mb_s || 0).toFixed(1)} ${escapeHtml(t("unit_mbs"))}</td>
        <td style="color:${ok ? "var(--emerald)" : "#f87171"};font-weight:700;">${escapeHtml(ok ? t("ok_label") : t("err_label"))}</td>
      `;
      body.appendChild(tr);
    });
    window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows);
  }

  function renderThemeChips() {
    const grid = $("themeChips");
    if (!grid) return;
    grid.innerHTML = "";
    THEMES.forEach((th) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = `theme-chip${state.settings.theme === th.id ? " active" : ""}`;
      b.innerHTML = `<span class="theme-swatch" style="background:${th.swatch};"></span>${escapeHtml(th.name)}`;
      b.addEventListener("click", () => {
        saveSettingsPatch({ theme: th.id });
        applyAppearance();
      });
      grid.appendChild(b);
    });
  }

  function renderAccentDots() {
    const grid = $("accentDots");
    if (!grid) return;
    grid.innerHTML = "";
    ACCENTS.forEach((hex) => {
      const d = document.createElement("button");
      d.type = "button";
      d.className = `accent-dot${(state.settings.accent || "").toLowerCase() === hex ? " active" : ""}`;
      d.style.background = hex;
      d.title = hex;
      d.addEventListener("click", () => {
        saveSettingsPatch({ accent: hex });
        applyAppearance();
      });
      grid.appendChild(d);
    });
  }

  function renderFontPills() {
    const grid = $("fontPills");
    if (!grid) return;
    grid.innerHTML = "";
    FONTS.forEach((f) => {
      const p = document.createElement("button");
      p.type = "button";
      p.className = `font-pill${(state.settings.font || "Inter") === f.id ? " active" : ""}`;
      p.style.fontFamily = `"${f.id}", "Inter", "Segoe UI", sans-serif`;
      p.textContent = f.label;
      p.addEventListener("click", () => {
        saveSettingsPatch({ font: f.id });
        applyAppearance();
      });
      grid.appendChild(p);
    });
  }

  function renderAssocGrid() {
    const grid = $("assocGrid");
    if (!grid) return;
    const q = ($("assocSearch")?.value || "").trim().toLowerCase();
    grid.innerHTML = "";
    state.allExts
      .filter((ext) => !q || ext.toLowerCase().includes(q))
      .forEach((ext) => {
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

  function renderFormatsMatrix() {
    const grid = $("formatsMatrixGrid");
    if (!grid) return;
    const q = ($("fmtMatrixSearch")?.value || "").trim().toLowerCase();
    grid.innerHTML = "";
    (state.formatCatalog || [])
      .filter((c) => !q || c.label.toLowerCase().includes(q) || c.extensions.some((x) => x.includes(q)))
      .forEach((cat) => {
        const card = document.createElement("div");
        card.className = "card";
        card.style.padding = "10px 12px";
        const rTag = cat.can_read ? `<span class="pill-tag ok">${escapeHtml(t("fmt_read"))}</span>` : "";
        const wTag = cat.can_write ? `<span class="pill-tag ok">${escapeHtml(t("fmt_write"))}</span>` : "";
        const eTag = `<span class="pill-tag">${escapeHtml(cat.engine === "native" ? t("fmt_native") : t("fmt_bridge"))}</span>`;
        card.innerHTML = `
          <div style="display:flex;justify-content:space-between;align-items:center;gap:6px;margin-bottom:6px;">
            <strong style="font-size:12.5px;">${escapeHtml(cat.label)}</strong>
          </div>
          <div style="display:flex;gap:5px;flex-wrap:wrap;margin-bottom:7px;">${rTag}${wTag}${eTag}</div>
          <div class="mono" style="font-size:11px;color:var(--muted);line-height:1.5;">${cat.extensions.map((x) => "." + x).join(" ")}</div>
        `;
        grid.appendChild(card);
      });
  }

  function renderVault(vault) {
    const box = $("vaultList");
    if (!box) return;
    box.innerHTML = "";
    (vault || []).forEach((v) => {
      const row = document.createElement("div");
      row.className = "source-chip";
      row.innerHTML = `<span>${escapeHtml(v.label)}</span><button class="btn-3d sm danger" type="button">${escapeHtml(t("btn_delete"))}</button>`;
      row.querySelector("button").addEventListener("click", async () => {
        const res = await api("/api/vault/delete", { method: "POST", body: JSON.stringify({ id: v.id }) });
        state.settings.password_vault = res.vault;
        renderVault(res.vault);
      });
      box.appendChild(row);
    });
  }

  function renderGuide() {
    const root = $("guideViewRoot");
    if (!root || !window.STORM_GUIDE) return;
    window.STORM_GUIDE.render(root, { t, esc: escapeHtml, switchView, openSettings });
  }

  function renderUpdateNotesHtml(raw) {
    const lines = String(raw || "").split(/\r?\n/).slice(0, 60);
    let html = "";
    let inList = false;
    lines.forEach((l) => {
      const tr = l.trim();
      if (tr.startsWith("###") || tr.startsWith("##") || tr.startsWith("#")) {
        if (inList) { html += "</ul>"; inList = false; }
        html += `<h4>${escapeHtml(tr.replace(/^#+\s*/, ""))}</h4>`;
      } else if (tr.startsWith("- ") || tr.startsWith("* ")) {
        if (!inList) { html += "<ul>"; inList = true; }
        html += `<li>${escapeHtml(tr.slice(2))}</li>`;
      } else if (tr && !tr.startsWith("<details") && !tr.startsWith("</details") && !tr.startsWith("<summary") && tr !== "---") {
        if (inList) { html += "</ul>"; inList = false; }
        html += `<p style="margin-bottom:4px;">${escapeHtml(tr.replace(/^>\s*/, ""))}</p>`;
      }
    });
    if (inList) html += "</ul>";
    return html || `<p>${escapeHtml(raw || "")}</p>`;
  }

  function showUpdateModal(info) {
    state.updateInfo = info;
    $("updCurVer").textContent = info.current_version;
    $("updNewVer").textContent = info.latest_version;
    const mirrorLbl = state.updateMirror === "gh" ? "GitHub" : "STORM GAMES WORLD";
    const sz = state.updateMirror === "gh" ? (info.github_asset_size || info.asset_size) : (info.sgw_asset_size || info.asset_size);
    const chips = [`<span class="storm-upd-chip active">${escapeHtml(mirrorLbl)}</span>`];
    if (sz > 0) chips.push(`<span class="storm-upd-chip tabular">${escapeHtml(fmtBytes(sz))}</span>`);
    if (info.published_at) {
      const fdt = fmtDateTime(info.published_at);
      if (fdt && fdt !== "-") chips.push(`<span class="storm-upd-chip">${escapeHtml(fdt)}</span>`);
    }
    $("updMetaChips").innerHTML = chips.join("");
    $("updNotes").innerHTML = renderUpdateNotesHtml(info.notes || info.title || "");
    $("btnMirrorSgw").disabled = !(info.sgw_download_url || info.download_url);
    $("btnMirrorGh").disabled = !(info.github_download_url || info.download_url);
    $("updateBackdrop").classList.remove("hidden");
  }

  window.__stormOnUpdateAvailable = function (info) {
    if (info && info.has_update && info.latest_version !== state.settings.skipped_version) {
      const pill = $("btnUpdatePill");
      if (pill) {
        pill.textContent = `${info.latest_version}`;
        pill.classList.remove("hidden");
      }
      showUpdateModal(info);
    }
  };
  // Law 56: silent when up to date!
  window.__stormOnUpdateResult = function (info) {
    if (info && info.has_update) showUpdateModal(info);
  };

  function openSettings() {
    const modal = $("settingsModal");
    modal.style.width = `${state.settings.settings_modal_w || 880}px`;
    modal.style.height = `${state.settings.settings_modal_h || 640}px`;
    $("settingsBackdrop").classList.remove("hidden");
    renderAssocGrid();
    renderThemeChips();
    renderAccentDots();
    renderFontPills();
  }

  function closeTopModal() {
    const order = ["exportBackdrop", "searchBackdrop", "renameBackdrop", "commentBackdrop", "analyzeBackdrop", "formatsBackdrop", "updateBackdrop", "settingsBackdrop"];
    for (const id of order) {
      const el = $(id);
      if (el && !el.classList.contains("hidden")) {
        if (id === "settingsBackdrop") persistSettingsModalSize();
        el.classList.add("hidden");
        return true;
      }
    }
    return false;
  }

  function persistSettingsModalSize() {
    const m = $("settingsModal");
    if (!m) return;
    const rect = m.getBoundingClientRect();
    if (rect.width >= 640 && rect.height >= 480) {
      saveSettingsPatch({ settings_modal_w: Math.round(rect.width), settings_modal_h: Math.round(rect.height) });
    }
  }

  function bindModalResize() {
    const modal = $("settingsModal");
    if (!modal) return;
    modal.querySelectorAll(".m-resize").forEach((handle) => {
      handle.addEventListener("pointerdown", (e) => {
        e.preventDefault();
        const dir = handle.dataset.mdir;
        const startX = e.clientX, startY = e.clientY;
        const rect = modal.getBoundingClientRect();
        const onMove = (ev) => {
          const dx = ev.clientX - startX, dy = ev.clientY - startY;
          if (dir.includes("e")) modal.style.width = `${Math.max(640, rect.width + dx)}px`;
          if (dir.includes("w")) modal.style.width = `${Math.max(640, rect.width - dx)}px`;
          if (dir.includes("s")) modal.style.height = `${Math.max(480, rect.height + dy)}px`;
          if (dir.includes("n")) modal.style.height = `${Math.max(480, rect.height - dy)}px`;
        };
        const onUp = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
          persistSettingsModalSize();
        };
        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
      });
    });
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
        } else if (msg.type === "telemetry") {
          state.telemetry = { cpu_pct: msg.cpu_pct || 0, ram_mb: msg.ram_mb || 0 };
          renderFooter();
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
    state.formatCatalog = boot.format_catalog || [];
    state.assocSelected = new Set(state.settings.associated_extensions || state.recExts);
    state.jobs = boot.jobs || [];
    state.drives = boot.drives || ["C:\\"];
    state.telemetry = boot.telemetry || { cpu_pct: 0, ram_mb: 0 };

    state.curPackFmt = state.settings.default_format || "zip";
    state.curPackProfile = state.settings.resource_profile || "balanced";

    const rc = $("recentChips");
    (state.settings.recent_archives || []).slice(0, 6).forEach((rp) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "btn-3d sm";
      b.textContent = rp.split(/[\\/]/).pop();
      b.addEventListener("click", () => openArchive(rp));
      rc.appendChild(b);
    });

    $("chkCloseToTray").checked = state.settings.close_to_tray !== false;
    $("chkDefAutoStore").checked = state.settings.smart_auto_store !== false;
    $("chkDefSmartExt").checked = state.settings.smart_extract !== false;
    $("chkDefVerify").checked = state.settings.verify_after_pack !== false;
    $("chkCtxMenu").checked = Boolean(state.settings.context_menu_enabled);
    $("chkDefAes").checked = state.settings.aes256_default !== false;
    $("rngThreads").max = String(state.system.logical_cores || 16);
    $("rngThreads").value = String(state.settings.custom_threads || 4);
    $("thrLbl").textContent = $("rngThreads").value;
    $("rngRam").value = String(state.settings.ram_limit_mb || 256);
    $("ramLbl").textContent = $("rngRam").value;
    $("rngMaxJobs").value = String(state.settings.max_concurrent_jobs || 2);
    $("maxJobsLbl").textContent = $("rngMaxJobs").value;
    ["packLevel", "rngThreads", "rngRam", "rngMaxJobs"].forEach((id) => updateRangeBg($(id)));

    applyAppearance();
    loadFs(state.drives[0]);
    connectSse();
    bindModalResize();
    bindEvents();
  }

  function bindEvents() {
    $("btnWinMin").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "minimize" }) });
    $("btnWinMax").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "maximize" }) });
    $("btnWinClose").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "close" }) });
    $("btnToggleSidebar").onclick = toggleSidebar;
    if (window.StormCharts && window.StormCharts.observeResize) {
      window.StormCharts.observeResize($("speedChart"), () => { if (state.curView === "tasks") renderJobs(); });
      window.StormCharts.observeResize($("benchChart"), () => { if (state.curView === "benchmark") window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows); });
    }
    $("titlebarDrag").addEventListener("mousedown", (e) => {
      if (e.button === 0) api("/api/window", { method: "POST", body: JSON.stringify({ action: "drag" }) });
    });
    document.querySelectorAll(".resize-grip").forEach((g) => {
      g.addEventListener("mousedown", (e) => {
        if (e.button === 0) api("/api/window", { method: "POST", body: JSON.stringify({ action: "resize", arg: g.dataset.resize }) });
      });
    });

    document.querySelectorAll(".nav-pill").forEach((b) => b.onclick = () => switchView(b.dataset.view));
    $("btnTopOpen").onclick = $("btnOpenArch").onclick = $("btnEmptyOpen").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_archive" }) });
    $("btnEmptyPack").onclick = () => switchView("pack");
    $("btnTopFormats").onclick = $("btnEmptyFormats").onclick = $("btnShowMatrix").onclick = () => {
      renderFormatsMatrix();
      $("formatsBackdrop").classList.remove("hidden");
    };
    $("btnFormatsClose").onclick = () => $("formatsBackdrop").classList.add("hidden");
    $("fmtMatrixSearch").oninput = renderFormatsMatrix;
    $("assocSearch").oninput = renderAssocGrid;
    $("btnTopSettings").onclick = openSettings;
    $("btnOpenGuide").onclick = () => switchView("guide");
    $("btnToggleTree").onclick = () => { state.treeMode = !state.treeMode; state.archiveDir = ""; renderArchiveEntries(); };
    document.querySelectorAll("#view-explorer th[data-sort]").forEach((th) => {
      th.onclick = () => {
        const key = th.dataset.sort;
        if (state.sortCol === key) state.sortDir *= -1;
        else { state.sortCol = key; state.sortDir = 1; }
        renderArchiveEntries();
      };
    });
    $("btnSearchArch").onclick = () => {
      if (!state.archive) return;
      $("archSrchBody").innerHTML = "";
      $("archSrchMeta").textContent = "";
      $("searchBackdrop").classList.remove("hidden");
      setTimeout(() => $("archSrchQuery").focus(), 50);
    };
    $("btnSearchClose").onclick = () => $("searchBackdrop").classList.add("hidden");
    const runArchSearch = async () => {
      if (!state.archive) return;
      const q = $("archSrchQuery").value.trim();
      if (!q) return;
      $("archSrchMeta").textContent = t("preview_loading");
      try {
        const rep = await api("/api/archive/search", {
          method: "POST",
          body: JSON.stringify({
            path: state.archive.path,
            query: q,
            case_sensitive: $("chkSrchCase").checked,
            search_content: $("chkSrchContent").checked,
            ext_filter: $("archSrchExt").value.trim(),
            password: $("expPassword").value || "",
            max_hits: 200,
          }),
        });
        $("archSrchMeta").textContent = `${rep.hits.length} / ${rep.scanned_files} (${rep.elapsed_ms.toFixed(1)} ${t("unit_ms")})`;
        const tb = $("archSrchBody");
        tb.innerHTML = "";
        rep.hits.forEach((h) => {
          const tr = document.createElement("tr");
          const badge = h.match_kind === "content" ? `<span class="pill-tag ok">L${h.line}</span>` : `<span class="pill-tag">${escapeHtml(t("srch_name"))}</span>`;
          tr.innerHTML = `<td>${badge}</td><td class="mono">${escapeHtml(h.path)}</td><td class="mono" style="font-size:11px;color:var(--muted);">${escapeHtml(h.snippet || fmtBytes(h.size))}</td>`;
          tr.style.cursor = "pointer";
          tr.onclick = () => {
            $("searchBackdrop").classList.add("hidden");
            state.selectedEntries.clear();
            state.selectedEntries.add(h.path);
            renderArchiveEntries();
            loadPreview(h.path);
          };
          tb.appendChild(tr);
        });
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnRunArchSearch").onclick = runArchSearch;
    $("archSrchQuery").onkeydown = (e) => { if (e.key === "Enter") runArchSearch(); };

    const downloadBlob = (filename, mime, content) => {
      const blob = new Blob([content], { type: mime });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url; link.download = filename;
      document.body.appendChild(link); link.click(); link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    };
    $("btnExportList").onclick = () => state.archive && $("exportBackdrop").classList.remove("hidden");
    $("btnExportClose").onclick = () => $("exportBackdrop").classList.add("hidden");
    $("btnExpCsv").onclick = () => {
      if (!state.archive) return;
      const escCsv = (s) => '"' + String(s ?? "").replace(/"/g, '""') + '"';
      const lines = ["path,size,packed_size,ratio,method,modified,crc32"];
      state.archive.entries.forEach((e) => lines.push([escCsv(e.path), e.size, e.packed_size, e.ratio.toFixed(2), escCsv(e.method), escCsv(fmtDateTime(e.modified)), e.crc32 ? e.crc32.toString(16).toUpperCase().padStart(8, "0") : ""].join(",")));
      downloadBlob(`${state.archive.file_name}.csv`, "text/csv;charset=utf-8", lines.join("\n"));
      $("exportBackdrop").classList.add("hidden"); toast(t("msg_exported"));
    };
    $("btnExpJson").onclick = () => {
      if (!state.archive) return;
      downloadBlob(`${state.archive.file_name}.json`, "application/json;charset=utf-8", JSON.stringify(state.archive.entries, null, 2));
      $("exportBackdrop").classList.add("hidden"); toast(t("msg_exported"));
    };
    $("btnExpTxt").onclick = () => {
      if (!state.archive) return;
      const lines = state.archive.entries.map((e) => `${e.is_dir ? "[DIR]" : fmtBytes(e.size).padStart(10)}  ${e.path}`);
      downloadBlob(`${state.archive.file_name}.txt`, "text/plain;charset=utf-8", lines.join("\n"));
      $("exportBackdrop").classList.add("hidden"); toast(t("msg_exported"));
    };
    $("btnUpdatePill").onclick = () => { if (state.updateInfo) showUpdateModal(state.updateInfo); };
    $("btnSettingsClose").onclick = () => { persistSettingsModalSize(); $("settingsBackdrop").classList.add("hidden"); };

    ["settingsBackdrop", "updateBackdrop", "formatsBackdrop", "analyzeBackdrop", "commentBackdrop", "renameBackdrop", "searchBackdrop", "exportBackdrop"].forEach((id) => {
      $(id).addEventListener("pointerdown", (e) => {
        if (e.target === $(id)) closeTopModal();
      });
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") closeTopModal();
      else if (e.key === "F1") { e.preventDefault(); switchView("guide"); }
      else if (e.ctrlKey && e.key.toLowerCase() === "b") { e.preventDefault(); toggleSidebar(); }
      else if (e.ctrlKey && e.key.toLowerCase() === "f" && state.curView === "explorer" && state.archive) { e.preventDefault(); $("btnSearchArch").click(); }
      else if (e.key === "F2" && state.curView === "explorer" && state.archive && state.selectedEntries.size === 1) {
        $("btnRenameEntry").click();
      } else if (state.curView === "guide" && window.STORM_GUIDE && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        window.STORM_GUIDE.step(e.key === "ArrowRight" ? 1 : -1, { t, esc: escapeHtml, switchView, openSettings });
      }
    });

    document.querySelectorAll("#settingsTabs .modal-tab").forEach((btn) => {
      btn.onclick = () => {
        document.querySelectorAll("#settingsTabs .modal-tab").forEach((x) => x.classList.toggle("active", x === btn));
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
        const res = await api("/api/archive/delete", { method: "POST", body: JSON.stringify({ archive_path: state.archive.path, entries: Array.from(state.selectedEntries) }) });
        toast(`${t("msg_deleted_entries")}: ${res.removed}`);
        openArchive(state.archive.path);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnAddEntry").onclick = () => {
      if (!state.archive) return;
      api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_add_to_archive", arg: state.archive.path }) });
    };
    $("btnCommentArch").onclick = () => {
      if (!state.archive) return;
      $("commentText").value = state.archive.comment || "";
      $("commentBackdrop").classList.remove("hidden");
    };
    $("btnCommentClose").onclick = () => $("commentBackdrop").classList.add("hidden");
    $("btnCommentSave").onclick = async () => {
      if (!state.archive) return;
      try {
        await api("/api/archive/comment", { method: "POST", body: JSON.stringify({ archive_path: state.archive.path, comment: $("commentText").value }) });
        $("commentBackdrop").classList.add("hidden");
        toast(t("msg_comment_saved"));
        openArchive(state.archive.path);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnRenameEntry").onclick = () => {
      if (!state.archive || state.selectedEntries.size !== 1) return;
      const [old] = Array.from(state.selectedEntries);
      $("renameInput").value = old;
      $("renameBackdrop").classList.remove("hidden");
    };
    $("btnRenameClose").onclick = () => $("renameBackdrop").classList.add("hidden");
    $("btnRenameSave").onclick = async () => {
      if (!state.archive || state.selectedEntries.size !== 1) return;
      const [oldName] = Array.from(state.selectedEntries);
      try {
        await api("/api/archive/rename", { method: "POST", body: JSON.stringify({ archive_path: state.archive.path, old_name: oldName, new_name: $("renameInput").value.trim() }) });
        $("renameBackdrop").classList.add("hidden");
        toast(t("msg_renamed"));
        openArchive(state.archive.path);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnAnalyzeArch").onclick = async () => {
      if (!state.archive) return;
      try {
        const rep = await api("/api/archive/analyze", { method: "POST", body: JSON.stringify({ path: state.archive.path, password: $("expPassword").value || "" }) });
        const extRows = rep.by_extension.map((x) => `<tr><td class="mono">${escapeHtml(x.ext)}</td><td class="mono">${x.count}</td><td class="mono">${fmtBytes(x.size)}</td><td class="mono">${x.ratio_pct.toFixed(1)}%</td></tr>`).join("");
        const topRows = rep.top_files.map(([p, sz, pk]) => `<tr><td class="mono">${escapeHtml(p)}</td><td class="mono">${fmtBytes(sz)}</td><td class="mono">${fmtBytes(pk)}</td></tr>`).join("");
        const dupHtml = rep.duplicates.length
          ? rep.duplicates.map((d) => `<div class="source-chip"><span class="mono">${escapeHtml(d.paths.join(" = "))}</span><span class="pill-tag warn">${escapeHtml(t("an_wasted"))}: ${fmtBytes(d.wasted_bytes)}</span></div>`).join("")
          : `<div style="color:var(--muted);font-size:12px;">${escapeHtml(t("an_no_dups"))}</div>`;
        $("analyzeBody").innerHTML = `
          <div class="stats-row" style="grid-template-columns:repeat(3,1fr);">
            <div class="stat-card"><span class="stat-label">${escapeHtml(t("stat_unpacked"))}</span><span class="stat-val tabular">${fmtBytes(rep.total_size)}</span></div>
            <div class="stat-card"><span class="stat-label">${escapeHtml(t("col_packed"))}</span><span class="stat-val tabular">${fmtBytes(rep.total_packed)}</span></div>
            <div class="stat-card"><span class="stat-label">${escapeHtml(t("an_saved"))}</span><span class="stat-val tabular" style="color:var(--emerald);">${fmtBytes(Math.max(0, rep.saved_bytes))}</span></div>
          </div>
          <strong>${escapeHtml(t("an_by_ext"))}</strong>
          <div class="table-wrap" style="max-height:170px;"><table class="storm-table"><thead><tr><th>${escapeHtml(t("an_ext"))}</th><th>${escapeHtml(t("an_count"))}</th><th>${escapeHtml(t("col_size"))}</th><th>${escapeHtml(t("col_ratio"))}</th></tr></thead><tbody>${extRows}</tbody></table></div>
          <strong>${escapeHtml(t("an_top_files"))}</strong>
          <div class="table-wrap" style="max-height:150px;"><table class="storm-table"><thead><tr><th>${escapeHtml(t("col_name"))}</th><th>${escapeHtml(t("col_size"))}</th><th>${escapeHtml(t("col_packed"))}</th></tr></thead><tbody>${topRows}</tbody></table></div>
          <strong>${escapeHtml(t("an_duplicates"))}</strong>
          <div style="display:flex;flex-direction:column;gap:6px;">${dupHtml}</div>
        `;
        $("analyzeBackdrop").classList.remove("hidden");
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnAnalyzeClose").onclick = () => $("analyzeBackdrop").classList.add("hidden");
    $("btnScanArch").onclick = async () => {
      if (!state.archive) return;
      try {
        const r = await api("/api/archive/scan", { method: "POST", body: JSON.stringify({ path: state.archive.path }) });
        if (r.status === "clean") toast(t("msg_av_clean"));
        else if (r.status === "threat") toast(t("msg_av_threat"), "err");
        else toast(`${t("msg_av_unavail")}: ${r.details || ""}`, "err");
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnTryVault").onclick = async () => {
      if (!state.archive) return;
      try {
        const r = await api("/api/archive/unlock-vault", { method: "POST", body: JSON.stringify({ path: state.archive.path }) });
        state.archive = r.archive;
        renderArchiveHeaderStats();
        renderArchiveEntries();
        toast(`${t("msg_vault_matched")}: ${r.matched_label}`);
      } catch { toast(t("msg_vault_none"), "err"); }
    };

    // Pack actions
    $("btnPackAddFiles").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_files" }) });
    $("btnPackAddFolder").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_folder" }) });
    $("btnPackClear").onclick = () => { state.packSources = []; $("packOutPath").value = ""; renderPackSources(); };
    $("btnPickOut").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_output", arg: `archive.${state.curPackFmt}`, arg2: state.curPackFmt }) });
    $("packLevel").oninput = (e) => { $("packLevelLbl").textContent = e.target.value; updateRangeBg(e.target); renderLevelPresets(); };
    $("btnGenPass").onclick = () => {
      const chars = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%&*-_";
      const arr = new Uint8Array(20);
      crypto.getRandomValues(arr);
      const pw = Array.from(arr, (b) => chars[b % chars.length]).join("");
      $("packPassword").value = pw;
      navigator.clipboard?.writeText(pw).catch(() => {});
      toast(t("msg_pass_gen"));
    };
    $("btnFsUp").onclick = () => {
      const p = state.fsPath.replace(/[\\/][^\\/]+[\\/]?$/, "");
      if (p) loadFs(p.length === 2 ? p + "\\" : p);
    };
    $("fsPathInput").onkeydown = (e) => { if (e.key === "Enter") loadFs($("fsPathInput").value); };
    $("btnFsAddSel").onclick = () => {
      if (state.fsSelected.size) window.__stormAddPackSources(Array.from(state.fsSelected));
    };
    $("btnStartPack").onclick = async () => {
      if (!state.packSources.length) return toast(t("msg_select_src"), "err");
      const outPath = $("packOutPath").value.trim();
      if (!outPath) return toast(t("msg_need_out"), "err");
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
            solid: $("chkSolid").checked,
            split_mb: Number($("packSplitMb").value || 0),
            comment: $("packComment").value || "",
            excludes,
            delete_sources_after: $("chkDelSrc").checked,
            verify_after_pack: $("chkVerifyAfter").checked,
            sfx: $("chkSfx").checked,
            separate_archives: $("chkSeparate").checked,
          }),
        });
        switchView("tasks");
        toast(t("msg_pack_started"));
      } catch (e) { toast(e.message, "err"); }
    };

    // File pickers for Tools / Converter
    const bindPick = (btnId, targetId) => {
      const b = $(btnId);
      if (b) b.onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_file_for", arg: targetId }) });
    };
    bindPick("btnPickConvFiles", "convPaths");
    bindPick("btnPickConvOut", "convOutDir");
    bindPick("btnPickHash", "hashFilePath");
    bindPick("btnPickRepSrc", "repSrcPath");
    bindPick("btnPickSplit", "splitSrcPath");
    bindPick("btnPickCmpA", "cmpPathA");
    bindPick("btnPickCmpB", "cmpPathB");
    bindPick("btnPickBatchExt", "batchExtPaths");
    bindPick("btnPickBatchExtOut", "batchExtOutDir");
    $("btnStartBatchExt").onclick = async () => {
      const archives = ($("batchExtPaths").value || "").split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
      const destDir = ($("batchExtOutDir").value || "").trim();
      if (!archives.length || !destDir) return toast(t("msg_conv_need"), "err");
      await api("/api/batch/extract", {
        method: "POST",
        body: JSON.stringify({
          archives,
          dest_dir: destDir,
          smart_extract: $("chkBatchSmart").checked,
          auto_vault: $("chkBatchVault").checked,
          delete_after: $("chkBatchDel").checked,
          profile: state.settings.resource_profile || "balanced",
        }),
      });
      switchView("tasks");
      toast(`${t("msg_batch_ext_queued")}: ${archives.length}`);
    };

    $("btnPauseAll").onclick = () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ action: "pause_all" }) });
    $("btnResumeAll").onclick = () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ action: "resume_all" }) });
    $("btnClearJobs").onclick = () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ action: "clear" }) });

    $("btnStartConvert").onclick = async () => {
      const archives = ($("convPaths").value || "").split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
      const outDir = ($("convOutDir").value || "").trim();
      if (!archives.length || !outDir) return toast(t("msg_conv_need"), "err");
      await api("/api/batch/convert", { method: "POST", body: JSON.stringify({ archives, output_dir: outDir, target_format: state.curConvFmt, profile: state.settings.resource_profile || "balanced" }) });
      switchView("tasks");
      toast(`${t("msg_conv_queued")}: ${archives.length}`);
    };
    $("btnCalcHash").onclick = async () => {
      try {
        const rep = await api("/api/hash", { method: "POST", body: JSON.stringify({ path: $("hashFilePath").value.trim() }) });
        state.lastHashReport = rep;
        const txt = `${t("col_size")}: ${fmtBytes(rep.size)} (${rep.speed_mb_s.toFixed(0)} ${t("unit_mbs")})\nCRC32:   ${rep.crc32}\nMD5:     ${rep.md5}\nSHA-1:   ${rep.sha1}\nSHA-256: ${rep.sha256}\nSHA-512: ${rep.sha512}\nBLAKE3:  ${rep.blake3}`;
        $("hashOutput").textContent = txt;
        const verify = ($("hashVerifyVal").value || "").trim().toLowerCase();
        const badgeBox = $("hashVerifyStatus");
        if (verify) {
          const pairs = [["CRC32", rep.crc32], ["MD5", rep.md5], ["SHA-1", rep.sha1], ["SHA-256", rep.sha256], ["SHA-512", rep.sha512], ["BLAKE3", rep.blake3]];
          const matched = pairs.find(([, h]) => h.toLowerCase() === verify);
          if (badgeBox) badgeBox.innerHTML = matched ? `<span class="hash-badge ok">${escapeHtml(t("msg_hash_match"))} (${matched[0]})</span>` : `<span class="hash-badge err">${escapeHtml(t("msg_hash_mismatch"))}</span>`;
          toast(matched ? `${t("msg_hash_match")} (${matched[0]})` : t("msg_hash_mismatch"), matched ? "ok" : "err");
        } else if (badgeBox) { badgeBox.innerHTML = ""; }
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnCopyHash").onclick = () => {
      const txt = $("hashOutput").textContent;
      if (txt && txt !== "-") {
        navigator.clipboard?.writeText(txt).catch(() => {});
        toast(t("msg_copied"));
      }
    };
    $("btnRepairZip").onclick = async () => {
      try {
        const r = await api("/api/repair", { method: "POST", body: JSON.stringify({ source_path: $("repSrcPath").value.trim(), output_path: $("repOutPath").value.trim() }) });
        toast(`${t("msg_repaired")}: ${r.recovered}`);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnSplitNow").onclick = async () => {
      try {
        const r = await api("/api/split", { method: "POST", body: JSON.stringify({ path: $("splitSrcPath").value.trim(), volume_mb: Number($("splitVolMb").value || 100) }) });
        toast(`${t("msg_split_done")}: ${r.volumes}`);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnJoinNow").onclick = async () => {
      const p = $("splitSrcPath").value.trim();
      const out = p.replace(/\.001$/i, "");
      try {
        const r = await api("/api/join", { method: "POST", body: JSON.stringify({ path: p, output_path: out }) });
        toast(`${t("msg_join_done")}: ${fmtBytes(r.bytes)}`);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnCompareArch").onclick = async () => {
      const pa = $("cmpPathA").value.trim(), pb = $("cmpPathB").value.trim();
      if (!pa || !pb) return;
      try {
        const rep = await api("/api/archive/compare", { method: "POST", body: JSON.stringify({ path_a: pa, path_b: pb }) });
        $("cmpSummary").textContent = `${t("diff_summary")}: +${rep.added.length} / -${rep.removed.length} / ~${rep.modified.length} / =${rep.identical_count}`;
        const rows = [].concat(
          rep.added.map((x) => ({ cls: "ok", lbl: t("diff_added"), x })),
          rep.removed.map((x) => ({ cls: "err", lbl: t("diff_removed"), x })),
          rep.modified.map((x) => ({ cls: "warn", lbl: t("diff_modified"), x }))
        );
        $("cmpTableBody").innerHTML = rows.map(({ cls, lbl, x }) => `
          <tr><td><span class="pill-tag ${cls}">${escapeHtml(lbl)}</span></td><td class="mono">${escapeHtml(x.path)}</td><td class="mono">${x.size_a ? fmtBytes(x.size_a) : "-"}</td><td class="mono">${x.size_b ? fmtBytes(x.size_b) : "-"}</td></tr>
        `).join("");
      } catch (e) { toast(e.message, "err"); }
    };

    $("btnRunBench").onclick = async () => {
      $("btnRunBench").disabled = true;
      toast(t("msg_bench_running"));
      try {
        const res = await api("/api/bench", { method: "POST", body: JSON.stringify({ include_external: true }) });
        state.benchRows = res.rows || [];
        renderBenchTable();
        toast(t("msg_bench_done"));
      } catch (e) { toast(e.message, "err"); }
      $("btnRunBench").disabled = false;
    };

    $("rngThreads").oninput = (e) => { $("thrLbl").textContent = e.target.value; updateRangeBg(e.target); saveSettingsPatch({ custom_threads: Number(e.target.value) }); };
    $("rngRam").oninput = (e) => { $("ramLbl").textContent = e.target.value; updateRangeBg(e.target); saveSettingsPatch({ ram_limit_mb: Number(e.target.value) }); };
    $("rngMaxJobs").oninput = (e) => { $("maxJobsLbl").textContent = e.target.value; updateRangeBg(e.target); saveSettingsPatch({ max_concurrent_jobs: Number(e.target.value) }); };
    $("chkCloseToTray").onchange = (e) => saveSettingsPatch({ close_to_tray: e.target.checked });
    $("chkDefAutoStore").onchange = (e) => saveSettingsPatch({ smart_auto_store: e.target.checked });
    $("chkDefSmartExt").onchange = (e) => saveSettingsPatch({ smart_extract: e.target.checked });
    $("chkDefVerify").onchange = (e) => saveSettingsPatch({ verify_after_pack: e.target.checked });
    $("chkDefAes").onchange = (e) => saveSettingsPatch({ aes256_default: e.target.checked });

    $("chkCtxMenu").onchange = async (e) => {
      try {
        await api("/api/shell/context", { method: "POST", body: JSON.stringify({ enabled: e.target.checked }) });
        toast(e.target.checked ? t("msg_ctx_on") : t("msg_ctx_off"));
      } catch (err) { toast(err.message, "err"); }
    };
    $("btnAssocRec").onclick = () => { state.assocSelected = new Set(state.recExts); renderAssocGrid(); };
    $("btnAssocAll").onclick = () => { state.assocSelected = new Set(state.allExts); renderAssocGrid(); };
    $("btnAssocClear").onclick = async () => {
      state.assocSelected.clear();
      renderAssocGrid();
      await api("/api/shell/assoc", { method: "POST", body: JSON.stringify({ extensions: [], clear: true }) });
      toast(t("msg_assoc_cleared"));
    };
    $("btnAssocApply").onclick = async () => {
      try {
        const res = await api("/api/shell/assoc", { method: "POST", body: JSON.stringify({ extensions: Array.from(state.assocSelected) }) });
        toast(`${t("msg_assoc_applied")}: ${res.count}`);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnVaultAdd").onclick = async () => {
      const label = $("vaultLabel").value.trim(), pw = $("vaultPass").value;
      if (!label || !pw) return;
      const res = await api("/api/vault/add", { method: "POST", body: JSON.stringify({ label, password: pw }) });
      $("vaultLabel").value = ""; $("vaultPass").value = "";
      state.settings.password_vault = res.vault;
      renderVault(res.vault);
      toast(t("msg_vault_saved"));
    };

    $("btnCheckUpdates").onclick = async () => {
      try {
        const info = await api("/api/update/check", { method: "POST" });
        window.__stormOnUpdateResult(info);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnLinkSgw").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_url", arg: "https://stormgamesworld.ru/programs?repo=STORM_ARCHIVATOR" }) });
    $("btnLinkGh").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_url", arg: "https://github.com/ReiKatari/STORM_ARCHIVATOR" }) });
    $("btnMirrorSgw").onclick = () => { state.updateMirror = "sgw"; $("btnMirrorSgw").classList.add("active"); $("btnMirrorGh").classList.remove("active"); if (state.updateInfo) showUpdateModal(state.updateInfo); };
    $("btnMirrorGh").onclick = () => { state.updateMirror = "gh"; $("btnMirrorGh").classList.add("active"); $("btnMirrorSgw").classList.remove("active"); if (state.updateInfo) showUpdateModal(state.updateInfo); };
    $("btnUpdLater").onclick = () => $("updateBackdrop").classList.add("hidden");
    $("btnUpdSkip").onclick = () => {
      if (state.updateInfo) saveSettingsPatch({ skipped_version: state.updateInfo.latest_version });
      $("updateBackdrop").classList.add("hidden");
    };
    $("btnUpdOpenRel").onclick = () => {
      if (!state.updateInfo) return;
      const url = state.updateMirror === "gh" ? state.updateInfo.github_release_url : state.updateInfo.sgw_release_url;
      if (url) api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_url", arg: url }) });
    };
    $("btnUpdInstall").onclick = async () => {
      if (!state.updateInfo) return;
      const url = state.updateMirror === "gh" ? (state.updateInfo.github_download_url || state.updateInfo.download_url) : (state.updateInfo.sgw_download_url || state.updateInfo.download_url);
      const name = state.updateMirror === "gh" ? (state.updateInfo.github_asset_name || state.updateInfo.asset_name) : (state.updateInfo.sgw_asset_name || state.updateInfo.asset_name);
      try {
        $("updProgWrap").classList.remove("hidden");
        $("updProgBar").style.width = "40%";
        $("updProgTxt").textContent = t("upd_downloading");
        await api("/api/update/install", { method: "POST", body: JSON.stringify({ url, asset_name: name, notes: state.updateInfo.notes || "" }) });
      } catch (e) { toast(e.message, "err"); }
    };

    window.__stormSeedDemo = function (payload) {
      if (payload.benchRows) { state.benchRows = payload.benchRows; renderBenchTable(); }
      if (payload.jobs) { state.jobs = payload.jobs; renderJobs(); }
      if (payload.sources) { state.packSources = payload.sources; renderPackSources(); }
      if (payload.language) { state.settings.language = payload.language; applyAppearance(); }
      if (payload.openSettings) openSettings();
    };
  }

  window.addEventListener("DOMContentLoaded", init);
})();
