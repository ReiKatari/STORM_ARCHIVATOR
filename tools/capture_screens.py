"""Capture real headless screenshots + full Playwright DOM, i18n, date-format & overflow audit."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "target" / "release" / "storm_archivator.exe"
SHOTS = ROOT / "assets" / "screenshots"
GUIDE = ROOT / "assets" / "guide"
WORK = ROOT / "WORK"
BENCH_JSON = WORK / "benchmark_results.json"
CREATE_NO_WINDOW = 0x08000000

RAW_KEY_RE = re.compile(
    r"\b(?:preset|opt|btn|pack|guide|chart|bench|conv|hash|repair|split|diff|ctx|assoc|vault|upd|fmt|srch|batch|crumb|status|mode|lbl|col|bcol|stat|nav|sec|sys|tip|foot|enc|meth|prof|pq|tab|scale|preview|backup|exit|about|shell|lang)_[a-z0-9_]+\b"
)


def make_demo_zip(path: Path) -> None:
    d = Path(tempfile.mkdtemp(prefix="storm_demo_"))
    try:
        (d / "src").mkdir()
        (d / "docs").mkdir()
        (d / "assets").mkdir()
        (d / "README.md").write_text(
            "# STORM ARCHIVATOR Demo Archive\n\nUltra-fast parallel ZIP archive powered by HyperZIP.\n"
            "- SIMD AVX2 libdeflater\n- Parallel striped RFC-1951 deflate\n- Parallel RFC-1952 GZIP\n- 160+ archive formats\n",
            encoding="utf-8",
        )
        (d / "src" / "engine.rs").write_text(
            "pub fn compress_hyper(data: &[u8]) -> Vec<u8> {\n    // AVX2 / PCLMULQDQ accelerated pipeline\n    data.to_vec()\n}\n" * 6,
            encoding="utf-8",
        )
        (d / "docs" / "architecture.txt").write_text("STORM AURORA FLUID 62 UI Laws + HyperZIP engine.\n" * 12, encoding="utf-8")
        (d / "assets" / "icon.png").write_bytes((ROOT / "assets" / "icon_128.png").read_bytes())
        subprocess.run(
            [str(EXE), "--cli-pack", "zip", "turbo", "3", str(path), str(d)],
            creationflags=CREATE_NO_WINDOW,
            check=True,
        )
    finally:
        shutil.rmtree(d, ignore_errors=True)


def run_dom_audit(page, label: str, check_ru_dates: bool = False) -> list[str]:
    issues: list[str] = []
    # Check ALL 7 views
    for view in ("explorer", "pack", "tasks", "convert", "tools", "benchmark", "guide"):
        page.evaluate(f"window.__stormSwitchView('{view}')")
        page.wait_for_timeout(160)
        res = page.evaluate("""(view) => {
            const content = document.querySelector('.content');
            const pane = document.getElementById('view-' + view);
            const text = pane ? pane.innerText : '';
            const cOver = content ? content.scrollWidth - content.clientWidth : 0;
            const pOver = pane ? pane.scrollWidth - pane.clientWidth : 0;
            // Check header toolbar right edge inside pane
            let clipBtns = [];
            if (pane) {
                const pr = pane.getBoundingClientRect();
                pane.querySelectorAll('button').forEach(b => {
                    const br = b.getBoundingClientRect();
                    if (br.width > 0 && br.height > 0 && br.right > pr.right + 3) {
                        clipBtns.push(b.innerText.trim() || b.id);
                    }
                });
            }
            return { cOver, pOver, clipBtns, text };
        }""", view)
        if res["cOver"] > 2 or res["pOver"] > 2:
            issues.append(f"[{label}] view={view} horizontal overflow: content=+{res['cOver']}px pane=+{res['pOver']}px")
        if res["clipBtns"]:
            issues.append(f"[{label}] view={view} clipped buttons: {res['clipBtns']}")
        raw_hits = sorted(set(RAW_KEY_RE.findall(res["text"])))
        if raw_hits:
            issues.append(f"[{label}] view={view} raw i18n keys visible: {raw_hits}")
        if check_ru_dates and view == "explorer":
            if re.search(r"\b20\d{2}-\d{2}-\d{2}\b", res["text"]):
                issues.append(f"[{label}] view=explorer still shows raw ISO YYYY-MM-DD date!")
            if not re.search(r"\b\d{2}\.\d{2}\.20\d{2} \d{2}:\d{2}\b", res["text"]):
                issues.append(f"[{label}] view=explorer missing dd.MM.yyyy HH:mm Russian date format!")
    # Check Settings modal (4 consolidated tabs) + overflow + hover preview + .ss-portal + exit modal
    page.evaluate("document.getElementById('btnTopSettings').click()")
    page.wait_for_timeout(200)
    tabs_over = page.evaluate("""() => {
        const t = document.getElementById('settingsTabs');
        return t ? t.scrollWidth - t.clientWidth : 0;
    }""")
    if tabs_over > 2:
        issues.append(f"[{label}] settings tabs horizontal overflow: +{tabs_over}px")
    for tab in ("appearance", "system", "security", "about"):
        page.evaluate(f"""() => {{
            const b = document.querySelector('#settingsTabs .modal-tab[data-tab="{tab}"]');
            if (b) b.click();
        }}""")
        page.wait_for_timeout(120)
        res_s = page.evaluate("""() => {
            const body = document.querySelector('#settingsBackdrop .modal-body');
            return {
                text: body ? body.innerText : '',
                over: body ? body.scrollWidth - body.clientWidth : 0,
            };
        }""")
        if res_s["over"] > 3:
            issues.append(f"[{label}] settings/{tab} horizontal overflow: +{res_s['over']}px")
        raw_hits = sorted(set(RAW_KEY_RE.findall(res_s["text"])))
        if raw_hits:
            issues.append(f"[{label}] settings/{tab} raw i18n keys visible: {raw_hits}")
        if tab == "security":
            v_ok = page.evaluate("""() => Boolean(
                document.getElementById('vaultSites') &&
                document.getElementById('chkVaultAutoApply') &&
                document.getElementById('btnVaultAdd')
            )""")
            if not v_ok:
                issues.append(f"[{label}] settings/security missing site-bound Key Vault controls")

    # Verify Explorer & Pack vault + Zero-Disk Virtual Run controls exist
    ev_ok = page.evaluate("""() => Boolean(
        document.getElementById('btnVaultPick') &&
        document.getElementById('btnSaveKeyQuick') &&
        document.getElementById('btnPackVaultPick') &&
        document.getElementById('saveKeyModal') &&
        document.getElementById('btnRunEntry') &&
        document.getElementById('btnPreviewExpand') &&
        document.getElementById('viewerBackdrop')
    )""")
    if not ev_ok:
        issues.append(f"[{label}] missing Explorer/Pack Key Vault or Zero-Disk Virtual Run controls")

    # Test hover preview on appearance tab
    page.evaluate("""() => {
        const b = document.querySelector('#settingsTabs .modal-tab[data-tab="appearance"]');
        if (b) b.click();
    }""")
    page.wait_for_timeout(120)
    before_prev = page.evaluate("document.getElementById('appearancePreview')?.getAttribute('data-preview-theme')")
    chip = page.locator('#themeChips .theme-chip[data-theme="cyberpunk_2077"]')
    chip.hover()
    page.wait_for_timeout(100)
    hover_prev = page.evaluate("document.getElementById('appearancePreview')?.getAttribute('data-preview-theme')")
    if hover_prev != "cyberpunk_2077":
        issues.append(f"[{label}] hover preview did not switch to cyberpunk_2077 (got {hover_prev!r})")
    page.mouse.move(5, 5)
    page.wait_for_timeout(100)
    after_prev = page.evaluate("document.getElementById('appearancePreview')?.getAttribute('data-preview-theme')")
    if after_prev != before_prev:
        issues.append(f"[{label}] hover preview did not revert to {before_prev!r} (got {after_prev!r})")

    # Test centered .ss-portal dropdown + Escape closing only portal
    lang_trig = page.locator('#setLang + .storm-select-trigger')
    lang_trig.click()
    page.wait_for_timeout(120)
    portal_ok = page.evaluate("""() => {
        const p = document.getElementById('stormSelectPortal');
        const m = p ? p.querySelector('.ss-menu') : null;
        if (!p || !m) return { ok: false, reason: 'missing portal' };
        const mr = m.getBoundingClientRect();
        const cx = window.innerWidth / 2;
        const cy = window.innerHeight / 2;
        return {
            ok: Math.abs((mr.left + mr.width / 2) - cx) < 60 && Math.abs((mr.top + mr.height / 2) - cy) < 60,
            reason: 'not centered',
        };
    }""")
    if not portal_ok["ok"]:
        issues.append(f"[{label}] .ss-portal check failed: {portal_ok['reason']}")
    page.keyboard.press("Escape")
    page.wait_for_timeout(120)
    portal_closed = page.evaluate("!document.getElementById('stormSelectPortal')")
    settings_still_open = page.evaluate("!document.getElementById('settingsBackdrop').classList.contains('hidden')")
    if not portal_closed or not settings_still_open:
        issues.append(f"[{label}] Escape on .ss-portal failed (portal_closed={portal_closed}, settings_still_open={settings_still_open})")

    page.evaluate("document.getElementById('btnSettingsClose').click()")
    page.wait_for_timeout(260)

    # Test exit confirmation modal
    page.evaluate("window.__stormRequestExit && window.__stormRequestExit()")
    page.wait_for_timeout(180)
    exit_check = page.evaluate("""() => {
        const el = document.getElementById('exitConfirmModal');
        if (!el || el.classList.contains('hidden')) return { open: false, over: 0, text: '' };
        const card = el.querySelector('.modal-card');
        return {
            open: true,
            over: card ? card.scrollWidth - card.clientWidth : 0,
            text: el.innerText,
        };
    }""")
    if not exit_check["open"]:
        issues.append(f"[{label}] __stormRequestExit did not open exitConfirmModal")
    elif exit_check["over"] > 2:
        issues.append(f"[{label}] exitConfirmModal horizontal overflow: +{exit_check['over']}px")
    raw_exit = sorted(set(RAW_KEY_RE.findall(exit_check["text"])))
    if raw_exit:
        issues.append(f"[{label}] exitConfirmModal raw i18n keys: {raw_exit}")
    page.evaluate("document.getElementById('btnCancelExit').click()")
    page.wait_for_timeout(260)
    return issues


def main() -> None:
    SHOTS.mkdir(parents=True, exist_ok=True)
    GUIDE.mkdir(parents=True, exist_ok=True)
    WORK.mkdir(parents=True, exist_ok=True)

    demo_zip = WORK / "demo_project.zip"
    make_demo_zip(demo_zip)

    bench_rows = []
    if BENCH_JSON.exists():
        raw = json.loads(BENCH_JSON.read_text(encoding="utf-8"))
        for r in raw:
            if r.get("workload") == "Mixed":
                item = dict(r)
                item["verified"] = bool(item.get("ok", True))
                bench_rows.append(item)

    port = 18771
    proc = subprocess.Popen(
        [str(EXE), "--headless-server", str(port)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        creationflags=CREATE_NO_WINDOW,
    )
    import socket
    deadline = time.time() + 10.0
    while time.time() < deadline:
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.3):
                break
        except OSError:
            time.sleep(0.2)
    audit_issues: list[str] = []
    try:
        with sync_playwright() as p:
            try:
                browser = p.chromium.launch(channel="msedge", headless=True)
            except Exception:
                browser = p.chromium.launch(headless=True)

            # Pass 1: Standard 1400x860 @ 1x (README & Guide screenshots + DOM/date/uniform-grid/console audit)
            page = browser.new_page(viewport={"width": 1400, "height": 860}, device_scale_factor=1)
            runtime_errors: list[str] = []
            page.on("pageerror", lambda err: runtime_errors.append(f"pageerror: {err}"))
            page.on("response", lambda resp: runtime_errors.append(f"HTTP {resp.status}: {resp.url}") if resp.status >= 400 else None)
            page.on("console", lambda msg: runtime_errors.append(f"console.{msg.type}: {msg.text}") if msg.type == "error" else None)
            page.goto(f"http://127.0.0.1:{port}/", wait_until="networkidle")
            page.wait_for_timeout(500)
            page.evaluate("window.__stormSeedDemo({ language: 'ru' })")
            page.wait_for_timeout(300)
            # Verify STORM HYPER VELVET 3-line uniform auto-sizing icon grid on empty Explorer screen
            grid_check = page.evaluate("""() => {
                const g = document.getElementById('emptyActionGrid');
                if (!g) return { ok: false, reason: 'missing emptyActionGrid' };
                const tiles = Array.from(g.querySelectorAll('.hv-icon-tile'));
                if (!tiles.length) return { ok: false, reason: 'no tiles' };
                const rects = tiles.map(t => t.getBoundingClientRect());
                const w0 = Math.round(rects[0].width), h0 = Math.round(rects[0].height);
                const uniform = rects.every(r => Math.abs(Math.round(r.width) - w0) <= 2 && Math.abs(Math.round(r.height) - h0) <= 2);
                const clipped = tiles.some(t => {
                    const lbl = t.querySelector('.hv-icon-label');
                    return lbl && lbl.scrollWidth > lbl.clientWidth + 1;
                });
                return { ok: uniform && !clipped && w0 > 60 && h0 > 40, uniform, clipped, w0, h0 };
            }""")
            if not grid_check.get("ok"):
                audit_issues.append(f"[1400x860@1x] HYPER VELVET uniform icon grid check failed: {grid_check}")
            # Verify zero sidebar nav-pill text clipping inside 204px HYPER COMPACT PRO sidebar
            nav_clip = page.evaluate("""() => {
                const sb = document.getElementById('sidebar');
                if (!sb) return [];
                const sr = sb.getBoundingClientRect();
                const bad = [];
                sb.querySelectorAll('.nav-pill').forEach(p => {
                    if (p.scrollWidth > p.clientWidth + 1 || p.getBoundingClientRect().right > sr.right + 1) {
                        bad.push(p.innerText.trim());
                    }
                });
                return bad;
            }""")
            if nav_clip:
                audit_issues.append(f"[1400x860@1x] Sidebar nav-pill clipping inside 204px sidebar: {nav_clip}")
            page.evaluate(f"window.__stormOpenArchive({json.dumps(str(demo_zip))})")
            page.wait_for_timeout(600)
            page.evaluate("""() => {
                const rows = Array.from(document.querySelectorAll('#expTableBody tr'));
                const rm = rows.find(r => r.textContent.includes('README.md'));
                if (rm) rm.click();
            }""")
            page.wait_for_timeout(450)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "main_explorer.png"))

            # Verify Image Quick Preview + Zero-Disk Studio Lightbox (switch to List view so assets/icon.png is clickable!)
            page.evaluate("document.getElementById('btnToggleTree')?.click()")
            page.wait_for_timeout(200)
            page.evaluate("""() => {
                const rows = Array.from(document.querySelectorAll('#expTableBody tr'));
                const imgRow = rows.find(r => r.textContent.includes('icon.png'));
                if (imgRow) imgRow.click();
            }""")
            page.wait_for_timeout(550)
            img_check = page.evaluate("""() => {
                const img = document.querySelector('#previewBody img');
                return img ? { complete: img.complete, nw: img.naturalWidth, nh: img.naturalHeight } : null;
            }""")
            if not img_check or not img_check["complete"] or img_check["nw"] <= 0:
                audit_issues.append(f"[1400x860@1x] Image Quick Preview failed to render cleanly: {img_check}")
            else:
                page.evaluate("document.getElementById('btnPreviewExpand')?.click()")
                page.wait_for_timeout(450)
                lb_ok = page.evaluate("""() => {
                    const vb = document.getElementById('viewerBackdrop');
                    const vimg = document.querySelector('#viewerBody img');
                    return Boolean(vb && !vb.classList.contains('hidden') && vimg && vimg.complete && vimg.naturalWidth > 0);
                }""")
                if not lb_ok:
                    audit_issues.append("[1400x860@1x] Zero-Disk Studio Lightbox failed to render full image via /api/archive/stream")
                page.screenshot(path=str(WORK / "qa_image_lightbox.png"))
                page.evaluate("document.getElementById('btnViewerClose')?.click()")
                page.wait_for_timeout(200)
            # Switch back to Tree view for subsequent checks
            page.evaluate("document.getElementById('btnToggleTree')?.click()")
            page.wait_for_timeout(180)

            # QA screenshot of Quick Pack view (shows presets, HyperZIP, localized checkboxes, 3 sections, dates!)
            page.evaluate("window.__stormSwitchView('pack')")
            page.wait_for_timeout(450)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(WORK / "qa_pack.png"))

            # Seed live multitasking queue & throughput chart
            demo_jobs = [
                {
                    "id": "demo_1", "kind": "pack", "title": "project_release_backup.zip",
                    "status": "running", "progress_pct": 74.5, "bytes_done": 1340000000,
                    "bytes_total": 1800000000, "output_size": 412000000, "ratio_pct": 30.7,
                    "avg_speed_mb_s": 1420.5, "elapsed_ms": 940,
                    "speed_history": [{"mb_s": x} for x in [480, 920, 1280, 1510, 1490, 1620, 1580, 1440, 1710, 1690, 1550, 1420]],
                },
                {
                    "id": "demo_2", "kind": "extract", "title": "assets_pack.7z",
                    "status": "completed", "progress_pct": 100.0, "bytes_done": 520000000,
                    "bytes_total": 520000000, "output_size": 520000000, "ratio_pct": 100.0,
                    "avg_speed_mb_s": 890.2, "elapsed_ms": 584,
                    "speed_history": [],
                },
            ]
            page.evaluate(f"window.__stormSeedDemo({json.dumps({'benchRows': bench_rows, 'jobs': demo_jobs, 'sources': ['C:\\\\Projects\\\\STORM_APP', 'D:\\\\Assets\\\\Textures']})})")
            page.evaluate("window.__stormSwitchView('tasks')")
            page.wait_for_timeout(450)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "pack_tasks.png"))

            # Mark demo_1 completed before shooting Benchmark, Settings & Guide so topbar shows READY instead of RUNNING
            idle_jobs = [dict(j, status="completed", progress_pct=100.0) for j in demo_jobs]
            page.evaluate(f"window.__stormSeedDemo({json.dumps({'jobs': idle_jobs})})")
            page.wait_for_timeout(150)

            # Benchmark view
            page.evaluate("window.__stormSwitchView('benchmark')")
            page.wait_for_timeout(450)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "benchmark.png"))

            # Settings modal (Appearance tab - canonical English ALL CAPS themes!)
            page.evaluate("document.getElementById('btnTopSettings').click()")
            page.wait_for_timeout(400)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "settings.png"))
            # Capture Security & Vault tab QA screenshot
            page.evaluate("document.querySelector('#settingsTabs .modal-tab[data-tab=\"security\"]')?.click()")
            page.wait_for_timeout(250)
            page.screenshot(path=str(WORK / "qa_vault.png"))
            page.evaluate("document.getElementById('btnSettingsClose').click()")
            page.wait_for_timeout(200)

            # Sync fresh base images BEFORE capturing guide.png
            shutil.copy2(SHOTS / "main_explorer.png", GUIDE / "explorer.png")
            shutil.copy2(SHOTS / "pack_tasks.png", GUIDE / "pack.png")
            shutil.copy2(SHOTS / "benchmark.png", GUIDE / "tools.png")
            shutil.copy2(SHOTS / "settings.png", GUIDE / "settings.png")

            page.evaluate("window.__stormSwitchView('guide')")
            page.wait_for_timeout(200)
            page.evaluate("document.querySelectorAll('#guideViewRoot img').forEach(img => { const u = img.src.split('?')[0]; img.src = u + '?t=' + Date.now(); })")
            page.wait_for_timeout(500)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "guide.png"))

            # Full DOM/i18n/date/overflow audit at 1400x860@1x
            audit_issues.extend(run_dom_audit(page, "1400x860@1x", check_ru_dates=True))
            if runtime_errors:
                audit_issues.append(f"[1400x860@1x] Runtime JS/Console errors: {runtime_errors[:5]}")
            page.close()

            # Pass 1b: Light DAY theme WCAG AA visual & overflow audit
            page_day = browser.new_page(viewport={"width": 1400, "height": 860}, device_scale_factor=1)
            page_day.goto(f"http://127.0.0.1:{port}/", wait_until="networkidle")
            page_day.wait_for_timeout(400)
            page_day.evaluate("window.__stormSeedDemo({ language: 'ru' }); document.body.className = 'theme-day';")
            page_day.wait_for_timeout(200)
            page_day.evaluate(f"window.__stormOpenArchive({json.dumps(str(demo_zip))})")
            page_day.wait_for_timeout(500)
            page_day.screenshot(path=str(WORK / "qa_day_explorer.png"))
            day_ok = page_day.evaluate("""() => {
                const cs = getComputedStyle(document.body);
                return {
                    bg: cs.getPropertyValue('--bg').trim().toLowerCase(),
                    text: cs.getPropertyValue('--text').trim().toLowerCase(),
                    fw: cs.getPropertyValue('--f-width').trim(),
                    icoViolet: cs.getPropertyValue('--ico-violet').trim().toLowerCase(),
                };
            }""")
            if day_ok["text"] != "#000000" or day_ok["fw"] != "1px" or day_ok["icoViolet"] != "#6d28d9":
                audit_issues.append(f"[DAY-theme] STORM HYPERION 2026 token mismatch: {day_ok}")
            page_day.close()

            # Pass 2: Narrow High-DPI scenario (1150x760 @ 1.5x) reproducing user screenshot #2!
            page2 = browser.new_page(viewport={"width": 1150, "height": 760}, device_scale_factor=1.5)
            page2.goto(f"http://127.0.0.1:{port}/", wait_until="networkidle")
            page2.wait_for_timeout(450)
            page2.evaluate("window.__stormSeedDemo({ language: 'ru' })")
            page2.wait_for_timeout(250)
            page2.evaluate("window.__stormSwitchView('tasks')")
            page2.wait_for_timeout(450)
            page2.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page2.screenshot(path=str(WORK / "qa_tasks_empty.png"))
            audit_issues.extend(run_dom_audit(page2, "1150x760@1.5x", check_ru_dates=False))
            page2.close()

            # Pass 3: Arabic RTL layout & overflow audit (1400x860@1x)
            page3 = browser.new_page(viewport={"width": 1400, "height": 860}, device_scale_factor=1)
            page3.goto(f"http://127.0.0.1:{port}/", wait_until="networkidle")
            page3.wait_for_timeout(450)
            page3.evaluate("window.__stormSeedDemo({ language: 'ar' })")
            page3.wait_for_timeout(300)
            rtl_dir = page3.evaluate("document.documentElement.dir")
            if rtl_dir != "rtl":
                audit_issues.append(f"[RTL-ar] Expected documentElement.dir='rtl', got {rtl_dir!r}")
            audit_issues.extend(run_dom_audit(page3, "RTL-ar@1400x860", check_ru_dates=False))
            page3.close()

            browser.close()

        matrix_tool = Path(r"F:\STORM TEAM\tools\storm_ui_runtime_audit.py")
        if matrix_tool.exists():
            matrix_env = dict(os.environ)
            matrix_env["STORM_QA_SILENT_BG"] = "1"
            matrix_env["PYTHONUTF8"] = "1"
            matrix_dir = WORK / "ui_matrix_proof"
            matrix_dir.mkdir(parents=True, exist_ok=True)
            m_res = subprocess.run(
                [
                    sys.executable,
                    str(matrix_tool),
                    "audit-matrix",
                    f"http://127.0.0.1:{port}/",
                    "--evidence-dir",
                    str(matrix_dir),
                    "--strict",
                ],
                env=matrix_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                creationflags=CREATE_NO_WINDOW,
            )
            if m_res.stdout.strip():
                print(m_res.stdout.strip())
            if m_res.returncode != 0:
                detail = (m_res.stdout + "\n" + m_res.stderr).strip().splitlines()[-8:]
                audit_issues.append(f"[audit-matrix] failed (rc={m_res.returncode}): {' | '.join(detail)}")

        print("Captured screenshots:", sorted(p.name for p in SHOTS.iterdir() if p.is_file()))
        if audit_issues:
            print("[FAIL] Playwright DOM/Overflow/i18n audit issues:")
            for iss in audit_issues:
                print(" ", iss)
            raise SystemExit(1)
        print("[PASS] Playwright DOM/i18n/date/RTL/overflow audit PASSED at 1400x860@1x, 1150x760@1.5x, and RTL-ar!")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    main()
