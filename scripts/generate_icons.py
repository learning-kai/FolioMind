#!/usr/bin/env python3
"""
FolioMind (智匣) High-DPI Crisp Icon Generator
---------------------------------------------
Generates optically hinted, analytically anti-aliased icons directly from
Signed Distance Field (SDF) vector geometry at every Windows DPI size:
  - 16, 20, 24, 32, 40, 48, 64, 96, 128 -> 32-bit uncompressed BGRA BMP/DIB + AND mask in icon.ico
  - 256                                 -> 32-bit PNG in icon.ico
  - 32x32.png, 128x128.png, 128x128@2x.png (256x256), icon.png (512x512)

Zero external dependencies (Python 3 stdlib only).
"""

import math
import os
import struct
import zlib

# Archival Washi Paper & Vermilion Seal palette
BG_DARK_TOP = (36, 33, 29)      # #24211D warm obsidian ink
BG_DARK_BOT = (20, 18, 16)      # #141210 deep archival ink
BORDER_HI   = (78, 71, 62)      # #4E473E crisp subtle rim

FOLDER_BACK = (182, 164, 138)   # #B6A48A warm archival tab
FOLDER_TOP  = (244, 236, 222)   # #F4ECDE bright washi paper
FOLDER_BOT  = (220, 206, 184)   # #DCCEB8 warm washi shadow
FOLDER_EDGE = (255, 250, 242)   # #FFFAF2 crisp top paper bevel
LINE_INK    = (110, 98, 84)     # #6E6254 crisp archival ink lines

SEAL_TOP    = (208, 68, 46)     # #D0442E bright vermilion seal
SEAL_BOT    = (164, 42, 26)     # #A42A1A deep vermilion seal
SEAL_RING   = (24, 21, 18)      # #181512 crisp cutout halo separating seal from folder
STAR_COLOR  = (255, 249, 240)   # #FFF9F0 warm ivory 4-point spark


def clamp(v: float, lo: float = 0.0, hi: float = 1.0) -> float:
    return lo if v < lo else (hi if v > hi else v)


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def lerp_rgb(c1, c2, t: float):
    return (
        lerp(c1[0], c2[0], t),
        lerp(c1[1], c2[1], t),
        lerp(c1[2], c2[2], t),
    )


def sd_rounded_box(px: float, py: float, cx: float, cy: float, hx: float, hy: float, r: float) -> float:
    dx = abs(px - cx) - (hx - r)
    dy = abs(py - cy) - (hy - r)
    outside = math.hypot(max(dx, 0.0), max(dy, 0.0))
    inside = min(max(dx, dy), 0.0)
    return outside + inside - r


def sd_circle(px: float, py: float, cx: float, cy: float, r: float) -> float:
    return math.hypot(px - cx, py - cy) - r


def sd_sparkle_4pt(px: float, py: float, cx: float, cy: float, r: float, sharpness: float = 0.24) -> float:
    """Analytical SDF for a crisp 4-pointed star / AI sparkle."""
    x = abs(px - cx) / r
    y = abs(py - cy) / r
    # Concave astroid-like 4-point star: (x/s + y) and (y/s + x) diamond union with curved waist
    # Using exact superellipse with exponent p=0.58 gives a super clean, crisp 4-point spark
    p = 0.56 if sharpness <= 0.25 else 0.62
    d = (x ** p + y ** p) ** (1.0 / p) - 1.0
    return d * r * 0.65


def over(dst_r, dst_g, dst_b, dst_a, src_r, src_g, src_b, src_a):
    if src_a <= 0.0:
        return dst_r, dst_g, dst_b, dst_a
    if src_a >= 1.0:
        return src_r, src_g, src_b, 1.0
    out_a = src_a + dst_a * (1.0 - src_a)
    if out_a <= 1e-6:
        return 0.0, 0.0, 0.0, 0.0
    out_r = (src_r * src_a + dst_r * dst_a * (1.0 - src_a)) / out_a
    out_g = (src_g * src_a + dst_g * dst_a * (1.0 - src_a)) / out_a
    out_b = (src_b * src_a + dst_b * dst_a * (1.0 - src_a)) / out_a
    return out_r, out_g, out_b, out_a


def sample_icon(u: float, v: float, size: int):
    """
    Evaluate icon color (r, g, b, a in 0..255 / 0..1) at normalized coords u, v in [0, 1].
    Includes optical hinting for small sizes (<= 32px) so lines & badge stay crisp.
    """
    small = size <= 24
    tiny = size <= 16
    aa = 0.85 / size  # crisp analytical AA width

    # 1. Outer rounded-square plate (92% full bleed — no wasted blurry drop-shadow margin!)
    plate_half = 0.465 if small else 0.455
    plate_r = 0.115 if small else 0.108
    d_plate = sd_rounded_box(u, v, 0.5, 0.5, plate_half, plate_half, plate_r)
    if d_plate > aa * 2.0:
        return 0.0, 0.0, 0.0, 0.0

    # Plate fill with subtle top-to-bottom obsidian ink gradient
    t_bg = clamp((v - 0.05) / 0.90)
    bg_rgb = lerp_rgb(BG_DARK_TOP, BG_DARK_BOT, t_bg)
    plate_a = clamp(0.5 - d_plate / aa)
    r, g, b, a = bg_rgb[0], bg_rgb[1], bg_rgb[2], plate_a

    # Crisp 1px inner rim highlight (makes the dark squircle pop on dark & light Windows themes)
    rim_w = max(0.018, 1.15 / size)
    if abs(d_plate + rim_w * 0.5) < rim_w * 0.5 + aa:
        rim_mask = clamp(0.5 - (abs(d_plate + rim_w * 0.5) - rim_w * 0.42) / aa)
        rim_alpha = rim_mask * (0.55 if v < 0.5 else 0.30) * plate_a
        r, g, b, a = over(r, g, b, a, BORDER_HI[0], BORDER_HI[1], BORDER_HI[2], rim_alpha)

    # 2. Folder back tab (top-left of archival folder)
    tab_d = sd_rounded_box(u, v, 0.345, 0.275, 0.145, 0.075, 0.038)
    back_d = sd_rounded_box(u, v, 0.49, 0.39, 0.295, 0.135, 0.048)
    d_folder_back = min(tab_d, back_d)
    if d_folder_back < aa:
        fa = clamp(0.5 - d_folder_back / aa)
        r, g, b, a = over(r, g, b, a, FOLDER_BACK[0], FOLDER_BACK[1], FOLDER_BACK[2], fa)

    # 3. Main Washi Paper Folder Body (generous size, high contrast)
    f_cx, f_cy = 0.49, 0.545
    f_hx, f_hy = 0.305, 0.225
    f_rad = 0.052 if small else 0.048
    d_folder = sd_rounded_box(u, v, f_cx, f_cy, f_hx, f_hy, f_rad)
    if d_folder < aa:
        fa = clamp(0.5 - d_folder / aa)
        t_f = clamp((v - (f_cy - f_hy)) / (2.0 * f_hy))
        f_rgb = lerp_rgb(FOLDER_TOP, FOLDER_BOT, t_f)
        # Subtle crisp top bevel highlight on folder
        if v < (f_cy - f_hy) + max(0.022, 1.2 / size):
            f_rgb = lerp_rgb(f_rgb, FOLDER_EDGE, 0.55)
        r, g, b, a = over(r, g, b, a, f_rgb[0], f_rgb[1], f_rgb[2], fa)

        # 4. Crisp Archival Ink Lines inside the folder (optically hinted by size)
        if tiny:
            # At 16px, 2 bold lines read far sharper than 3 thin blurry ones
            lines = [
                (0.42, 0.475, 0.155, 0.028),
                (0.38, 0.595, 0.115, 0.028),
            ]
        else:
            lh = 0.024 if small else 0.019
            lines = [
                (0.455, 0.455, 0.185, lh),
                (0.415, 0.545, 0.145, lh),
                (0.380, 0.635, 0.110, lh),
            ]
        for lx, ly, lhx, lhy in lines:
            dl = sd_rounded_box(u, v, lx, ly, lhx, lhy, lhy)
            if dl < aa:
                la = clamp(0.5 - dl / aa) * fa * 0.92
                r, g, b, a = over(r, g, b, a, LINE_INK[0], LINE_INK[1], LINE_INK[2], la)

    # 5. Vermilion Seal AI Badge (bottom-right) with crisp dark cutout ring
    seal_cx = 0.715
    seal_cy = 0.715
    seal_r = 0.185 if small else 0.178
    ring_r = seal_r + (0.044 if small else 0.036)

    d_ring = sd_circle(u, v, seal_cx, seal_cy, ring_r)
    if d_ring < aa:
        ra = clamp(0.5 - d_ring / aa) * plate_a
        r, g, b, a = over(r, g, b, a, SEAL_RING[0], SEAL_RING[1], SEAL_RING[2], ra)

    d_seal = sd_circle(u, v, seal_cx, seal_cy, seal_r)
    if d_seal < aa:
        sa = clamp(0.5 - d_seal / aa)
        t_s = clamp((v - (seal_cy - seal_r)) / (2.0 * seal_r))
        s_rgb = lerp_rgb(SEAL_TOP, SEAL_BOT, t_s)
        r, g, b, a = over(r, g, b, a, s_rgb[0], s_rgb[1], s_rgb[2], sa)

        # 6. Crisp 4-point AI Sparkle inside the Vermilion Seal
        spark_r = seal_r * (0.64 if small else 0.60)
        d_spark = sd_sparkle_4pt(u, v, seal_cx, seal_cy, spark_r, sharpness=0.28 if small else 0.24)
        if d_spark < aa:
            spa = clamp(0.5 - d_spark / aa) * sa
            r, g, b, a = over(r, g, b, a, STAR_COLOR[0], STAR_COLOR[1], STAR_COLOR[2], spa)

    return r, g, b, a


def render_rgba(size: int, ss: int = 4) -> bytes:
    """Render size x size RGBA buffer using ss x ss supersampling."""
    out = bytearray(size * size * 4)
    inv_ss = 1.0 / ss
    inv_n = 1.0 / (ss * ss)
    offsets = [(i + 0.5) * inv_ss for i in range(ss)]

    idx = 0
    for y in range(size):
        for x in range(size):
            ar = ag = ab = aa = 0.0
            for oy in offsets:
                v = (y + oy) / size
                for ox in offsets:
                    u = (x + ox) / size
                    sr, sg, sb, sa = sample_icon(u, v, size)
                    ar += sr * sa
                    ag += sg * sa
                    ab += sb * sa
                    aa += sa
            aa *= inv_n
            if aa > 1e-5:
                inv_a = inv_n / aa
                out[idx]     = min(255, max(0, int(round(ar * inv_a))))
                out[idx + 1] = min(255, max(0, int(round(ag * inv_a))))
                out[idx + 2] = min(255, max(0, int(round(ab * inv_a))))
                out[idx + 3] = min(255, max(0, int(round(aa * 255.0))))
            idx += 4
    return bytes(out)


def encode_png(w: int, h: int, rgba: bytes) -> bytes:
    def chunk(ctype: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(ctype + data) & 0xFFFFFFFF
        return struct.pack('>I4s', len(data), ctype) + data + struct.pack('>I', crc)

    raw = bytearray()
    stride = w * 4
    for y in range(h):
        raw.append(0)  # filter type None
        raw.extend(rgba[y * stride:(y + 1) * stride])

    ihdr = struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)
    return (
        b'\x89PNG\r\n\x1a\n'
        + chunk(b'IHDR', ihdr)
        + chunk(b'IDAT', idat)
        + chunk(b'IEND', b'')
    )


def encode_ico_dib(w: int, h: int, rgba: bytes) -> bytes:
    """
    Encode a 32-bit uncompressed BGRA DIB + 1-bit AND mask for Windows ICO.
    Required for <=128px frames so Windows Shell / Explorer / LoadIcon renders
    exact native pixels without blurry fallback scaling.
    """
    # BITMAPINFOHEADER (40 bytes), biHeight = 2 * h (XOR + AND masks)
    bih = struct.pack(
        '<IIIHHIIIIII',
        40,         # biSize
        w,          # biWidth
        h * 2,      # biHeight (XOR + AND)
        1,          # biPlanes
        32,         # biBitCount (BGRA)
        0,          # biCompression = BI_RGB
        w * h * 4,  # biSizeImage
        0, 0, 0, 0,
    )
    # XOR mask: bottom-up BGRA
    xor_buf = bytearray(w * h * 4)
    dst = 0
    for y in range(h - 1, -1, -1):
        row_off = y * w * 4
        for x in range(w):
            src = row_off + x * 4
            xor_buf[dst]     = rgba[src + 2]  # B
            xor_buf[dst + 1] = rgba[src + 1]  # G
            xor_buf[dst + 2] = rgba[src]      # R
            xor_buf[dst + 3] = rgba[src + 3]  # A
            dst += 4

    # AND mask: bottom-up 1bpp, each row padded to 4 bytes (32-bit boundary)
    and_row_bytes = ((w + 31) // 32) * 4
    and_buf = bytearray(and_row_bytes * h)
    for y in range(h - 1, -1, -1):
        dst_row = (h - 1 - y) * and_row_bytes
        for x in range(w):
            a = rgba[(y * w + x) * 4 + 3]
            if a == 0:
                and_buf[dst_row + (x >> 3)] |= (0x80 >> (x & 7))

    return bih + bytes(xor_buf) + bytes(and_buf)


def encode_ico(frames):
    """
    frames: list of (size, payload_bytes)
    """
    count = len(frames)
    header = struct.pack('<HHH', 0, 1, count)
    entries = bytearray()
    offset = 6 + 16 * count
    blobs = bytearray()
    for size, payload in frames:
        b_dim = 0 if size >= 256 else size
        entries.extend(struct.pack(
            '<BBBBHHII',
            b_dim, b_dim,
            0,      # color count
            0,      # reserved
            1,      # planes
            32,     # bit count
            len(payload),
            offset,
        ))
        blobs.extend(payload)
        offset += len(payload)
    return header + bytes(entries) + bytes(blobs)


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    icons_dir = os.path.join(root, 'src-tauri', 'icons')
    os.makedirs(icons_dir, exist_ok=True)

    # All native Windows DPI sizes: 100%, 125%, 150%, 200%, 250%, 300%
    ico_sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
    rendered = {}

    for sz in ico_sizes:
        # Higher supersampling for smaller sizes for ultra-clean AA
        ss = 6 if sz <= 48 else (4 if sz <= 128 else 3)
        print(f"Rendering {sz}x{sz} (ss={ss}x{ss})...")
        rendered[sz] = render_rgba(sz, ss=ss)

    print("Rendering 512x512 (ss=2x2)...")
    rendered[512] = render_rgba(512, ss=2)

    # Build Windows-compliant multi-resolution icon.ico
    # <=128px as uncompressed 32-bit BGRA DIB + AND mask; 256px as PNG
    ico_frames = []
    for sz in ico_sizes:
        if sz == 256:
            ico_frames.append((sz, encode_png(sz, sz, rendered[sz])))
        else:
            ico_frames.append((sz, encode_ico_dib(sz, sz, rendered[sz])))

    ico_path = os.path.join(icons_dir, 'icon.ico')
    with open(ico_path, 'wb') as f:
        f.write(encode_ico(ico_frames))
    print(f"Wrote {ico_path} ({os.path.getsize(ico_path)} bytes, {len(ico_frames)} frames)")

    # Write Tauri PNGs
    png_targets = [
        ('32x32.png', 32),
        ('128x128.png', 128),
        ('128x128@2x.png', 256),
        ('icon.png', 512),
    ]
    for fname, sz in png_targets:
        path = os.path.join(icons_dir, fname)
        with open(path, 'wb') as f:
            f.write(encode_png(sz, sz, rendered[sz]))
        print(f"Wrote {path} ({sz}x{sz}, {os.path.getsize(path)} bytes)")

    # Also write Edge / Chrome browser extension PNG icons
    ext_icons_dir = os.path.join(root, 'browser-extension', 'icons')
    os.makedirs(ext_icons_dir, exist_ok=True)
    for fname, sz in [('icon16.png', 16), ('icon32.png', 32), ('icon48.png', 48), ('icon128.png', 128)]:
        path = os.path.join(ext_icons_dir, fname)
        with open(path, 'wb') as f:
            f.write(encode_png(sz, sz, rendered[sz]))
        print(f"Wrote {path} ({sz}x{sz}, {os.path.getsize(path)} bytes)")


if __name__ == '__main__':
    main()
