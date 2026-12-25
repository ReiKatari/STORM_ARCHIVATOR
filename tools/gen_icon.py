"""Generate STORM ARCHIVATOR official icons and logo matching STORM TORRENT / STORM READER neon style."""

from __future__ import annotations

import struct
from io import BytesIO
from pathlib import Path

from PIL import Image, ImageFilter
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
ASSETS_DIR = ROOT / "assets"


def build_svg(*, rounded: bool = True, tray: bool = False) -> str:
    """Build 1024x1024 SVG: glowing isometric vault cube + compression zipper ribs + cyan STORM bolt."""
    if tray:
        rect_x, rect_y, rect_size, rect_rx = 20, 20, 984, 196
        rim_stroke = 12.0
        emblem_scale = 1.12
        cube_stroke = 24.0
        rib_stroke = 16.0
        bolt_scale = 1.24
        show_zip_teeth = False
    else:
        rect_x, rect_y, rect_size, rect_rx = 36, 36, 952, 190
        rim_stroke = 4.5
        emblem_scale = 1.0 if rounded else 1.06
        cube_stroke = 14.0
        rib_stroke = 9.5
        bolt_scale = 1.0
        show_zip_teeth = True

    # Isometric precision archive vault cube centered at (512, 520)
    top_face = "M 512 204 L 802 362 L 512 520 L 222 362 Z"
    left_face = "M 222 362 L 512 520 L 512 836 L 222 678 Z"
    right_face = "M 802 362 L 512 520 L 512 836 L 802 678 Z"
    outer_hex = "M 512 204 L 802 362 L 802 678 L 512 836 L 222 678 L 222 362 Z"

    # Inner compression clamp / strap notches along left & right faces
    left_ribs = (
        '<path d="M 278 486 L 456 584" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rs}" stroke-linecap="round" opacity="0.82"/>'
        '<path d="M 278 566 L 456 664" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rs}" stroke-linecap="round" opacity="0.82"/>'
        '<path d="M 278 646 L 456 744" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rs}" stroke-linecap="round" opacity="0.72"/>'
    ).format(rs=f"{rib_stroke:.1f}")
    right_ribs = (
        '<path d="M 746 486 L 568 584" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rs}" stroke-linecap="round" opacity="0.82"/>'
        '<path d="M 746 566 L 568 664" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rs}" stroke-linecap="round" opacity="0.82"/>'
        '<path d="M 746 646 L 568 744" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rs}" stroke-linecap="round" opacity="0.72"/>'
    ).format(rs=f"{rib_stroke:.1f}")

    # Subtle zipper teeth down the center vertical spine (512, 540..815)
    teeth_svg = ""
    if show_zip_teeth:
        teeth = []
        for idx, y in enumerate(range(548, 796, 30)):
            if idx % 2 == 0:
                teeth.append(f'<rect x="478" y="{y}" width="32" height="12" rx="4" fill="#00E5FF" opacity="0.85"/>')
            else:
                teeth.append(f'<rect x="514" y="{y}" width="32" height="12" rx="4" fill="#DF3BFF" opacity="0.85"/>')
        teeth_svg = '<g>' + ''.join(teeth) + '</g>'

    # Outer speed orbit arcs signifying breakthrough throughput
    arc_left = "M 158 430 A 382 382 0 0 1 384 148"
    arc_right = "M 640 148 A 382 382 0 0 1 866 430"

    # Glowing central electric cyan STORM lightning bolt on top face / spine junction
    bolt_points = "546,248 448,442 508,442 480,618 584,410 524,410"

    if rounded:
        bg_block = f"""
  <g filter="url(#squircleShadow)">
    <rect x="{rect_x}" y="{rect_y}" width="{rect_size}" height="{rect_size}" rx="{rect_rx}" ry="{rect_rx}" fill="#060918"/>
  </g>"""
        clip_open = '<g clip-path="url(#squircleClip)">'
        clip_close = "</g>"
        rim_block = f"""
    <rect x="{rect_x + rim_stroke / 2:.2f}" y="{rect_y + rim_stroke / 2:.2f}"
          width="{rect_size - rim_stroke:.2f}" height="{rect_size - rim_stroke:.2f}"
          rx="{rect_rx - rim_stroke / 2:.2f}" ry="{rect_rx - rim_stroke / 2:.2f}"
          fill="none" stroke="url(#rimGrad)" stroke-width="{rim_stroke}" filter="url(#rimGlow)"/>"""
        clip_def = f"""
    <clipPath id="squircleClip">
      <rect x="{rect_x}" y="{rect_y}" width="{rect_size}" height="{rect_size}" rx="{rect_rx}" ry="{rect_rx}"/>
    </clipPath>"""
    else:
        bg_block = '<rect x="0" y="0" width="1024" height="1024" fill="#060918"/>'
        clip_open = "<g>"
        clip_close = "</g>"
        rim_block = ""
        clip_def = ""

    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <defs>
    <radialGradient id="topCyanGlow" cx="50%" cy="24%" r="48%">
      <stop offset="0%" stop-color="#00F0FF" stop-opacity="0.28"/>
      <stop offset="46%" stop-color="#0284C7" stop-opacity="0.12"/>
      <stop offset="100%" stop-color="#060918" stop-opacity="0"/>
    </radialGradient>

    <radialGradient id="midBlueGlow" cx="50%" cy="52%" r="46%">
      <stop offset="0%" stop-color="#3B82F6" stop-opacity="0.24"/>
      <stop offset="56%" stop-color="#1D4ED8" stop-opacity="0.09"/>
      <stop offset="100%" stop-color="#060918" stop-opacity="0"/>
    </radialGradient>

    <radialGradient id="bottomPurpleGlow" cx="50%" cy="78%" r="48%">
      <stop offset="0%" stop-color="#DF3BFF" stop-opacity="0.26"/>
      <stop offset="46%" stop-color="#7E22CE" stop-opacity="0.12"/>
      <stop offset="100%" stop-color="#060918" stop-opacity="0"/>
    </radialGradient>

    <linearGradient id="neonVertGrad" gradientUnits="userSpaceOnUse" x1="512" y1="150" x2="512" y2="860">
      <stop offset="0%" stop-color="#00F0FF"/>
      <stop offset="28%" stop-color="#0EA5E9"/>
      <stop offset="52%" stop-color="#6366F1"/>
      <stop offset="76%" stop-color="#9333EA"/>
      <stop offset="100%" stop-color="#DF3BFF"/>
    </linearGradient>

    <linearGradient id="neonCoreGrad" gradientUnits="userSpaceOnUse" x1="512" y1="150" x2="512" y2="860">
      <stop offset="0%" stop-color="#C8FFFF"/>
      <stop offset="50%" stop-color="#A5C9FF"/>
      <stop offset="100%" stop-color="#F7C2FF"/>
    </linearGradient>

    <linearGradient id="faceTopGrad" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#0E2E5A" stop-opacity="0.72"/>
      <stop offset="100%" stop-color="#1E1B4B" stop-opacity="0.62"/>
    </linearGradient>

    <linearGradient id="faceLeftGrad" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#0A183B" stop-opacity="0.78"/>
      <stop offset="100%" stop-color="#1A103D" stop-opacity="0.82"/>
    </linearGradient>

    <linearGradient id="faceRightGrad" x1="100%" y1="0%" x2="0%" y2="100%">
      <stop offset="0%" stop-color="#10183E" stop-opacity="0.75"/>
      <stop offset="100%" stop-color="#2D124B" stop-opacity="0.84"/>
    </linearGradient>

    <linearGradient id="rimGrad" x1="0%" y1="0%" x2="0%" y2="100%">
      <stop offset="0%" stop-color="#00F0FF" stop-opacity="0.65"/>
      <stop offset="50%" stop-color="#3B82F6" stop-opacity="0.45"/>
      <stop offset="100%" stop-color="#DF3BFF" stop-opacity="0.65"/>
    </linearGradient>

    <linearGradient id="boltCyanGrad" x1="25%" y1="0%" x2="75%" y2="100%">
      <stop offset="0%" stop-color="#C8FFFF"/>
      <stop offset="42%" stop-color="#22F8FF"/>
      <stop offset="100%" stop-color="#00C8FF"/>
    </linearGradient>

    <filter id="squircleShadow" x="-10%" y="-10%" width="120%" height="120%">
      <feDropShadow dx="0" dy="3" stdDeviation="6" flood-color="#000000" flood-opacity="0.60"/>
    </filter>

    <filter id="rimGlow" x="-8%" y="-8%" width="116%" height="116%">
      <feGaussianBlur in="SourceGraphic" stdDeviation="4" result="b"/>
      <feMerge>
        <feMergeNode in="b"/>
        <feMergeNode in="SourceGraphic"/>
      </feMerge>
    </filter>

    <filter id="neonGlow" x="-35%" y="-35%" width="170%" height="170%">
      <feGaussianBlur in="SourceGraphic" stdDeviation="18" result="gOuter"/>
      <feGaussianBlur in="SourceGraphic" stdDeviation="7" result="gMid"/>
      <feGaussianBlur in="SourceGraphic" stdDeviation="2.2" result="gTight"/>
      <feMerge>
        <feMergeNode in="gOuter"/>
        <feMergeNode in="gMid"/>
        <feMergeNode in="gTight"/>
        <feMergeNode in="SourceGraphic"/>
      </feMerge>
    </filter>

    <filter id="boltGlow" x="-60%" y="-60%" width="220%" height="220%">
      <feGaussianBlur in="SourceGraphic" stdDeviation="24" result="bOuter"/>
      <feGaussianBlur in="SourceGraphic" stdDeviation="9" result="bMid"/>
      <feGaussianBlur in="SourceGraphic" stdDeviation="3" result="bInner"/>
      <feMerge>
        <feMergeNode in="bOuter"/>
        <feMergeNode in="bMid"/>
        <feMergeNode in="bInner"/>
        <feMergeNode in="SourceGraphic"/>
      </feMerge>
    </filter>

    <mask id="boltCutoutMask">
      <rect x="0" y="0" width="1024" height="1024" fill="#FFFFFF"/>
      <g transform="translate(512,434) scale({bolt_scale:.3f}) translate(-512,-434)">
        <polygon points="{bolt_points}" fill="#000000" stroke="#000000" stroke-width="28" stroke-linejoin="round"/>
      </g>
    </mask>
    {clip_def}
  </defs>

  {bg_block}

  {clip_open}
    <rect x="0" y="0" width="1024" height="1024" fill="url(#midBlueGlow)"/>
    <rect x="0" y="0" width="1024" height="1024" fill="url(#topCyanGlow)"/>
    <rect x="0" y="0" width="1024" height="1024" fill="url(#bottomPurpleGlow)"/>

    <g transform="translate(512,520) scale({emblem_scale:.3f}) translate(-512,-520)">
      <!-- Isometric translucent vault faces -->
      <path d="{top_face}" fill="url(#faceTopGrad)"/>
      <path d="{left_face}" fill="url(#faceLeftGrad)"/>
      <path d="{right_face}" fill="url(#faceRightGrad)"/>

      <g filter="url(#neonGlow)" mask="url(#boltCutoutMask)">
        <!-- Orbit arcs -->
        <path d="{arc_left}" fill="none" stroke="url(#neonVertGrad)" stroke-width="7.5" stroke-linecap="round" opacity="0.58"/>
        <path d="{arc_right}" fill="none" stroke="url(#neonVertGrad)" stroke-width="7.5" stroke-linecap="round" opacity="0.58"/>

        <!-- Outer cube hex wireframe -->
        <path d="{outer_hex}" fill="none" stroke="url(#neonVertGrad)" stroke-width="{cube_stroke:.1f}" stroke-linejoin="round" stroke-linecap="round"/>
        <path d="{outer_hex}" fill="none" stroke="url(#neonCoreGrad)" stroke-width="{max(2.2, cube_stroke * 0.25):.1f}" stroke-linejoin="round" opacity="0.5"/>

        <!-- Inner Y edges -->
        <path d="M 222 362 L 512 520 L 802 362" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rib_stroke * 1.15:.1f}" stroke-linejoin="round" stroke-linecap="round"/>
        <path d="M 512 520 L 512 836" fill="none" stroke="url(#neonVertGrad)" stroke-width="{rib_stroke * 1.15:.1f}" stroke-linecap="round"/>

        <!-- Compression ribs -->
        {left_ribs}
        {right_ribs}
        {teeth_svg}
      </g>

      <!-- Glowing central Electric Cyan STORM lightning bolt -->
      <g transform="translate(512,434) scale({bolt_scale:.3f}) translate(-512,-434)">
        <g filter="url(#boltGlow)">
          <polygon points="{bolt_points}" fill="#00E5FF"/>
          <polygon points="{bolt_points}" fill="url(#boltCyanGrad)"/>
        </g>
        <polygon points="{bolt_points}" fill="none" stroke="#C8FFFF" stroke-width="2.6" stroke-linejoin="round" opacity="0.88"/>
      </g>
    </g>
    {rim_block}
  {clip_close}
</svg>
"""


def render_svg(page, svg: str) -> Image.Image:
    html = (
        "<!DOCTYPE html><html><head><meta charset='utf-8'>"
        "<style>html,body{margin:0;padding:0;background:transparent;overflow:hidden;}"
        "svg{display:block;width:2048px;height:2048px;}</style></head>"
        f"<body>{svg}</body></html>"
    )
    page.set_content(html)
    png_bytes = page.screenshot(type="png", omit_background=True)
    return Image.open(BytesIO(png_bytes)).convert("RGBA")


def build_ico(hi_res: Image.Image, tray_hi_res: Image.Image, out_ico: Path) -> None:
    """Pack crisp multi-layer ICO containing all 9 standard sizes (16..256 px)."""
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    entries = []
    payloads = []
    offset = 6 + 16 * len(sizes)

    for s in sizes:
        src = tray_hi_res if s <= 24 else hi_res
        layer = src.resize((s, s), Image.Resampling.LANCZOS)
        if s <= 48:
            layer = layer.filter(ImageFilter.UnsharpMask(radius=0.8, percent=120, threshold=2))
        buf = BytesIO()
        layer.save(buf, format="PNG", optimize=True)
        data = buf.getvalue()
        w_byte = 0 if s >= 256 else s
        h_byte = 0 if s >= 256 else s
        entry = struct.pack("<BBBBHHII", w_byte, h_byte, 0, 0, 1, 32, len(data), offset)
        entries.append(entry)
        payloads.append(data)
        offset += len(data)

    header = struct.pack("<HHH", 0, 1, len(sizes))
    out_ico.write_bytes(header + b"".join(entries) + b"".join(payloads))


def main() -> None:
    ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    (ASSETS_DIR / "screenshots").mkdir(parents=True, exist_ok=True)
    (ASSETS_DIR / "guide").mkdir(parents=True, exist_ok=True)

    icon_svg = build_svg(rounded=True, tray=False)
    tray_svg = build_svg(rounded=True, tray=True)
    logo_svg = build_svg(rounded=False, tray=False)

    with sync_playwright() as p:
        try:
            browser = p.chromium.launch(channel="msedge", headless=True)
        except Exception:
            browser = p.chromium.launch(headless=True)
        page = browser.new_page(viewport={"width": 2048, "height": 2048}, device_scale_factor=1)
        hi_res = render_svg(page, icon_svg)
        tray_hi_res = render_svg(page, tray_svg)
        logo_hi_res = render_svg(page, logo_svg)
        browser.close()

    icon_1024 = hi_res.resize((1024, 1024), Image.Resampling.LANCZOS)
    icon_1024.save(ASSETS_DIR / "icon.png", format="PNG", optimize=True)

    icon_128 = hi_res.resize((128, 128), Image.Resampling.LANCZOS)
    icon_128.save(ASSETS_DIR / "icon_128.png", format="PNG", optimize=True)

    logo_1024 = logo_hi_res.resize((1024, 1024), Image.Resampling.LANCZOS)
    logo_1024.save(ASSETS_DIR / "logo.png", format="PNG", optimize=True)

    build_ico(hi_res, tray_hi_res, ASSETS_DIR / "AppIcon.ico")
    print("Generated icons:", sorted(p.name for p in ASSETS_DIR.iterdir() if p.is_file()))


if __name__ == "__main__":
    main()
