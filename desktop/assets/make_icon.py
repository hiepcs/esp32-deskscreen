"""Draws the app icon (rounded square, 3×3 dots like the Quick actions grid).

    python3 desktop/assets/make_icon.py desktop/assets   # writes AppIcon.icns (on a Mac) and AppIcon.ico

The outputs are committed, so builds don't need Pillow.
"""
import os, subprocess, sys, tempfile
from PIL import Image, ImageDraw

DOTS = [0xE5674D, 0x553A8C, 0x2C2F34, 0x2C2F34, 0x8C2A2A, 0x2C2F34, 0x84305E, 0x553A8C, 0x1F4E8C]

def draw(size):
    scale = 4
    s = size * scale
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    pad = int(s * 0.09)
    d.rounded_rectangle([pad, pad, s - pad, s - pad], radius=int(s * 0.2), fill=(16, 18, 20, 255))
    inner = s - 2 * pad
    gap = inner * 0.07
    cell = (inner - 4 * gap) / 3
    for i, color in enumerate(DOTS):
        x = pad + gap + (i % 3) * (cell + gap)
        y = pad + gap + (i // 3) * (cell + gap)
        rgb = ((color >> 16) & 255, (color >> 8) & 255, color & 255, 255)
        d.rounded_rectangle([x, y, x + cell, y + cell], radius=int(cell * 0.22), fill=rgb)
    return img.resize((size, size), Image.LANCZOS)

out_dir = sys.argv[1]
draw(256).save(os.path.join(out_dir, "AppIcon.ico"), sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
draw(512).save(os.path.join(out_dir, "AppIcon.png"))
out = os.path.join(out_dir, "AppIcon.icns")
with tempfile.TemporaryDirectory() as tmp:
    iconset = os.path.join(tmp, "AppIcon.iconset")
    os.mkdir(iconset)
    for base in (16, 32, 128, 256, 512):
        draw(base).save(os.path.join(iconset, f"icon_{base}x{base}.png"))
        draw(base * 2).save(os.path.join(iconset, f"icon_{base}x{base}@2x.png"))
    subprocess.run(["iconutil", "-c", "icns", iconset, "-o", out], check=True)
