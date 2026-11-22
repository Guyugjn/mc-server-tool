import { describe, expect, it } from "vitest";
import { createOverrideResolver, matchesOverride, resolveOverride } from "./override-scope";
import type { ModProfile, OverrideEntry } from "./types";

const 档案 = { mod_id: "示例", version: "1", loader: "fabric", file_sha256: "a".repeat(64) } as ModProfile;
function 记录(字段: Partial<OverrideEntry> = {}): OverrideEntry {
  return { mod_id: "示例", requirement: "both-sides", note: "通用", created_at: "", last_used_at: null, ...字段 };
}

describe("共享改判检索", () => {
  it("索引和单条检索保持精确文件、版本加载器、旧全版本及同级首条语义", () => {
    const 全部 = 记录();
    const 版本 = 记录({ scope: "version-loader", mod_version: "1", loader: "fabric", note: "版本" });
    const 文件 = 记录({ scope: "file", file_sha256: "A".repeat(64), note: "文件" });
    const 重复 = { ...文件, note: "不应覆盖首条" };
    const 列表 = [全部, 版本, 文件, 重复];
    const 查询 = createOverrideResolver(列表);
    for (const 当前 of [档案, { ...档案, file_sha256: null }, { ...档案, version: "2", file_sha256: null }]) {
      expect(查询(当前)).toBe(resolveOverride(列表, 当前));
    }
    expect(查询(档案)).toBe(文件);
    expect(查询({ ...档案, file_sha256: null })).toBe(版本);
    expect(查询({ ...档案, version: "2", file_sha256: null })).toBe(全部);
    expect(查询({ ...档案, mod_id: "未收录" })).toBeUndefined();
  });

  it("无效精确上下文不扩大匹配范围", () => {
    expect(matchesOverride(记录({ scope: "file" }), 档案)).toBe(false);
    expect(matchesOverride(记录({ scope: "version-loader", loader: "fabric" }), 档案)).toBe(false);
    expect(createOverrideResolver([记录({ scope: "file" })])(档案)).toBeUndefined();
  });

  it("一千五百档案批量检索只访问同标识记录", () => {
    let 比较次数 = 0;
    const 列表 = Array.from({ length: 1500 }, (_, i) => {
      const item = 记录({ mod_id: `模组${i}` });
      Object.defineProperty(item, "mod_id", { get() { 比较次数++; return `模组${i}`; } });
      return item;
    });
    const 查询 = createOverrideResolver(列表);
    for (let i = 0; i < 列表.length; i++) {
      expect(查询({ ...档案, mod_id: `模组${i}` })).toBe(列表[i]);
    }
    expect(比较次数).toBeLessThanOrEqual(4500);
  });
});
