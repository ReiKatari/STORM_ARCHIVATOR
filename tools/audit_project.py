"""Automated STORM quality & compliance audit for STORM ARCHIVATOR."""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FORBIDDEN_DASHES = {"\u2012", "\u2013", "\u2014", "\u2015"}
SKIP_DIRS = {"target", "Files", "WORK", ".git", "bin", "obj", "__pycache__"}
TEXT_EXTS = {".rs", ".js", ".html", ".css", ".cs", ".csproj", ".manifest", ".py", ".md", ".toml", ".json"}


def check_dashes() -> list[str]:
    issues = []
    for p in ROOT.rglob("*"):
        if not p.is_file():
            continue
        if any(part in SKIP_DIRS for part in p.parts):
            continue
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
    # Parse keys inside each PACKS entry via node for exact 100% parity verification
    import json, subprocess
    node_script = (
        "const fs=require('fs'),vm=require('vm');"
        "const code=fs.readFileSync(process.argv[1],'utf8');"
        "const ctx={window:{},document:{documentElement:{},querySelectorAll:()=>[]}};"
        "vm.runInNewContext(code.replace('const PACKS = {', 'const PACKS = window.__PACKS = {'),ctx);"
        "const P=ctx.window.__PACKS||{};"
        "const ref=Object.keys(P.en||{});"
        "const out={};"
        "for(const c of Object.keys(P)){const miss=ref.filter(k=>!(k in P[c])||!String(P[c][k]).trim());if(miss.length)out[c]=miss;}"
        "console.log(JSON.stringify({refCount:ref.length,langs:Object.keys(P),missing:out}));"
    )
    res = subprocess.run(["node", "-e", node_script, str(ROOT / "ui" / "i18n.js")], capture_output=True, text=True)
    if res.returncode == 0 and res.stdout.strip():
        data = json.loads(res.stdout)
        if len(data["langs"]) != 16:
            issues.append(f"ui/i18n.js has {len(data['langs'])} packs (expected 16)")
        for lang, miss in data["missing"].items():
            issues.append(f"ui/i18n.js [{lang}] missing {len(miss)} keys: {miss[:5]}")
        # Verify every key referenced in index.html, app.js, charts.js, guide.js exists in en pack
        html = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
        app = (ROOT / "ui" / "app.js").read_text(encoding="utf-8")
        charts = (ROOT / "ui" / "charts.js").read_text(encoding="utf-8")
        guide = (ROOT / "ui" / "guide.js").read_text(encoding="utf-8")
        used = set(re.findall(r'data-i18n(?:-(?:ph|title|aria))?="([^"]+)"', html))
        used |= set(re.findall(r'\bt\("([a-z0-9_]+)"\)', app + "\n" + charts))
        used |= set(re.findall(r'(?:titleKey|descKey|jumpKey|tKey|dKey):\s*"([^"]+)"', guide))
        en_raw = subprocess.run(
            ["node", "-e",
             "const fs=require('fs'),vm=require('vm');const code=fs.readFileSync(process.argv[1],'utf8');"
             "const ctx={window:{},document:{documentElement:{},querySelectorAll:()=>[]}};"
             "vm.runInNewContext(code.replace('const PACKS = {', 'const PACKS = window.__PACKS = {'),ctx);"
             "console.log(JSON.stringify(Object.keys(ctx.window.__PACKS.en||{})));",
             str(ROOT / "ui" / "i18n.js")],
            capture_output=True, text=True,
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
    csproj = (ROOT / "installer" / "StormArchivator.Installer.csproj").read_text(encoding="utf-8")
    if f"<Version>{ver}</Version>" not in csproj:
        issues.append(f"csproj Version mismatch (expected {ver})")
    prog = (ROOT / "installer" / "Program.cs").read_text(encoding="utf-8")
    if f'AppVersion = "{ver}"' not in prog:
        issues.append(f"Program.cs AppVersion mismatch (expected {ver})")
    man = (ROOT / "installer" / "app.manifest").read_text(encoding="utf-8")
    if f'version="{ver}.0"' not in man:
        issues.append(f"app.manifest version mismatch (expected {ver}.0)")
    ps1 = (ROOT / "tools" / "sign_and_package.ps1").read_text(encoding="utf-8")
    if f'$Version = "{ver}"' not in ps1:
        issues.append(f"sign_and_package.ps1 Version mismatch (expected {ver})")
    return issues




def check_all_i18n_literals_and_law61_62() -> list[str]:
    issues = []
    import json, subprocess
    res = subprocess.run(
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
            "job_", "status_", "state_", "kind_", "lbl_", "theme_", "enc_", "chart_",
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
    for th in ("MIDNIGHT", "NIGHT", "DARK", "DAY", "FANTASY", "CYBERPUNK", "WARHAMMER 40K", "ELEMENTAL", "STORM"):
        if f'name: "{th}"' not in app_js:
            issues.append(f"ui/app.js missing canonical English theme name: {th}")
    if "t(th.labelKey)" in app_js:
        issues.append("ui/app.js must NOT translate theme names via t(th.labelKey) (Law 59)")

    guide_js = (ROOT / "ui" / "guide.js").read_text(encoding="utf-8")
    for marker in ("guide-shell", "guide-pin", "guide-box", "guide-step-card", "guide-tabs"):
        if marker not in guide_js:
            issues.append(f"ui/guide.js missing canonical interactive marker: {marker} (Law 46)")

    i18n_js = (ROOT / "ui" / "i18n.js").read_text(encoding="utf-8")
    import json, subprocess
    res = subprocess.run(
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

def main() -> None:
    issues = []
    issues.extend(check_dashes())
    issues.extend(check_readme())
    issues.extend(check_i18n())
    issues.extend(check_version_parity())
    issues.extend(check_canonical_ui_rules())
    issues.extend(check_all_i18n_literals_and_law61_62())
    if issues:
        for i in issues:
            print("[FAIL]", i)
        sys.exit(1)
    print("[PASS] Zero forbidden dashes, README clean, 16 languages x 100% keys OK, version parity OK, EN themes & canonical Guide OK.")


if __name__ == "__main__":
    main()
