"""生成双层机架应用图标、多尺寸 Windows 图标及深浅背景预览。"""
import struct
from io import BytesIO
from pathlib import Path

from PIL import Image, ImageDraw


def draw_mark() -> Image.Image:
    scale = 6
    side = 64 * scale
    image = Image.new("RGBA", (side, side))
    draw = ImageDraw.Draw(image)

    def box(bounds: tuple[int, int, int, int], color: str, radius: int) -> None:
        draw.rounded_rectangle(
            tuple(value * scale for value in bounds), radius=radius * scale, fill=color
        )

    box((4, 4, 60, 60), "#182B48", 12)
    box((7, 7, 57, 57), "#294873", 9)
    for y in (15, 34):
        box((14, y, 50, y + 15), "#D4EAFF", 4)
        box((20, y + 5, 33, y + 10), "#4777A3", 2)
        box((39, y + 4, 46, y + 11), "#208675" if y == 34 else "#4777A3", 3)
    return image


def main() -> None:
    root = Path(__file__).resolve().parents[2]
    icons = root / "src-tauri" / "icons"
    assets = root / "src" / "assets"
    icons.mkdir(parents=True, exist_ok=True)
    image = draw_mark()

    def scaled(size: int) -> Image.Image:
        return image.resize((size, size), Image.Resampling.LANCZOS)

    scaled(32).save(assets / "app-icon.png")
    for size in (32, 128, 256, 512):
        scaled(size).save(icons / f"{size}x{size}.png")
    scaled(512).save(icons / "icon.png")

    sizes = (16, 24, 32, 48, 64, 128, 256)
    header = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    entries = []
    frames = []
    for size in sizes:
        buffer = BytesIO()
        scaled(size).save(buffer, format="PNG")
        data = buffer.getvalue()
        edge = size if size < 256 else 0
        entries.append(struct.pack("<BBBBHHII", edge, edge, 0, 0, 1, 32, len(data), offset))
        frames.append(data)
        offset += len(data)
    (icons / "icon.ico").write_bytes(header + b"".join(entries) + b"".join(frames))

    preview = Image.new("RGB", (440, 260), "#E5EDFA")
    ImageDraw.Draw(preview).rectangle((0, 130, 439, 259), fill="#1B2634")
    for x, size in ((22, 16), (59, 24), (104, 32), (158, 48), (230, 64), (326, 88)):
        icon = scaled(size)
        for top in (0, 130):
            preview.paste(icon, (x, top + (130 - size) // 2), icon)
    preview.save(assets / "app-icon-preview.png")


if __name__ == "__main__":
    main()
