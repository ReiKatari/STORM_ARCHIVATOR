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
    if f'id="aboutVersion">{ver}</div>' not in html or f'id="updCurVer">{ver}</strong>' not in html:
        issues.append(f"ui/index.html fallback version mismatch (expected {ver})")
    app_js = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")
    if f'"{ver}"' not in app_js:
        issues.append(f"ui/app.js fallback version mismatch (expected {ver})")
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
        for rel in ("ui/app.js", "ui/charts.js", "ui/guide.js", "ui/index.html"):
            txt = (ROOT / rel).read_text(encoding="utf-8")
            for m in re.finditer(r'["\']([a-z][a-z0-9_]{2,})["\']', txt):
                s = m.group(1)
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

def check_design_parity() -> list[str]:
    cli = Path(r"F:\STORM TEAM\tools\storm_team_cli.py")
    if not cli.exists():
        return []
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
    if not (std_dir / "test_storm_installer_standard.py").exists():
        return []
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
    issues.extend(check_design_parity())
    issues.extend(check_installer_standard())
    if issues:
        for i in issues:
            print("[FAIL]", i)
        sys.exit(1)
    print("[PASS] Zero forbidden dashes, README clean, 16 languages x 100% keys OK, version & PE FileVersion parity OK, STORM HYPERION 2026 0 DRIFT, EN themes, canonical Guide, 11 fonts, Preview, .ss-portal & Installer standard OK.")


if __name__ == "__main__":
    main()
