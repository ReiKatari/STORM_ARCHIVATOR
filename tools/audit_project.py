"""Automated STORM quality & compliance audit for STORM ARCHIVATOR."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FORBIDDEN_DASHES = {"\u2012", "\u2013", "\u2014", "\u2015"}
SKIP_DIRS = {"target", "Files", "WORK", ".git", "bin", "obj", "__pycache__"}
TEXT_EXTS = {".rs", ".js", ".html", ".css", ".cs", ".csproj", ".manifest", ".py", ".md", ".toml", ".json", ".ps1", ".xml"}
CREATE_NO_WINDOW = 0x08000000


def run_silent(cmd: list[str], **kwargs):
    if os.name == "nt":
        kwargs.setdefault("creationflags", CREATE_NO_WINDOW)
    return subprocess.run(cmd, **kwargs)


def read_pe_file_version(path: Path) -> str | None:
    if os.name != "nt" or not path.exists():
        return None
    import ctypes
    from ctypes import wintypes

    class VS_FIXEDFILEINFO(ctypes.Structure):
        _fields_ = [
            ("dwSignature", wintypes.DWORD),
            ("dwStrucVersion", wintypes.DWORD),
            ("dwFileVersionMS", wintypes.DWORD),
            ("dwFileVersionLS", wintypes.DWORD),
            ("dwProductVersionMS", wintypes.DWORD),
            ("dwProductVersionLS", wintypes.DWORD),
            ("dwFileFlagsMask", wintypes.DWORD),
            ("dwFileFlags", wintypes.DWORD),
            ("dwFileOS", wintypes.DWORD),
            ("dwFileType", wintypes.DWORD),
            ("dwFileSubtype", wintypes.DWORD),
            ("dwFileDateMS", wintypes.DWORD),
            ("dwFileDateLS", wintypes.DWORD),
        ]

    ver_dll = ctypes.windll.version
    ver_dll.GetFileVersionInfoSizeW.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(wintypes.DWORD)]
    ver_dll.GetFileVersionInfoSizeW.restype = wintypes.DWORD
    ver_dll.GetFileVersionInfoW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    ver_dll.GetFileVersionInfoW.restype = wintypes.BOOL
    ver_dll.VerQueryValueW.argtypes = [
        ctypes.c_void_p,
        wintypes.LPCWSTR,
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(wintypes.UINT),
    ]
    ver_dll.VerQueryValueW.restype = wintypes.BOOL

    p_str = str(path)
    handle = wintypes.DWORD(0)
    size = ver_dll.GetFileVersionInfoSizeW(p_str, ctypes.byref(handle))
    if not size:
        return None
    buf = ctypes.create_string_buffer(size)
    if not ver_dll.GetFileVersionInfoW(p_str, 0, size, buf):
        return None
    lp = ctypes.c_void_p()
    u_len = wintypes.UINT(0)
    if not ver_dll.VerQueryValueW(buf, "\\", ctypes.byref(lp), ctypes.byref(u_len)):
        return None
    if u_len.value < ctypes.sizeof(VS_FIXEDFILEINFO):
        return None
    ffi = ctypes.cast(lp, ctypes.POINTER(VS_FIXEDFILEINFO)).contents
    if ffi.dwSignature != 0xFEEF04BD:
        return None
    major = (ffi.dwFileVersionMS >> 16) & 0xFFFF
    minor = ffi.dwFileVersionMS & 0xFFFF
    patch = (ffi.dwFileVersionLS >> 16) & 0xFFFF
    rev = ffi.dwFileVersionLS & 0xFFFF
    return f"{major}.{minor}.{patch}.{rev}"


def check_dashes() -> list[str]:
    issues = []
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
        for fname in filenames:
            p = Path(dirpath) / fname
            if p.suffix.lower() not in TEXT_EXTS:
                continue
            txt = p.read_text(encoding="utf-8", errors="ignore")
            for idx, ch in enumerate(txt):
                if ch in FORBIDDEN_DASHES:
                    line = txt.count("\n", 0, idx) + 1
                    issues.append(f"Forbidden dash U+{ord(ch):04X} in {p.relative_to(ROOT)}:{line}")
                    break
    return issues


def check_readme() -> list[str]:
    issues = []
    rm = ROOT / "README.md"
    if not rm.exists():
        return ["README.md missing"]
    txt = rm.read_text(encoding="utf-8")
    # Ban version numbers like 1.0.0, v1.0, etc. (allow 7.30? Better avoid version digits X.Y.Z!)
    if re.search(r"\b\d+\.\d+\.\d+\b", txt):
        issues.append("README.md contains a semver version number (X.Y.Z)!")
    if re.search(r"\bv\d+\.\d+\b", txt, re.I):
        issues.append("README.md contains a vX.Y version prefix!")
    for banned in ("Лицензия", "авторские права", "Все права защищены", "Разработано STORM TEAM", "©", "All rights reserved"):
        if banned.lower() in txt.lower():
            issues.append(f"README.md contains banned license/copyright phrase: {banned}")
    # Check >= 3 screenshots exist and are referenced
    shots = re.findall(r"assets/screenshots/[A-Za-z0-9_.-]+\.png", txt)
    unique_shots = sorted(set(shots))
    if len(unique_shots) < 3:
        issues.append(f"README.md references only {len(unique_shots)} screenshots (need >= 3)")
    for s in unique_shots:
        if not (ROOT / s).exists():
            issues.append(f"README.md references missing screenshot: {s}")
    return issues


def check_i18n() -> list[str]:
    issues = []
    js = (ROOT / "ui" / "i18n.js").read_text(encoding="utf-8")
    expected_codes = ["de", "en", "es", "fr", "it", "pt-BR", "vi", "be", "ru", "uk", "ur", "ar", "hi", "bn", "ja", "zh"]
    for code in expected_codes:
        if f'code: "{code}"' not in js and f'"code": "{code}"' not in js:
            issues.append(f"ui/i18n.js missing language code: {code}")
    if "Object.assign({}, EN" in js:
        issues.append("ui/i18n.js still contains partial Object.assign({}, EN, ...) fallback!")
    # Parse keys inside each PACKS entry via node for exact 100% key-set parity verification
    node_script = (
        "const fs=require('fs'),vm=require('vm');"
        "const code=fs.readFileSync(process.argv[1],'utf8');"
        "const ctx={window:{},document:{documentElement:{},querySelectorAll:()=>[]}};"
        "vm.runInNewContext(code.replace('const PACKS = {', 'const PACKS = window.__PACKS = {'),ctx);"
        "const P=ctx.window.__PACKS||{};"
        "const ref=Object.keys(P.en||{});"
        "const refSet=new Set(ref);"
        "const missing={},extra={};"
        "for(const c of Object.keys(P)){"
        "const keys=Object.keys(P[c]||{});"
        "const miss=ref.filter(k=>!(k in P[c])||!String(P[c][k]).trim());"
        "const ext=keys.filter(k=>!refSet.has(k));"
        "if(miss.length)missing[c]=miss;"
        "if(ext.length)extra[c]=ext;"
        "}"
        "console.log(JSON.stringify({refCount:ref.length,langs:Object.keys(P),missing,extra}));"
    )
    res = run_silent(["node", "-e", node_script, str(ROOT / "ui" / "i18n.js")], capture_output=True, text=True, encoding="utf-8")
    if res.returncode == 0 and res.stdout.strip():
        data = json.loads(res.stdout)
        if len(data["langs"]) != 16 or set(data["langs"]) != set(expected_codes):
            issues.append(f"ui/i18n.js language pack set mismatch: {sorted(data['langs'])} (expected 16 canonical packs)")
        for lang, miss in data["missing"].items():
            issues.append(f"ui/i18n.js [{lang}] missing {len(miss)} keys: {miss[:5]}")
        for lang, ext in data.get("extra", {}).items():
            issues.append(f"ui/i18n.js [{lang}] has {len(ext)} extra keys not in en: {ext[:5]}")
        # Verify every key referenced in index.html, app.js, charts.js, guide.js exists in en pack
        html = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
        app = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")
        charts = (ROOT / "ui" / "charts.js").read_text(encoding="utf-8")
        guide = (ROOT / "ui" / "guide.js").read_text(encoding="utf-8")
        used = set(re.findall(r'data-i18n(?:-(?:ph|title|aria))?="([^"]+)"', html))
        used |= set(re.findall(r'\bt\("([a-z0-9_]+)"\)', app + "\n" + charts))
        used |= set(re.findall(r'(?:titleKey|descKey|jumpKey|tKey|dKey):\s*"([^"]+)"', guide))
        en_raw = run_silent(
            ["node", "-e",
             "const fs=require('fs'),vm=require('vm');const code=fs.readFileSync(process.argv[1],'utf8');"
             "const ctx={window:{},document:{documentElement:{},querySelectorAll:()=>[]}};"
             "vm.runInNewContext(code.replace('const PACKS = {', 'const PACKS = window.__PACKS = {'),ctx);"
             "console.log(JSON.stringify(Object.keys(ctx.window.__PACKS.en||{})));",
             str(ROOT / "ui" / "i18n.js")],
            capture_output=True, text=True, encoding="utf-8",
        )
        if en_raw.returncode == 0 and en_raw.stdout.strip():
            en_keys = set(json.loads(en_raw.stdout))
            unmapped = sorted(used - en_keys)
            if unmapped:
                issues.append(f"UI references missing i18n keys: {unmapped[:10]}")
    else:
        issues.append(f"ui/i18n.js parity check failed: {res.stderr[:200]}")
    return issues


def check_version_parity() -> list[str]:
    issues = []
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'^version\s*=\s*"([^"]+)"', cargo, re.M)
    if not m:
        return ["Cargo.toml version not found"]
    ver = m.group(1)
    if 'license = "MIT"' not in cargo:
        issues.append("Cargo.toml missing license = \"MIT\" metadata")
    shell_cargo = (ROOT / "shell_ext" / "Cargo.toml").read_text(encoding="utf-8")
    if f'version = "{ver}"' not in shell_cargo:
        issues.append(f"shell_ext/Cargo.toml version mismatch (expected {ver})")
    if 'license = "MIT"' not in shell_cargo:
        issues.append("shell_ext/Cargo.toml missing license = \"MIT\" metadata")
    appx = (ROOT / "shell_ext" / "AppxManifest.xml").read_text(encoding="utf-8")
    if f'Version="{ver}.0"' not in appx:
        issues.append(f"shell_ext/AppxManifest.xml Version mismatch (expected {ver}.0)")
    csproj = (ROOT / "installer" / "StormArchivator.Installer.csproj").read_text(encoding="utf-8")
    for tag, expected in (
        ("AssemblyName", f"STORM_ARCHIVATOR_{ver}_Setup"),
        ("Version", ver),
        ("AssemblyVersion", f"{ver}.0"),
        ("FileVersion", f"{ver}.0"),
    ):
        if f"<{tag}>{expected}</{tag}>" not in csproj:
            issues.append(f"csproj {tag} mismatch (expected {expected})")
    prog = (ROOT / "installer" / "Program.cs").read_text(encoding="utf-8")
    if f'AppVersion = "{ver}"' not in prog:
        issues.append(f"Program.cs AppVersion mismatch (expected {ver})")
    man = (ROOT / "installer" / "app.manifest").read_text(encoding="utf-8")
    if f'version="{ver}.0"' not in man:
        issues.append(f"app.manifest version mismatch (expected {ver}.0)")
    if f'name="STORM_ARCHIVATOR_{ver}_Setup.app"' not in man:
        issues.append(f"app.manifest assemblyIdentity name mismatch (expected STORM_ARCHIVATOR_{ver}_Setup.app)")
    ps1 = (ROOT / "tools" / "sign_and_package.ps1").read_text(encoding="utf-8")
    if f'$Version = "{ver}"' not in ps1:
        issues.append(f"sign_and_package.ps1 Version mismatch (expected {ver})")
    html = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
    for m_hv in re.finditer(r'id="(?:aboutVersion|updCurVer)">(\d+\.\d+\.\d+)<', html):
        if m_hv.group(1) != ver:
            issues.append(f"ui/index.html stale hardcoded version {m_hv.group(1)} (expected {ver} or dynamic)")
    app_js = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")
    if "state.system.version" not in app_js and f'"{ver}"' not in app_js:
        issues.append(f"ui/app.js must bind state.system.version dynamically or match {ver}")
    win_shell = (ROOT / "src" / "win_shell.rs").read_text(encoding="utf-8")
    shell_ver_ok = (
        'SHELL_EXT_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), ".0");' in win_shell
        or f'SHELL_EXT_VERSION: &str = "{ver}.0";' in win_shell
    )
    if not shell_ver_ok:
        issues.append(f"src/win_shell.rs SHELL_EXT_VERSION mismatch (expected {ver}.0 or CARGO_PKG_VERSION)")
    if os.name == "nt":
        pe_targets = [
            ROOT / "target" / "release" / "STORM ARCHIVATOR.exe",
            ROOT / "target" / "release" / "storm_archivator.exe",
            ROOT / "target" / "release" / "storm_sfx.exe",
            ROOT / "shell_ext" / "target" / "release" / "storm_shell_ext.dll",
        ]
        for pe_path in pe_targets:
            if pe_path.exists():
                fv = read_pe_file_version(pe_path)
                if not fv or not (fv == f"{ver}.0" or fv.startswith(f"{ver}.")):
                    issues.append(
                        f"{pe_path.relative_to(ROOT)} PE FileVersion mismatch (got {fv!r}, expected {ver}.0)"
                    )
    return issues


def check_legal_files() -> list[str]:
    issues = []
    for rel in ("LICENSE", "THIRD_PARTY_NOTICES.txt"):
        p = ROOT / rel
        if not p.exists() or p.stat().st_size < 100:
            issues.append(f"Missing or empty legal file: {rel}")
    return issues




def check_all_i18n_literals_and_law61_62() -> list[str]:
    issues = []
    res = run_silent(
        ["node", "-e",
         "const fs=require('fs'),vm=require('vm');const code=fs.readFileSync(process.argv[1],'utf8');"
         "const ctx={window:{},document:{documentElement:{},querySelectorAll:()=>[]}};"
         "vm.runInNewContext(code.replace('const PACKS = {', 'const PACKS = window.__PACKS = {'),ctx);"
         "console.log(JSON.stringify(Object.keys(ctx.window.__PACKS.en||{})));",
         str(ROOT / "ui" / "i18n.js")],
        capture_output=True, text=True, encoding="utf-8",
    )
    if res.returncode == 0 and res.stdout.strip():
        en_keys = set(json.loads(res.stdout))
        prefixes = (
            "nav_", "sec_", "sys_", "exp_", "btn_", "empty_", "col_", "stat_", "ph_", "preview_",
            "pack_", "opt_", "preset_", "meth_", "prof_", "tasks_", "pq_", "conv_", "tools_",
            "hash_", "repair_", "split_", "diff_", "bench_", "bcol_", "guide_", "tip_", "foot_",
            "mode_", "set_", "tab_", "ctx_", "assoc_", "vault_", "about_", "ack_", "upd_",
            "formats_", "fmt_", "analyze_", "an_", "comment_", "rename_", "drop_", "search_",
            "srch_", "export_", "batch_", "msg_", "err_", "ok_", "unit_", "crumb_", "tag_",
            "job_", "status_", "state_", "kind_", "lbl_", "theme_", "enc_", "chart_", "diag_",
        )
        non_i18n_ids = {"set_max_btn_rect", "nav_structure"}
        for rel in ("ui/app.js", "ui/charts.js", "ui/guide.js", "ui/index.html"):
            txt = (ROOT / rel).read_text(encoding="utf-8")
            for m in re.finditer(r'["\']([a-z][a-z0-9_]{2,})["\']', txt):
                s = m.group(1)
                if s in non_i18n_ids:
                    continue
                if any(s.startswith(p) for p in prefixes) and s not in en_keys:
                    issues.append(f"Unmapped i18n literal '{s}' in {rel}")
    app_js = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")
    if "function fmtDateTime(" not in app_js:
        issues.append("ui/app.js missing fmtDateTime() regional formatter (Law 61)")
    html = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
    css = (ROOT / "ui" / "styles.css").read_text(encoding="utf-8")
    if "chart-canvas-wrap" not in html or ".chart-canvas-wrap" not in css:
        issues.append("Missing responsive .chart-canvas-wrap container (Law 62)")
    if "ResizeObserver" not in (ROOT / "ui" / "charts.js").read_text(encoding="utf-8"):
        issues.append("ui/charts.js missing ResizeObserver support (Law 62)")
    return issues


def check_canonical_ui_rules() -> list[str]:
    issues = []
    app_js = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")
    for th in (
        "STORM DAY", "STORM NIGHT", "STORM MIDNIGHT", "STORM DREAM",
        "STORM ELEMENTS", "STORM GOTHIC", "STORM ENERGY", "STORM BLADE",
        "STORM ELECTRO", "STORM FANTASY", "STORM CYBERPUNK 2077",
        "STORM WARHAMMER 40K", "STORM CITY",
    ):
        if f'name: "{th}"' not in app_js:
            issues.append(f"ui/app.js missing canonical English theme name: {th}")
    if "t(th.labelKey)" in app_js:
        issues.append("ui/app.js must NOT translate theme names via t(th.labelKey) (Law 59)")

    # 11 canonical fonts with Century Gothic first (Law 59/61)
    if 'id: "Century Gothic"' not in app_js:
        issues.append("ui/app.js missing Century Gothic font (Law 59/61)")
    fm = re.search(r"const FONTS = \[(.*?)\];", app_js, re.S)
    if not fm:
        issues.append("ui/app.js missing FONTS array")
    else:
        font_ids = re.findall(r'id:\s*"([^"]+)"', fm.group(1))
        if len(font_ids) != 11 or font_ids[0] != "Century Gothic":
            issues.append(f"ui/app.js FONTS must have 11 entries starting with 'Century Gothic', got {font_ids}")

    # Live preview, exit confirm, centered .ss-portal dropdowns, scale_auto (Laws 55/56/61)
    html = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
    css = (ROOT / "ui" / "styles.css").read_text(encoding="utf-8")
    for marker in ("appearancePreview", "exitConfirmModal", "scale_auto", "setLang", "setScale"):
        if marker not in html:
            issues.append(f"ui/index.html missing canonical marker: {marker}")
    if "stormSelectPortal" not in app_js or ".ss-portal" not in css:
        issues.append("Missing centered .ss-portal / stormSelectPortal dropdown support (Law 55/61)")

    guide_js = (ROOT / "ui" / "guide.js").read_text(encoding="utf-8")
    for marker in ("guide-shell", "guide-pin", "guide-box", "guide-step-card", "guide-tabs"):
        if marker not in guide_js:
            issues.append(f"ui/guide.js missing canonical interactive marker: {marker} (Law 46)")

    res = run_silent(
        ["node", "-e",
         "const fs=require('fs'),vm=require('vm');const code=fs.readFileSync(process.argv[1],'utf8');"
         "const ctx={window:{},document:{documentElement:{},querySelectorAll:()=>[]}};"
         "vm.runInNewContext(code.replace('const PACKS = {', 'const PACKS = window.__PACKS = {'),ctx);"
         "console.log(JSON.stringify({ru_nav:ctx.window.__PACKS.ru.nav_guide,ru_title:ctx.window.__PACKS.ru.guide_title}));",
         str(ROOT / "ui" / "i18n.js")],
        capture_output=True, text=True, encoding="utf-8",
    )
    if res.returncode == 0 and res.stdout.strip():
        d = json.loads(res.stdout)
        if d.get("ru_nav") != "Инструкция":
            issues.append(f"Russian nav_guide must be 'Инструкция', got {d.get('ru_nav')!r} (Law 46)")
        if "Руководств" in str(d.get("ru_title", "")):
            issues.append(f"Russian guide_title must not use 'Руководство': {d.get('ru_title')!r}")
    return issues

def check_law69_exit_and_grip() -> list[str]:
    issues = []
    main_rs = (ROOT / "src" / "main.rs").read_text(encoding="utf-8")
    if "with_ipc_handler" not in main_rs:
        issues.append("Law 69 (P1-229): src/main.rs missing with_ipc_handler")

    m_close = re.search(
        r"WindowEvent::CloseRequested.*?(?=Event::WindowEvent|Event::UserEvent|\Z)",
        main_rs,
        re.S,
    )
    if not m_close:
        issues.append("Law 69 (P1-229): src/main.rs missing WindowEvent::CloseRequested handler")
    else:
        close_arm = m_close.group(0)
        if "__stormRequestExit" in close_arm:
            issues.append("Law 69 (P1-229): WindowEvent::CloseRequested must NOT block on async __stormRequestExit")
        if "ControlFlow::Exit" not in close_arm:
            issues.append("Law 69 (P1-229): WindowEvent::CloseRequested must set ControlFlow::Exit directly when close_to_tray == false")

    css = (ROOT / "ui" / "styles.css").read_text(encoding="utf-8")
    m_grip = re.search(r"\.grip-ne\s*\{([^}]*)\}", css)
    if not m_grip:
        issues.append("Law 69 (P1-229): ui/styles.css missing .grip-ne rule")
    else:
        body = m_grip.group(1)
        hidden = bool(re.search(r"display\s*:\s*none|pointer-events\s*:\s*none", body))
        if not hidden:
            mw = re.search(r"width\s*:\s*(\d+)px", body)
            mh = re.search(r"height\s*:\s*(\d+)px", body)
            gw = int(mw.group(1)) if mw else 999
            gh = int(mh.group(1)) if mh else 999
            if gw > 6 or gh > 6:
                issues.append(
                    f"Law 69 (P1-229): .grip-ne ({gw}x{gh}px) overlaps #btnWinClose hit area; shrink <= 6x6px or disable over titlebar buttons"
                )
    return issues


def check_def013_ecosystem_sync() -> list[str]:
    issues = []
    storage_rs = (ROOT / "src" / "storage.rs").read_text(encoding="utf-8")
    for marker in ("save_user_appearance_settings", "user_appearance", "change_source", "appearance_rev"):
        if marker not in storage_rs:
            issues.append(f"DEF-013 (P1-230): src/storage.rs missing '{marker}'")
    m_save = re.search(r"pub fn save_settings\s*\([^)]*\).*?^\}", storage_rs, re.M | re.S)
    if not m_save:
        issues.append("DEF-013 (P1-230): src/storage.rs missing pub fn save_settings")
    elif "ecosystem_profile" in m_save.group(0):
        issues.append("DEF-013 (P1-230): save_settings must NOT write ecosystem_profile.json")
    if "is_portable()" not in storage_rs:
        issues.append("DEF-013 (P1-230): src/storage.rs missing is_portable() isolation guard")
    return issues


def check_def014_window_controls() -> list[str]:
    issues = []
    html = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
    css = (ROOT / "ui" / "styles.css").read_text(encoding="utf-8")
    app_js = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")

    if 'id="btnCompact"' not in html:
        issues.append("DEF-014 (P1-231): ui/index.html missing #btnCompact")
    if 'id="winMaxSvg"' not in html:
        issues.append("DEF-014 (P1-231): ui/index.html missing #winMaxSvg inside #btnWinMax")
    if "winMaxSvg" not in app_js:
        issues.append("DEF-014 (P1-231): ui/app.js missing dynamic #winMaxSvg Maximize/Restore swap")

    m_btn = re.search(r"\.win-btn\s*\{([^}]*)\}", css)
    if not m_btn:
        issues.append("DEF-014 (P1-231): ui/styles.css missing .win-btn rule")
    else:
        b = m_btn.group(1)
        if "width: 34px" not in b and "width:34px" not in b:
            issues.append("DEF-014 (P1-231): .win-btn width must be 34px (28px in compact)")
        if "height: 28px" not in b and "height:28px" not in b:
            issues.append("DEF-014 (P1-231): .win-btn height must be 28px")
        if "border-radius: 6px" not in b and "border-radius:6px" not in b:
            issues.append("DEF-014 (P1-231): .win-btn must have border-radius: 6px")
        if "border:" not in b and "border :" not in b:
            issues.append("DEF-014 (P1-231): .win-btn must have framed 1px bevel border")

    if "border-left" not in css:
        issues.append("DEF-014 (P1-231): ui/styles.css missing .win-controls left divider (border-left)")

    for m_media in re.finditer(r"@media\s*\([^)]*max-width[^)]*\)\s*\{((?:[^{}]|\{[^{}]*\})*)\}", css, re.S):
        block = m_media.group(1)
        if re.search(r"#btnCompact\s*\{[^}]*(?:display\s*:\s*none|visibility\s*:\s*hidden)", block, re.S):
            issues.append("DEF-014 (P1-231): narrow @media rule hides #btnCompact")
    return issues


def check_def015_snap_layouts() -> list[str]:
    issues = []
    main_rs = (ROOT / "src" / "main.rs").read_text(encoding="utf-8")
    app_js = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")
    css = (ROOT / "ui" / "styles.css").read_text(encoding="utf-8")

    for marker in ("STORM_SNAP_MAX_OVERLAY", "HTMAXBUTTON", "IDC_HAND"):
        if marker not in main_rs:
            issues.append(f"DEF-015 (P0-208): src/main.rs missing {marker}")

    min_matches = re.findall(r"with_min_inner_size\([^)]*LogicalSize::new\(\s*([0-9.]+)\s*,\s*([0-9.]+)", main_rs)
    if not min_matches:
        issues.append("DEF-015 (P0-208): src/main.rs missing with_min_inner_size(LogicalSize::new(...))")
    for w_s, h_s in min_matches:
        if float(w_s) > 500.0 or float(h_s) > 500.0:
            issues.append(f"DEF-015 (P0-208): min_inner_size {w_s}x{h_s} exceeds 500px Win11 Snap limit")

    if "syncWinMaxSnapRect" not in app_js:
        issues.append("DEF-015 (P0-208): ui/app.js missing syncWinMaxSnapRect")
    if re.search(r"#btnWinMax[^}]*app-region\s*:\s*drag", css, re.S):
        issues.append("DEF-015 (P0-208): #btnWinMax must NOT use app-region: drag")
    return issues


def check_def016_def018_def019_placement_and_smoke() -> list[str]:
    issues = []
    main_rs = (ROOT / "src" / "main.rs").read_text(encoding="utf-8")
    models_rs = (ROOT / "src" / "models.rs").read_text(encoding="utf-8")

    for fn_name in ("clamp_rect_to_work_area", "should_persist_normal_bounds"):
        if fn_name not in models_rs or fn_name not in main_rs:
            issues.append(f"DEF-016 (P1-232): {fn_name} missing in src/models.rs or src/main.rs")

    if "SYNCING_WEBVIEW" not in main_rs:
        issues.append("DEF-016/DEF-019 (P1-232): src/main.rs missing SYNCING_WEBVIEW guard")
    if "--startup-smoke-test" not in main_rs:
        issues.append("DEF-018/DEF-019 (P1-232): src/main.rs missing --startup-smoke-test handler")

    checked_arms = 0
    for m_res in re.finditer(r"WindowEvent::Resized\s*\([^)]*\)", main_rs):
        arrow = main_rs.find("=>", m_res.end())
        if arrow == -1 or arrow - m_res.end() > 260:
            continue
        brace = main_rs.find("{", arrow)
        if brace == -1 or brace - arrow > 40:
            continue
        depth = 0
        end_pos = brace
        for idx in range(brace, min(len(main_rs), brace + 4000)):
            ch = main_rs[idx]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    end_pos = idx
                    break
        res_arm = main_rs[brace:end_pos + 1]
        checked_arms += 1
        for bad in ("sync_webview_to_client_rect", "SendMessageW", "WM_SIZE", "SWP_FRAMECHANGED"):
            if bad in res_arm:
                issues.append(f"DEF-019 (P1-232): WindowEvent::Resized must NOT contain {bad}")
    if checked_arms == 0:
        issues.append("DEF-019 (P1-232): src/main.rs missing WindowEvent::Resized arm")
    return issues


def check_def017_mobile_and_contrast() -> list[str]:
    issues = []
    html = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
    css = (ROOT / "ui" / "styles.css").read_text(encoding="utf-8")
    app_js = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")

    if 'name="color-scheme"' not in html:
        issues.append('DEF-017 (P1-233): ui/index.html missing <meta name="color-scheme">')
    if 'name="theme-color"' not in html:
        issues.append('DEF-017 (P1-233): ui/index.html missing <meta name="theme-color">')
    if "color-scheme" not in app_js or "theme-color" not in app_js:
        issues.append("DEF-017 (P1-233): ui/app.js missing dynamic color-scheme/theme-color meta sync")

    if 'id="btnMobileFiltersToggle"' not in html or "btnMobileFiltersToggle" not in app_js:
        issues.append("DEF-017 (P1-233): missing btnMobileFiltersToggle mobile filter collapse control")

    if not re.search(r"#E2E8F0[^}\n]*#000000|#E2E8F0[^}]*#000000|accentText\s*:\s*['\"]#000000['\"]", app_js + "\n" + css, re.I):
        issues.append("DEF-017 (P1-233): silver #E2E8F0 accent must enforce #000000 dark foreground contrast")

    if not re.search(r"@media\s*\(\s*max-width\s*:\s*640px\s*\)", css):
        issues.append("DEF-017 (P1-233): ui/styles.css missing @media (max-width: 640px) mobile budget rules")

    receipt_path = ROOT / "WORK" / "ui_matrix_proof" / "storm_ui_verification_receipt.json"
    if not receipt_path.exists():
        issues.append("DEF-017 (P1-233): missing live UI matrix receipt WORK/ui_matrix_proof/storm_ui_verification_receipt.json")
    else:
        try:
            rec = json.loads(receipt_path.read_text(encoding="utf-8"))
            states = {s.get("state"): s for s in rec.get("state_results", [])}
            for req_state in ("mobile_390x844", "mobile_430x932"):
                st = states.get(req_state)
                if not st:
                    issues.append(f"DEF-017 (P1-233): live UI matrix receipt missing state {req_state}")
                else:
                    if st.get("status") != "PASS":
                        issues.append(f"DEF-017 (P1-233): live UI matrix {req_state} status={st.get('status')}")
                    cnt = st.get("counts") or {}
                    if cnt.get("mobile_scroll_viewport_issues", 0) > 0:
                        issues.append(f"DEF-017 (P1-233): {req_state} mobile_scroll_viewport_issues={cnt.get('mobile_scroll_viewport_issues')}")
                    if cnt.get("dark_contrast_issues", 0) > 0:
                        issues.append(f"DEF-017 (P1-233): {req_state} dark_contrast_issues={cnt.get('dark_contrast_issues')}")
                    if st.get("horizontal_overflow_px", 0) > 0:
                        issues.append(f"DEF-017 (P1-233): {req_state} horizontal_overflow_px={st.get('horizontal_overflow_px')}")
        except Exception as exc:
            issues.append(f"DEF-017 (P1-233): failed to parse live UI matrix receipt: {exc}")
    return issues


def check_design_parity() -> list[str]:
    cli = Path(r"F:\STORM TEAM\tools\storm_team_cli.py")
    if not cli.exists():
        return [f"FAIL-CLOSED (P2-220): Required external design gate missing: {cli}"]
    res = run_silent(
        [sys.executable, str(cli), "audit-design", "--projects", str(ROOT), "--strict"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="ignore",
    )
    if res.returncode != 0:
        msg = (res.stdout + "\n" + res.stderr).strip().splitlines()
        return [f"STORM HYPERION 2026 design parity DRIFT: {' | '.join(msg[-4:])}"]
    return []


def check_installer_standard() -> list[str]:
    std_dir = Path(r"F:\STORM STANDARTS\STORM UI\04_tests")
    std_file = std_dir / "test_storm_installer_standard.py"
    if not std_file.exists():
        return [f"FAIL-CLOSED (P2-220): Required external installer standard gate missing: {std_file}"]
    sys.path.insert(0, str(std_dir))
    try:
        import test_storm_installer_standard as t
        prog = (ROOT / "installer" / "Program.cs").read_text(encoding="utf-8")
        return t.validate_installer_source(prog, "STORM ARCHIVATOR installer/Program.cs", check_styled_path_and_font=True)
    except Exception as exc:
        return [f"Installer standard check failed to run: {exc}"]


def main() -> None:
    issues = []
    issues.extend(check_dashes())
    issues.extend(check_readme())
    issues.extend(check_i18n())
    issues.extend(check_version_parity())
    issues.extend(check_legal_files())
    issues.extend(check_canonical_ui_rules())
    issues.extend(check_all_i18n_literals_and_law61_62())
    issues.extend(check_law69_exit_and_grip())
    issues.extend(check_def013_ecosystem_sync())
    issues.extend(check_def014_window_controls())
    issues.extend(check_def015_snap_layouts())
    issues.extend(check_def016_def018_def019_placement_and_smoke())
    issues.extend(check_def017_mobile_and_contrast())
    issues.extend(check_design_parity())
    issues.extend(check_installer_standard())
    if issues:
        for i in issues:
            print("[FAIL]", i)
        sys.exit(1)
    print("[PASS] Zero forbidden dashes, README clean, 16 languages x 100% keys OK, version & PE FileVersion parity OK, STORM HYPERION 2026 0 DRIFT, EN themes, canonical Guide, 11 fonts, Preview, .ss-portal & Installer standard OK.")


if __name__ == "__main__":
    main()
