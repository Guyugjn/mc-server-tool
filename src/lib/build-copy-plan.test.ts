import { expect, it } from "vitest";
import { resolveBuildCopyPlan } from "./build-copy-plan";
import type { CopyableDir } from "./types";

const dirs: CopyableDir[] = [
  { name: "配置", path: "D:/实例/配置", bytes: 1, file_count: 1, recommended: true, loader_managed: false },
  { name: "其它", path: "D:/实例/其它", bytes: 1, file_count: 1, recommended: false, loader_managed: false },
  { name: "saves", path: "D:/实例/saves", bytes: 1, file_count: 1, recommended: true, loader_managed: false },
];

it("旧空配置沿用推荐目录，但显式清空和单个存档不是未设置", () => {
  expect(resolveBuildCopyPlan(dirs, [], [], null, null, false).copyDirs).toEqual(["配置", "saves"]);
  expect(resolveBuildCopyPlan(dirs, ["其它"], [], null, null, false).copyDirs).toEqual(["其它"]);
  expect(resolveBuildCopyPlan(dirs, ["其它"], [], [], null, false).copyDirs).toEqual([]);
  expect(resolveBuildCopyPlan(dirs, [], [], null, null, true).copyDirs).toEqual(["配置"]);
});

it("空源与空落点不由前端重写；高级规格全被排除仍不回退旧目录", () => {
  const rootRule = { source: "", destination: "配置", include: ["toml"], exclude: [], recursive: true };
  const blocked = { ...rootRule, source: "配置", destination: "./VeRsIoNs\\运行时" };
  const launch = { ...blocked, destination: "启动服务器.ps1" };
  expect(resolveBuildCopyPlan(dirs, [], [rootRule], null, null, false).copySpecs).toEqual([rootRule]);
  expect(resolveBuildCopyPlan(dirs, ["其它"], [rootRule], null, [], false)).toMatchObject({ advanced: true, copyDirs: [], copySpecs: [] });
  expect(resolveBuildCopyPlan(dirs, ["其它"], [rootRule, blocked, launch], null, null, true)).toMatchObject({
    advanced: true, copyDirs: [], copySpecs: [], rules: [{ blocked: "world" }, { blocked: "managed" }, { blocked: "managed" }],
  });
});
