/**
 * 「一键去分类」的路径换算。
 *
 * 实例根目录转换为模组目录时需要兼容不同路径分隔符。
 */

import { describe, expect, it } from "vitest";
import { modsDirOf } from "../lib/paths";

describe("modsDirOf：实例根 → mods 目录", () => {
  it("Windows 路径：拼反斜杠", () => {
    expect(modsDirOf("D:\\整合包\\1.20.1-Forge")).toBe(
      "D:\\整合包\\1.20.1-Forge\\mods",
    );
  });

  it("正斜杠路径：拼正斜杠，不混用分隔符", () => {
    // 混出 `D:/x\mods` 这种路径在 Windows 上能用，但日志与报错里
    // 会显得像拼接 bug，而且真到了大小写敏感的文件系统上就不可靠
    expect(modsDirOf("D:/packs/atm8")).toBe("D:/packs/atm8/mods");
  });

  it("已经以 mods 结尾时原样返回，不拼成 mods/mods", () => {
    expect(modsDirOf("D:\\整合包\\mods")).toBe("D:\\整合包\\mods");
    expect(modsDirOf("D:/packs/mods")).toBe("D:/packs/mods");
  });

  it("结尾的大小写不影响判断（Mods / MODS）", () => {
    expect(modsDirOf("D:\\整合包\\Mods")).toBe("D:\\整合包\\Mods");
    expect(modsDirOf("D:\\整合包\\MODS")).toBe("D:\\整合包\\MODS");
  });

  it("结尾多余的分隔符先去掉，不产生双斜杠", () => {
    expect(modsDirOf("D:\\整合包\\atm8\\")).toBe("D:\\整合包\\atm8\\mods");
    expect(modsDirOf("D:/packs/atm8//")).toBe("D:/packs/atm8/mods");
  });

  it("中文与空格路径不被改写", () => {
    expect(modsDirOf("D:\\我的 整合包\\ATM 8")).toBe(
      "D:\\我的 整合包\\ATM 8\\mods",
    );
  });
});
