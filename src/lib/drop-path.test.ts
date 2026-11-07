import { describe, expect, it } from "vitest";
import { decideDroppedPaths } from "./drop-path";
import type { PathProbeResult } from "./bridge";

function entry(path: string, entry_type: "file" | "directory") {
  return { path, probe: { severity: "ok", message: "", suggested_path: null, can_continue: true, entry_type } as PathProbeResult };
}
describe("拖放类型判断", () => {
  it("扩展名不改变真实目录类型", () => {
    expect(decideDroppedPaths([entry("D:/实例.zip", "directory")], "build")).toEqual({ kind: "directory", path: "D:/实例.zip" });
  });
  it("多个目录不静默选择", () => {
    expect(decideDroppedPaths([entry("A", "directory"), entry("B", "directory")], "classify")).toEqual({ kind: "multiple" });
  });
  it("构建页混入整合包文件先给提示", () => {
    expect(decideDroppedPaths([entry("实例", "directory"), entry("包.MRPACK", "file")], "build")).toEqual({ kind: "pack" });
  });
  it("设置页拖入目录不修改路径", () => {
    expect(decideDroppedPaths([entry("实例", "directory")], "settings")).toEqual({ kind: "ignore" });
  });
});
