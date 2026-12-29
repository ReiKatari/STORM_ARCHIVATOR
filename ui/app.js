/* STORM ARCHIVATOR - STORM HYPERION 2026 (3.0.0) UI Controller (Laws 1-76) */
(function () {
  "use strict";

  // Immediate Wry IPC + DEF-014/DEF-015 Window Controls & Snap Overlay Sync (runs BEFORE async init)
  let lastMaxBtnRectFp = "";
  let compactMode = false;
  let isFullscreen = false;

  function sendIpc(cmd, payload = {}) {
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      try {
        window.ipc.postMessage(JSON.stringify({ cmd, ...payload }));
        return;
      } catch {}
    }
    const actionMap = {
      window_minimize: { action: "minimize" },
      window_toggle_maximize: { action: "maximize" },
      window_request_close: { action: "close" },
      confirm_exit: { action: "exit" },
      window_drag: { action: "drag" },
      window_resize: { action: "resize", arg: String(payload.direction || payload.arg || "") },
      window_toggle_compact: { action: "toggle_compact", arg: payload.compact ? "1" : "0" },
    };
    const mapped = actionMap[cmd];
    if (!mapped) return;
    if (typeof state === "undefined" || !state || !state.token) return;
    const headers = { "Content-Type": "application/json", "X-Storm-Token": state.token };
    fetch("/api/window", { method: "POST", headers, body: JSON.stringify(mapped) }).catch(() => {});
  }

  function trSafe(key, fallback) {
    const raw = window.STORM_I18N && typeof window.STORM_I18N.t === "function" ? window.STORM_I18N.t(key) : "";
    if (raw && raw !== key) return raw;
    return fallback || key;
  }

  function hasAnyOpenOverlay() {
    if (document.querySelector(".modal-backdrop:not(.hidden)")) return true;
    if (document.getElementById("stormSelectPortal")) return true;
    const dropEl = document.getElementById("dropOverlay");
    if (dropEl && !dropEl.classList.contains("hidden")) return true;
    return false;
  }

  function syncWinMaxSnapRect(force) {
    const btn = document.getElementById("btnWinMax");
    if (!btn) return;
    const modalOpen = hasAnyOpenOverlay();
    document.body.setAttribute("data-modal-open", modalOpen ? "1" : "0");
    const tb = document.getElementById("titlebar") || document.querySelector(".titlebar");
    const tbRect = tb ? tb.getBoundingClientRect() : null;
    const ratio = tbRect && tbRect.width > 0 ? (window.innerWidth / tbRect.width) : 1;
    const effZoom = Math.abs(ratio - 1) > 0.015 ? ratio : 1;
    const dpr = window.devicePixelRatio || 1;
    const k = effZoom * dpr;
    const r = btn.getBoundingClientRect();
    const visible = !modalOpen && r.width > 4 && r.height > 4 && getComputedStyle(btn).visibility !== "hidden";
    const payload = {
      visible,
      x: Math.round(r.left * k),
      y: Math.round(r.top * k),
      w: Math.round(r.width * k),
      h: Math.round(r.height * k),
    };
    const fp = `${payload.visible ? 1 : 0}|${payload.x},${payload.y},${payload.w},${payload.h}`;
    if (!force && fp === lastMaxBtnRectFp) return;
    lastMaxBtnRectFp = fp;
    sendIpc("set_max_btn_rect", payload);
  }

  window.__stormSnapMaxState = function (snapState) {
    const btn = document.getElementById("btnWinMax");
    if (!btn) return;
    btn.classList.toggle("snap-hover", snapState === "hover" || snapState === "active");
    btn.classList.toggle("snap-active", snapState === "active");
  };

  window.__stormWindowState = function (payload) {
    const isMax = !!(payload && (typeof payload === "object" ? payload.maximized : payload));
    document.body.classList.toggle("is-maximized", isMax);
    const maxBtn = document.getElementById("btnWinMax");
    if (maxBtn) {
      const tipKey = isMax ? "tip_restore" : "tip_maximize";
      const tipTxt = trSafe(tipKey, isMax ? "Restore" : "Maximize");
      maxBtn.title = tipTxt;
      maxBtn.setAttribute("aria-label", tipTxt);
      maxBtn.setAttribute("aria-pressed", isMax ? "true" : "false");
      maxBtn.innerHTML = isMax
        ? '<svg id="winMaxSvg" data-ico-exempt="true" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="3" y="5" width="7.5" height="7.5" rx="1.4"/><path d="M5.5 5V3.6A1.1 1.1 0 0 1 6.6 2.5h5.8a1.1 1.1 0 0 1 1.1 1.1v5.8a1.1 1.1 0 0 1-1.1 1.1H10.5"/></svg>'
        : '<svg id="winMaxSvg" data-ico-exempt="true" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="3.5" y="3.5" width="9" height="9" rx="1.6"/></svg>';
    }
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
  };

  window.__stormSetMaximized = function (flag) {
    window.__stormWindowState({ maximized: !!flag });
  };

  window.__stormSetCompact = function (flag) {
    compactMode = !!flag;
    document.body.classList.toggle("compact-mode", compactMode);
    const btn = document.getElementById("btnCompact");
    if (btn) {
      btn.classList.toggle("active", compactMode);
      btn.setAttribute("aria-pressed", compactMode ? "true" : "false");
    }
    if (typeof state !== "undefined" && state && state.settings) {
      state.settings.compact_mode = compactMode;
    }
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
  };

  window.__stormSetFullscreen = function (flag) {
    isFullscreen = !!flag;
    document.body.classList.toggle("is-fullscreen", isFullscreen);
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
  };

  function toggleStormFullscreen() {
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      sendIpc("window_toggle_fullscreen", {});
      return;
    }
    if (!document.fullscreenElement && document.documentElement.requestFullscreen) {
      document.documentElement.requestFullscreen().then(() => window.__stormSetFullscreen(true)).catch(() => {});
    } else if (document.fullscreenElement && document.exitFullscreen) {
      document.exitFullscreen().then(() => window.__stormSetFullscreen(false)).catch(() => {});
    }
  }

  function exitStormFullscreen() {
    if (!isFullscreen && !document.fullscreenElement) return false;
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      sendIpc("window_exit_fullscreen", {});
    } else if (document.fullscreenElement && document.exitFullscreen) {
      document.exitFullscreen().catch(() => {});
    }
    window.__stormSetFullscreen(false);
    return true;
  }

  window.__stormDragOverlay = function (show) {
    const overlay = document.getElementById("dropOverlay");
    if (overlay) overlay.classList.toggle("hidden", !show);
    syncWinMaxSnapRect(true);
  };

  function bindImmediateWindowControls() {
    const bindClick = (id, fn) => {
      const el = document.getElementById(id);
      if (el) el.addEventListener("click", fn);
    };
    bindClick("btnWinMin", () => sendIpc("window_minimize", {}));
    bindClick("btnWinMax", () => sendIpc("window_toggle_maximize", {}));
    bindClick("btnWinClose", () => sendIpc("window_request_close", {}));
    bindClick("btnCompact", () => {
      const next = !compactMode;
      window.__stormSetCompact(next);
      sendIpc("window_toggle_compact", { compact: next });
    });
    const dragEl = document.getElementById("titlebarDrag");
    if (dragEl) {
      dragEl.addEventListener("mousedown", (e) => {
        if (e.button === 0) sendIpc("window_drag", {});
      });
    }
    document.querySelectorAll(".resize-grip").forEach((g) => {
      g.addEventListener("mousedown", (e) => {
        if (e.button === 0) sendIpc("window_resize", { direction: g.dataset.resize });
      });
    });
    bindClick("btnCancelExit", () => {
      if (typeof closeModalEl === "function") closeModalEl("exitConfirmModal");
    });
    bindClick("btnConfirmExit", () => {
      if (typeof closeModalEl === "function") closeModalEl("exitConfirmModal", true);
      sendIpc("confirm_exit", {});
    });
    window.addEventListener("resize", () => requestAnimationFrame(() => syncWinMaxSnapRect()));
    if (typeof ResizeObserver !== "undefined") {
      const ro = new ResizeObserver(() => requestAnimationFrame(() => syncWinMaxSnapRect()));
      const tb = document.getElementById("titlebar");
      const maxBtn = document.getElementById("btnWinMax");
      if (tb) ro.observe(tb);
      if (maxBtn) ro.observe(maxBtn);
    }
    if (typeof MutationObserver !== "undefined") {
      const mo = new MutationObserver(() => requestAnimationFrame(() => syncWinMaxSnapRect(true)));
      document.querySelectorAll(".modal-backdrop, #dropOverlay").forEach((el) => {
        mo.observe(el, { attributes: true, attributeFilter: ["class"] });
      });
    }
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
  }

  bindImmediateWindowControls();

  const THEMES = [
    {
      id: "day", name: "STORM DAY", swatch: "#f8fafd", isLight: true,
      bg: "#f8fafd", bg2: "#edf2f8", surface: "#ffffff", surface2: "#f1f5fb",
      text: "#000000", muted: "#000000", border: "rgba(15, 23, 42, 0.18)",
    },
    {
      id: "night", name: "STORM NIGHT", swatch: "#06070a", isLight: false,
      bg: "#06070a", bg2: "#0d1016", surface: "#12161f", surface2: "#1b212e",
      text: "#ffffff", muted: "#ffffff", border: "rgba(255, 255, 255, 0.22)",
    },
    {
      id: "midnight", name: "STORM MIDNIGHT", swatch: "#0a091c", isLight: false,
      bg: "#0a091c", bg2: "#121030", surface: "#18163e", surface2: "#221f54",
      text: "#ffffff", muted: "#ffffff", border: "rgba(186, 198, 255, 0.26)",
    },
    {
      id: "dream", name: "STORM DREAM", swatch: "#e4d2fc", isLight: true,
      bg: "#e4d2fc", bg2: "#d6bcf9", surface: "#f7eeff", surface2: "#ecdcfb",
      text: "#000000", muted: "#000000", border: "rgba(109, 40, 217, 0.34)",
    },
    {
      id: "elements", name: "STORM ELEMENTS", swatch: "#efede4", isLight: true,
      bg: "#efede4", bg2: "#e4e1d5", surface: "#fcfbf7", surface2: "#edeae0",
      text: "#000000", muted: "#000000", border: "rgba(45, 62, 48, 0.24)",
    },
    {
      id: "gothic", name: "STORM GOTHIC", swatch: "#100b14", isLight: false,
      bg: "#100b14", bg2: "#1a1221", surface: "#21172b", surface2: "#2d1f3a",
      text: "#ffffff", muted: "#ffffff", border: "rgba(216, 180, 254, 0.26)",
    },
    {
      id: "energy", name: "STORM ENERGY", swatch: "#09121e", isLight: false,
      bg: "#09121e", bg2: "#101e30", surface: "#15273e", surface2: "#1d3554",
      text: "#ffffff", muted: "#ffffff", border: "rgba(56, 189, 248, 0.30)",
    },
    {
      id: "blade", name: "STORM BLADE", swatch: "#0f1216", isLight: false,
      bg: "#0f1216", bg2: "#181c22", surface: "#1f252d", surface2: "#29313b",
      text: "#ffffff", muted: "#ffffff", border: "rgba(203, 213, 225, 0.24)",
    },
    {
      id: "electro", name: "STORM ELECTRO", swatch: "#061522", isLight: false,
      bg: "#061522", bg2: "#0b2236", surface: "#102d47", surface2: "#173d5e",
      text: "#ffffff", muted: "#ffffff", border: "rgba(34, 211, 238, 0.32)",
    },
    {
      id: "fantasy", name: "STORM FANTASY", swatch: "#130e24", isLight: false,
      bg: "#130e24", bg2: "#1d1636", surface: "#251c45", surface2: "#31255a",
      text: "#ffffff", muted: "#ffffff", border: "rgba(234, 197, 114, 0.34)",
    },
    {
      id: "cyberpunk_2077", name: "STORM CYBERPUNK 2077", swatch: "#14080e", isLight: false,
      bg: "#08070c", bg2: "#14080e", surface: "#1d0c14", surface2: "#28101b",
      text: "#ffffff", muted: "#ffffff", border: "rgba(252, 238, 10, 0.48)",
    },
    {
      id: "warhammer_40k", name: "STORM WARHAMMER 40K", swatch: "#16100e", isLight: false,
      bg: "#0b0908", bg2: "#16100e", surface: "#1f1613", surface2: "#2b1d19",
      text: "#ffffff", muted: "#ffffff", border: "rgba(212, 175, 55, 0.52)",
    },
    {
      id: "city", name: "STORM CITY", swatch: "#b9c3d1", isLight: true,
      bg: "#b9c3d1", bg2: "#a8b4c5", surface: "#d3dce7", surface2: "#c6d1df",
      text: "#000000", muted: "#000000", border: "rgba(15, 23, 42, 0.40)",
    },
  ];

  const LEGACY_THEME_MAP = {
    dark: "blade",
    cyberpunk: "cyberpunk_2077",
    warhammer: "warhammer_40k",
    elemental: "elements",
    storm: "energy",
  };

  function normalizeThemeId(raw) {
    const k = String(raw || "day").trim().toLowerCase();
    const mapped = LEGACY_THEME_MAP[k] || k;
    return THEMES.some((th) => th.id === mapped) ? mapped : "day";
  }

  function themeCssClass(themeId) {
    return "theme-" + normalizeThemeId(themeId).replace(/_/g, "-");
  }

  const ACCENTS = [
    "#8B5CF6", "#06B6D4", "#3B82F6", "#6366F1", "#14B8A6", "#10B981",
    "#84CC16", "#F59E0B", "#F97316", "#EF4444", "#F43F5E", "#EC4899", "#E2E8F0",
  ];

  // Canonical STORM HYPERION 2026 Harmonized Jewel Button Gradients (WCAG AA >= 4.5:1)
  const ACCENT_BUTTON_GRADIENTS = {
    "#8B5CF6": { top: "#7c3aed", bot: "#6d28d9", fg: "#ffffff" },
    "#06B6D4": { top: "#0e7490", bot: "#155e75", fg: "#ffffff" },
    "#3B82F6": { top: "#2563eb", bot: "#1d4ed8", fg: "#ffffff" },
    "#6366F1": { top: "#4f46e5", bot: "#4338ca", fg: "#ffffff" },
    "#14B8A6": { top: "#0f766e", bot: "#115e59", fg: "#ffffff" },
    "#10B981": { top: "#047857", bot: "#065f46", fg: "#ffffff" },
    "#84CC16": { top: "#4d7c0f", bot: "#3f6212", fg: "#ffffff" },
    "#F59E0B": { top: "#b45309", bot: "#92400e", fg: "#ffffff" },
    "#F97316": { top: "#c2410c", bot: "#9a3412", fg: "#ffffff" },
    "#EF4444": { top: "#dc2626", bot: "#b91c1c", fg: "#ffffff" },
    "#F43F5E": { top: "#e11d48", bot: "#be123c", fg: "#ffffff" },
    "#EC4899": { top: "#db2777", bot: "#be185d", fg: "#ffffff" },
    "#E2E8F0": { top: "#e2e8f0", bot: "#cbd5e1", fg: "#000000" },
  };

  function hexLuminance(hex) {
    const h = String(hex || "#8B5CF6").replace("#", "").trim();
    if (h.length !== 6) return 0;
    const toLin = (c) => {
      const s = c / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    };
    const r = toLin(parseInt(h.slice(0, 2), 16));
    const g = toLin(parseInt(h.slice(2, 4), 16));
    const b = toLin(parseInt(h.slice(4, 6), 16));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  }

  function isLightAccent(hex) {
    return hexLuminance(hex) >= 0.55;
  }

  function getAccentButtonGrad(hex) {
    const key = String(hex || "#8B5CF6").toUpperCase();
    return ACCENT_BUTTON_GRADIENTS[key] || ACCENT_BUTTON_GRADIENTS["#8B5CF6"];
  }

  const previewHover = { theme: null, accent: null, font: null };

  const FONTS = [
    { id: "Century Gothic", label: "Century Gothic", family: '"Century Gothic", "Trebuchet MS", "Segoe UI", sans-serif' },
    { id: "Segoe UI", label: "Segoe UI", family: '"Segoe UI", "Plus Jakarta Sans", system-ui, sans-serif' },
    { id: "Inter", label: "Inter", family: '"Inter", "Segoe UI", system-ui, sans-serif' },
    { id: "Geist", label: "Geist", family: '"Geist", "Calibri", "Segoe UI", sans-serif' },
    { id: "Manrope", label: "Manrope", family: '"Manrope", "Corbel", "Segoe UI", sans-serif' },
    { id: "Nunito", label: "Nunito", family: '"Nunito", "Outfit", "Candara", "Segoe UI", sans-serif' },
    { id: "Montserrat", label: "Montserrat", family: '"Montserrat", "Trebuchet MS", "Segoe UI", sans-serif' },
    { id: "Rubik", label: "Rubik", family: '"Rubik", "Verdana", "Segoe UI", sans-serif' },
    { id: "Rajdhani", label: "Rajdhani", family: '"Rajdhani", "Franklin Gothic Medium", "Segoe UI", sans-serif' },
    { id: "JetBrains Mono", label: "JetBrains Mono", family: '"JetBrains Mono", "Consolas", monospace' },
    { id: "Cascadia Code", label: "Cascadia Code", family: '"Cascadia Code", "Cascadia Mono", "Consolas", monospace' },
  ];

  const FONT_ALIASES = {
    "inter variable": "Inter",
    "geist sans": "Geist",
    "plus jakarta sans": "Segoe UI",
    "outfit": "Nunito",
    "orbitron": "Rajdhani",
    "fira code": "Cascadia Code",
  };

  function normalizeFontId(raw) {
    const val = String(raw || "Century Gothic").trim();
    const mapped = FONT_ALIASES[val.toLowerCase()] || val;
    const found = FONTS.find((f) => f.id === mapped || f.label === mapped);
    return found ? found.id : "Century Gothic";
  }

  const STRUCTURES = [
    { id: "s1", key: "struct_s1" },
    { id: "s2", key: "struct_s2" },
    { id: "s3", key: "struct_s3" },
    { id: "s4", key: "struct_s4" },
    { id: "s5", key: "struct_s5" },
  ];

  const ICON_PACKS = [
    { id: "minimal", key: "icopack_minimal" },
    { id: "studio_3d", key: "icopack_studio_3d" },
    { id: "neon_prism", key: "icopack_neon_prism" },
    { id: "jewel_craft", key: "icopack_jewel_craft" },
    { id: "aurora_glass", key: "icopack_aurora_glass" },
  ];

  const LAYOUT_VIEWS = [
    { id: "flagship", key: "view_flagship" },
    { id: "compact", key: "view_compact" },
    { id: "minimal", key: "view_minimal" },
    { id: "cybergrid", key: "view_cybergrid" },
  ];

  const PACK_FORMATS = ["zip", "7z", "rar", "tar.zst", "tar.gz", "tar.xz", "tar.bz2", "tar.lz4", "tar.br", "tar", "asar", "pak", "cab", "ar", "cpio", "iso", "wim", "sfx", "zst", "gz", "xz", "bz2", "lz4", "br"];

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
    vrunSessions: [],
    curPreview: null,
    pendingSmartExtractOnOpen: false,
    viewerZoom: 1,
    viewerRot: 0,
    viewerEntry: null,
    benchRows: [],
    telemetry: { cpu_pct: 0, ram_mb: 0 },
    updateInfo: null,
    updateMirror: "sgw",
    curEncoding: "auto",
    curPackFmt: "zip",
    curPackProfile: "balanced",
    curPackMethod: "",
    curPackVaultId: "",
    curConvFmt: "zip",
    curView: "explorer",
    drives: ["C:\\"],
    lastHashReport: null,
    ctrlKIndex: 0,
    ctrlKItems: [],
  };

  function $(id) { return document.getElementById(id); }

  function t(k) {
    if (window.STORM_I18N && typeof window.STORM_I18N.t === "function") {
      const val = window.STORM_I18N.t(k);
      if (val && val !== k) return val;
      if (k === "opt_icon_only_nav") {
        const alt = window.STORM_I18N.t("opt_icon_only_mode");
        if (alt && alt !== "opt_icon_only_mode") return alt;
      }
      if (k === "preview_empty_hint") {
        const alt = window.STORM_I18N.t("preview_hint");
        if (alt && alt !== "preview_hint") return alt;
      }
    }
    return k;
  }

  const LOCALE_MAP = {
    de: "de-DE", en: "en-US", es: "es-ES", fr: "fr-FR", it: "it-IT", "pt-BR": "pt-BR",
    vi: "vi-VN", be: "be-BY", ru: "ru-RU", uk: "uk-UA", ur: "ur-PK", ar: "ar-SA",
    hi: "hi-IN", bn: "bn-BD", ja: "ja-JP", zh: "zh-CN",
  };
  const DOT_DMY_LANGS = new Set(["ru", "be", "uk", "de"]);

  function detectOsLangFromState() {
    const raw = (state.system && state.system.os_language) || (navigator.language || "en");
    const norm = String(raw).toLowerCase();
    if (norm.startsWith("pt")) return "pt-BR";
    if (norm.startsWith("zh")) return "zh";
    const two = norm.slice(0, 2);
    return LOCALE_MAP[two] ? two : "en";
  }

  function getActiveLang() {
    const s = state.settings || {};
    if (s.language && s.language !== "auto" && LOCALE_MAP[s.language]) return s.language;
    return detectOsLangFromState();
  }

  function getScaleFactor() {
    const s = state.settings || {};
    if (s.scale && s.scale !== "auto") {
      const pct = parseInt(s.scale, 10);
      if (!isNaN(pct) && pct >= 75 && pct <= 200) return pct / 100;
    }
    if (s.scale === "auto") return 1;
    const f = Number(s.ui_scale || 1);
    return f >= 0.75 && f <= 2.0 ? f : 1;
  }

  function fmtDateTime(raw) {
    if (!raw || raw === "-") return "-";
    const str = String(raw).trim();
    if (!str) return "-";
    let dt = null;
    const m = str.match(/^(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{2}):(\d{2})(?::(\d{2}))?)?/);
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

  function debounce(fn, waitMs) {
    let timer = null;
    return function (...args) {
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => { timer = null; fn.apply(this, args); }, waitMs);
    };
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

  /* Canonical Centered Select Portal (ARIA role=listbox + Focus Restoration) */
  let portalTriggerEl = null;

  function stormCloseSelectMenu() {
    const existing = document.getElementById("stormSelectPortal");
    if (existing) existing.remove();
    document.querySelectorAll(".storm-select-trigger.open, .storm-dd.open").forEach((el) => el.classList.remove("open"));
    if (portalTriggerEl && document.contains(portalTriggerEl)) {
      const target = portalTriggerEl;
      portalTriggerEl = null;
      target.focus();
    } else {
      portalTriggerEl = null;
    }
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
  }

  function openCenteredChoicePortal(titleText, icoHtml, items, curVal, onPick, triggerEl) {
    stormCloseSelectMenu();
    portalTriggerEl = triggerEl || document.activeElement;
    if (triggerEl) triggerEl.classList.add("open");

    const portal = document.createElement("div");
    portal.id = "stormSelectPortal";
    portal.className = "ss-portal";
    const menu = document.createElement("div");
    menu.className = "ss-menu";
    menu.setAttribute("role", "dialog");
    menu.setAttribute("aria-modal", "true");

    if (titleText) {
      const head = document.createElement("div");
      head.className = "ss-head";
      head.innerHTML = `<span class="ss-head-title">${icoHtml || ""}<span>${escapeHtml(titleText)}</span></span>`;
      menu.appendChild(head);
    }

    const list = document.createElement("div");
    list.className = "ss-list";
    list.setAttribute("role", "listbox");
    if (titleText) list.setAttribute("aria-label", titleText);

    const frag = document.createDocumentFragment();
    const btns = [];
    items.forEach((it) => {
      const isActive = String(it.value) === String(curVal);
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "ss-item" + (isActive ? " active" : "");
      btn.setAttribute("role", "option");
      btn.setAttribute("aria-selected", isActive ? "true" : "false");
      btn.innerHTML = `<span class="ss-mark"></span><span class="ss-label">${escapeHtml(it.label)}</span>`;
      btn.addEventListener("click", () => {
        stormCloseSelectMenu();
        onPick(it.value, it.label);
      });
      btns.push(btn);
      frag.appendChild(btn);
    });
    list.appendChild(frag);
    list.addEventListener("keydown", (e) => {
      const idx = btns.indexOf(document.activeElement);
      if (e.key === "ArrowDown") {
        e.preventDefault();
        const next = btns[(idx + 1) % btns.length];
        if (next) next.focus();
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        const prev = btns[(idx - 1 + btns.length) % btns.length];
        if (prev) prev.focus();
      } else if (e.key === "Home" && btns[0]) {
        e.preventDefault();
        btns[0].focus();
      } else if (e.key === "End" && btns.length) {
        e.preventDefault();
        btns[btns.length - 1].focus();
      }
    });
    menu.appendChild(list);

    let downOnBackdrop = false;
    portal.addEventListener("pointerdown", (e) => { downOnBackdrop = e.target === portal; });
    portal.addEventListener("click", (e) => {
      if (e.target === portal && downOnBackdrop) stormCloseSelectMenu();
    });
    portal.appendChild(menu);
    document.body.appendChild(portal);

    const activeBtn = btns.find((b) => b.getAttribute("aria-selected") === "true") || btns[0];
    if (activeBtn) setTimeout(() => activeBtn.focus(), 10);
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
  }

  function stormOpenSelectMenu(selectEl, triggerEl) {
    const row = selectEl.closest(".form-row");
    const lblEl = row ? row.querySelector(".form-label") : null;
    const lblIconSvg = lblEl ? lblEl.querySelector("svg") : null;
    const headTitle = (lblEl && lblEl.textContent.trim()) || selectEl.getAttribute("aria-label") || "";
    const icoHtml = lblIconSvg ? lblIconSvg.outerHTML : "";
    const items = Array.from(selectEl.options).map((opt) => ({ value: opt.value, label: opt.textContent }));
    openCenteredChoicePortal(headTitle, icoHtml, items, selectEl.value, (val) => {
      selectEl.value = val;
      selectEl.dispatchEvent(new Event("change", { bubbles: true }));
      stormSyncSelectTrigger(selectEl);
    }, triggerEl);
  }

  function stormSyncSelectTrigger(selectEl) {
    if (!selectEl) return;
    selectEl.classList.add("storm-select-native");
    let trig = selectEl.nextElementSibling;
    if (!trig || !trig.classList.contains("storm-select-trigger")) {
      trig = document.createElement("button");
      trig.type = "button";
      trig.className = "storm-select-trigger";
      trig.addEventListener("click", () => stormOpenSelectMenu(selectEl, trig));
      selectEl.insertAdjacentElement("afterend", trig);
    }
    const selOpt = selectEl.options[selectEl.selectedIndex];
    const lbl = selOpt ? selOpt.textContent : "";
    const row = selectEl.closest(".form-row");
    const lblEl = row ? row.querySelector(".form-label") : null;
    const lblIconSvg = lblEl ? lblEl.querySelector("svg") : null;
    const icoHtml = lblIconSvg ? lblIconSvg.outerHTML : "";
    trig.innerHTML = `<span class="ss-trig-left">${icoHtml}<span class="ss-trig-label">${escapeHtml(lbl)}</span></span><svg class="ss-chev" viewBox="0 0 12 12"><path d="M2 4l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>`;
  }

  function stormSyncAllSelects() {
    document.querySelectorAll("select.storm-select").forEach((el) => stormSyncSelectTrigger(el));
  }

  function populateLanguageSelect() {
    const sel = $("setLang");
    if (!sel) return;
    const langs = window.STORM_LANGS || [];
    const osCode = detectOsLangFromState();
    const osPack = langs.find((l) => l.code === osCode);
    const autoBase = t("lang_auto_os");
    const autoLabel = osPack ? `${autoBase} - ${osPack.name}` : autoBase;
    const opts = [`<option value="auto">${escapeHtml(autoLabel)}</option>`];
    langs.forEach((l) => opts.push(`<option value="${escapeHtml(l.code)}">${escapeHtml(l.name)}</option>`));
    sel.innerHTML = opts.join("");
    sel.value = state.settings.language || "auto";
  }

  function mountDropdown(containerId, items, initialVal, onSelect) {
    const wrap = $(containerId);
    if (!wrap) return;
    let curVal = initialVal;
    const norm = items.map((it) => typeof it === "string" ? { value: it, label: it } : it);
    const getLabel = (v) => (norm.find((x) => String(x.value) === String(v)) || norm[0] || { label: v }).label;

    wrap.innerHTML = "";
    const trig = document.createElement("button");
    trig.type = "button";
    trig.className = "storm-dd-trigger";
    trig.innerHTML = `<span class="lbl">${escapeHtml(getLabel(curVal))}</span><svg class="chev" width="12" height="12" viewBox="0 0 12 12"><path d="M2 4l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>`;

    trig.addEventListener("click", (e) => {
      e.stopPropagation();
      const row = wrap.closest(".form-row");
      const lblEl = row ? row.querySelector("label") : null;
      const headTitle = (lblEl && lblEl.textContent.trim()) || "";
      const icoEl = lblEl ? lblEl.querySelector("svg") : null;
      const icoHtml = icoEl ? icoEl.outerHTML : "";
      wrap.classList.add("open");
      openCenteredChoicePortal(headTitle, icoHtml, norm, curVal, (val, lbl) => {
        curVal = val;
        const lblSpan = trig.querySelector(".lbl");
        if (lblSpan) lblSpan.textContent = lbl;
        wrap.classList.remove("open");
        onSelect(curVal);
      }, trig);
    });
    wrap.appendChild(trig);
  }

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
    mountDropdown("ddEncoding", encodings, state.curEncoding, (v) => {
      state.curEncoding = v;
      if (state.archive) openArchive(state.archive.path, v);
    });
    mountDropdown("ddPackFormat", PACK_FORMATS, state.curPackFmt, (v) => {
      state.curPackFmt = v;
      if ($("packOutPath").value) {
        $("packOutPath").value = $("packOutPath").value.replace(/\.(tar\.\w+|\w+)$/i, `.${v}`);
      }
      if ($("chkSolid") && v === "7z") $("chkSolid").checked = true;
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
    });
    mountDropdown("ddPostQueue", postActions, state.settings.post_queue_action || "none", (v) => saveSettingsPatch({ post_queue_action: v }));
    populateLanguageSelect();
    const selScale = $("setScale");
    if (selScale) selScale.value = state.settings.scale || "auto";
    stormSyncAllSelects();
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
    const frag = document.createDocumentFragment();
    items.forEach((it) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = `preset-pill${cur === it.v ? " active" : ""}`;
      b.textContent = t(it.k);
      b.onclick = () => {
        $("packLevel").value = String(it.v);
        $("packLevelLbl").textContent = String(it.v);
        updateRangeBg($("packLevel"));
        if (it.v >= 5 && $("chkSolid") && (state.curPackFmt === "7z" || state.curPackFmt === "rar")) {
          $("chkSolid").checked = true;
        }
        renderLevelPresets();
      };
      frag.appendChild(b);
    });
    box.innerHTML = "";
    box.appendChild(frag);
  }

  function renderFooter() {
    const active = state.jobs.filter((j) => j.status === "running" || j.status === "paused" || j.status === "queued");
    const busy = active.some((j) => j.status === "running");
    $("footDot")?.classList.toggle("busy", busy);
    const stText = busy ? t("status_busy") : t("status_ready");
    if ($("footState")) $("footState").textContent = stText;
    if ($("footApp")) $("footApp").textContent = "STORM ARCHIVATOR";

    let center = `${(state.settings.default_format || "zip").toUpperCase()} (${t("foot_zip_default")})`;
    if (active.length > 0) {
      center = `${t("foot_active_jobs")}: ${active.length}`;
    } else if (state.archive) {
      center = `${state.archive.file_name} | ${state.archive.entry_count} ${t("unit_items")}`;
    }
    if ($("footContext")) $("footContext").textContent = center;

    const ramText = `${Math.round(state.telemetry.ram_mb || 0)} ${t("unit_mb")}`;
    const cpuText = `${(state.telemetry.cpu_pct || 0).toFixed(0)}%`;
    if ($("footRam")) $("footRam").textContent = `${t("foot_ram")}: ${ramText}`;
    if ($("footCpu")) $("footCpu").textContent = `${t("foot_cpu")}: ${cpuText}`;
    if ($("footMode")) $("footMode").textContent = state.system.portable ? t("foot_portable") : t("foot_installed");
    const wr = state.system.detected_winrar ? t("bridge_ok") : t("bridge_no");
    const z7 = state.system.detected_7zip ? t("bridge_ok") : t("bridge_no");
    if ($("footBridges")) $("footBridges").textContent = `WinRAR: ${wr} | 7-Zip: ${z7}`;
  }

  function renderAboutAndSystem() {
    const ver = state.system.version || "-";
    const modeLbl = state.system.portable ? t("foot_portable") : t("foot_installed");
    const dataDir = state.system.data_dir || "";
    const pathLine = $("sysDataDirLine");
    if (pathLine) {
      pathLine.innerHTML = `${escapeHtml(t("sys_data_dir_lbl"))}: <code>${escapeHtml(dataDir)}</code> (${escapeHtml(modeLbl)})`;
    }
    const aboutCard = $("aboutSysCard");
    if (aboutCard) {
      aboutCard.innerHTML = `
        <div class="about-sys-row"><span class="about-sys-lbl">${escapeHtml(t("about_lbl_version"))}</span><span class="about-sys-val tabular">${escapeHtml(ver)}</span></div>
        <div class="about-sys-row"><span class="about-sys-lbl">${escapeHtml(t("about_lbl_cpu"))}</span><span class="about-sys-val">${escapeHtml(state.system.cpu_brand || "x64 CPU")} (${state.system.logical_cores || 0})</span></div>
        <div class="about-sys-row"><span class="about-sys-lbl">${escapeHtml(t("about_lbl_ram"))}</span><span class="about-sys-val tabular">${Math.round((state.system.total_ram_mb || 0) / 1024)} ${escapeHtml(t("unit_ram_gb"))}</span></div>
        <div class="about-sys-row"><span class="about-sys-lbl">${escapeHtml(t("about_lbl_mode"))}</span><span class="about-sys-val">${escapeHtml(modeLbl)}</span></div>
        <div class="about-sys-row"><span class="about-sys-lbl">${escapeHtml(t("about_lbl_protection"))}</span><span class="about-sys-val">${escapeHtml(t("about_val_dpapi"))}</span></div>
        <div class="about-sys-row"><span class="about-sys-lbl">${escapeHtml(t("about_lbl_formats"))}</span><span class="about-sys-val tabular">${state.allExts.length}+</span></div>
        <div class="about-sys-row span-2"><span class="about-sys-lbl">${escapeHtml(t("about_lbl_data_dir"))}</span><span class="about-sys-val mono">${escapeHtml(dataDir)}</span></div>`;
    }
  }

  function applyAppearancePreview() {
    const preview = $("appearancePreview");
    if (!preview) return;
    const s = state.settings || {};
    const themeId = normalizeThemeId(previewHover.theme || s.theme || "day");
    const themeObj = THEMES.find((th) => th.id === themeId) || THEMES[0];
    const accentHex = String(previewHover.accent || s.accent || "#8B5CF6").toUpperCase();
    const normFontId = normalizeFontId(previewHover.font || s.font || "Century Gothic");
    const fontObj = FONTS.find((f) => f.id === normFontId) || FONTS[0];

    preview.setAttribute("data-preview-theme", themeObj.id);
    preview.style.setProperty("--prev-bg", themeObj.bg);
    preview.style.setProperty("--prev-bg-2", themeObj.bg2);
    preview.style.setProperty("--prev-surface", themeObj.surface);
    preview.style.setProperty("--prev-surface-2", themeObj.surface2);
    preview.style.setProperty("--prev-text", themeObj.text);
    preview.style.setProperty("--prev-muted", themeObj.muted);
    preview.style.setProperty("--prev-border", themeObj.border);
    const prevGrad = getAccentButtonGrad(accentHex);
    const prevFg = isLightAccent(accentHex) ? "#000000" : prevGrad.fg;
    preview.style.setProperty("--prev-accent", accentHex);
    preview.style.setProperty("--prev-accent-rgb", hexToRgb(accentHex));
    preview.style.setProperty("--prev-accent-fg", prevFg);
    preview.style.setProperty("--prev-btn-top", prevGrad.top);
    preview.style.setProperty("--prev-btn-bot", prevGrad.bot);
    preview.style.setProperty("--prev-font", fontObj.family);

    const fontSample = $("previewFontSample");
    if (fontSample) fontSample.textContent = fontObj.label;
    const spdSample = $("previewSpeedSample");
    if (spdSample) spdSample.textContent = `HyperZIP - 1420 ${t("unit_mbs")}`;
    const metaSample = $("previewMetaSample");
    if (metaSample) metaSample.textContent = `ZIP - 160+ ${t("about_lbl_formats")}`;

    const badge = $("previewStateBadge");
    if (badge) {
      const isHover = Boolean(previewHover.theme || previewHover.accent || previewHover.font);
      const prefix = t(isHover ? "preview_hover_badge" : "preview_active_badge");
      badge.classList.toggle("is-hovering", isHover);
      badge.textContent = `${prefix}: ${themeObj.name} - ${accentHex} - ${fontObj.label}`;
    }
  }

  function applySettingsModalSize() {
    const modal = $("settingsModal");
    if (!modal) return;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const minW = Math.min(540, Math.max(320, vw - 24));
    const minH = Math.min(420, Math.max(320, vh - 24));
    const maxW = Math.max(minW, vw - 32);
    const maxH = Math.max(minH, vh - 24);
    const w = Math.round(Math.max(minW, Math.min(maxW, Number(state.settings.settings_modal_w) || 980)));
    const h = Math.round(Math.max(minH, Math.min(maxH, Number(state.settings.settings_modal_h) || 760)));
    modal.style.width = `${w}px`;
    modal.style.height = `${h}px`;
  }

  function setSidebarWidthPx(px) {
    const clamped = Math.round(Math.max(224, Math.min(420, Number(px) || 268)));
    document.documentElement.style.setProperty("--sidebar-width", `${clamped}px`);
    const resizer = $("sidebarResizer");
    if (resizer) resizer.setAttribute("aria-valuenow", String(clamped));
    return clamped;
  }

  const APPEARANCE_KEYS = new Set([
    "theme", "accent", "font", "nav_structure", "icon_pack", "layout_view",
    "language", "scale", "ui_scale", "icon_only_nav", "reduced_motion", "sidebar_collapsed",
  ]);

  function applyAppearance() {
    const s = state.settings;
    const themeId = normalizeThemeId(s.theme || "day");
    const themeObj = THEMES.find((th) => th.id === themeId) || THEMES[0];
    const themeCls = themeCssClass(themeId);
    const collapsed = Boolean(s.icon_only_nav ?? s.sidebar_collapsed);
    const reducedMotion = Boolean(s.reduced_motion);
    const isMax = document.body.classList.contains("is-maximized");
    const isCompact = compactMode || Boolean(s.compact_mode);
    const structId = STRUCTURES.some((x) => x.id === s.nav_structure) ? s.nav_structure : "s1";
    const iconPack = ICON_PACKS.some((x) => x.id === s.icon_pack) ? s.icon_pack : "studio_3d";
    const layoutView = LAYOUT_VIEWS.some((x) => x.id === s.layout_view) ? s.layout_view : "flagship";

    const acc = String(s.accent || "#8B5CF6").toUpperCase();
    const grad = getAccentButtonGrad(acc);
    const brightAcc = isLightAccent(acc);
    const accFg = brightAcc ? "#000000" : "#ffffff";

    document.documentElement.className = themeCls;
    document.documentElement.dataset.theme = themeId;
    document.documentElement.style.colorScheme = themeObj.isLight ? "only light" : "only dark";

    const bodyClasses = [themeCls];
    if (collapsed) bodyClasses.push("sidebar-collapsed");
    if (reducedMotion) bodyClasses.push("reduced-motion");
    if (isCompact) bodyClasses.push("compact-mode");
    if (isMax) bodyClasses.push("is-maximized");
    document.body.className = bodyClasses.join(" ");
    document.body.dataset.theme = themeId;
    document.body.dataset.struct = structId;
    document.body.dataset.iconPack = iconPack;
    document.body.dataset.layoutView = layoutView;
    document.body.dataset.accentLight = brightAcc ? "1" : "0";

    const metaScheme = document.querySelector('meta[name="color-scheme"]');
    if (metaScheme) metaScheme.setAttribute("content", themeObj.isLight ? "only light" : "only dark");
    const metaTheme = document.querySelector('meta[name="theme-color"]');
    if (metaTheme) metaTheme.setAttribute("content", themeObj.bg);

    const sbEl = $("sidebar");
    if (sbEl) {
      sbEl.classList.toggle("collapsed", collapsed);
      sbEl.classList.toggle("icon-only", collapsed);
    }
    if ($("chkIconOnlyNav")) $("chkIconOnlyNav").checked = collapsed;
    if ($("chkReducedMotion")) $("chkReducedMotion").checked = reducedMotion;

    const sbToggle = $("btnToggleSidebar");
    if (sbToggle) {
      sbToggle.classList.toggle("active", collapsed);
      sbToggle.setAttribute("aria-pressed", collapsed ? "true" : "false");
    }
    const cmpBtn = $("btnCompact");
    if (cmpBtn) {
      cmpBtn.classList.toggle("active", isCompact);
      cmpBtn.setAttribute("aria-pressed", isCompact ? "true" : "false");
    }
    const maxBtn = $("btnWinMax");
    if (maxBtn) maxBtn.setAttribute("aria-pressed", isMax ? "true" : "false");

    setSidebarWidthPx(s.sidebar_width || 268);

    if (window.StormCharts && window.StormCharts.syncStormCanvas) window.StormCharts.syncStormCanvas();

    document.documentElement.style.setProperty("--accent", acc);
    document.documentElement.style.setProperty("--accent-rgb", hexToRgb(acc));
    document.documentElement.style.setProperty("--accent-fg", accFg);
    document.documentElement.style.setProperty("--s-btn-top", grad.top);
    document.documentElement.style.setProperty("--s-btn-bot", grad.bot);

    const normFont = normalizeFontId(s.font || "Century Gothic");
    const fontObj = FONTS.find((f) => f.id === normFont) || FONTS[0];
    document.documentElement.style.setProperty("--font-family", fontObj.family);
    const scale = getScaleFactor();
    document.documentElement.style.setProperty("--ui-scale", String(scale));

    const lang = getActiveLang();
    window.STORM_I18N.setLang(lang);

    if ($("titlebarText")) $("titlebarText").textContent = "STORM ARCHIVATOR";
    if ($("aboutVersion")) $("aboutVersion").textContent = state.system.version || "-";

    applySettingsModalSize();
    rebuildLocalizedDropdowns();
    renderLevelPresets();
    renderThemeChips();
    renderAccentDots();
    renderStructureGrid();
    renderIconPackGrid();
    renderLayoutViewGrid();
    renderFontPills();
    applyAppearancePreview();
    renderAboutAndSystem();
    renderGuide();
    renderArchiveHeaderStats();
    renderArchiveEntries();
    renderFsTable();
    renderPackSources();
    renderJobs();
    renderBenchTable();
    renderVault(state.settings.password_vault || []);
    renderFooter();
    if (window.StormUniformIconGrid && $("emptyActionGrid")) {
      window.StormUniformIconGrid.sync($("emptyActionGrid"), { maxLines: 3 });
    }
    requestAnimationFrame(() => syncWinMaxSnapRect());
  }

  function saveSettingsPatch(patch) {
    Object.assign(state.settings, patch);
    if (!state.token) return;
    const isAppearanceEdit = Object.keys(patch).some((k) => APPEARANCE_KEYS.has(k));
    const bodyPayload = isAppearanceEdit ? Object.assign({}, patch, { user_appearance_edit: true }) : patch;
    api("/api/settings/save", { method: "POST", body: JSON.stringify(bodyPayload) }).catch(() => {});
  }

  function toggleSidebar() {
    const next = !Boolean(state.settings.icon_only_nav ?? state.settings.sidebar_collapsed);
    saveSettingsPatch({ sidebar_collapsed: next, icon_only_nav: next });
    document.body.classList.toggle("sidebar-collapsed", next);
    const sbEl = $("sidebar");
    if (sbEl) {
      sbEl.classList.toggle("collapsed", next);
      sbEl.classList.toggle("icon-only", next);
    }
    const sbToggle = $("btnToggleSidebar");
    if (sbToggle) {
      sbToggle.classList.toggle("active", next);
      sbToggle.setAttribute("aria-pressed", next ? "true" : "false");
    }
    if ($("chkIconOnlyNav")) $("chkIconOnlyNav").checked = next;
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
    setTimeout(() => {
      syncWinMaxSnapRect(true);
      if (state.curView === "tasks") renderJobs();
      else if (state.curView === "benchmark") window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows);
    }, 180);
  }

  function switchView(name) {
    state.curView = name;
    document.querySelectorAll(".nav-pill").forEach((b) => {
      const act = b.dataset.view === name;
      b.classList.toggle("active", act);
      if (act) b.setAttribute("aria-current", "page");
      else b.removeAttribute("aria-current");
    });
    document.querySelectorAll(".mob-tab-btn").forEach((b) => {
      const act = b.dataset.view === name;
      b.classList.toggle("active", act);
      if (act) b.setAttribute("aria-current", "page");
      else b.removeAttribute("aria-current");
    });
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
    renderExplorerVaultBanner(info);
    const saveQuick = $("btnSaveKeyQuick");
    if (saveQuick) {
      saveQuick.classList.toggle("hidden", !info.is_encrypted);
    }
  }

  function renderExplorerVaultBanner(info) {
    const strip = $("expVaultBadge");
    if (!strip) return;
    if (!info) {
      strip.classList.add("hidden");
      strip.innerHTML = "";
      return;
    }
    const unlockedLbl = info.auto_unlocked_label || "";
    const unlockedSite = info.auto_unlocked_site || "";
    const sites = Array.isArray(info.detected_source_sites) ? info.detected_source_sites : [];
    if (!unlockedLbl && sites.length === 0) {
      strip.classList.add("hidden");
      strip.innerHTML = "";
      return;
    }
    strip.classList.remove("hidden");
    strip.classList.toggle("origin-only", !unlockedLbl);
    const parts = [];
    if (unlockedLbl) {
      if (unlockedSite) {
        parts.push(`<span class="site-pill auto">${escapeHtml(t("vault_site_matched"))}: ${escapeHtml(unlockedSite)}</span>`);
      }
      parts.push(`<span>${escapeHtml(t("vault_unlocked_by"))}: <strong>${escapeHtml(unlockedLbl)}</strong></span>`);
    }
    sites.slice(0, 4).forEach((d) => {
      parts.push(`<span class="site-pill mono">${escapeHtml(d)}</span>`);
    });
    strip.innerHTML = parts.join("");
  }

  function openSaveKeyModal(entry) {
    const modal = $("saveKeyModal");
    if (!modal) return;
    const isEdit = Boolean(entry && entry.id);
    $("saveKeyTitle").textContent = t(isEdit ? "vault_edit_title" : "vault_save_title");
    $("saveKeyId").value = isEdit ? entry.id : "";
    $("saveKeyLabel").value = isEdit ? (entry.label || "") : (state.archive && state.archive.detected_source_sites && state.archive.detected_source_sites[0]) || (state.archive ? state.archive.file_name : "");
    $("saveKeyPass").value = isEdit ? "" : ($("expPassword").value || "");
    $("saveKeyPass").placeholder = t(isEdit ? "ph_vault_pass_keep" : "ph_vault_pass");
    const defaultSites = isEdit
      ? (entry.sites || []).join(", ")
      : ((state.archive && state.archive.detected_source_sites) || []).join(", ");
    $("saveKeySites").value = defaultSites;
    $("saveKeyAuto").checked = isEdit ? entry.auto_apply !== false : true;
    openModalEl("saveKeyModal");
    setTimeout(() => ($("saveKeyPass").value ? $("saveKeyLabel") : $("saveKeyPass")).focus(), 40);
  }

  function renderPackVaultHint() {
    const hint = $("packVaultHint");
    if (!hint) return;
    if (!state.curPackVaultId) {
      hint.classList.add("hidden");
      hint.innerHTML = "";
      return;
    }
    const found = (state.settings.password_vault || []).find((v) => v.id === state.curPackVaultId);
    if (!found) {
      state.curPackVaultId = "";
      hint.classList.add("hidden");
      hint.innerHTML = "";
      return;
    }
    hint.classList.remove("hidden");
    hint.innerHTML = `<span>${escapeHtml(t("vault_pack_selected"))}: <strong>${escapeHtml(found.label)}</strong></span><button class="btn-3d sm" type="button" id="btnPackVaultClear">${escapeHtml(t("vault_pack_clear"))}</button>`;
    const clr = $("btnPackVaultClear");
    if (clr) clr.onclick = () => { state.curPackVaultId = ""; renderPackVaultHint(); };
  }

  async function openArchive(path, encoding) {
    if (!path) return;
    if (!encoding && (!state.archive || state.archive.path !== path)) {
      state.curEncoding = "auto";
    }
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
      state.curPreview = null;
      if ($("previewMeta")) $("previewMeta").textContent = "-";
      if ($("previewBody")) $("previewBody").textContent = t("preview_empty_hint");
      $("btnPreviewExpand")?.classList.add("hidden");
      $("expEmpty").classList.add("hidden");
      $("expLoaded").classList.remove("hidden");
      $("expLoaded").style.display = "flex";
      renderArchiveHeaderStats();

      ["btnRunEntry", "btnExtractSmart", "btnExtractTo", "btnTestArch", "btnAnalyzeArch", "btnScanArch", "btnSearchArch", "btnExportList"].forEach((id) => $(id).classList.remove("hidden"));
      ["btnCommentArch", "btnRenameEntry", "btnAddEntry", "btnDelEntry"].forEach((id) => $(id).classList.toggle("hidden", !info.supports_write || info.format !== "zip"));
      renderArchiveEntries();
      renderFooter();
      switchView("explorer");
      toast(`${info.file_name} (${info.entry_count} ${t("unit_items")}, ${info.load_ms.toFixed(1)} ${t("unit_ms")})`);
      if (state.pendingSmartExtractOnOpen) {
        state.pendingSmartExtractOnOpen = false;
        const parent = info.path.replace(/[\\/][^\\/]+$/, "");
        await window.__stormOnExtractDirPicked(info.path, parent);
      }
    } catch (e) {
      state.pendingSmartExtractOnOpen = false;
      toast(e.message, "err");
    }
  }
  window.__stormOpenArchive = openArchive;

  function renderCrumbs() {
    const box = $("expCrumbs");
    if (!box) return;
    box.innerHTML = "";
    if (!state.archive) return;
    const frag = document.createDocumentFragment();
    const rootBtn = document.createElement("button");
    rootBtn.type = "button";
    rootBtn.className = "crumb-btn";
    rootBtn.textContent = t("crumb_root");
    rootBtn.onclick = () => { state.archiveDir = ""; renderArchiveEntries(); };
    frag.appendChild(rootBtn);
    if (state.archiveDir) {
      let acc = "";
      state.archiveDir.split("/").filter(Boolean).forEach((seg) => {
        acc += (acc ? "/" : "") + seg;
        const snap = acc;
        const b = document.createElement("button");
        b.type = "button";
        b.className = "crumb-btn";
        b.textContent = seg;
        b.onclick = () => { state.archiveDir = snap; renderArchiveEntries(); };
        frag.appendChild(b);
      });
    }
    box.appendChild(frag);
  }

  let expVirtualRows = [];
  let expVirtualBound = false;
  let expVirtualRaf = null;
  let expRowHeight = 34;

  function renderVirtualSlice() {
    const body = $("expTableBody");
    if (!body) return;
    const wrap = body.closest(".table-wrap");
    const total = expVirtualRows.length;
    const q = ($("expSearch")?.value || "").trim();
    const showTreeName = !q && state.treeMode;

    if (!wrap || total <= 120) {
      const html = [];
      for (let i = 0; i < total; i++) {
        html.push(buildEntryRowHtml(expVirtualRows[i], i, showTreeName));
      }
      body.innerHTML = html.join("");
      return;
    }

    const scrollTop = wrap.scrollTop || 0;
    const viewH = wrap.clientHeight || 540;
    const overscan = 18;
    const start = Math.max(0, Math.floor(scrollTop / expRowHeight) - overscan);
    const visibleCount = Math.ceil(viewH / expRowHeight) + overscan * 2;
    const end = Math.min(total, start + visibleCount);

    const html = [];
    if (start > 0) {
      html.push(`<tr class="virt-spacer" style="height:${start * expRowHeight}px;pointer-events:none;"><td colspan="7" style="padding:0;border:none;"></td></tr>`);
    }
    for (let i = start; i < end; i++) {
      html.push(buildEntryRowHtml(expVirtualRows[i], i, showTreeName));
    }
    if (end < total) {
      html.push(`<tr class="virt-spacer" style="height:${(total - end) * expRowHeight}px;pointer-events:none;"><td colspan="7" style="padding:0;border:none;"></td></tr>`);
    }
    body.innerHTML = html.join("");
  }

  function buildEntryRowHtml(e, idx, showTreeName) {
    if (e.__upDir) {
      return `<tr tabindex="0" data-vidx="${idx}" data-up="1"><td colspan="7" data-label="${escapeHtml(t("col_name"))}"><span class="cell-name"><strong>..</strong></span></td></tr>`;
    }
    const sel = state.selectedEntries.has(e.path) ? " class=\"selected\"" : "";
    const iconSvg = e.is_dir
      ? `<svg class="storm-ico" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" fill="var(--ico-amber)" fill-opacity="0.24" stroke="var(--ico-amber)"/><path d="M3 10h18" stroke="var(--ico-orange)"/></svg>`
      : `<svg class="storm-ico" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" fill="var(--ico-sky)" fill-opacity="0.20" stroke="var(--ico-sky)"/><polyline points="14 2 14 8 20 8" stroke="var(--ico-cyan)"/></svg>`;
    const lock = e.encrypted ? ` [${t("tag_encrypted")}]` : "";
    return `<tr${sel} tabindex="0" data-vidx="${idx}">
      <td data-label="${escapeHtml(t("col_name"))}"><span class="cell-name">${iconSvg}<span>${escapeHtml(showTreeName ? (e.name || e.path) : e.path)}${escapeHtml(lock)}</span></span></td>
      <td data-label="${escapeHtml(t("col_size"))}" class="mono">${e.is_dir ? "-" : fmtBytes(e.size)}</td>
      <td data-label="${escapeHtml(t("col_packed"))}" class="mono">${e.is_dir ? "-" : fmtBytes(e.packed_size)}</td>
      <td data-label="${escapeHtml(t("col_ratio"))}" class="mono">${e.is_dir || !e.size ? "-" : e.ratio.toFixed(1) + "%"}</td>
      <td data-label="${escapeHtml(t("col_method"))}"><span class="pill-tag">${escapeHtml(e.method)}</span></td>
      <td data-label="${escapeHtml(t("col_mod"))}" class="mono tabular">${escapeHtml(fmtDateTime(e.modified))}</td>
      <td data-label="${escapeHtml(t("col_crc"))}" class="mono">${e.crc32 ? e.crc32.toString(16).toUpperCase().padStart(8, "0") : "-"}</td>
    </tr>`;
  }

  function ensureExpTableDelegation() {
    if (expVirtualBound) return;
    const body = $("expTableBody");
    if (!body) return;
    expVirtualBound = true;
    const wrap = body.closest(".table-wrap");
    if (wrap) {
      wrap.addEventListener("scroll", () => {
        if (expVirtualRows.length <= 120) return;
        if (expVirtualRaf) return;
        expVirtualRaf = requestAnimationFrame(() => {
          expVirtualRaf = null;
          renderVirtualSlice();
        });
      }, { passive: true });
    }
    const selectRow = (tr, ev) => {
      const idx = Number(tr.dataset.vidx);
      const e = expVirtualRows[idx];
      if (!e) return;
      if (e.__upDir) {
        const parts = state.archiveDir.split("/").filter(Boolean);
        parts.pop();
        state.archiveDir = parts.join("/");
        renderArchiveEntries();
        return;
      }
      if (ev && ev.ctrlKey) {
        if (state.selectedEntries.has(e.path)) state.selectedEntries.delete(e.path);
        else state.selectedEntries.add(e.path);
        tr.classList.toggle("selected", state.selectedEntries.has(e.path));
      } else {
        state.selectedEntries.clear();
        state.selectedEntries.add(e.path);
        body.querySelectorAll("tr.selected").forEach((r) => r.classList.remove("selected"));
        tr.classList.add("selected");
      }
      if (!e.is_dir) loadPreview(e.path);
    };
    const activateRow = (tr) => {
      const idx = Number(tr.dataset.vidx);
      const e = expVirtualRows[idx];
      if (!e) return;
      if (e.__upDir) {
        const parts = state.archiveDir.split("/").filter(Boolean);
        parts.pop();
        state.archiveDir = parts.join("/");
        renderArchiveEntries();
      } else if (e.is_dir) {
        state.archiveDir = e.path.replace(/\/+$/, "");
        renderArchiveEntries();
      } else {
        openOrRunEntry(e.path, false);
      }
    };
    body.addEventListener("click", (ev) => {
      const tr = ev.target.closest("tr[data-vidx]");
      if (tr) selectRow(tr, ev);
    });
    body.addEventListener("dblclick", (ev) => {
      const tr = ev.target.closest("tr[data-vidx]");
      if (tr) activateRow(tr);
    });
    body.addEventListener("keydown", (ev) => {
      const tr = ev.target.closest("tr[data-vidx]");
      if (!tr) return;
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        if (ev.key === "Enter") activateRow(tr);
        else selectRow(tr, ev);
      }
    });
  }

  function renderArchiveEntries() {
    ensureExpTableDelegation();
    renderCrumbs();
    const body = $("expTableBody");
    if (!body) return;
    if (!state.archive) {
      expVirtualRows = [];
      body.innerHTML = "";
      return;
    }

    document.querySelectorAll("#view-explorer th[data-sort]").forEach((th) => {
      const key = th.dataset.sort;
      const base = t(th.dataset.i18n || "") || key.toUpperCase();
      th.textContent = state.sortCol === key ? `${base} ${state.sortDir === 1 ? "▲" : "▼"}` : base;
    });
    const tb = $("btnToggleTree");
    if (tb) {
      tb.textContent = t(state.treeMode ? "btn_flat_view" : "btn_tree_view");
      tb.setAttribute("aria-pressed", state.treeMode ? "true" : "false");
    }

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
      rows.unshift({ __upDir: true, is_dir: true, path: ".." });
    }
    expVirtualRows = rows;
    const wrap = body.closest(".table-wrap");
    if (wrap) wrap.scrollTop = 0;
    renderVirtualSlice();
  }

  function buildStreamUrl(entryPath) {
    if (!state.archive) return "";
    const qs = new URLSearchParams({
      archive: state.archive.path,
      entry: entryPath,
      password: $("expPassword").value || "",
      encoding: state.curEncoding || "auto",
    });
    if (state.token) qs.set("token", state.token);
    return `/api/archive/stream?${qs.toString()}`;
  }

  function extOfEntry(entryPath) {
    const fn = String(entryPath || "").split("/").pop() || "";
    const dot = fn.lastIndexOf(".");
    return dot >= 0 ? fn.slice(dot + 1).toLowerCase() : "";
  }

  function isInAppViewable(entryPath) {
    const ext = extOfEntry(entryPath);
    return new Set([
      "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif",
      "mp4", "m4v", "webm", "mov", "ogv",
      "mp3", "wav", "ogg", "oga", "flac", "m4a", "aac", "opus",
      "pdf", "html", "htm",
      "txt", "md", "log", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "csv",
      "rs", "js", "ts", "py", "cs", "cpp", "c", "h", "hpp", "java", "go", "css", "sh", "ps1", "bat", "sql",
    ]).has(ext);
  }

  function renderVrunBar() {
    const bar = $("expVrunBar");
    if (!bar) return;
    const list = state.vrunSessions || [];
    if (!list.length) {
      bar.classList.add("hidden");
      bar.innerHTML = "";
      return;
    }
    const totalB = list.reduce((a, s) => a + (s.staged_bytes || 0), 0);
    const names = list.map((s) => s.file_name).slice(0, 3).join(", ");
    bar.classList.remove("hidden");
    bar.innerHTML = `<span><strong>${escapeHtml(t("vrun_active_lbl"))}:</strong> ${list.length} (${escapeHtml(names)} - ${fmtBytes(totalB)})</span><button class="btn-3d sm" type="button" id="btnVrunCleanAll">${escapeHtml(t("vrun_clean_now"))}</button>`;
    const btn = $("btnVrunCleanAll");
    if (btn) {
      btn.onclick = async () => {
        try {
          const res = await api("/api/vrun/cleanup", { method: "POST", body: JSON.stringify({}) });
          state.vrunSessions = res.sessions || [];
          renderVrunBar();
          toast(t("vrun_cleaned"));
        } catch (e) { toast(e.message, "err"); }
      };
    }
  }

  function updateViewerImgTransform() {
    const img = document.querySelector("#viewerBody img");
    if (!img) return;
    const zoomed = Math.abs(state.viewerZoom - 1) > 0.01;
    img.classList.toggle("zoomed", zoomed);
    img.style.transform = `scale(${state.viewerZoom}) rotate(${state.viewerRot}deg)`;
    $("btnViewerZoomFit").textContent = zoomed ? `${Math.round(state.viewerZoom * 100)}%` : t("viewer_fit");
  }

  function closeViewerModal() {
    const body = $("viewerBody");
    if (body) body.innerHTML = "";
    state.viewerEntry = null;
    closeModalEl("viewerBackdrop");
  }

  async function openZeroDiskViewer(entryPath) {
    if (!state.archive) return;
    const ext = extOfEntry(entryPath);
    const fn = entryPath.split("/").pop() || entryPath;
    state.viewerEntry = entryPath;
    state.viewerZoom = 1;
    state.viewerRot = 0;
    $("viewerTitle").textContent = fn;
    const infoEntry = (state.archive.entries || []).find((x) => x.path === entryPath);
    $("viewerMeta").textContent = infoEntry ? fmtBytes(infoEntry.size) : "-";

    const body = $("viewerBody");
    const zoomBar = $("viewerZoomControls");
    const url = buildStreamUrl(entryPath);
    const isImg = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif"].includes(ext);
    const isVid = ["mp4", "m4v", "webm", "mov", "ogv"].includes(ext);
    const isAud = ["mp3", "wav", "ogg", "oga", "flac", "m4a", "aac", "opus"].includes(ext);
    const isPdf = ext === "pdf";
    const isHtml = ext === "html" || ext === "htm";

    zoomBar.classList.toggle("hidden", !isImg);
    body.innerHTML = "";

    if (isImg) {
      const img = document.createElement("img");
      img.src = url;
      img.alt = fn;
      img.onload = () => {
        if (img.naturalWidth && img.naturalHeight) {
          $("viewerMeta").textContent = `${img.naturalWidth}x${img.naturalHeight} | ${infoEntry ? fmtBytes(infoEntry.size) : ""}`;
        }
      };
      body.appendChild(img);
      updateViewerImgTransform();
    } else if (isVid) {
      const v = document.createElement("video");
      v.controls = true;
      v.autoplay = true;
      v.src = url;
      body.appendChild(v);
    } else if (isAud) {
      const a = document.createElement("audio");
      a.controls = true;
      a.autoplay = true;
      a.src = url;
      body.appendChild(a);
    } else if (isPdf || isHtml) {
      const f = document.createElement("iframe");
      f.src = url;
      f.setAttribute("sandbox", "");
      body.appendChild(f);
    } else {
      const pre = document.createElement("pre");
      pre.textContent = t("preview_loading");
      body.appendChild(pre);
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
        pre.textContent = p.content + (p.truncated ? `\n\n... [${t("preview_truncated")}]` : "");
      } catch (e) {
        pre.textContent = e.message;
      }
    }
    openModalEl("viewerBackdrop");
  }

  async function runEntryInOs(entryPath) {
    if (!state.archive) return;
    try {
      const res = await api("/api/archive/run", {
        method: "POST",
        body: JSON.stringify({
          archive_path: state.archive.path,
          entry_path: entryPath,
          password: $("expPassword").value || "",
          encoding: state.curEncoding || "auto",
          with_deps: true,
        }),
      });
      if (res.session) {
        const exists = state.vrunSessions.some((s) => s.id === res.session.id);
        if (!exists) state.vrunSessions.push(res.session);
        renderVrunBar();
      }
      toast(`${t("vrun_started")}: ${entryPath.split("/").pop()}`);
    } catch (e) {
      toast(e.message, "err");
    }
  }

  function openOrRunEntry(entryPath, forceOs) {
    if (!state.archive || !entryPath) return;
    if (!forceOs && isInAppViewable(entryPath)) {
      openZeroDiskViewer(entryPath);
    } else {
      runEntryInOs(entryPath);
    }
  }

  let previewAbortCtrl = null;
  let previewReqSeq = 0;

  async function loadPreview(entryPath) {
    if (!state.archive) return;
    if (previewAbortCtrl) {
      try { previewAbortCtrl.abort(); } catch {}
    }
    previewAbortCtrl = new AbortController();
    const mySeq = ++previewReqSeq;
    state.curPreview = entryPath;
    $("previewMeta").textContent = t("preview_loading");
    $("btnPreviewExpand")?.classList.remove("hidden");
    try {
      const p = await api("/api/archive/preview", {
        method: "POST",
        signal: previewAbortCtrl.signal,
        body: JSON.stringify({
          archive_path: state.archive.path,
          entry_path: entryPath,
          password: $("expPassword").value || "",
          encoding: state.curEncoding || "auto",
        }),
      });
      if (mySeq !== previewReqSeq) return;
      const dims = p.width && p.height ? ` | ${p.width}x${p.height}` : "";
      $("previewMeta").textContent = `${p.kind.toUpperCase()}${dims} | ${fmtBytes(p.size)}`;
      const box = $("previewBody");
      box.classList.remove("preview-media");
      if (p.kind === "image") {
        box.classList.add("preview-media");
        box.innerHTML = "";
        const img = document.createElement("img");
        img.src = `data:${p.mime};base64,${p.content}`;
        img.alt = p.file_name;
        img.title = t("btn_preview_expand");
        img.onclick = () => openZeroDiskViewer(entryPath);
        box.appendChild(img);
      } else if (p.kind === "video") {
        box.classList.add("preview-media");
        box.innerHTML = "";
        const v = document.createElement("video");
        v.controls = true;
        v.preload = "metadata";
        v.src = buildStreamUrl(entryPath);
        box.appendChild(v);
      } else if (p.kind === "audio") {
        box.classList.add("preview-media");
        box.innerHTML = `<div style="font-size:12px;color:var(--muted);text-align:center;">${escapeHtml(p.file_name)}</div>`;
        const a = document.createElement("audio");
        a.controls = true;
        a.src = buildStreamUrl(entryPath);
        box.appendChild(a);
      } else if (p.kind === "pdf") {
        box.classList.add("preview-media");
        box.innerHTML = `<div style="font-size:12.5px;color:var(--muted);text-align:center;">${escapeHtml(t("viewer_pdf_hint"))}</div><button class="btn-3d primary sm" type="button" id="btnPreviewOpenPdf">${escapeHtml(t("btn_preview_expand"))}</button>`;
        const b = $("btnPreviewOpenPdf");
        if (b) b.onclick = () => openZeroDiskViewer(entryPath);
      } else if (p.kind === "binary") {
        box.textContent = p.content || t("preview_binary_hint");
      } else if (p.too_large) {
        box.textContent = p.content || t("preview_too_large");
      } else {
        box.textContent = p.content + (p.truncated ? `\n\n... [${t("preview_truncated")}]` : "");
      }
    } catch (e) {
      if (e && e.name === "AbortError") return;
      if (mySeq !== previewReqSeq) return;
      $("previewMeta").textContent = t("preview_err");
      const box = $("previewBody");
      box.classList.remove("preview-media");
      box.textContent = e.message;
    }
  }

  function renderPackSources() {
    const list = $("packSourcesList");
    if (!list) return;
    $("packCount").textContent = String(state.packSources.length);
    if (!state.packSources.length) {
      list.innerHTML = `<div style="color:var(--muted);padding:16px;text-align:center;">${escapeHtml(t("pack_empty_src"))}</div>`;
      return;
    }
    const frag = document.createDocumentFragment();
    state.packSources.forEach((p, idx) => {
      const row = document.createElement("div");
      row.className = "source-chip";
      const lbl = escapeHtml(t("btn_delete"));
      row.innerHTML = `<span class="mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(p)}</span><button class="btn-3d sm danger icon-sq" type="button" aria-label="${lbl}" title="${lbl}" style="width:26px;height:26px;"><svg class="storm-ico" viewBox="0 0 24 24" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="3 6 5 6 21 6" stroke="var(--ico-amber)"/><path d="M19 6l-1 14H6L5 6" stroke="var(--ico-rose)"/><line x1="10" y1="11" x2="10" y2="17" stroke="var(--ico-amber)"/><line x1="14" y1="11" x2="14" y2="17" stroke="var(--ico-amber)"/></svg></button>`;
      row.querySelector("button").addEventListener("click", () => {
        state.packSources.splice(idx, 1);
        renderPackSources();
      });
      frag.appendChild(row);
    });
    list.innerHTML = "";
    list.appendChild(frag);
    if (!$("packOutPath").value && state.packSources[0]) {
      const first = state.packSources[0].replace(/[\\/]+$/, "");
      const base = first.split(/[\\/]/).pop() || "archive";
      const parent = first.slice(0, Math.max(0, first.length - base.length));
      const parentClean = parent.replace(/[\\/]+$/, "");
      const parentName = parentClean.split(/[\\/]/).pop() || "";
      let stem = (state.packSources.length > 1 && parentName && !parentName.endsWith(":")) ? parentName : base;
      if (state.packSources.length === 1) {
        const dot = stem.lastIndexOf(".");
        if (dot > 0) stem = stem.slice(0, dot);
      }
      $("packOutPath").value = `${parent}${stem}.${state.curPackFmt}`;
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
    const frag = document.createDocumentFragment();
    const colName = escapeHtml(t("col_name"));
    const colSize = escapeHtml(t("col_size"));
    const colMod = escapeHtml(t("col_mod"));
    (state.fsEntries || []).slice(0, 500).forEach((e) => {
      const tr = document.createElement("tr");
      tr.tabIndex = 0;
      const prefix = e.is_dir ? `[${t("dir_tag")}] ` : "";
      tr.innerHTML = `<td data-label="${colName}">${escapeHtml(prefix + e.name)}</td><td data-label="${colSize}" class="mono">${e.is_dir ? "-" : fmtBytes(e.size)}</td><td data-label="${colMod}" class="mono tabular">${escapeHtml(fmtDateTime(e.modified))}</td>`;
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
      frag.appendChild(tr);
    });
    body.innerHTML = "";
    body.appendChild(frag);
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
    if (badge) {
      badge.textContent = String(active.length);
      badge.classList.toggle("hidden", active.length === 0);
    }
    renderFooter();

    const chartSource = active[0] || state.jobs[0];
    const samples = chartSource ? chartSource.speed_history : [];
    const peak = samples.length ? Math.max(...samples.map((s) => s.mb_s || 0)) : 0;
    if ($("chartPeakLbl")) $("chartPeakLbl").textContent = `${peak.toFixed(0)} ${t("unit_mbs")} ${t("unit_peak")}`;
    if (state.curView === "tasks") {
      window.StormCharts.drawThroughputChart($("speedChart"), samples);
    }

    const list = $("jobsList");
    if (!list) return;
    if (!state.jobs.length) {
      list.innerHTML = `<div class="card" style="text-align:center;color:var(--muted);">${escapeHtml(t("jobs_empty"))}</div>`;
      return;
    }
    const frag = document.createDocumentFragment();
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
          ${j.error ? `<span style="color:var(--rose);">${escapeHtml(j.error)}</span>` : ""}
        </div>
      `;
      card.querySelectorAll("[data-act]").forEach((b) => {
        b.addEventListener("click", () => api("/api/jobs/control", { method: "POST", body: JSON.stringify({ id: b.dataset.id, action: b.dataset.act }) }));
      });
      card.querySelectorAll("[data-open]").forEach((b) => {
        b.addEventListener("click", () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "show_explorer", arg: b.dataset.open }) }));
      });
      frag.appendChild(card);
    });
    list.innerHTML = "";
    list.appendChild(frag);
  }

  function renderBenchTable() {
    const body = $("benchTableBody");
    if (!body) return;
    const frag = document.createDocumentFragment();
    state.benchRows.forEach((r) => {
      const tr = document.createElement("tr");
      const ok = Boolean(r.verified || r.ok);
      tr.innerHTML = `
        <td data-label="${escapeHtml(t("bcol_engine"))}"><strong>${escapeHtml(r.tool)}</strong></td>
        <td data-label="${escapeHtml(t("col_format"))}"><span class="pill-tag">${escapeHtml(r.format)}</span></td>
        <td data-label="${escapeHtml(t("bcol_profile"))}">${escapeHtml(r.profile)}</td>
        <td data-label="${escapeHtml(t("bcol_size"))}" class="mono">${Number(r.output_mb || 0).toFixed(2)} ${escapeHtml(t("unit_mb"))}</td>
        <td data-label="${escapeHtml(t("col_ratio"))}" class="mono">${Number(r.ratio_pct || 0).toFixed(1)}%</td>
        <td data-label="${escapeHtml(t("bcol_pack"))}" class="mono" style="color:var(--ico-emerald);font-weight:700;">${Number(r.pack_mb_s || 0).toFixed(1)} ${escapeHtml(t("unit_mbs"))}</td>
        <td data-label="${escapeHtml(t("bcol_unpack"))}" class="mono" style="color:var(--ico-cyan);font-weight:700;">${Number(r.unpack_mb_s || 0).toFixed(1)} ${escapeHtml(t("unit_mbs"))}</td>
        <td data-label="${escapeHtml(t("bcol_ok"))}" style="color:${ok ? "var(--ico-emerald)" : "var(--ico-rose)"};font-weight:700;">${escapeHtml(ok ? t("ok_label") : t("err_label"))}</td>
      `;
      frag.appendChild(tr);
    });
    body.innerHTML = "";
    body.appendChild(frag);
    window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows);
  }

  function renderThemeChips() {
    const grid = $("themeChips");
    if (!grid) return;
    const curTheme = normalizeThemeId(state.settings.theme || "day");
    const frag = document.createDocumentFragment();
    THEMES.forEach((th) => {
      const b = document.createElement("button");
      b.type = "button";
      b.dataset.theme = th.id;
      b.className = `theme-chip${curTheme === th.id ? " active" : ""}`;
      b.innerHTML = `<span class="theme-swatch" style="background:${th.swatch};"></span><span>${escapeHtml(th.name)}</span>`;
      b.addEventListener("click", () => {
        previewHover.theme = null;
        saveSettingsPatch({ theme: th.id });
        applyAppearance();
      });
      frag.appendChild(b);
    });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderAccentDots() {
    const grid = $("accentDots");
    if (!grid) return;
    const curAcc = String(state.settings.accent || "#8B5CF6").toUpperCase();
    const frag = document.createDocumentFragment();
    ACCENTS.forEach((hex) => {
      const d = document.createElement("button");
      d.type = "button";
      d.dataset.accent = hex;
      d.className = `accent-dot${curAcc === hex ? " active" : ""}`;
      d.style.background = hex;
      d.title = hex;
      d.setAttribute("aria-label", hex);
      d.addEventListener("click", () => {
        previewHover.accent = null;
        saveSettingsPatch({ accent: hex });
        applyAppearance();
      });
      frag.appendChild(d);
    });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderStructureGrid() {
    const grid = $("structGrid");
    if (!grid) return;
    const cur = state.settings.nav_structure || "s1";
    const frag = document.createDocumentFragment();
    STRUCTURES.forEach((st) => {
      const b = document.createElement("button");
      b.type = "button";
      b.dataset.struct = st.id;
      b.className = `hyp-opt-btn${cur === st.id ? " active" : ""}`;
      b.textContent = t(st.key);
      b.addEventListener("click", () => {
        saveSettingsPatch({ nav_structure: st.id });
        applyAppearance();
      });
      frag.appendChild(b);
    });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderIconPackGrid() {
    const grid = $("iconPackGrid");
    if (!grid) return;
    const cur = state.settings.icon_pack || "studio_3d";
    const frag = document.createDocumentFragment();
    ICON_PACKS.forEach((pk) => {
      const b = document.createElement("button");
      b.type = "button";
      b.dataset.iconPack = pk.id;
      b.className = `hyp-opt-btn${cur === pk.id ? " active" : ""}`;
      b.textContent = t(pk.key);
      b.addEventListener("click", () => {
        saveSettingsPatch({ icon_pack: pk.id });
        applyAppearance();
      });
      frag.appendChild(b);
    });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderLayoutViewGrid() {
    const grid = $("layoutViewGrid");
    if (!grid) return;
    const cur = state.settings.layout_view || "flagship";
    const frag = document.createDocumentFragment();
    LAYOUT_VIEWS.forEach((vw) => {
      const b = document.createElement("button");
      b.type = "button";
      b.dataset.layoutView = vw.id;
      b.className = `hyp-opt-btn${cur === vw.id ? " active" : ""}`;
      b.textContent = t(vw.key);
      b.addEventListener("click", () => {
        saveSettingsPatch({ layout_view: vw.id });
        applyAppearance();
      });
      frag.appendChild(b);
    });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderFontPills() {
    const grid = $("fontPills");
    if (!grid) return;
    const activeFontId = normalizeFontId(state.settings.font || "Century Gothic");
    const frag = document.createDocumentFragment();
    FONTS.forEach((f) => {
      const p = document.createElement("button");
      p.type = "button";
      p.dataset.font = f.id;
      p.className = `font-pill${activeFontId === f.id ? " active" : ""}`;
      p.style.fontFamily = f.family;
      p.textContent = f.label;
      p.addEventListener("click", () => {
        previewHover.font = null;
        saveSettingsPatch({ font: f.id });
        applyAppearance();
      });
      frag.appendChild(p);
    });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderAssocGrid() {
    const grid = $("assocGrid");
    if (!grid) return;
    const q = ($("assocSearch")?.value || "").trim().toLowerCase();
    const frag = document.createDocumentFragment();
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
        frag.appendChild(lbl);
      });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderFormatsMatrix() {
    const grid = $("formatsMatrixGrid");
    if (!grid) return;
    const q = ($("fmtMatrixSearch")?.value || "").trim().toLowerCase();
    const frag = document.createDocumentFragment();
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
        frag.appendChild(card);
      });
    grid.innerHTML = "";
    grid.appendChild(frag);
  }

  function renderVault(vault) {
    const box = $("vaultList");
    if (!box) return;
    const list = Array.isArray(vault) ? vault : [];
    if (!list.length) {
      box.innerHTML = `<div class="vault-empty">${escapeHtml(t("vault_empty"))}</div>`;
      return;
    }
    const frag = document.createDocumentFragment();
    list.forEach((v) => {
      const card = document.createElement("div");
      card.className = "vault-card";
      const sites = Array.isArray(v.sites) ? v.sites : [];
      const sitePills = sites.length
        ? sites.map((s) => `<span class="site-pill mono">${escapeHtml(s)}</span>`).join("")
        : `<span class="site-pill global">${escapeHtml(t("vault_no_sites"))}</span>`;
      const autoPill = v.auto_apply !== false
        ? `<span class="site-pill auto">${escapeHtml(t("vault_auto_badge"))}</span>`
        : "";
      const uses = Number(v.use_count || 0);
      const usesHtml = `<span class="pill-tag tabular">${escapeHtml(t("vault_uses_lbl"))}: ${uses}</span>`;
      card.innerHTML = `
        <div class="vault-card-main">
          <div class="vault-card-top">
            <span class="vault-card-title">${escapeHtml(v.label)}</span>
            ${autoPill}
            ${usesHtml}
          </div>
          <div class="vault-sites">${sitePills}</div>
        </div>
        <div class="vault-card-actions">
          <button class="btn-3d sm" data-act="edit" type="button">${escapeHtml(t("btn_edit"))}</button>
          <button class="btn-3d sm danger" data-act="del" type="button">${escapeHtml(t("btn_delete"))}</button>
        </div>
      `;
      card.querySelector('[data-act="edit"]').addEventListener("click", () => openSaveKeyModal(v));
      card.querySelector('[data-act="del"]').addEventListener("click", async () => {
        const res = await api("/api/vault/delete", { method: "POST", body: JSON.stringify({ id: v.id }) });
        state.settings.password_vault = res.vault;
        if (state.curPackVaultId === v.id) { state.curPackVaultId = ""; renderPackVaultHint(); }
        renderVault(res.vault);
      });
      frag.appendChild(card);
    });
    box.innerHTML = "";
    box.appendChild(frag);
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
    openModalEl("updateBackdrop");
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
  window.__stormOnUpdateResult = function (info) {
    if (info && info.has_update) showUpdateModal(info);
  };

  function openModalEl(id) {
    const el = $(id);
    if (!el) return;
    el.classList.remove("modal-closing");
    el.classList.remove("hidden");
    requestAnimationFrame(() => syncWinMaxSnapRect(true));
  }

  function closeModalEl(id, immediate) {
    const el = $(id);
    if (!el || el.classList.contains("hidden")) return;
    stormCloseSelectMenu();
    if (id === "settingsBackdrop") persistSettingsModalSize();
    if (immediate) {
      el.classList.remove("modal-closing");
      el.classList.add("hidden");
      requestAnimationFrame(() => syncWinMaxSnapRect(true));
      return;
    }
    el.classList.add("modal-closing");
    setTimeout(() => {
      el.classList.remove("modal-closing");
      el.classList.add("hidden");
      requestAnimationFrame(() => syncWinMaxSnapRect(true));
    }, 160);
  }

  function openSettings() {
    applySettingsModalSize();
    openModalEl("settingsBackdrop");
    renderAssocGrid();
    renderThemeChips();
    renderAccentDots();
    renderStructureGrid();
    renderIconPackGrid();
    renderLayoutViewGrid();
    renderFontPills();
    applyAppearancePreview();
    renderAboutAndSystem();
    populateLanguageSelect();
    const selScale = $("setScale");
    if (selScale) selScale.value = state.settings.scale || "auto";
    stormSyncAllSelects();
  }

  /* Ctrl+K Smart Search & Hotkeys (?) (P1-125) */
  function buildSmartSearchItems(query) {
    const q = String(query || "").trim().toLowerCase();
    const items = [
      { kind: t("ctrlk_type_view"), label: t("nav_explorer"), hint: "Explorer", run: () => switchView("explorer") },
      { kind: t("ctrlk_type_view"), label: t("nav_pack"), hint: "HyperZIP", run: () => switchView("pack") },
      { kind: t("ctrlk_type_view"), label: t("nav_tasks"), hint: "Queue", run: () => switchView("tasks") },
      { kind: t("ctrlk_type_view"), label: t("nav_convert"), hint: "Batch", run: () => switchView("convert") },
      { kind: t("ctrlk_type_view"), label: t("nav_tools"), hint: "Hash / Diff / Repair", run: () => switchView("tools") },
      { kind: t("ctrlk_type_view"), label: t("nav_bench"), hint: "WinRAR / 7-Zip", run: () => switchView("benchmark") },
      { kind: t("ctrlk_type_view"), label: t("nav_guide"), hint: "F1", run: () => switchView("guide") },
      { kind: t("ctrlk_type_action"), label: t("btn_open_arch"), hint: "Open", run: () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_archive" }) }) },
      { kind: t("ctrlk_type_action"), label: t("btn_formats_matrix"), hint: "160+", run: () => { renderFormatsMatrix(); openModalEl("formatsBackdrop"); } },
      { kind: t("ctrlk_type_action"), label: t("settings_title"), hint: "Settings", run: openSettings },
      { kind: t("ctrlk_type_action"), label: t("hotkeys_title"), hint: "?", run: openHotkeysModal },
    ];
    if (state.archive && Array.isArray(state.archive.entries)) {
      let added = 0;
      for (const e of state.archive.entries) {
        if (q && !e.path.toLowerCase().includes(q)) continue;
        items.push({
          kind: t("ctrlk_type_entry"),
          label: e.path,
          hint: e.is_dir ? "DIR" : fmtBytes(e.size),
          run: () => {
            switchView("explorer");
            if (e.is_dir) {
              state.archiveDir = e.path.replace(/\/+$/, "");
              renderArchiveEntries();
            } else {
              state.selectedEntries.clear();
              state.selectedEntries.add(e.path);
              renderArchiveEntries();
              loadPreview(e.path);
            }
          },
        });
        if (++added >= 24) break;
      }
    }
    return items.filter((it) => !q || it.label.toLowerCase().includes(q) || it.kind.toLowerCase().includes(q) || it.hint.toLowerCase().includes(q));
  }

  function renderCtrlKList() {
    const list = $("ctrlKList");
    const inp = $("ctrlKInput");
    if (!list) return;
    const items = buildSmartSearchItems(inp ? inp.value : "");
    state.ctrlKItems = items;
    if (state.ctrlKIndex >= items.length) state.ctrlKIndex = 0;
    if (!items.length) {
      list.innerHTML = `<div class="vault-empty">${escapeHtml(t("ctrlk_empty"))}</div>`;
      return;
    }
    const frag = document.createDocumentFragment();
    items.forEach((it, idx) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.role = "option";
      btn.className = `hyp-cmd-item${idx === state.ctrlKIndex ? " selected" : ""}`;
      btn.setAttribute("aria-selected", idx === state.ctrlKIndex ? "true" : "false");
      btn.innerHTML = `<span><span class="pill-tag" style="margin-right:6px;">${escapeHtml(it.kind)}</span>${escapeHtml(it.label)}</span><span class="mono" style="font-size:11px;">${escapeHtml(it.hint)}</span>`;
      btn.addEventListener("click", () => {
        closeModalEl("ctrlKBackdrop", true);
        it.run();
      });
      frag.appendChild(btn);
    });
    list.innerHTML = "";
    list.appendChild(frag);
  }

  function openCtrlKModal() {
    state.ctrlKIndex = 0;
    if ($("ctrlKInput")) $("ctrlKInput").value = "";
    renderCtrlKList();
    openModalEl("ctrlKBackdrop");
    setTimeout(() => $("ctrlKInput")?.focus(), 20);
  }

  function openHotkeysModal() {
    const body = $("hotkeysTableBody");
    if (body) {
      const rows = [
        ["F11", t("hk_fullscreen")],
        ["Ctrl+K", t("hk_smart_search")],
        ["Ctrl+,", t("hk_settings")],
        ["?", t("hk_hotkeys")],
        ["Ctrl+B", t("hk_toggle_sidebar")],
        ["Ctrl+F", t("hk_search_arch")],
        ["Ctrl+1..6", t("hk_switch_tabs")],
        ["Ctrl++ / - / 0", t("hk_zoom")],
        ["F5 / Ctrl+R", t("hk_refresh")],
        ["F1", t("hk_guide")],
        ["F2", t("hk_rename")],
        ["Esc", t("hk_close_modal")],
      ];
      const frag = document.createDocumentFragment();
      const colKey = escapeHtml(t("hk_col_key"));
      const colAct = escapeHtml(t("hk_col_action"));
      rows.forEach(([k, act]) => {
        const tr = document.createElement("tr");
        tr.innerHTML = `<td data-label="${colKey}"><span class="pill-tag mono">${escapeHtml(k)}</span></td><td data-label="${colAct}">${escapeHtml(act)}</td>`;
        frag.appendChild(tr);
      });
      body.innerHTML = "";
      body.appendChild(frag);
    }
    openModalEl("hotkeysBackdrop");
  }

  window.__stormRequestExit = function () {
    openModalEl("exitConfirmModal");
  };

  function closeTopModal() {
    if ($("stormSelectPortal")) {
      stormCloseSelectMenu();
      return true;
    }
    const openDd = document.querySelector(".storm-dd.open");
    if (openDd) {
      openDd.classList.remove("open");
      return true;
    }
    const order = [
      "exitConfirmModal", "ctrlKBackdrop", "hotkeysBackdrop", "viewerBackdrop",
      "saveKeyModal", "exportBackdrop", "searchBackdrop", "renameBackdrop",
      "commentBackdrop", "analyzeBackdrop", "formatsBackdrop", "updateBackdrop", "settingsBackdrop",
    ];
    for (const id of order) {
      const el = $(id);
      if (el && !el.classList.contains("hidden")) {
        if (id === "viewerBackdrop") closeViewerModal();
        else closeModalEl(id);
        return true;
      }
    }
    return false;
  }

  function persistSettingsModalSize() {
    const m = $("settingsModal");
    if (!m) return;
    const rect = m.getBoundingClientRect();
    const w = Math.round(rect.width);
    const h = Math.round(rect.height);
    if (w >= 480 && h >= 360) {
      saveSettingsPatch({ settings_modal_w: w, settings_modal_h: h });
    }
  }

  function bindSidebarResizer() {
    const resizer = $("sidebarResizer");
    const sidebar = $("sidebar");
    if (!resizer || !sidebar) return;

    const onDown = (e) => {
      if (e.button !== undefined && e.button !== 0) return;
      if (document.body.classList.contains("sidebar-collapsed")) return;
      e.preventDefault();
      const startX = e.clientX;
      const startW = sidebar.getBoundingClientRect().width;
      const isRtl = document.documentElement.dir === "rtl";
      resizer.classList.add("dragging");

      const onMove = (ev) => {
        const dx = isRtl ? (startX - ev.clientX) : (ev.clientX - startX);
        setSidebarWidthPx(startW + dx);
      };
      const onUp = () => {
        resizer.classList.remove("dragging");
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        const w = Math.round(sidebar.getBoundingClientRect().width);
        saveSettingsPatch({ sidebar_width: w });
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    };

    resizer.addEventListener("pointerdown", onDown);
    resizer.addEventListener("dblclick", () => {
      const defW = setSidebarWidthPx(268);
      saveSettingsPatch({ sidebar_width: defW });
    });
    resizer.addEventListener("keydown", (e) => {
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      e.preventDefault();
      const isRtl = document.documentElement.dir === "rtl";
      const step = e.shiftKey ? 20 : 8;
      const sign = (e.key === "ArrowRight" ? 1 : -1) * (isRtl ? -1 : 1);
      const cur = sidebar.getBoundingClientRect().width;
      const w = setSidebarWidthPx(cur + sign * step);
      saveSettingsPatch({ sidebar_width: w });
    });
  }

  function bindModalResize() {
    const modal = $("settingsModal");
    if (!modal) return;
    modal.querySelectorAll(".m-resize").forEach((handle) => {
      handle.addEventListener("pointerdown", (e) => {
        e.preventDefault();
        e.stopPropagation();
        const dir = handle.dataset.mdir || "se";
        const isRtl = document.documentElement.dir === "rtl";
        const startX = e.clientX, startY = e.clientY;
        const rect = modal.getBoundingClientRect();
        const startW = rect.width, startH = rect.height;
        const onMove = (ev) => {
          const dx = ev.clientX - startX;
          const dy = ev.clientY - startY;
          const vw = window.innerWidth;
          const vh = window.innerHeight;
          const minW = Math.min(540, Math.max(320, vw - 24));
          const minH = Math.min(420, Math.max(320, vh - 24));
          const limW = Math.max(minW, vw - 32);
          const limH = Math.max(minH, vh - 24);
          let nw = startW;
          let nh = startH;
          if (dir === "se" && isRtl) nw = startW - dx * 2;
          else if (dir.includes("e")) nw = startW + dx * 2;
          else if (dir.includes("w")) nw = startW - dx * 2;
          if (dir.includes("s")) nh = startH + dy * 2;
          else if (dir.includes("n")) nh = startH - dy * 2;
          modal.style.width = `${Math.round(Math.max(minW, Math.min(limW, nw)))}px`;
          modal.style.height = `${Math.round(Math.max(minH, Math.min(limH, nh)))}px`;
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

  function bindAppearanceLivePreview() {
    const groups = [
      { id: "themeChips", key: "theme", attr: "data-theme" },
      { id: "accentDots", key: "accent", attr: "data-accent" },
      { id: "fontPills", key: "font", attr: "data-font" },
    ];
    groups.forEach(({ id, key, attr }) => {
      const box = $(id);
      if (!box) return;
      const enter = (e) => {
        const btn = e.target.closest(`[${attr}]`);
        if (!btn) return;
        previewHover[key] = btn.getAttribute(attr);
        applyAppearancePreview();
      };
      const leave = () => {
        previewHover[key] = null;
        applyAppearancePreview();
      };
      box.addEventListener("pointerover", enter);
      box.addEventListener("focusin", enter);
      box.addEventListener("pointerleave", leave);
      box.addEventListener("focusout", (e) => {
        if (!box.contains(e.relatedTarget)) leave();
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
        } else if (msg.type === "vrun") {
          state.vrunSessions = msg.sessions || [];
          renderVrunBar();
        } else if (msg.type === "telemetry") {
          state.telemetry = { cpu_pct: msg.cpu_pct || 0, ram_mb: msg.ram_mb || 0 };
          renderFooter();
        } else if (msg.type === "resync") {
          api("/api/bootstrap").then((b) => {
            state.jobs = b.jobs || [];
            state.vrunSessions = b.vrun_sessions || [];
            renderJobs();
            renderVrunBar();
          }).catch(() => {});
        }
      } catch {}
    };
  }

  async function init() {
    try {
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
      state.vrunSessions = boot.vrun_sessions || [];
      state.drives = boot.drives || ["C:\\"];
      state.telemetry = boot.telemetry || { cpu_pct: 0, ram_mb: 0 };
      compactMode = Boolean(state.settings.compact_mode);
      renderVrunBar();

      state.curPackFmt = state.settings.default_format || "zip";
      state.curPackProfile = state.settings.resource_profile || "balanced";

      const defLvl = Math.max(0, Math.min(6, Number(state.settings.default_level ?? 3)));
      if ($("packLevel")) $("packLevel").value = String(defLvl);
      if ($("packLevelLbl")) $("packLevelLbl").textContent = String(defLvl);
      if ($("chkAutoStore")) $("chkAutoStore").checked = state.settings.smart_auto_store !== false;
      if ($("chkAes256")) $("chkAes256").checked = state.settings.aes256_default !== false;
      if ($("chkVerifyAfter")) $("chkVerifyAfter").checked = state.settings.verify_after_pack !== false;
      if ($("chkSolid")) $("chkSolid").checked = state.curPackFmt === "7z" || defLvl >= 5;

      if ($("btnExportDiag")) {
        $("btnExportDiag").addEventListener("click", async () => {
          try {
            const res = await api("/api/diagnostics/export", { method: "POST" });
            if (res.ok && res.path) toast(`${t("diag_exported")}: ${res.path}`);
          } catch (e) { toast(e.message, "err"); }
        });
      }

      const rc = $("recentChips");
      if (rc) {
        const frag = document.createDocumentFragment();
        (state.settings.recent_archives || []).slice(0, 6).forEach((rp) => {
          const b = document.createElement("button");
          b.type = "button";
          b.className = "btn-3d sm";
          b.textContent = rp.split(/[\\/]/).pop();
          b.addEventListener("click", () => openArchive(rp));
          frag.appendChild(b);
        });
        rc.appendChild(frag);
      }

      if ($("chkCloseToTray")) $("chkCloseToTray").checked = state.settings.close_to_tray !== false;
      if ($("chkSyncEcoProfile")) $("chkSyncEcoProfile").checked = state.settings.sync_ecosystem_profile !== false;
      if ($("chkAutoCheckUpdates")) $("chkAutoCheckUpdates").checked = state.settings.auto_check_updates !== false;
      if ($("chkDefAutoStore")) $("chkDefAutoStore").checked = state.settings.smart_auto_store !== false;
      if ($("chkDefSmartExt")) $("chkDefSmartExt").checked = state.settings.smart_extract !== false;
      if ($("chkDefVerify")) $("chkDefVerify").checked = state.settings.verify_after_pack !== false;
      if ($("chkCtxMenu")) $("chkCtxMenu").checked = Boolean(state.settings.context_menu_enabled);
      if ($("chkDefAes")) $("chkDefAes").checked = state.settings.aes256_default !== false;
      if ($("rngThreads")) {
        $("rngThreads").max = String(state.system.logical_cores || 16);
        $("rngThreads").value = String(state.settings.custom_threads || 4);
        $("thrLbl").textContent = $("rngThreads").value;
      }
      if ($("rngRam")) {
        $("rngRam").value = String(state.settings.ram_limit_mb || 256);
        $("ramLbl").textContent = $("rngRam").value;
      }
      if ($("rngMaxJobs")) {
        $("rngMaxJobs").value = String(state.settings.max_concurrent_jobs || 2);
        $("maxJobsLbl").textContent = $("rngMaxJobs").value;
      }
      ["packLevel", "rngThreads", "rngRam", "rngMaxJobs"].forEach((id) => updateRangeBg($(id)));

      applyAppearance();
      loadFs(state.drives[0]);
      connectSse();
      bindSidebarResizer();
      bindModalResize();
      bindAppearanceLivePreview();
      bindEvents();
    } finally {
      sendIpc("ui_ready", {});
      requestAnimationFrame(() => syncWinMaxSnapRect(true));
    }
  }

  function bindEvents() {
    $("btnToggleSidebar").onclick = toggleSidebar;
    if ($("btnMobileFiltersToggle")) {
      $("btnMobileFiltersToggle").onclick = () => {
        const viewEl = $("view-explorer");
        if (!viewEl) return;
        const nextOpen = !viewEl.classList.contains("mob-filters-open");
        viewEl.classList.toggle("mob-filters-open", nextOpen);
        $("btnMobileFiltersToggle").classList.toggle("active", nextOpen);
        $("btnMobileFiltersToggle").setAttribute("aria-pressed", nextOpen ? "true" : "false");
      };
    }
    if (window.StormCharts && window.StormCharts.observeResize) {
      window.StormCharts.observeResize($("speedChart"), () => { if (state.curView === "tasks") renderJobs(); });
      window.StormCharts.observeResize($("benchChart"), () => { if (state.curView === "benchmark") window.StormCharts.drawBenchmarkBars($("benchChart"), state.benchRows); });
    }

    document.querySelectorAll(".nav-pill, .mob-tab-btn").forEach((b) => b.onclick = () => switchView(b.dataset.view));
    $("btnOpenArch").onclick = $("btnEmptyOpen").onclick = () => {
      state.pendingSmartExtractOnOpen = false;
      api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_archive" }) });
    };
    if ($("btnEmptyExtract")) {
      $("btnEmptyExtract").onclick = () => {
        if (state.archive) {
          api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_extract_dir", arg: state.archive.path }) });
        } else {
          state.pendingSmartExtractOnOpen = true;
          api("/api/window", { method: "POST", body: JSON.stringify({ action: "pick_archive" }) });
        }
      };
    }
    $("btnShowMatrix").onclick = () => {
      renderFormatsMatrix();
      openModalEl("formatsBackdrop");
    };
    $("btnFormatsClose").onclick = () => closeModalEl("formatsBackdrop");
    $("fmtMatrixSearch").oninput = renderFormatsMatrix;
    $("assocSearch").oninput = renderAssocGrid;
    $("btnTopSettings").onclick = openSettings;
    if ($("btnCtrlK")) $("btnCtrlK").onclick = openCtrlKModal;
    if ($("btnCtrlKClose")) $("btnCtrlKClose").onclick = () => closeModalEl("ctrlKBackdrop");
    if ($("btnHotkeys")) $("btnHotkeys").onclick = openHotkeysModal;
    if ($("btnHotkeysClose")) $("btnHotkeysClose").onclick = () => closeModalEl("hotkeysBackdrop");
    if ($("ctrlKInput")) {
      $("ctrlKInput").addEventListener("input", () => {
        state.ctrlKIndex = 0;
        renderCtrlKList();
      });
      $("ctrlKInput").addEventListener("keydown", (e) => {
        const items = state.ctrlKItems || [];
        if (!items.length) return;
        if (e.key === "ArrowDown") {
          e.preventDefault();
          state.ctrlKIndex = (state.ctrlKIndex + 1) % items.length;
          renderCtrlKList();
        } else if (e.key === "ArrowUp") {
          e.preventDefault();
          state.ctrlKIndex = (state.ctrlKIndex - 1 + items.length) % items.length;
          renderCtrlKList();
        } else if (e.key === "Enter") {
          e.preventDefault();
          const picked = items[state.ctrlKIndex] || items[0];
          if (picked) {
            closeModalEl("ctrlKBackdrop", true);
            picked.run();
          }
        }
      });
    }

    $("btnRunEntry").onclick = () => {
      const first = Array.from(state.selectedEntries)[0] || state.curPreview;
      if (first) openOrRunEntry(first, false);
    };
    $("btnPreviewExpand").onclick = () => { if (state.curPreview) openZeroDiskViewer(state.curPreview); };
    $("btnViewerClose").onclick = closeViewerModal;
    $("btnViewerOpenOs").onclick = () => { if (state.viewerEntry) runEntryInOs(state.viewerEntry); };
    $("btnViewerZoomIn").onclick = () => { state.viewerZoom = Math.min(5, +(state.viewerZoom + 0.25).toFixed(2)); updateViewerImgTransform(); };
    $("btnViewerZoomOut").onclick = () => { state.viewerZoom = Math.max(0.25, +(state.viewerZoom - 0.25).toFixed(2)); updateViewerImgTransform(); };
    $("btnViewerZoomFit").onclick = () => { state.viewerZoom = 1; state.viewerRot = 0; updateViewerImgTransform(); };
    $("btnViewerRotate").onclick = () => { state.viewerRot = (state.viewerRot + 90) % 360; updateViewerImgTransform(); };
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
      openModalEl("searchBackdrop");
      setTimeout(() => $("archSrchQuery").focus(), 50);
    };
    $("btnSearchClose").onclick = () => closeModalEl("searchBackdrop");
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
        const frag = document.createDocumentFragment();
        const colMatch = escapeHtml(t("col_match"));
        const colName = escapeHtml(t("col_name"));
        const colSnippet = escapeHtml(t("col_snippet"));
        rep.hits.forEach((h) => {
          const tr = document.createElement("tr");
          tr.tabIndex = 0;
          const badge = h.match_kind === "content" ? `<span class="pill-tag ok">L${h.line}</span>` : `<span class="pill-tag">${escapeHtml(t("srch_name"))}</span>`;
          tr.innerHTML = `<td data-label="${colMatch}">${badge}</td><td data-label="${colName}" class="mono">${escapeHtml(h.path)}</td><td data-label="${colSnippet}" class="mono" style="font-size:11px;color:var(--muted);">${escapeHtml(h.snippet || fmtBytes(h.size))}</td>`;
          tr.style.cursor = "pointer";
          tr.onclick = () => {
            closeModalEl("searchBackdrop");
            state.selectedEntries.clear();
            state.selectedEntries.add(h.path);
            renderArchiveEntries();
            loadPreview(h.path);
          };
          frag.appendChild(tr);
        });
        tb.innerHTML = "";
        tb.appendChild(frag);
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
    $("btnExportList").onclick = () => state.archive && openModalEl("exportBackdrop");
    $("btnExportClose").onclick = () => closeModalEl("exportBackdrop");
    $("btnExpCsv").onclick = () => {
      if (!state.archive) return;
      const escCsv = (s) => '"' + String(s ?? "").replace(/"/g, '""') + '"';
      const lines = ["path,size,packed_size,ratio,method,modified,crc32"];
      state.archive.entries.forEach((e) => lines.push([escCsv(e.path), e.size, e.packed_size, e.ratio.toFixed(2), escCsv(e.method), escCsv(fmtDateTime(e.modified)), e.crc32 ? e.crc32.toString(16).toUpperCase().padStart(8, "0") : ""].join(",")));
      downloadBlob(`${state.archive.file_name}.csv`, "text/csv;charset=utf-8", lines.join("\n"));
      closeModalEl("exportBackdrop"); toast(t("msg_exported"));
    };
    $("btnExpJson").onclick = () => {
      if (!state.archive) return;
      downloadBlob(`${state.archive.file_name}.json`, "application/json;charset=utf-8", JSON.stringify(state.archive.entries, null, 2));
      closeModalEl("exportBackdrop"); toast(t("msg_exported"));
    };
    $("btnExpTxt").onclick = () => {
      if (!state.archive) return;
      const lines = state.archive.entries.map((e) => `${e.is_dir ? "[DIR]" : fmtBytes(e.size).padStart(10)}  ${e.path}`);
      downloadBlob(`${state.archive.file_name}.txt`, "text/plain;charset=utf-8", lines.join("\n"));
      closeModalEl("exportBackdrop"); toast(t("msg_exported"));
    };
    $("btnUpdatePill").onclick = () => { if (state.updateInfo) showUpdateModal(state.updateInfo); };
    $("btnSettingsClose").onclick = () => closeModalEl("settingsBackdrop");

    [
      "exitConfirmModal", "ctrlKBackdrop", "hotkeysBackdrop", "viewerBackdrop",
      "saveKeyModal", "settingsBackdrop", "updateBackdrop", "formatsBackdrop",
      "analyzeBackdrop", "commentBackdrop", "renameBackdrop", "searchBackdrop", "exportBackdrop",
    ].forEach((id) => {
      const bd = $(id);
      if (!bd) return;
      let startedOutside = false;
      bd.addEventListener("pointerdown", (e) => { startedOutside = e.target === bd; });
      bd.addEventListener("click", (e) => {
        if (e.target === bd && startedOutside) {
          if (id === "viewerBackdrop") closeViewerModal();
          else closeModalEl(id);
        }
        startedOutside = false;
      });
    });

    const isTypingTarget = (el) => {
      if (!el) return false;
      const tag = (el.tagName || "").toUpperCase();
      return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || Boolean(el.isContentEditable);
    };
    const VIEW_SHORTCUTS = ["explorer", "pack", "tasks", "convert", "tools", "benchmark"];
    const SCALE_STEPS = [75, 90, 100, 110, 125, 150, 175, 200];
    const stepUiScale = (delta) => {
      const curPct = Math.round(getScaleFactor() * 100);
      let nextPct = 100;
      if (delta !== 0) {
        let idx = SCALE_STEPS.findIndex((x) => x >= curPct);
        if (idx < 0) idx = SCALE_STEPS.length - 1;
        idx = Math.max(0, Math.min(SCALE_STEPS.length - 1, idx + delta));
        nextPct = SCALE_STEPS[idx];
      }
      const nextStr = nextPct === 100 && delta === 0 ? "auto" : String(nextPct);
      saveSettingsPatch({ scale: nextStr, ui_scale: nextPct / 100 });
      applyAppearance();
    };

    document.addEventListener("keydown", (e) => {
      const inEditable = isTypingTarget(document.activeElement);
      const code = e.code || "";
      const mod = e.ctrlKey || e.metaKey;
      if (e.key === "F11" || code === "F11") {
        e.preventDefault();
        toggleStormFullscreen();
        return;
      }
      if (e.key === "Escape" || code === "Escape") {
        if (!closeTopModal()) exitStormFullscreen();
      } else if (mod && !e.altKey && (code === "KeyK" || e.key.toLowerCase() === "k")) {
        e.preventDefault();
        openCtrlKModal();
      } else if (mod && !e.altKey && (code === "Comma" || e.key === ",")) {
        e.preventDefault();
        openSettings();
      } else if ((e.key === "?" || (e.shiftKey && code === "Slash")) && !inEditable) {
        e.preventDefault();
        openHotkeysModal();
      } else if (e.key === "F1" || code === "F1") {
        e.preventDefault();
        switchView("guide");
      } else if (mod && !e.altKey && (code === "KeyB" || e.key.toLowerCase() === "b")) {
        e.preventDefault();
        toggleSidebar();
      } else if (mod && !e.altKey && (code === "KeyF" || e.key.toLowerCase() === "f") && state.curView === "explorer" && state.archive) {
        e.preventDefault();
        $("btnSearchArch").click();
      } else if ((e.key === "F5" || code === "F5" || (mod && !e.altKey && code === "KeyR")) && !inEditable) {
        e.preventDefault();
        if (state.curView === "explorer" && state.archive) openArchive(state.archive.path);
        else if (state.curView === "pack" && state.fsPath) loadFs(state.fsPath);
      } else if (mod && !e.altKey && (code === "Equal" || code === "NumpadAdd")) {
        e.preventDefault();
        stepUiScale(1);
      } else if (mod && !e.altKey && (code === "Minus" || code === "NumpadSubtract")) {
        e.preventDefault();
        stepUiScale(-1);
      } else if (mod && !e.altKey && (code === "Digit0" || code === "Numpad0")) {
        e.preventDefault();
        stepUiScale(0);
      } else if (mod && !e.altKey && /^Digit[1-6]$/.test(code) && !inEditable) {
        const idx = Number(code.slice(5)) - 1;
        if (VIEW_SHORTCUTS[idx]) {
          e.preventDefault();
          switchView(VIEW_SHORTCUTS[idx]);
        }
      } else if ((e.key === "F2" || code === "F2") && state.curView === "explorer" && state.archive && state.selectedEntries.size === 1) {
        $("btnRenameEntry").click();
      } else if (state.curView === "guide" && window.STORM_GUIDE && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        window.STORM_GUIDE.step(e.key === "ArrowRight" ? 1 : -1, { t, esc: escapeHtml, switchView, openSettings });
      }
    });

    document.querySelectorAll("#settingsTabs .modal-tab").forEach((btn) => {
      btn.onclick = () => {
        document.querySelectorAll("#settingsTabs .modal-tab").forEach((x) => {
          const isSel = x === btn;
          x.classList.toggle("active", isSel);
          x.setAttribute("aria-selected", isSel ? "true" : "false");
        });
        document.querySelectorAll(".stab-pane").forEach((p) => p.classList.toggle("hidden", p.id !== `stab-${btn.dataset.tab}`));
      };
    });

    if ($("chkIconOnlyNav")) {
      $("chkIconOnlyNav").onchange = (e) => {
        const next = Boolean(e.target.checked);
        const cur = Boolean(state.settings.icon_only_nav ?? state.settings.sidebar_collapsed);
        if (cur !== next) toggleSidebar();
      };
    }
    if ($("chkReducedMotion")) {
      $("chkReducedMotion").onchange = (e) => {
        const next = Boolean(e.target.checked);
        document.body.classList.toggle("reduced-motion", next);
        saveSettingsPatch({ reduced_motion: next });
      };
    }

    // Explorer actions (120ms debounced search for P2-111)
    $("expSearch").addEventListener("input", debounce(renderArchiveEntries, 120));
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
      openModalEl("commentBackdrop");
    };
    $("btnCommentClose").onclick = () => closeModalEl("commentBackdrop");
    $("btnCommentSave").onclick = async () => {
      if (!state.archive) return;
      try {
        await api("/api/archive/comment", { method: "POST", body: JSON.stringify({ archive_path: state.archive.path, comment: $("commentText").value }) });
        closeModalEl("commentBackdrop");
        toast(t("msg_comment_saved"));
        openArchive(state.archive.path);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnRenameEntry").onclick = () => {
      if (!state.archive || state.selectedEntries.size !== 1) return;
      const [old] = Array.from(state.selectedEntries);
      $("renameInput").value = old;
      openModalEl("renameBackdrop");
    };
    $("btnRenameClose").onclick = () => closeModalEl("renameBackdrop");
    $("btnRenameSave").onclick = async () => {
      if (!state.archive || state.selectedEntries.size !== 1) return;
      const [oldName] = Array.from(state.selectedEntries);
      try {
        await api("/api/archive/rename", { method: "POST", body: JSON.stringify({ archive_path: state.archive.path, old_name: oldName, new_name: $("renameInput").value.trim() }) });
        closeModalEl("renameBackdrop");
        toast(t("msg_renamed"));
        openArchive(state.archive.path);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnAnalyzeArch").onclick = async () => {
      if (!state.archive) return;
      try {
        const rep = await api("/api/archive/analyze", { method: "POST", body: JSON.stringify({ path: state.archive.path, password: $("expPassword").value || "" }) });
        const cExt = escapeHtml(t("an_ext"));
        const cCnt = escapeHtml(t("an_count"));
        const cSize = escapeHtml(t("col_size"));
        const cRatio = escapeHtml(t("col_ratio"));
        const cName = escapeHtml(t("col_name"));
        const cPack = escapeHtml(t("col_packed"));
        const extRows = rep.by_extension.map((x) => `<tr><td data-label="${cExt}" class="mono">${escapeHtml(x.ext)}</td><td data-label="${cCnt}" class="mono">${x.count}</td><td data-label="${cSize}" class="mono">${fmtBytes(x.size)}</td><td data-label="${cRatio}" class="mono">${x.ratio_pct.toFixed(1)}%</td></tr>`).join("");
        const topRows = rep.top_files.map(([p, sz, pk]) => `<tr><td data-label="${cName}" class="mono">${escapeHtml(p)}</td><td data-label="${cSize}" class="mono">${fmtBytes(sz)}</td><td data-label="${cPack}" class="mono">${fmtBytes(pk)}</td></tr>`).join("");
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
          <div class="table-wrap" style="max-height:170px;"><table class="storm-table"><thead><tr><th scope="col">${cExt}</th><th scope="col">${cCnt}</th><th scope="col">${cSize}</th><th scope="col">${cRatio}</th></tr></thead><tbody>${extRows}</tbody></table></div>
          <strong>${escapeHtml(t("an_top_files"))}</strong>
          <div class="table-wrap" style="max-height:150px;"><table class="storm-table"><thead><tr><th scope="col">${cName}</th><th scope="col">${cSize}</th><th scope="col">${cPack}</th></tr></thead><tbody>${topRows}</tbody></table></div>
          <strong>${escapeHtml(t("an_duplicates"))}</strong>
          <div style="display:flex;flex-direction:column;gap:6px;">${dupHtml}</div>
        `;
        openModalEl("analyzeBackdrop");
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnAnalyzeClose").onclick = () => closeModalEl("analyzeBackdrop");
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
        const extra = r.matched_site ? ` (${r.matched_site})` : "";
        toast(`${t("msg_vault_matched")}: ${r.matched_label}${extra}`);
      } catch { toast(t("msg_vault_none"), "err"); }
    };
    $("btnVaultPick").onclick = () => {
      if (!state.archive) return;
      const list = state.settings.password_vault || [];
      if (!list.length) return toast(t("vault_empty"), "err");
      const items = list.map((v) => ({
        value: v.id,
        label: v.sites && v.sites.length ? `${v.label} (${v.sites.join(", ")})` : v.label,
      }));
      openCenteredChoicePortal(t("vault_title"), "", items, "", async (vid) => {
        try {
          const r = await api("/api/archive/unlock-vault", { method: "POST", body: JSON.stringify({ path: state.archive.path, vault_id: vid }) });
          state.archive = r.archive;
          renderArchiveHeaderStats();
          renderArchiveEntries();
          toast(`${t("msg_vault_matched")}: ${r.matched_label}`);
        } catch (e) { toast(e.message || t("msg_vault_none"), "err"); }
      }, $("btnVaultPick"));
    };
    $("btnSaveKeyQuick").onclick = () => openSaveKeyModal(null);
    $("btnSaveKeyCancel").onclick = () => closeModalEl("saveKeyModal");
    $("btnSaveKeyCommit").onclick = async () => {
      const id = ($("saveKeyId").value || "").trim();
      const label = ($("saveKeyLabel").value || "").trim();
      const pw = $("saveKeyPass").value || "";
      const sitesText = ($("saveKeySites").value || "").trim();
      const autoApply = $("saveKeyAuto").checked;
      if (!label || (!id && !pw)) return;
      try {
        const res = id
          ? await api("/api/vault/update", { method: "POST", body: JSON.stringify({ id, label, password: pw || null, sites_text: sitesText, auto_apply: autoApply }) })
          : await api("/api/vault/add", { method: "POST", body: JSON.stringify({ label, password: pw, sites_text: sitesText, auto_apply: autoApply }) });
        state.settings.password_vault = res.vault;
        renderVault(res.vault);
        closeModalEl("saveKeyModal");
        toast(t(id ? "msg_vault_updated" : "msg_vault_saved"));
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnPackVaultPick").onclick = () => {
      const list = state.settings.password_vault || [];
      if (!list.length) return toast(t("vault_empty"), "err");
      const items = list.map((v) => ({
        value: v.id,
        label: v.sites && v.sites.length ? `${v.label} (${v.sites.join(", ")})` : v.label,
      }));
      openCenteredChoicePortal(t("vault_pack_use"), "", items, state.curPackVaultId, (vid) => {
        state.curPackVaultId = vid;
        $("packPassword").value = "";
        renderPackVaultHint();
      }, $("btnPackVaultPick"));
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
            vault_id: ($("packPassword").value ? "" : state.curPackVaultId) || "",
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
        const cSt = escapeHtml(t("col_status"));
        const cNm = escapeHtml(t("col_name"));
        const cSa = escapeHtml(t("col_size_a"));
        const cSb = escapeHtml(t("col_size_b"));
        $("cmpTableBody").innerHTML = rows.map(({ cls, lbl, x }) => `
          <tr><td data-label="${cSt}"><span class="pill-tag ${cls}">${escapeHtml(lbl)}</span></td><td data-label="${cNm}" class="mono">${escapeHtml(x.path)}</td><td data-label="${cSa}" class="mono">${x.size_a ? fmtBytes(x.size_a) : "-"}</td><td data-label="${cSb}" class="mono">${x.size_b ? fmtBytes(x.size_b) : "-"}</td></tr>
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
    if ($("chkSyncEcoProfile")) $("chkSyncEcoProfile").onchange = (e) => saveSettingsPatch({ sync_ecosystem_profile: e.target.checked });
    if (window.StormUniformIconGrid && $("emptyActionGrid")) {
      window.StormUniformIconGrid.observe($("emptyActionGrid"), { maxLines: 3 });
    }
    document.addEventListener("pointerdown", (ev) => {
      const btn = ev.target && ev.target.closest ? ev.target.closest(".btn-3d") : null;
      if (!btn || btn.disabled) return;
      if (window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      const r = btn.getBoundingClientRect();
      const size = Math.max(r.width, r.height) * 0.75;
      const dot = document.createElement("span");
      dot.className = "hv-ripple";
      dot.style.width = dot.style.height = `${size}px`;
      dot.style.left = `${ev.clientX - r.left - size / 2}px`;
      dot.style.top = `${ev.clientY - r.top - size / 2}px`;
      btn.appendChild(dot);
      setTimeout(() => dot.remove(), 450);
    });
    $("chkAutoCheckUpdates").onchange = (e) => saveSettingsPatch({ auto_check_updates: e.target.checked });
    $("setLang").onchange = (e) => {
      saveSettingsPatch({ language: e.target.value });
      applyAppearance();
    };
    $("setScale").onchange = (e) => {
      const val = e.target.value;
      const factor = val === "auto" ? 1 : (parseInt(val, 10) || 100) / 100;
      saveSettingsPatch({ scale: val, ui_scale: factor });
      applyAppearance();
    };
    $("btnOpenDataDir").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_data_dir" }) }).catch(() => {});
    $("btnExportBackup").onclick = async () => {
      try {
        const res = await api("/api/backup/export", { method: "POST", body: JSON.stringify({}) });
        if (res.cancelled) return;
        toast(res.path ? `${t("msg_backup_exported")}: ${res.path}` : t("msg_backup_exported"));
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnImportBackup").onclick = async () => {
      try {
        const res = await api("/api/backup/import", { method: "POST", body: JSON.stringify({}) });
        if (res.cancelled) return;
        if (res.settings) {
          state.settings = res.settings;
          state.assocSelected = new Set(state.settings.associated_extensions || state.recExts);
          applyAppearance();
          renderAssocGrid();
          $("chkCloseToTray").checked = state.settings.close_to_tray !== false;
          if ($("chkSyncEcoProfile")) $("chkSyncEcoProfile").checked = state.settings.sync_ecosystem_profile !== false;
          $("chkAutoCheckUpdates").checked = state.settings.auto_check_updates !== false;
          $("chkDefAutoStore").checked = state.settings.smart_auto_store !== false;
          $("chkDefSmartExt").checked = state.settings.smart_extract !== false;
          $("chkDefVerify").checked = state.settings.verify_after_pack !== false;
          $("chkDefAes").checked = state.settings.aes256_default !== false;
          toast(t("msg_backup_imported"));
        }
      } catch (e) { toast(t("err_backup_invalid") + ": " + e.message, "err"); }
    };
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
      const sitesText = ($("vaultSites")?.value || "").trim();
      const autoApply = $("chkVaultAutoApply") ? $("chkVaultAutoApply").checked : true;
      if (!label || !pw) return;
      const res = await api("/api/vault/add", {
        method: "POST",
        body: JSON.stringify({ label, password: pw, sites_text: sitesText, auto_apply: autoApply }),
      });
      $("vaultLabel").value = ""; $("vaultPass").value = "";
      if ($("vaultSites")) $("vaultSites").value = "";
      state.settings.password_vault = res.vault;
      renderVault(res.vault);
      toast(t("msg_vault_saved"));
    };

    const runUpdateCheck = async () => {
      try {
        const info = await api("/api/update/check", { method: "POST" });
        window.__stormOnUpdateResult(info);
      } catch (e) { toast(e.message, "err"); }
    };
    $("btnCheckUpdates").onclick = runUpdateCheck;
    $("btnLinkSgw").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_url", arg: "https://stormgamesworld.ru/programs?repo=STORM_ARCHIVATOR" }) });
    $("btnLinkGh").onclick = () => api("/api/window", { method: "POST", body: JSON.stringify({ action: "open_url", arg: "https://github.com/ReiKatari/STORM_ARCHIVATOR" }) });
    $("btnMirrorSgw").onclick = () => { state.updateMirror = "sgw"; $("btnMirrorSgw").classList.add("active"); $("btnMirrorGh").classList.remove("active"); if (state.updateInfo) showUpdateModal(state.updateInfo); };
    $("btnMirrorGh").onclick = () => { state.updateMirror = "gh"; $("btnMirrorGh").classList.add("active"); $("btnMirrorSgw").classList.remove("active"); if (state.updateInfo) showUpdateModal(state.updateInfo); };
    $("btnUpdLater").onclick = () => closeModalEl("updateBackdrop");
    $("btnUpdSkip").onclick = () => {
      if (state.updateInfo) saveSettingsPatch({ skipped_version: state.updateInfo.latest_version });
      closeModalEl("updateBackdrop");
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
