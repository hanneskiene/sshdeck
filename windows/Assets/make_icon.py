"""Draws the SSH Deck icon: a dark rounded tile with a terminal prompt (>_) and a status dot."""
import sys
from PIL import Image, ImageDraw

out_ico, out_png = sys.argv[1], sys.argv[2]
S = 1024  # master canvas; every size is downsampled from this


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def master():
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))

    # Tile: vertical gradient, clipped to a rounded square.
    m = 56
    grad = Image.new("RGBA", (S, S))
    gd = ImageDraw.Draw(grad)
    top, bottom = (46, 49, 62), (20, 21, 26)
    for y in range(S):
        gd.line([(0, y), (S, y)], fill=lerp(top, bottom, y / S) + (255,))
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle([m, m, S - m, S - m], radius=200, fill=255)
    img.paste(grad, (0, 0), mask)

    d = ImageDraw.Draw(img)
    # Subtle top highlight edge
    d.rounded_rectangle([m, m, S - m, S - m], radius=200, outline=(255, 255, 255, 28), width=8)

    # Chevron ">"
    w = 92
    pts = [(300, 360), (480, 512), (300, 664)]
    d.line(pts, fill=(228, 228, 232, 255), width=w, joint="curve")
    for p in (pts[0], pts[2]):
        d.ellipse([p[0] - w / 2, p[1] - w / 2, p[0] + w / 2, p[1] + w / 2], fill=(228, 228, 232, 255))

    # Underscore cursor in accent blue
    d.rounded_rectangle([540, 618, 744, 618 + w], radius=w / 2, fill=(122, 162, 247, 255))

    # Connected-status dot, top right
    r = 62
    cx, cy = 742, 282
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=(125, 207, 125, 255))
    return img


big = master()
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
frames = [big.resize((s, s), Image.LANCZOS) for s in sizes]
frames[-1].save(out_ico, format="ICO", sizes=[(s, s) for s in sizes], append_images=frames[:-1])

# Preview strip on the app's background color
strip = Image.new("RGBA", (sum(sizes) + 20 * (len(sizes) + 1), 296), (17, 17, 19, 255))
x = 20
for f in frames:
    strip.alpha_composite(f, (x, 20 + (256 - f.height)))
    x += f.width + 20
strip.save(out_png)
print("ok")
