"""Draws Tonearm's app icon: a record under a tonearm on a dark squircle.

Writes icon.png (1024 px), Tonearm.icns (macOS) and tonearm.ico (Windows) next to this file.
Run: python3 packaging/make_icon.py (needs Pillow).
"""
import math
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

HERE = Path(__file__).resolve().parent
S = 4  # supersampling
N = 1024 * S


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))


def squircle_mask(size, inset, radius):
    m = Image.new("L", (size, size), 0)
    ImageDraw.Draw(m).rounded_rectangle([inset, inset, size - inset, size - inset], radius=radius, fill=255)
    return m


def main():
    inset, radius = 100 * S, 186 * S
    # Background: a deep plum-to-ink gradient.
    bg = Image.new("RGBA", (N, N))
    top, bottom = (58, 30, 64), (14, 13, 20)
    px = bg.load()
    for y in range(N):
        c = lerp(top, bottom, (y / N) ** 0.9)
        for x in range(N):
            px[x, y] = c + (255,)
    # A soft coral glow behind the record.
    glow = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    cx, cy, r = N * 0.46, N * 0.54, N * 0.33
    gd.ellipse([cx - r * 1.15, cy - r * 1.15, cx + r * 1.15, cy + r * 1.15], fill=(255, 110, 96, 120))
    glow = glow.filter(ImageFilter.GaussianBlur(70 * S))
    bg = Image.alpha_composite(bg, glow)

    d = ImageDraw.Draw(bg)
    # The record: black vinyl with grooves.
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=(16, 16, 20, 255))
    for k in range(14):
        rr = r * (0.95 - k * 0.042)
        shade = 34 + (k % 2) * 10
        d.ellipse([cx - rr, cy - rr, cx + rr, cy + rr], outline=(shade, shade, shade + 6, 255), width=int(2.2 * S))
    # A highlight sweeping across the grooves.
    sheen = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    sd = ImageDraw.Draw(sheen)
    sd.pieslice([cx - r, cy - r, cx + r, cy + r], 200, 250, fill=(255, 255, 255, 34))
    sd.pieslice([cx - r, cy - r, cx + r, cy + r], 20, 70, fill=(255, 255, 255, 20))
    sheen = sheen.filter(ImageFilter.GaussianBlur(6 * S))
    bg = Image.alpha_composite(bg, sheen)
    d = ImageDraw.Draw(bg)
    # The label: coral, with the spindle.
    lr = r * 0.34
    d.ellipse([cx - lr, cy - lr, cx + lr, cy + lr], fill=(255, 112, 98, 255))
    d.ellipse([cx - lr * 0.86, cy - lr * 0.86, cx + lr * 0.86, cy + lr * 0.86], outline=(255, 160, 140, 255), width=int(3 * S))
    sr = r * 0.045
    d.ellipse([cx - sr, cy - sr, cx + sr, cy + sr], fill=(28, 22, 30, 255))

    # The tonearm: a pivot top-right, an arm down to the groove, a headshell.
    px_, py_ = N * 0.77, N * 0.26
    d.ellipse([px_ - 62 * S, py_ - 62 * S, px_ + 62 * S, py_ + 62 * S], fill=(205, 206, 214, 255))
    d.ellipse([px_ - 36 * S, py_ - 36 * S, px_ + 36 * S, py_ + 36 * S], fill=(120, 122, 132, 255))
    ex, ey = cx + r * 0.52, cy + r * 0.28
    angle = math.atan2(ey - py_, ex - px_)
    w = 22 * S
    nx, ny = -math.sin(angle) * w / 2, math.cos(angle) * w / 2
    d.polygon([(px_ + nx, py_ + ny), (ex + nx, ey + ny), (ex - nx, ey - ny), (px_ - nx, py_ - ny)], fill=(222, 223, 230, 255))
    # Headshell, turned across the arm's end.
    hl, hw = 70 * S, 44 * S
    a2 = angle + math.radians(28)
    hx, hy = ex + math.cos(a2) * hl * 0.5, ey + math.sin(a2) * hl * 0.5
    cnx, cny = -math.sin(a2) * hw / 2, math.cos(a2) * hw / 2
    ux, uy = math.cos(a2) * hl / 2, math.sin(a2) * hl / 2
    d.polygon([(hx - ux + cnx, hy - uy + cny), (hx + ux + cnx, hy + uy + cny), (hx + ux - cnx, hy + uy - cny), (hx - ux - cnx, hy - uy - cny)], fill=(240, 240, 246, 255))

    # Clip to the squircle, with a hairline edge and a drop shadow.
    mask = squircle_mask(N, inset, radius)
    icon = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    shadow = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle([inset, inset + 14 * S, N - inset, N - inset + 14 * S], radius=radius, fill=(0, 0, 0, 110))
    shadow = shadow.filter(ImageFilter.GaussianBlur(18 * S))
    icon = Image.alpha_composite(icon, shadow)
    body = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    body.paste(bg, (0, 0), mask)
    icon = Image.alpha_composite(icon, body)
    ImageDraw.Draw(icon).rounded_rectangle([inset, inset, N - inset, N - inset], radius=radius, outline=(255, 255, 255, 30), width=2 * S)

    out = icon.resize((1024, 1024), Image.LANCZOS)
    out.save(HERE / "icon.png")
    out.save(HERE / "tonearm.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    out.save(HERE / "Tonearm.icns")
    print("wrote icon.png, tonearm.ico, Tonearm.icns")


if __name__ == "__main__":
    main()
