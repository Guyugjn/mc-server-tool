"""生成应用方块图标及多尺寸 Windows 图标。"""
from io import BytesIO
from pathlib import Path
import struct

from PIL import Image, ImageDraw

root = Path(__file__).resolve().parents[2]
icons = root / "src-tauri" / "icons"
assets = root / "src" / "assets"
icons.mkdir(parents=True, exist_ok=True)

image = Image.new("RGBA", (32, 32), (0, 0, 0, 0))
draw = ImageDraw.Draw(image)
draw.polygon([(16, 1), (30, 8), (30, 23), (16, 31), (2, 23), (2, 8)], fill="#162d3b")
draw.polygon([(16, 3), (27, 9), (16, 15), (5, 9)], fill="#80d9c7")
draw.polygon([(4, 11), (15, 17), (15, 28), (4, 22)], fill="#398a94")
draw.polygon([(17, 17), (28, 11), (28, 22), (17, 28)], fill="#286075")
draw.rectangle((9, 8, 11, 9), fill="#b4f0dd")
draw.rectangle((16, 5, 18, 6), fill="#a4e8d6")
draw.rectangle((7, 15, 9, 17), fill="#63b3ac")
draw.rectangle((21, 18, 23, 20), fill="#408797")


def scaled(size: int) -> Image.Image:
    return image.resize((size, size), Image.Resampling.NEAREST)


image.save(assets / "app-icon.png")
for size in (32, 128, 256, 512):
    scaled(size).save(icons / f"{size}x{size}.png")
scaled(512).save(icons / "icon.png")

sizes = (16, 24, 32, 48, 64, 128, 256)
frames = []
for size in sizes:
    buffer = BytesIO()
    scaled(size).save(buffer, format="PNG")
    frames.append(buffer.getvalue())
header = struct.pack("<HHH", 0, 1, len(sizes))
offset = 6 + 16 * len(sizes)
entries = []
for size, data in zip(sizes, frames):
    edge = size if size < 256 else 0
    entries.append(struct.pack("<BBBBHHII", edge, edge, 0, 0, 1, 32, len(data), offset))
    offset += len(data)
(icons / "icon.ico").write_bytes(header + b"".join(entries) + b"".join(frames))

preview = Image.new("RGB", (440, 260), "#f7f8fa")
preview_draw = ImageDraw.Draw(preview)
preview_draw.rectangle((0, 130, 439, 259), fill="#1b232b")
for top in (0, 130):
    for x, size in ((24, 18), (72, 32), (136, 48), (224, 80), (330, 88)):
        icon = scaled(size)
        preview.paste(icon, (x, top + (130 - size) // 2), icon)
preview.save(assets / "app-icon-preview.png")
