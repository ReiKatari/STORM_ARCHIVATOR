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
    else:
        issues.append(f"ui/i18n.js parity check failed: {res.stderr[:200]}")
    return issues


def main() -> None:
    issues = []
    issues.extend(check_dashes())
    issues.extend(check_readme())
    issues.extend(check_i18n())
    if issues:
        for i in issues:
            print("[FAIL]", i)
        sys.exit(1)
    print("[PASS] Zero forbidden dashes, README clean (no version/license/copyright, >=3 screenshots), 16 languages OK.")


if __name__ == "__main__":
    main()
