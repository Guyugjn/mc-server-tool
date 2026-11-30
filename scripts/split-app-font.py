"""由完整离线字体重建应用字体分片及 CSS。"""

from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[1]
FONT_DIR = ROOT / "src" / "assets" / "fonts"
SOURCE = FONT_DIR / "NotoSansSC-VF.woff2"


def css_ranges(points: list[int]) -> str:
    spans: list[tuple[int, int]] = []
    for point in sorted(points):
        if spans and spans[-1][1] + 1 == point:
            spans[-1] = (spans[-1][0], point)
        else:
            spans.append((point, point))
    return ", ".join(
        f"U+{first:X}" if first == last else f"U+{first:X}-{last:X}"
        for first, last in spans
    )


def main() -> None:
    with TTFont(SOURCE) as font:
        available = set(font.getBestCmap())
    common = set(range(0x20, 0x100)) | set(range(0x2000, 0x2070)) | set(range(0x3000, 0x3040))
    common |= set(range(0xFF00, 0xFFF0)) | {0x2212, 0x2713}
    for path in sorted((ROOT / "src").rglob("*")):
        if path.suffix not in {".ts", ".tsx", ".html"} or ".test." in path.name:
            continue
        for char in path.read_text(encoding="utf-8-sig"):
            if ord(char) >= 0x20:
                common.add(ord(char))
    common &= available
    others = sorted(available - common)
    groups = [sorted(common)] + [others[i:i + 4096] for i in range(0, len(others), 4096)]
    rules = []
    for index, points in enumerate(groups):
        part = "ui" if index == 0 else f"{index:02}"
        name = f"NotoSansSC-{part}.woff2"
        options = subset.Options()
        options.recalc_timestamp = False
        options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14, 16, 17, 25]
        options.name_languages = ["*"]
        with TTFont(SOURCE, recalcTimestamp=False) as font:
            operation = subset.Subsetter(options=options)
            operation.populate(unicodes=points)
            operation.subset(font)
            font.save(FONT_DIR / name)
        rules.append(f'''@font-face {{
  font-family: "Noto Sans SC";
  src: url("./assets/fonts/{name}") format("woff2");
  font-style: normal;
  font-weight: 100 900;
  font-display: swap;
  unicode-range: {css_ranges(points)};
}}''')
    (ROOT / "src" / "fonts.css").write_text("\n\n".join(rules) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
