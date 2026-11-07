"""构造用于端到端验证的测试 jar。

不是伪造假数据——这些都是各加载器格式的真实结构，只是内容极简。
用来验证：探测顺序、字段映射、本地判定规则、报告导出是否串得起来。

默认输出到仓库根的 .tmp-test/mods（该目录已在 .gitignore 里）。
"""

import json
import sys
import zipfile
from pathlib import Path

仓库根 = Path(__file__).resolve().parent.parent
输出 = Path(sys.argv[1]) if len(sys.argv) > 1 else 仓库根 / ".tmp-test" / "mods"
输出.mkdir(parents=True, exist_ok=True)


def 造(name: str, files: dict[str, str]) -> None:
    路径 = 输出 / name
    with zipfile.ZipFile(路径, "w", zipfile.ZIP_DEFLATED) as z:
        for 内路径, 内容 in files.items():
            z.writestr(内路径, 内容)
    print(f"生成 {name}")


# 1. Fabric，声明 environment=client → 应判「仅客户端」
造("jei-1.20.1-fabric-15.2.0.jar", {
    "fabric.mod.json": json.dumps({
        "id": "jei",
        "name": "Just Enough Items",
        "description": "查看物品和配方",
        "version": "15.2.0",
        "environment": "client",
        "entrypoints": {"client": ["mezz.jei.fabric.JEI"]},
    }, ensure_ascii=False),
})

# 2. Fabric，声明 environment=server → 应判「两端都需要」
造("lithium-1.20.1-fabric-0.11.0.jar", {
    "fabric.mod.json": json.dumps({
        "id": "lithium",
        "name": "Lithium",
        "description": "服务端性能优化",
        "version": "0.11.0",
        "environment": "server",
    }, ensure_ascii=False),
})

# 3. Fabric，无 environment → 应判「待确认」，然后走联网
造("sodium-1.20.1-fabric-0.5.8.jar", {
    "fabric.mod.json": json.dumps({
        "id": "sodium",
        "name": "Sodium",
        "description": "渲染优化",
        "version": "0.5.8",
        "entrypoints": {"main": ["net.caffeinemc.sodium.Sodium"]},
    }, ensure_ascii=False),
})

# 4. Forge，依赖块 side=SERVER → 应判「两端都需要」
造("create-1.20.1-forge-0.5.1.jar", {
    "META-INF/mods.toml": '''modLoader = "javafml"
loaderVersion = "[47,)"
license = "MIT"

[[mods]]
modId = "create"
version = "0.5.1"
displayName = "Create"
description = "机械动力"

[[dependencies.create]]
    modId = "forge"
    mandatory = true
    side = "BOTH"

[[dependencies.create]]
    modId = "minecraft"
    mandatory = true
    side = "SERVER"
''',
})

# 5. NeoForge → 应正确识别为 NeoForge 而不是 Forge
造("neoforge-test-1.21-neoforge-1.0.jar", {
    "META-INF/neoforge.mods.toml": '''modLoader = "javafml"

[[mods]]
modId = "neotest"
displayName = "Neo 测试模组"
version = "1.0"
''',
})

# 6. 旧版 Forge mcmod.info → 应识别为 Forge
造("oldmod-1.12.2-forge-1.0.jar", {
    "mcmod.info": json.dumps([{
        "modid": "oldmod",
        "name": "Old Mod",
        "description": "老模组",
        "version": "1.0",
    }], ensure_ascii=False),
})

# 7. Quilt → 应识别为 Quilt
造("quilt-test-1.20.1-quilt-1.0.jar", {
    "quilt.mod.json": json.dumps({
        "schema_version": 1,
        "quilt_loader": {
            "id": "quilt_test",
            "version": "1.0.0",
            "metadata": {"name": "Quilt 测试", "description": "测试"},
            "minecraft": {"environment": "client"},
            "entrypoints": {"client": ["com.example.Client"]},
        },
    }, ensure_ascii=False),
})

# 8. 完全无元数据 → 应降级为文件名推断，加载器未知
造("mystery-mod-1.0.jar", {
    "some/random.txt": "没有元数据",
})

# 9. 损坏的 jar（不是 zip）→ 应标记为无法读取而不是崩溃
(输出 / "broken.jar").write_bytes(b"this is not a zip file at all")
print("生成 broken.jar")

print(f"\n共 {len(list(输出.glob('*.jar')))} 个测试 jar，位于 {输出}")
