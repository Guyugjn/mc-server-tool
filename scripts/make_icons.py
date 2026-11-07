"""把一张源图转成 Tauri 需要的一整套图标。

Tauri 在 Windows 上必须有 icon.ico，另外打包配置里引用了 32/128 的 png。
ICO 里塞多个尺寸，让任务栏、窗口、文件管理器各取所需，
统一缩放会糊。

用法：
    python scripts/make_icons.py <源图.png> [输出目录]

输出目录省略时写到 src-tauri/icons。源图不写死路径，换图时直接传参数，
避免把某台机器上的目录结构固化进仓库。
"""

import sys
from pathlib import Path

from PIL import Image

if len(sys.argv) < 2:
    sys.exit("用法：python scripts/make_icons.py <源图.png> [输出目录]")

源图 = Path(sys.argv[1])
# 默认输出到仓库内的 src-tauri/icons，与脚本自身位置相对，不依赖绝对路径
仓库根 = Path(__file__).resolve().parent.parent
输出目录 = Path(sys.argv[2]) if len(sys.argv) > 2 else 仓库根 / "src-tauri" / "icons"
输出目录.mkdir(parents=True, exist_ok=True)

if not 源图.is_file():
    sys.exit(f"找不到源图：{源图}")

图 = Image.open(源图).convert("RGBA")

# 统一尺寸的 PNG，Tauri 打包与 Linux/macOS 都用得上
for 尺寸 in (32, 128, 256, 512):
    缩 = 图.resize((尺寸, 尺寸), Image.LANCZOS)
    缩.save(输出目录 / f"{尺寸}x{尺寸}.png", "PNG")
    print(f"写出 {尺寸}x{尺寸}.png")

# 主图标用 512，Tauri 默认引用的就是它
图.resize((512, 512), Image.LANCZOS).save(输出目录 / "icon.png", "PNG")
print("写出 icon.png")

# Windows 的 ICO 要含多种尺寸
ico尺寸 = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
图.save(输出目录 / "icon.ico", format="ICO", sizes=ico尺寸)
print("写出 icon.ico")

# macOS 的 icns 这里不生成——当前只做 Windows，等要发布 mac 版再补。
