"""Head-to-head real speed benchmark: STORM ARCHIVATOR vs WinRAR 7.30 vs 7-Zip."""

from __future__ import annotations

import json
import os
import random
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STORM_EXE = ROOT / "target" / "release" / "storm_archivator.exe"
WINRAR_EXE = Path(r"C:\Program Files\WinRAR\Rar.exe")
UNRAR_EXE = Path(r"C:\Program Files\WinRAR\UnRAR.exe")
SEVENZ_EXE = Path(r"F:\STORM ALL PROJECTS\tools\7z.exe")
CREATE_NO_WINDOW = 0x08000000


def build_mixed_corpus(dst: Path) -> int:
    dst.mkdir(parents=True, exist_ok=True)
    for sub in ("src", "json", "logs", "media", "bin"):
        (dst / sub).mkdir(exist_ok=True)
    total = 0

    code_tpl = (
        b"pub fn hyper_compress_block(src: &[u8], lvl: u32) -> Result<Vec<u8>> {\n"
        b"    let crc = crc32fast::hash(src);\n"
        b"    let mut out = vec![0u8; src.len() + 128];\n"
        b"    Ok(compress_simd(src, lvl, crc, &mut out)?)\n"
        b"}\n"
    )
    for i in range(600):
        p = dst / "src" / f"mod_{i:04d}.rs"
        data = (f"// STORM module {i}\n".encode() + code_tpl) * 180
        p.write_bytes(data)
        total += len(data)

    for i in range(200):
        p = dst / "json" / f"records_{i:03d}.json"
        chunk = f'{{"id":{i},"app":"STORM ARCHIVATOR","mode":"hyper","ok":true,"tags":["zip","7z","zst"]}},'
        data = ("[" + chunk * 2200 + "null]").encode()
        p.write_bytes(data)
        total += len(data)

    # Big 64 MB compressible log file (tests parallel striped deflate!)
    big_log = dst / "logs" / "trace_64mb.log"
    line = b"[2026-12-25 03:30:00] INFO storm::hyperzip: worker=7 chunk=2MB crc=DEADBEEF ratio=24.8% speed=1840MB/s\n"
    repeat_cnt = (64 * 1024 * 1024) // len(line)
    with big_log.open("wb") as f:
        block = line * 1024
        full_blocks = repeat_cnt // 1024
        for _ in range(full_blocks):
            f.write(block)
        rem = repeat_cnt % 1024
        if rem:
            f.write(line * rem)
    total += big_log.stat().st_size

    # 12 incompressible media files (~24 MB total) testing Smart Auto-Store
    rng = random.Random(20261225)
    for i in range(12):
        p = dst / "media" / f"video_{i:02d}.mp4"
        blob = rng.randbytes(2 * 1024 * 1024)
        p.write_bytes(blob)
        total += len(blob)

    return total


def build_single_128mb(dst: Path) -> int:
    dst.mkdir(parents=True, exist_ok=True)
    p = dst / "large_structured_128mb.log"
    line = b"[2026-12-25 03:31:00.421] WARN storm::telemetry: shard=14 latency_us=112 crc=0x91FA4B20 state=ACTIVE payload=ABCDEFGHIJKLMNOPQRSTUVWXYZ\n"
    target = 128 * 1024 * 1024
    block = line * 2048
    written = 0
    with p.open("wb") as f:
        while written < target:
            w = min(len(block), target - written)
            f.write(block[:w])
            written += w
    return written


def build_game_assets_160mb(dst: Path) -> int:
    dst.mkdir(parents=True, exist_ok=True)
    rng = random.Random(20261226)
    total = 0
    # 16 realistic game asset bundles (10 MB each): 8 KB readable XML/JSON header + compressed body!
    for i in range(16):
        p = dst / f"bundle_{i:02d}.pak"
        hdr = (f'<asset id="{i}" engine="STORM" version="1.1.0" compressed="true">\n' + "  <entry name='tex.dds' />\n" * 280 + "</asset>\n").encode()
        body = rng.randbytes(10 * 1024 * 1024 - len(hdr))
        p.write_bytes(hdr + body)
        total += len(hdr) + len(body)
    return total


def run_timed(cmd: list[str], cwd: Path | None = None) -> tuple[float, bool, str]:
    t0 = time.perf_counter()
    res = subprocess.run(
        cmd,
        cwd=str(cwd) if cwd else None,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        creationflags=CREATE_NO_WINDOW,
    )
    ms = (time.perf_counter() - t0) * 1000.0
    out = (res.stdout + res.stderr).decode("utf-8", errors="replace")
    return ms, res.returncode == 0, out


def bench_workload(name: str, corpus: Path, corpus_bytes: int, work: Path) -> list[dict]:
    corpus_mb = corpus_bytes / (1024 * 1024)
    out_dir = work / f"out_{name}"
    ext_dir = work / f"ext_{name}"
    out_dir.mkdir(parents=True, exist_ok=True)
    ext_dir.mkdir(parents=True, exist_ok=True)
    rows: list[dict] = []

    cases = [
        ("STORM ARCHIVATOR", "ZIP", "Turbo (lvl 2)", "storm", "zip", "turbo", "2"),
        ("STORM ARCHIVATOR", "ZIP", "Balanced (lvl 3)", "storm", "zip", "balanced", "3"),
        ("STORM ARCHIVATOR", "TAR.LZ4", "Turbo (lvl 1)", "storm", "tar.lz4", "turbo", "1"),
        ("STORM ARCHIVATOR", "TAR.ZST", "Turbo (lvl 2)", "storm", "tar.zst", "turbo", "2"),
        ("STORM ARCHIVATOR", "TAR.GZ", "Turbo (lvl 2)", "storm", "tar.gz", "turbo", "2"),
        ("STORM ARCHIVATOR", "7Z", "Turbo (lvl 1)", "storm", "7z", "turbo", "1"),
        ("STORM ARCHIVATOR", "7Z", "Balanced (lvl 3)", "storm", "7z", "balanced", "3"),
    ]
    if WINRAR_EXE.exists():
        cases.append(("STORM ARCHIVATOR", "RAR5", "Turbo (lvl 1)", "storm", "rar", "turbo", "1"))
        cases.append(("STORM ARCHIVATOR", "RAR5", "Balanced (lvl 3)", "storm", "rar", "turbo", "3"))

    for tool, fmt_lbl, prof_lbl, kind, fmt, prof, lvl in cases:
        arch = out_dir / f"storm_{prof}_l{lvl}_{fmt.replace('.', '_')}.{fmt}"
        ed = ext_dir / f"storm_{prof}_l{lvl}_{fmt.replace('.', '_')}"
        if arch.exists():
            arch.unlink()
        if ed.exists():
            shutil.rmtree(ed)

        p_ms, p_ok, p_out = run_timed([str(STORM_EXE), "--cli-pack", fmt, prof, lvl, str(arch), str(corpus)])
        u_ms, u_ok, u_out = run_timed([str(STORM_EXE), "--cli-extract", prof, str(arch), str(ed)])
        out_sz = arch.stat().st_size if arch.exists() else 0
        rows.append({
            "workload": name,
            "tool": tool,
            "format": fmt_lbl,
            "profile": prof_lbl,
            "corpus_mb": round(corpus_mb, 2),
            "output_mb": round(out_sz / (1024 * 1024), 2),
            "ratio_pct": round((out_sz / corpus_bytes) * 100.0, 2) if corpus_bytes else 0.0,
            "pack_ms": round(p_ms, 1),
            "pack_mb_s": round(corpus_mb / max(p_ms / 1000.0, 0.001), 1),
            "unpack_ms": round(u_ms, 1),
            "unpack_mb_s": round(corpus_mb / max(u_ms / 1000.0, 0.001), 1),
            "ok": p_ok and u_ok,
        })
        if not (p_ok and u_ok):
            print(f"[WARN] {name} {tool} {fmt_lbl} failed: pack={p_ok} unpack={u_ok} {p_out[:120]} {u_out[:120]}")
        shutil.rmtree(ed, ignore_errors=True)

    # 7-Zip ZIP & 7Z
    if SEVENZ_EXE.exists():
        for fmt_lbl, flag, ext, mx in [("ZIP", "-tzip", "zip", "-mx=5"), ("7Z", "-t7z", "7z", "-mx=5")]:
            arch = out_dir / f"sevenz.{ext}"
            ed = ext_dir / f"sevenz_{ext}"
            p_ms, p_ok, _ = run_timed([str(SEVENZ_EXE), "a", flag, mx, "-mmt=on", "-bd", "-bso0", str(arch), str(corpus / "*")])
            u_ms, u_ok, _ = run_timed([str(SEVENZ_EXE), "x", "-y", "-bd", "-bso0", f"-o{ed}", str(arch)])
            out_sz = arch.stat().st_size if arch.exists() else 0
            rows.append({
                "workload": name,
                "tool": "7-Zip",
                "format": fmt_lbl,
                "profile": f"Default {mx}",
                "corpus_mb": round(corpus_mb, 2),
                "output_mb": round(out_sz / (1024 * 1024), 2),
                "ratio_pct": round((out_sz / corpus_bytes) * 100.0, 2) if corpus_bytes else 0.0,
                "pack_ms": round(p_ms, 1),
                "pack_mb_s": round(corpus_mb / max(p_ms / 1000.0, 0.001), 1),
                "unpack_ms": round(u_ms, 1),
                "unpack_mb_s": round(corpus_mb / max(u_ms / 1000.0, 0.001), 1),
                "ok": p_ok and u_ok,
            })
            shutil.rmtree(ed, ignore_errors=True)

    # WinRAR 7.30 RAR5 (Rar.exe)
    if WINRAR_EXE.exists():
        arch = out_dir / "winrar.rar"
        ed = ext_dir / "winrar_rar"
        ed.mkdir(parents=True, exist_ok=True)
        p_ms, p_ok, _ = run_timed([str(WINRAR_EXE), "a", "-r", "-m3", "-ep1", "-inul", str(arch), str(corpus / "*")])
        unrar = UNRAR_EXE if UNRAR_EXE.exists() else WINRAR_EXE
        u_ms, u_ok, _ = run_timed([str(unrar), "x", "-y", "-inul", str(arch), f"{ed}\\"])
        out_sz = arch.stat().st_size if arch.exists() else 0
        rows.append({
            "workload": name,
            "tool": "WinRAR 7.30",
            "format": "RAR5",
            "profile": "Default -m3",
            "corpus_mb": round(corpus_mb, 2),
            "output_mb": round(out_sz / (1024 * 1024), 2),
            "ratio_pct": round((out_sz / corpus_bytes) * 100.0, 2) if corpus_bytes else 0.0,
            "pack_ms": round(p_ms, 1),
            "pack_mb_s": round(corpus_mb / max(p_ms / 1000.0, 0.001), 1),
            "unpack_ms": round(u_ms, 1),
            "unpack_mb_s": round(corpus_mb / max(u_ms / 1000.0, 0.001), 1),
            "ok": p_ok and u_ok,
        })
        shutil.rmtree(ed, ignore_errors=True)

    return rows


def main() -> None:
    if not STORM_EXE.exists():
        raise SystemExit(f"Release binary missing: {STORM_EXE}")

    work = Path(tempfile.mkdtemp(prefix="storm_bench_"))
    try:
        mixed_dir = work / "mixed"
        mixed_bytes = build_mixed_corpus(mixed_dir)
        single_dir = work / "single"
        single_bytes = build_single_128mb(single_dir)
        game_dir = work / "game"
        game_bytes = build_game_assets_160mb(game_dir)

        print(f"Mixed: {mixed_bytes/(1024*1024):.1f} MB | Single: {single_bytes/(1024*1024):.1f} MB | GameAssets: {game_bytes/(1024*1024):.1f} MB")
        all_rows = []
        all_rows.extend(bench_workload("Mixed", mixed_dir, mixed_bytes, work))
        all_rows.extend(bench_workload("Single128MB", single_dir, single_bytes, work))
        all_rows.extend(bench_workload("GameAssets160MB", game_dir, game_bytes, work))

        out_json = ROOT / "WORK" / "benchmark_results.json"
        out_json.parent.mkdir(parents=True, exist_ok=True)
        out_json.write_text(json.dumps(all_rows, indent=2), encoding="utf-8")

        for wl in ("Mixed", "Single128MB", "GameAssets160MB"):
            print(f"\n=== {wl} ===")
            print(f"{'Tool':<18} {'Format':<9} {'Profile':<18} {'Ratio':>7} {'Pack MB/s':>11} {'Unpack MB/s':>12} {'OK':>4}")
            for r in all_rows:
                if r["workload"] != wl:
                    continue
                print(
                    f"{r['tool']:<18} {r['format']:<9} {r['profile']:<18} "
                    f"{r['ratio_pct']:>6.1f}% {r['pack_mb_s']:>11.1f} {r['unpack_mb_s']:>12.1f} {str(r['ok']):>4}"
                )
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
