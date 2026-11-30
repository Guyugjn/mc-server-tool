import { describe, expect, it } from "vitest";
import { modsDirOfInstanceRoot, normalizeDirPath, normalizeDirPathFolded, trimDirSeparators } from "./paths";

describe("目录比较的共享口径", () => {
  it("统一分隔符和尾部分隔符，但保留大小写及UNC前缀", () => {
    expect(normalizeDirPath("  D:\\实例\\mods\\  ")).toBe("D:/实例/mods");
    expect(normalizeDirPath("\\\\服务器\\共享\\mods\\")).toBe("//服务器/共享/mods");
    expect(normalizeDirPath("/实例/Mods/")).not.toBe(normalizeDirPath("/实例/mods/"));
  });

  it("仅重叠检查明确折叠大小写，不解析点目录", () => {
    expect(normalizeDirPathFolded(" D:\\实例\\MODS\\ ")).toBe("d:/实例/mods");
    expect(normalizeDirPath("/实例/../mods/")).toBe("/实例/../mods");
  });

  it("实际路径换算保留原始方向与大小写，确认的根始终追加子目录", () => {
    expect(trimDirSeparators("D:\\实例\\")).toBe("D:\\实例");
    expect(modsDirOfInstanceRoot("D:\\实例\\")).toBe("D:\\实例\\mods");
    expect(modsDirOfInstanceRoot("D:/实例/")).toBe("D:/实例/mods");
    expect(modsDirOfInstanceRoot("D:/实例/MODS/")).toBe("D:/实例/MODS/mods");
  });
});
