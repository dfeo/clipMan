#!/usr/bin/env python3
"""Genera los iconos de clipMan sin dependencias externas.

- src-tauri/icons/appicon.png  (1024x1024, para `tauri icon`)
- src-tauri/icons/tray.png     (44x44, plantilla monocroma para la barra de menú)

Solo usa la librería estándar (zlib + struct) y dibuja con SDF antialiased.
"""

import math
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "src-tauri", "icons")


def clamp01(v):
    return 0.0 if v < 0.0 else (1.0 if v > 1.0 else v)


def sd_round_rect(x, y, cx, cy, hw, hh, r):
    """Distancia con signo a un rectángulo redondeado (centrado en cx,cy)."""
    dx = abs(x - cx) - (hw - r)
    dy = abs(y - cy) - (hh - r)
    ox = dx if dx > 0.0 else 0.0
    oy = dy if dy > 0.0 else 0.0
    outside = math.hypot(ox, oy)
    inside = min(max(dx, dy), 0.0)
    return outside + inside - r


def solid(cx, cy, hw, hh, r, color, alpha=255):
    """Capa: rectángulo redondeado relleno."""
    cr, cg, cb = color
    pad = hw + hh + 4.0
    x0, x1 = cx - pad, cx + pad
    y0, y1 = cy - pad, cy + pad

    def f(x, y):
        if x < x0 or x > x1 or y < y0 or y > y1:
            return (0.0, 0, 0, 0)
        c = clamp01(0.5 - sd_round_rect(x + 0.5, y + 0.5, cx, cy, hw, hh, r))
        if c <= 0.0:
            return (0.0, 0, 0, 0)
        return (c * alpha, cr, cg, cb)

    return f


def ring(cx, cy, hw, hh, r, t, color=(0, 0, 0), alpha=255):
    """Capa: contorno (anillo) de un rectángulo redondeado."""
    cr, cg, cb = color
    pad = hw + hh + t + 4.0
    x0, x1 = cx - pad, cx + pad
    y0, y1 = cy - pad, cy + pad

    def f(x, y):
        if x < x0 or x > x1 or y < y0 or y > y1:
            return (0.0, 0, 0, 0)
        sd = abs(sd_round_rect(x + 0.5, y + 0.5, cx, cy, hw, hh, r)) - t
        c = clamp01(0.5 - sd)
        if c <= 0.0:
            return (0.0, 0, 0, 0)
        return (c * alpha, cr, cg, cb)

    return f


def gradient_round_rect(cx, cy, hw, hh, r, top, bottom):
    """Capa: rectángulo redondeado con degradado vertical."""
    pad = hw + hh + 4.0
    x0, x1 = cx - pad, cx + pad
    y0, y1 = cy - pad, cy + pad
    span = 2.0 * hh

    def f(x, y):
        if x < x0 or x > x1 or y < y0 or y > y1:
            return (0.0, 0, 0, 0)
        c = clamp01(0.5 - sd_round_rect(x + 0.5, y + 0.5, cx, cy, hw, hh, r))
        if c <= 0.0:
            return (0.0, 0, 0, 0)
        t = clamp01((y + 0.5 - (cy - hh)) / span)
        return (
            c * 255.0,
            top[0] + (bottom[0] - top[0]) * t,
            top[1] + (bottom[1] - top[1]) * t,
            top[2] + (bottom[2] - top[2]) * t,
        )

    return f


def render(w, h, layers):
    """Compone capas (encima de transparente) y devuelve el buffer RGBA."""
    px = bytearray(w * h * 4)
    pos = 0
    for y in range(h):
        for x in range(w):
            ar = ag = ab = 0.0
            aa = 0.0
            for f in layers:
                la, lr, lg, lb = f(x, y)
                if la <= 0.5:
                    continue
                s = la / 255.0
                # "over" con RGB premultiplicado
                ar = lr * s + ar * (1.0 - s)
                ag = lg * s + ag * (1.0 - s)
                ab = lb * s + ab * (1.0 - s)
                aa = s + aa * (1.0 - s)
            if aa > 0.0:
                inv = 1.0 / aa
                px[pos] = min(255, int(ar * inv + 0.5))
                px[pos + 1] = min(255, int(ag * inv + 0.5))
                px[pos + 2] = min(255, int(ab * inv + 0.5))
                px[pos + 3] = min(255, int(aa * 255.0 + 0.5))
            pos += 4
    return px


def write_png(path, w, h, px):
    def chunk(tag, data):
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    stride = w * 4
    raw = bytearray()
    for y in range(h):
        raw.append(0)  # filtro "none"
        raw += px[y * stride:(y + 1) * stride]

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as fh:
        fh.write(png)
    print(f"✓ {path} ({w}x{h})")


def app_icon_layers():
    # Lienzo 1024: placa redondeada con degradado + portapapeles blanco.
    return [
        gradient_round_rect(512, 512, 412, 412, 190, (64, 64, 78), (24, 24, 32)),
        # cuerpo del portapapeles
        solid(512, 545, 175, 225, 40, (246, 246, 250)),
        # clip superior
        solid(512, 322, 80, 42, 26, (196, 196, 210)),
        # líneas de "texto" (alineadas a la izquierda)
        solid(512, 452, 115, 16, 16, (58, 58, 74), 235),
        solid(512, 537, 115, 16, 16, (58, 58, 74), 235),
        solid(512, 622, 115, 16, 16, (58, 58, 74), 235),
        solid(465, 707, 68, 16, 16, (58, 58, 74), 235),
    ]


def tray_layers():
    # 44x44, negro con alpha: plantilla monocroma para macOS/Windows.
    return [
        ring(22, 24, 10, 13, 5, 1.8),
        solid(22, 9, 5.5, 4, 3, (0, 0, 0)),
        solid(22, 19.5, 7, 1.3, 1.3, (0, 0, 0)),
        solid(22, 24, 7, 1.3, 1.3, (0, 0, 0)),
        solid(22, 28.5, 7, 1.3, 1.3, (0, 0, 0)),
    ]


def main():
    os.makedirs(OUT, exist_ok=True)
    write_png(os.path.join(OUT, "appicon.png"), 1024, 1024, render(1024, 1024, app_icon_layers()))
    write_png(os.path.join(OUT, "tray.png"), 44, 44, render(44, 44, tray_layers()))


if __name__ == "__main__":
    main()
