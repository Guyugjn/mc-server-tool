import { describe, expect, it } from "vitest";
import { buildEnvironmentBlockers, buildJavaAssessment, canStartBuild } from "../lib/build-gates";
import type { ClientInstance, JavaRuntime } from "../lib/types";

function java(major: number, arch = "64"): JavaRuntime {
  return { path: `C:/Java${major}/bin/java.exe`, major, arch, version: `${major}`, vendor: "测试", source: "registry" };
}

function instance(autoInstall: ClientInstance["loader_capabilities"]["auto_install"] = "supported"): ClientInstance {
  return { root: "D:/实例", loader: "fabric", loader_version: "0.17.0", game_version: "1.21.1", mods_count: 1,
    required_java: 21, dirs: [], warnings: [], loader_capabilities: { auto_install: autoInstall } };
}

describe("生产生成门槛", () => {
  it.each([[21, 17, true], [17, 21, false], [21, 21, false], [25, 21, true], [null, 8, false]])(
    "所需 Java %s、选中 Java %s 时风险为 %s", (required, major, risk) => {
      expect(buildJavaAssessment(required, java(major)).javaRisky).toBe(risk);
    },
  );
  it("未识别版本的手填路径由后端检查；明确 32 位始终需确认", () => {
    expect(buildJavaAssessment(21, null).javaRisky).toBe(false);
    expect(buildEnvironmentBlockers(instance(), java(25, "32"), false)).toEqual(["java32"]);
    expect(buildEnvironmentBlockers(instance(), java(21, "32"), true)).toEqual([]);
    expect(buildEnvironmentBlockers(instance(), java(17), false)).toEqual(["javaVersion"]);
    expect(buildEnvironmentBlockers(instance(), java(17), true)).toEqual([]);
  });
  it("接受 Java 风险不能绕过加载器门槛，错误顺序稳定", () => {
    expect(buildEnvironmentBlockers(instance("unsupported-quilt"), java(17), false)).toEqual(["quilt", "javaVersion"]);
    expect(buildEnvironmentBlockers(instance("unsupported-quilt"), java(21), true)).toEqual(["quilt"]);
    expect(buildEnvironmentBlockers(instance("unknown-loader"), java(21), true)).toEqual(["unknownLoader"]);
    expect(buildEnvironmentBlockers(instance(), java(21), false)).toEqual([]);
  });
  const flow = { selectedDir: "D:/实例/mods", scanning: false, hasResult: true, unresolved: 0,
    hasInstance: true, hasJava: true, optionsReviewed: true, hasBuildResult: false, acceptUnresolved: false };
  const ready: Parameters<typeof canStartBuild>[0] = { flow, building: false, importBusy: false,
    pickingInstance: false, javaLoading: false, environmentBlocked: false, status: "idle", desktop: true };
  it("真实门槛阻断环境、冲突任务和缺失分类；待确认须本轮同意", () => {
    expect(canStartBuild(ready)).toBe(true);
    for (const key of ["building", "importBusy", "pickingInstance", "javaLoading", "environmentBlocked"] as const) {
      expect(canStartBuild({ ...ready, [key]: true })).toBe(false);
    }
    for (const status of ["running", "cancelling"] as const) expect(canStartBuild({ ...ready, status })).toBe(false);
    expect(canStartBuild({ ...ready, desktop: false })).toBe(false);
    for (const key of ["hasInstance", "hasJava", "hasResult"] as const) {
      expect(canStartBuild({ ...ready, flow: { ...flow, [key]: false } })).toBe(false);
    }
    expect(canStartBuild({ ...ready, flow: { ...flow, unresolved: 1 } })).toBe(false);
    expect(canStartBuild({ ...ready, flow: { ...flow, unresolved: 1, acceptUnresolved: true } })).toBe(true);
  });
});
