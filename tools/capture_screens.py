"""Capture real headless 1400x860 screenshots of STORM ARCHIVATOR for README & Guide."""

from __future__ import annotations

import json
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "target" / "release" / "storm_archivator.exe"
SHOTS = ROOT / "assets" / "screenshots"
GUIDE = ROOT / "assets" / "guide"
BENCH_JSON = ROOT / "WORK" / "benchmark_results.json"
CREATE_NO_WINDOW = 0x08000000


def make_demo_zip(path: Path) -> None:
    d = Path(tempfile.mkdtemp(prefix="storm_demo_"))
    try:
        (d / "src").mkdir()
        (d / "docs").mkdir()
        (d / "assets").mkdir()
        (d / "README.md").write_text(
            "# STORM ARCHIVATOR Demo Archive\n\nUltra-fast parallel ZIP archive powered by HyperZIP.\n"
            "- SIMD AVX2 libdeflater\n- Parallel striped RFC-1951 deflate\n- Zero-copy mmap extraction\n- 160+ archive formats\n",
            encoding="utf-8",
        )
        (d / "src" / "engine.rs").write_text(
            "pub fn compress_hyper(data: &[u8]) -> Vec<u8> {\n    // AVX2 / PCLMULQDQ accelerated pipeline\n    data.to_vec()\n}\n" * 6,
            encoding="utf-8",
        )
        (d / "docs" / "architecture.txt").write_text("STORM AURORA FLUID 60 UI Laws + HyperZIP v2 engine.\n" * 12, encoding="utf-8")
        (d / "assets" / "icon.png").write_bytes((ROOT / "assets" / "icon_128.png").read_bytes())
        subprocess.run(
            [str(EXE), "--cli-pack", "zip", "turbo", "3", str(path), str(d)],
            creationflags=CREATE_NO_WINDOW,
            check=True,
        )
    finally:
        shutil.rmtree(d, ignore_errors=True)


def main() -> None:
    SHOTS.mkdir(parents=True, exist_ok=True)
    GUIDE.mkdir(parents=True, exist_ok=True)

    demo_zip = ROOT / "WORK" / "demo_project.zip"
    demo_zip.parent.mkdir(parents=True, exist_ok=True)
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
    time.sleep(1.0)
    try:
        with sync_playwright() as p:
            try:
                browser = p.chromium.launch(channel="msedge", headless=True)
            except Exception:
                browser = p.chromium.launch(headless=True)
            page = browser.new_page(viewport={"width": 1400, "height": 860}, device_scale_factor=1)
            page.goto(f"http://127.0.0.1:{port}/", wait_until="networkidle")
            page.wait_for_timeout(500)

            # Switch cleanly to Russian UI via app hook (re-renders dropdowns, charts, footer, theme/font chips!)
            page.evaluate("window.__stormSeedDemo({ language: 'ru' })")
            page.wait_for_timeout(300)
            # Open demo archive and select README.md for preview
            page.evaluate(f"window.__stormOpenArchive({json.dumps(str(demo_zip))})")
            page.wait_for_timeout(600)
            page.evaluate("""() => {
                const rows = Array.from(document.querySelectorAll('#expTableBody tr'));
                const rm = rows.find(r => r.textContent.includes('README.md'));
                if (rm) rm.click();
            }""")
            page.wait_for_timeout(500)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "main_explorer.png"))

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
            page.wait_for_timeout(500)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "pack_tasks.png"))

            # Benchmark view
            page.evaluate("window.__stormSwitchView('benchmark')")
            page.wait_for_timeout(500)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "benchmark.png"))

            # Settings modal
            page.evaluate("document.getElementById('btnTopSettings').click()")
            page.wait_for_timeout(450)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "settings.png"))

            # Sync fresh base screenshots into assets/guide/ BEFORE capturing guide.png!
            shutil.copy2(SHOTS / "main_explorer.png", GUIDE / "explorer.png")
            shutil.copy2(SHOTS / "pack_tasks.png", GUIDE / "pack.png")
            shutil.copy2(SHOTS / "benchmark.png", GUIDE / "tools.png")
            shutil.copy2(SHOTS / "settings.png", GUIDE / "settings.png")

            # Close Settings and capture canonical interactive Instructions view (guide.png)
            page.evaluate("document.getElementById('btnSettingsClose').click()")
            page.wait_for_timeout(250)
            page.evaluate("window.__stormSwitchView('guide')")
            page.wait_for_timeout(500)
            page.evaluate("document.getElementById('toast-box').innerHTML = '';")
            page.screenshot(path=str(SHOTS / "guide.png"))

            browser.close()

        shutil.copy2(SHOTS / "main_explorer.png", GUIDE / "explorer.png")
        shutil.copy2(SHOTS / "pack_tasks.png", GUIDE / "pack.png")
        shutil.copy2(SHOTS / "benchmark.png", GUIDE / "tools.png")
        shutil.copy2(SHOTS / "settings.png", GUIDE / "settings.png")
        print("Captured screenshots:", sorted(p.name for p in SHOTS.iterdir() if p.is_file()))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    main()
