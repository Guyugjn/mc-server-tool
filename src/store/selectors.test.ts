import { expect, it } from "vitest";
import type { Evidence, ModProfile } from "../lib/types";
import { filterProfiles, profileSearchTerms } from "./selectors";

const 来源: Evidence = {
  provider: "mcmod", provider_label: "MC 百科", supports: null, confidence: "hint", rationale: "未核实跨端声明", elapsed_ms: 1,
};

const 档案: ModProfile = {
  id: "a", file_name: "create-addon_1.20.10.jar", file_path: "D:/本机专用目录/create-addon_1.20.10.jar", file_size: 1,
  loader: "neo-forge", metadata_origin: null, descriptor_read: true, warnings: [], nested_jars: 0,
  mod_id: "create-addon", display_name: "机械动力：扩展", description: "设备与配方", version: "1.20.10", declared_environment: null,
  entrypoints: [], dependency_sides: [], readable: true, read_error: null, overridden: false,
  provides: ["flywheel"], bundled_mods: [{ mod_id: "ponder", version: "2.0" }],
  verdict: { requirement: "both-sides", supporting: [], dissenting: [{ ...来源, rationale: "存在明确分歧" }], inconclusive: [来源] },
};

it("搜索忽略全半角、大小写，并用中英文标点分隔多个关键词", () => {
  expect(profileSearchTerms(" 扩展、ＮｅｏＦｏｒｇｅ，机械动力！  ")).toEqual(["扩展", "neoforge", "机械动力"]);
  expect(filterProfiles([档案], "all", "扩展、ＮｅｏＦｏｒｇｅ，机械动力！")).toEqual([档案]);
  expect(filterProfiles([档案], "all", "ＭＣ 百科／存在明确分歧／未核实跨端声明")).toEqual([档案]);
  expect(filterProfiles([档案], "all", "ＰＯＮＤＥＲ；flywheel；设备与配方")).toEqual([档案]);
  expect(filterProfiles([档案], "all", "扩展、某个不存在的词")).toEqual([]);
  expect(filterProfiles([档案], "all", "本机专用目录")).toEqual([]);
});

it("保留文件名、模组 ID 与版本号内部的分隔符", () => {
  expect(filterProfiles([档案], "all", "ＣＲＥＡＴＥ－ＡＤＤＯＮ＿１．２０．１０．ＪＡＲ")).toEqual([档案]);
  expect(filterProfiles([档案], "all", "1.10.20")).toEqual([]);
  expect(filterProfiles([档案], "all", "addon-create")).toEqual([]);
});

it("只输入分隔符不激活搜索，筛选始终叠加且保持输入顺序", () => {
  const 第二条 = { ...档案, id: "b" };
  const 客户端 = { ...档案, id: "c", verdict: { ...档案.verdict, requirement: "display-only" as const } };
  const 输入 = [第二条, 客户端, 档案];
  expect(profileSearchTerms(" ；——, … 。 . 　")).toEqual([]);
  expect(filterProfiles(输入, "all", "；——, … 。 .")).toEqual(输入);
  expect(filterProfiles(输入, "both-sides", "扩展，配方")).toEqual([第二条, 档案]);
  expect(filterProfiles(输入, "display-only", "扩展，配方")).toEqual([客户端]);
});

it("同一档案反复搜索用缓存，新档案替换后按新的依据匹配", () => {
  let 读取次数 = 0;
  const 初版 = { ...档案, get description() { 读取次数++; return "旧说明"; } };
  expect(filterProfiles([初版], "all", "旧说明")).toEqual([初版]);
  expect(filterProfiles([初版], "all", "设备与配方")).toEqual([]);
  expect(读取次数).toBe(1);
  const 新版 = { ...初版, description: "新说明" };
  expect(filterProfiles([新版], "all", "旧说明")).toEqual([]);
  expect(filterProfiles([新版], "all", "新说明")).toEqual([新版]);
});
