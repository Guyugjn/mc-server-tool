/**
 * 应用状态与目录切换回归。
 *
 * 断言目录切换、结果复用和复制动作的状态边界。
 * 关键防线应在对应错误行为出现时失败，不能只验证调用次数。
 *
 * 覆盖：
 * 1. 换目录要清掉旧结果（否则「新目录 + 旧结果」同时在场）
 * 2. 换目录时同一路径不误清（点两次「浏览」选同一个文件夹）
 * 3. 落地成功后目标目录仍然可用（否则「打开目录」永远置灰）
 * 4. 落地失败的返回值必须如实（否则按钮显示「已复制 0」）
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../lib/bridge", () => {
  return {
    IN_TAURI: true,
    NOT_IN_TAURI_HINT: "",
    formatUserError: (e: unknown) =>
      typeof e === "string" ? e : e instanceof Error ? e.message : String(e),
    reportActionError: () => {},
    getAppInfo: vi.fn(),
    loadConfig: vi.fn(),
    saveConfig: vi.fn(async () => {}),
    loadLastResult: vi.fn(async () => null),
    probeClientInstance: vi.fn(),
    pickJavaFor: vi.fn(async () => null),
    findJavaRuntimes: vi.fn(async () => []),
    inspectJava: vi.fn(),
    startScan: vi.fn(),
    cancelScan: vi.fn(async () => true),
    clearLastResult: vi.fn(async () => {}),
    onScanProgress: vi.fn(async () => () => {}),
    onScanRow: vi.fn(async () => () => {}),
    onClassifyLog: vi.fn(async () => () => {}),
    readClassifyLog: vi.fn(async () => ({ entries: [], dropped: 0 })),
    onBuildProgress: vi.fn(async () => () => {}),
    startBuild: vi.fn(),
    cancelBuild: vi.fn(async () => true),
    setOverride: vi.fn(),
    clearOverride: vi.fn(async () => {}),
    clearAllOverrides: vi.fn(async () => {}),
    previewOutput: vi.fn(),
    applyOutput: vi.fn(),
    exportReport: vi.fn(),
    setBackground: vi.fn(),
    resetAppearanceConfig: vi.fn(async () => ({
      theme: "light", density: "comfortable", skin: "paper", material: "frosted", glass: true,
      first_run_done: true, allow_drag_drop: true,
      background: { enabled: false, file: null, fit: "cover", dim: 0.1, blur: 0.12, opacity: 1, backdrop_blur: 0, card_opacity: 0.62 },
    })),
    updateBackgroundOptions: vi.fn(),
    readBackground: vi.fn(async () => null),
    backgroundUrl: vi.fn(async () => null),
    openPath: vi.fn(async () => {}),
    revealInExplorer: vi.fn(async () => {}),
    copyToClipboard: vi.fn(async () => {}),
    runSelfCheck: vi.fn(),
    defaultRules: vi.fn(),
    cacheInfo: vi.fn(),
    clearQueryCache: vi.fn(),
    buildSummaryMarkdown: vi.fn(),
    describeStage: () => "",
    stagePercent: () => null,
    describeBuildStage: () => ({ text: "", percent: null }),
  };
});

import * as api from "../lib/bridge";
import { useApp } from "./app";
import { SCAN_ROW_BATCH_MS } from "../lib/scan-row-batch";
import { SCAN_PROGRESS_BATCH_MS } from "../lib/scan-progress-batch";

/** 一份最小可用配置。字段与 `Config` 逐字对应 */
function baseConfig() {
  return {
    version: 1,
    sources: [],
    recheck: { enabled: true, extra_sources: [] },
    output: {
      write_csv: true,
      write_json: true,
      write_summary: true,
      write_html: true,
      write_markdown: true,
    },
    rules: { rules: [], client_entrypoint_hints: [] },
    worker_limit: 4,
    cache_ttl_secs: 7 * 24 * 3600,
    ui: {
      theme: "light" as const,
      density: "comfortable" as const,
      surface: "glass" as const,
      background: {
        enabled: false,
        file: null,
        fit: "cover" as const,
        dim: 0.15,
        blur: 0.02,
        opacity: 0.35,
        backdrop_blur: 0,
      },
      first_run_done: true,
      allow_drag_drop: true,
    },
    paths: {
      last_mods_dir: null,
      last_client_root: null,
    },
    scan: { concurrency: 3, retries: 2 },
    server: {
      jvm: { xms: "2G", xmx: "4G", use_preset: true, extra_args: [] },
      properties: {
        port: 25565,
        max_players: 20,
        view_distance: 10,
        simulation_distance: 10,
        online_mode: true,
        motd: "",
      },
      copy_dirs: [],
      verify_launch: false,
      zip_after: false,
    },
    overrides: [],
  };
}

function makeProfile(id: string) {
  return {
    id,
    file_name: `${id}.jar`,
    file_path: `D:/mods/${id}.jar`,
    file_size: 1024,
    loader: "fabric",
    metadata_origin: "fabric.mod.json",
    descriptor_read: true,
    warnings: [],
    nested_jars: 0,
    mod_id: id,
    display_name: id,
    description: "",
    version: "1.0.0",
    declared_environment: null,
    entrypoints: [],
    dependency_sides: [],
    readable: true,
    read_error: null,
    verdict: {
      requirement: "both-sides",
      supporting: [],
      dissenting: [],
      inconclusive: [],
    },
    overridden: false,
  };
}

const idleTask = {
  status: "idle" as const,
  stage: "",
  percent: null,
  current: null,
  error: null,
  retryable: false,
  logPath: null,
  done: 0,
  total: 0,
};

describe("扫描行更新与进度", () => {
  it("实时日志订阅失败不阻断分类，并提供提示和快照回退", async () => {
    vi.mocked(api.onClassifyLog).mockRejectedValueOnce(new Error("分类日志订阅失败"));
    vi.mocked(api.startScan).mockResolvedValueOnce({
      run_id: 2, directory: "D:/mods", profiles: [], cancelled: false,
      summary: { total: 0, both_sides: 0, display_only: 0, unresolved: 0, contested: 0, damaged: 0, elapsed_ms: 1 },
      finished_at: "2026-11-08T06:00:00Z",
    } as never);
    useApp.setState({ config: baseConfig() as never, selectedDir: "D:/mods", notices: [] });
    await useApp.getState().runScan();
    expect(useApp.getState().scanning).toBe(false);
    expect(useApp.getState().result?.run_id).toBe(2);
    expect(useApp.getState().notices.some((n) => n.message.includes("分类日志订阅失败"))).toBe(true);
    expect(api.readClassifyLog).toHaveBeenCalled();
  });

  it("乱序和重复行更新不应改变阶段进度", async () => {
    let onRow: ((event: never) => void) | undefined;
    let onProgress: ((event: never) => void) | undefined;
    vi.mocked(api.onScanRow).mockImplementationOnce(async (callback) => {
      onRow = callback;
      return () => {};
    });
    vi.mocked(api.onScanProgress).mockImplementationOnce(async (callback) => {
      onProgress = callback;
      return () => {};
    });
    let finish!: (result: never) => void;
    vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    useApp.setState({ config: baseConfig() as never, selectedDir: "D:/mods" });
    const scan = useApp.getState().runScan();
    await vi.waitFor(() => expect(onRow).toBeDefined());
    await vi.waitFor(() => expect(finish).toBeDefined());
    vi.useFakeTimers();
    try {
      onProgress?.({ run_id: 3, stage: { kind: "online-progress", done: 1, total: 3 } } as never);
      vi.advanceTimersByTime(SCAN_PROGRESS_BATCH_MS);
      onRow?.({ run_id: 3, index: 2, total: 3, profile: makeProfile("c") } as never);
      onRow?.({ run_id: 3, index: 0, total: 3, profile: makeProfile("a") } as never);
      onRow?.({ run_id: 3, index: 2, total: 3, profile: makeProfile("c") } as never);
      vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
      expect(useApp.getState().scanTask.done).toBe(1);
      expect(useApp.getState().scanTask.total).toBe(3);
      expect(useApp.getState().live[2]?.id).toBe("c");
      expect(useApp.getState().live[0]?.id).toBe("a");
    } finally {
      finish({ run_id: 3, profiles: [], summary: { total: 0 }, cancelled: false } as never);
      await scan;
      vi.useRealTimers();
    }
  });
});

describe("setSelectedDir：换目录必须清掉旧结果", () => {
  beforeEach(() => {
    useApp.setState({
      config: baseConfig() as never,
      selectedDir: "D:/整合包A/mods",
      live: [makeProfile("a")] as never,
      baselineProfiles: [makeProfile("a")] as never,
      result: {
        run_id: 1,
        profiles: [makeProfile("a")],
        summary: {
          total: 1,
          both_sides: 1,
          display_only: 0,
          unresolved: 0,
          contested: 0,
          damaged: 0,
          elapsed_ms: 1000,
        },
        cancelled: false,
        finished_at: "2026-11-05T00:00:00Z",
        directory: "D:/整合包A/mods",
      } as never,
      restored: true,
      inspectingId: "a",
      outputPreview: null,
      outputReport: null,
      lastApplyTargets: null,
      scanError: null,
      scanTask: idleTask,
    });
  });

  it("换到另一个目录：结果、live、恢复标记、选中项全部清空", () => {
    useApp.getState().setSelectedDir("D:/整合包B/mods");

    const s = useApp.getState();
    expect(s.selectedDir).toBe("D:/整合包B/mods");
    // 这四项是本条缺陷的核心：只要漏一个，界面就会出现
    // 「新目录 + 旧数据」同时在场，而两者长得一模一样
    expect(s.result).toBeNull();
    expect(s.live).toEqual([]);
    expect(s.restored).toBe(false);
    expect(s.inspectingId).toBeNull();
    expect(s.baselineProfiles).toEqual([]);
  });

  it("同一目录（仅尾部分隔符不同）不清空结果", () => {
    useApp.getState().setSelectedDir("D:/整合包A/mods/");

    const s = useApp.getState();
    // 用户只是又点了一次「浏览」选到同一个文件夹，
    // 不该因此丢掉刚才那一轮扫描
    expect(s.result).not.toBeNull();
    expect(s.live).toHaveLength(1);
  });

  it("反斜杠与正斜杠混用视为同一目录", () => {
    useApp.getState().setSelectedDir("D:\\整合包A\\mods");

    expect(useApp.getState().result).not.toBeNull();
  });
});

describe("落地：目标目录与成败判定", () => {
  const targets = {
    root: "D:/便携/data/输出/分类模组/本批",
    server: "D:/整合包A/mods/服务端",
    optional: "D:/整合包A/mods/服务端可选",
    client: "D:/整合包A/mods/客户端",
    pending: "D:/整合包A/mods/待确认",
  };

  beforeEach(() => {
    useApp.setState({
      config: baseConfig() as never,
      selectedDir: "D:/整合包A/mods",
      live: [makeProfile("a")] as never,
      result: null,
      outputPreview: null,
      outputReport: null,
      lastApplyTargets: null,
      applyTask: idleTask,
    });
    vi.mocked(api.previewOutput).mockReset().mockResolvedValue({
      items: [], total_bytes: 0, conflicts: 0, targets,
    } as never);
    vi.mocked(api.applyOutput).mockReset();
  });

  it("预览与执行提交同一来源及覆盖授权，不提交目标目录", async () => {
    await useApp.getState().previewOutput(false);
    expect(await useApp.getState().applyOutput(true)).toBe(false);
    expect(api.applyOutput).not.toHaveBeenCalled();
    await useApp.getState().applyOutput(false);
    const [previewPlan, previewProfiles] = vi.mocked(api.previewOutput).mock.calls[0]!;
    const [applyPlan, applyProfiles] = vi.mocked(api.applyOutput).mock.calls[0]!;
    expect(applyPlan).toEqual(previewPlan);
    expect(applyPlan).toEqual({ mods_dir: "D:/整合包A/mods", overwrite: false });
    expect(applyProfiles).toEqual(previewProfiles);
  });

  it("修改扫描路径或分类后旧预览失效，不能执行", async () => {
    await useApp.getState().previewOutput(false);
    useApp.setState({ selectedDir: "D:/新实例/mods" });
    expect(useApp.getState().outputPreview).toBeNull();
    expect(await useApp.getState().applyOutput(false)).toBe(false);
    await useApp.getState().previewOutput(false);
    useApp.setState({ live: [makeProfile("b")] as never });
    expect(useApp.getState().outputPreview).toBeNull();
    expect(await useApp.getState().applyOutput(false)).toBe(false);
    expect(api.applyOutput).not.toHaveBeenCalled();
  });

  it("在途预览期间修改目录会丢弃响应", async () => {
    let finish!: (value: never) => void;
    vi.mocked(api.previewOutput).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const pending = useApp.getState().previewOutput(false);
    useApp.getState().setSelectedDir("D:/新实例/mods");
    finish({ items: [], total_bytes: 1, conflicts: 0, targets } as never);
    await pending;
    expect(useApp.getState().outputPreview).toBeNull();
    expect(await useApp.getState().applyOutput(false)).toBe(false);
    expect(api.applyOutput).not.toHaveBeenCalled();
  });

  it("在途预览过期或乱序返回时不会恢复旧预览", async () => {
    let finish!: (value: never) => void;
    vi.mocked(api.previewOutput).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const old = useApp.getState().previewOutput(false);
    useApp.getState().invalidateOutputPreview();
    await useApp.getState().previewOutput(true);
    const latest = useApp.getState().outputPreview;
    finish({ items: [], total_bytes: 9, conflicts: 9, targets } as never);
    await old;
    expect(useApp.getState().outputPreview).toBe(latest);
    expect(useApp.getState().outputPreview?.total_bytes).toBe(0);
    expect(await useApp.getState().applyOutput(false)).toBe(false);
  });

  it("复制期间修改输入记忆不被回执覆盖", async () => {
    await useApp.getState().previewOutput(false);
    let finish!: (value: never) => void;
    vi.mocked(api.applyOutput).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const applying = useApp.getState().applyOutput(false);
    const config = structuredClone(useApp.getState().config!);
    config.paths.last_mods_dir = "D:/新输入/mods";
    useApp.setState({ config });
    finish({ copied: [], skipped: [], failed: [], total_bytes: 0, cancelled: false } as never);
    await applying;
    expect(useApp.getState().config?.paths.last_mods_dir).toBe("D:/新输入/mods");
  });

  it("预览算出来后目标目录被留住——复制成功后仍然可用", async () => {
    vi.mocked(api.previewOutput).mockResolvedValue({
      items: [],
      total_bytes: 0,
      conflicts: 0,
      targets,
    } as never);
    vi.mocked(api.applyOutput).mockResolvedValue({
      copied: [{ file_name: "a.jar", file_size: 1024, from: "x", to: "y", requirement: "both-sides" }],
      skipped: [],
      failed: [],
      total_bytes: 1024,
      cancelled: false,
    } as never);

    await useApp.getState().previewOutput(false);
    expect(useApp.getState().lastApplyTargets).toEqual(targets);

    const ok = await useApp.getState().applyOutput(false);

    // 预览按设计被清空（它是「将要发生什么」的快照）
    expect(useApp.getState().outputPreview).toBeNull();
    // 但目标目录必须还在，否则「打开服务端目录」按钮永远置灰
    expect(useApp.getState().lastApplyTargets).toEqual(targets);
    expect(ok).toBe(true);
  });

  it("整批失败时返回 false——按钮不能显示「已复制」", async () => {
    vi.mocked(api.applyOutput).mockResolvedValue({
      copied: [],
      skipped: [],
      failed: [{ file_name: "a.jar", reason: "磁盘已满" }],
      total_bytes: 0,
      cancelled: false,
    } as never);

    await useApp.getState().previewOutput(false);
    const ok = await useApp.getState().applyOutput(false);

    // 原来这里是 Promise<void>，调用方 await 之后无条件点亮「已复制」，
    // 于是界面上同时出现「红色失败条」与「已复制 0」
    expect(ok).toBe(false);
    expect(useApp.getState().applyTask.status).toBe("failed");
  });

  it("取消后即使已经复制部分文件也不显示成功", async () => {
    vi.mocked(api.applyOutput).mockResolvedValue({
      copied: [{ file_name: "a.jar", file_size: 1, from: "x", to: "y", requirement: "both-sides" }],
      skipped: [], failed: [], total_bytes: 1, cancelled: true,
    } as never);
    await useApp.getState().previewOutput(false);
    expect(await useApp.getState().applyOutput(false)).toBe(false);
    expect(useApp.getState().applyTask.status).toBe("cancelled");
  });

  it("一个文件都没复制（空成功）也不算成功", async () => {
    vi.mocked(api.applyOutput).mockResolvedValue({
      copied: [],
      skipped: [],
      failed: [],
      total_bytes: 0,
      cancelled: false,
    } as never);

    await useApp.getState().previewOutput(false);
    expect(await useApp.getState().applyOutput(false)).toBe(false);
  });

  it("抛异常时返回 false，而不是让异常冒出去", async () => {
    vi.mocked(api.applyOutput).mockRejectedValue(new Error("目标目录不可写"));

    await useApp.getState().previewOutput(false);
    expect(await useApp.getState().applyOutput(false)).toBe(false);
    // 失败原因要落到任务状态里，页面才有的可显示
    expect(useApp.getState().applyTask.status).toBe("failed");
  });

  it("只把本批实际目录放进回执，不把自动目录固化成自定义路径", async () => {
    vi.mocked(api.applyOutput).mockResolvedValue({
      copied: [{ file_name: "a.jar", file_size: 1, from: "x", to: "y", requirement: "both-sides" }],
      skipped: [],
      failed: [],
      total_bytes: 1,
      cancelled: false,
    } as never);

    await useApp.getState().previewOutput(false);
    await useApp.getState().applyOutput(false);

    const paths = useApp.getState().config?.paths;
    expect(paths).not.toHaveProperty("server_out_dir");
    expect(paths).not.toHaveProperty("client_out_dir");
    expect(paths).not.toHaveProperty("pending_out_dir");
    expect(useApp.getState().lastApplyTargets?.server).toContain("服务端");
  });

  /**
   * 落地失败**不该**污染 `scanError`。
   *
   * `scanError` 是全局红条（渲染在 `<main>` 顶部），语义是「扫描失败」。
   * 往里写落地错误，红条会跟着用户切到设置页、下载页、生成服务端页，
   * 一直挂到下次扫描——位置错了，而且与页面内的任务条重复。
   */
  it("落地失败只写任务状态，不污染全局 scanError", async () => {
    vi.mocked(api.applyOutput).mockRejectedValue(new Error("磁盘已满"));

    await useApp.getState().previewOutput(false);
    await useApp.getState().applyOutput(false);

    expect(useApp.getState().scanError).toBeNull();
    expect(useApp.getState().applyTask.status).toBe("failed");
  });
});

describe("probeClient：连点两次只认最后一次", () => {
  beforeEach(() => {
    useApp.setState({
      config: baseConfig() as never,
      clientInstance: null,
      clientSwitched: false,
      javaPath: "",
      buildResult: null,
      buildError: null,
      buildTask: idleTask,
    });
    vi.mocked(api.probeClientInstance).mockReset();
    vi.mocked(api.pickJavaFor).mockReset();
    vi.mocked(api.pickJavaFor).mockResolvedValue(null);
  });

  function inst(root: string, version: string) {
    return {
      root,
      loader: "fabric",
      loader_version: "0.15.0",
      game_version: version,
      mods_count: 10,
      required_java: 17,
      dirs: [],
    };
  }

  /**
   * 先发的 A 晚于后发的 B 返回时，界面必须停在 B。
   *
   * 探测要读目录、可能还要读 jar 判断加载器，两次响应顺序不保证。
   * 没有序号校验时，A 的结果晚到就会覆盖 B——用户以为选的是 B，
   * 实际界面与 `last_client_root` 都是 A。
   */
  it("晚到的旧探测不会覆盖新选的实例", async () => {
    let releaseA: (v: unknown) => void = () => {};
    const slowA = new Promise((resolve) => {
      releaseA = resolve;
    });

    vi.mocked(api.probeClientInstance).mockImplementation(((root: string) => {
      if (root === "D:/A") return slowA as never;
      return Promise.resolve(inst("D:/B", "1.21.1")) as never;
    }) as never);

    // 先发 A（挂住），再发 B（立刻完成）
    const pa = useApp.getState().probeClient("D:/A");
    await useApp.getState().probeClient("D:/B");

    expect(useApp.getState().clientInstance?.root).toBe("D:/B");

    // 现在让 A 返回——它已经过期了，不许覆盖 B
    releaseA(inst("D:/A", "1.20.1"));
    await pa;

    expect(useApp.getState().clientInstance?.root).toBe("D:/B");
  });

  /**
   * 过期探测**失败**时也不能把新实例清成 null。
   *
   * 这是同一处缺陷的另一条分支：catch 里无条件 `clientInstance: null`。
   * 用户手快点了两下，第一下选的目录不存在，第二下选的正常——
   * 如果旧失败晚到，界面会变成「什么都没选」。
   */
  it("晚到的旧探测失败不会清掉新实例", async () => {
    let failA: (e: unknown) => void = () => {};
    const failingA = new Promise((_, reject) => {
      failA = reject;
    });

    vi.mocked(api.probeClientInstance).mockImplementation(((root: string) => {
      if (root === "D:/A") return failingA as never;
      return Promise.resolve(inst("D:/B", "1.21.1")) as never;
    }) as never);

    const pa = useApp.getState().probeClient("D:/A");
    await useApp.getState().probeClient("D:/B");
    expect(useApp.getState().clientInstance?.root).toBe("D:/B");

    failA(new Error("目录不存在"));
    await pa;

    expect(useApp.getState().clientInstance?.root).toBe("D:/B");
  });
});

describe("选择实例自动衔接分类目录", () => {
  it.each([true, false])("已有同目录分类=%s时正确复用或清除", async (same) => {
    const directory = same ? "D:/实例/mods" : "D:/旧实例/mods";
    const result = { directory, profiles: [makeProfile("a")], cancelled: false } as never;
    useApp.setState({ config: baseConfig() as never, selectedDir: directory, result, live: [makeProfile("a")] as never });
    vi.mocked(api.probeClientInstance).mockResolvedValue({ root: "D:/实例", game_version: null, loader: "fabric", dirs: [] } as never);
    await useApp.getState().probeClient("D:/实例");
    expect(useApp.getState().selectedDir).toBe("D:/实例/mods");
    expect(useApp.getState().result).toBe(same ? result : null);
  });
});

describe("自动 Java 推荐不能覆盖用户后选的运行时", () => {
  it("推荐请求晚到时保留手动选择", async () => {
    useApp.setState({ config: baseConfig() as never, javaPath: "", clientInstance: null });
    vi.mocked(api.probeClientInstance).mockResolvedValue({
      root: "D:/实例", game_version: "1.20.1", loader: "fabric", dirs: [],
    } as never);
    let finish!: (value: never) => void;
    let started!: () => void;
    const picking = new Promise<void>((resolve) => { started = resolve; });
    vi.mocked(api.pickJavaFor).mockImplementationOnce(() => {
      started();
      return new Promise((resolve) => { finish = resolve; });
    });
    const probe = useApp.getState().probeClient("D:/实例");
    await picking;
    useApp.getState().setJavaPath("D:/用户选的Java/bin/java.exe");
    finish({ path: "D:/自动推荐/bin/java.exe" } as never);
    await probe;
    expect(useApp.getState().javaPath).toBe("D:/用户选的Java/bin/java.exe");
  });
});

 describe("生成入口：只接受当前实例的完整分类", () => {
  const params = {
    clientRoot: "D:/实例A", outDir: "D:/服务端", javaPath: "D:/java.exe", copyDirs: [],
    verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null,
    acceptEula: false, acceptJavaRisk: false,
  };
  beforeEach(() => {
    const profiles = [makeProfile("a")];
    useApp.setState({
      config: baseConfig() as never, building: false, scanning: false,
      selectedDir: "D:/实例A/mods", live: profiles as never,
      clientInstance: { root: "D:/实例A", loader: "fabric", game_version: "1.20.1" } as never,
      result: { profiles, directory: "D:/实例A/mods", cancelled: false, run_id: 9, finished_at: "完整扫描" } as never,
    });
    vi.mocked(api.startBuild).mockReset().mockResolvedValue({ copied_mods: 1, run_id: 1 } as never);
  });

  it.each(["无结果", "取消", "空结果", "旧实例", "扫描中", "生成中"])("%s时不调用后端生成", async (kind) => {
    if (kind === "无结果") useApp.setState({ result: null });
    if (kind === "取消") useApp.setState({ result: { ...useApp.getState().result!, cancelled: true } });
    if (kind === "空结果") useApp.setState({ result: { ...useApp.getState().result!, profiles: [] } });
    if (kind === "旧实例") useApp.setState({ selectedDir: "D:/实例B/mods" });
    if (kind === "扫描中") useApp.setState({ scanning: true });
    if (kind === "生成中") useApp.setState({ building: true });
    await useApp.getState().startBuild(params);
    expect(api.startBuild).not.toHaveBeenCalled();
  });

  it("空目录选择作为明确选择传给后端", async () => {
    await useApp.getState().startBuild(params);
    expect(api.startBuild).toHaveBeenCalledWith(expect.objectContaining({
      copy_dirs: [], copy_dirs_resolved: true, copy_specs: [],
    }));
  });

  it("向后端原样传递存档名称，旧调用默认为 null", async () => {
    await useApp.getState().startBuild(params);
    expect(api.startBuild).toHaveBeenCalledWith(expect.objectContaining({ world_name: null }));
    useApp.setState({ building: false });
    const worldName = "中文 & # 🌍";
    await useApp.getState().startBuild({ ...params, worldName });
    expect(api.startBuild).toHaveBeenLastCalledWith(expect.objectContaining({ world_name: worldName }));
  });

  it("将仅输出 ZIP 选项传给后端", async () => {
    await useApp.getState().startBuild({ ...params, zipOnly: true });
    expect(api.startBuild).toHaveBeenCalledWith(expect.objectContaining({ zip_only: true }));
  });

  it("待确认项必须显式接受后才能传给生成命令", async () => {
    useApp.setState({ live: [{ ...makeProfile("a"), verdict: { requirement: "unresolved" } }] as never });
    await useApp.getState().startBuild(params);
    expect(api.startBuild).not.toHaveBeenCalled();
    await useApp.getState().startBuild({ ...params, acceptUnresolved: true });
    expect(api.startBuild).toHaveBeenCalledTimes(1);
    expect(vi.mocked(api.startBuild).mock.calls[0]![0]).toMatchObject({
      server_mods: ["a.jar"], server_mods_resolved: true, include_unresolved: true,
      classification_run_id: 9, classification_finished_at: "完整扫描",
    });
  });

  it.each([undefined, false])("服务端可选选择为 %s 时不触发待确认确认，生成种子随选择切换", async (includeOptional) => {
    const profiles = [makeProfile("必需"), { ...makeProfile("可选"), verdict: { requirement: "server-optional" } }];
    useApp.setState({ live: profiles as never, result: { ...useApp.getState().result!, profiles: profiles as never } });
    await useApp.getState().startBuild({ ...params, includeOptional });
    expect(api.startBuild).toHaveBeenCalledWith(expect.objectContaining({
      include_optional: includeOptional ?? true, include_unresolved: false,
      server_mods: includeOptional === false ? ["必需.jar"] : ["必需.jar", "可选.jar"],
    }));
  });

  it("实时名单为空也不能漏掉完整结果中的待确认门槛", async () => {
    const profiles = [{ ...makeProfile("待确认"), verdict: { requirement: "unresolved" } }];
    useApp.setState({ live: [], result: { ...useApp.getState().result!, profiles: profiles as never } });
    await useApp.getState().startBuild(params);
    expect(api.startBuild).not.toHaveBeenCalled();
  });

  it.each([false, true])("局部重扫取消=%s后生成使用实际保存的完整分类标识", async (cancelled) => {
    const profiles = [
      makeProfile("两端"),
      { ...makeProfile("待确认"), verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] } },
      { ...makeProfile("仅客户端"), verdict: { requirement: "display-only", supporting: [], dissenting: [], inconclusive: [] } },
    ];
    const summary = { total: 3, both_sides: 1, display_only: 1, unresolved: 1, contested: 0, damaged: 0, elapsed_ms: 1 };
    useApp.setState({
      live: profiles as never,
      result: { ...useApp.getState().result!, profiles: profiles as never, summary },
    });
    const previouslyKept = profiles[0]!;
    const lostRescue = { ...previouslyKept, verdict: { requirement: "display-only", supporting: [], dissenting: [], inconclusive: [] } };
    const rescanned = { ...profiles[1]!, verdict: { requirement: "both-sides", supporting: [], dissenting: [], inconclusive: [] } };
    const freshSummary = { ...summary, display_only: 2, unresolved: 0 };
    vi.mocked(api.startScan).mockResolvedValueOnce({
      run_id: 10, finished_at: "局部重扫", directory: "D:/实例A/mods",
      profiles: cancelled ? [rescanned] : [lostRescue, rescanned, profiles[2]],
      summary: freshSummary, cancelled, partial: true,
    } as never);

    await useApp.getState().recheckPending();
    const expected = cancelled
      ? { run_id: 9, finished_at: "完整扫描" }
      : { run_id: 10, finished_at: "局部重扫" };
    expect(useApp.getState().result).toMatchObject({ ...expected, summary: cancelled ? summary : freshSummary });
    expect(useApp.getState().result?.profiles).toHaveLength(3);
    await useApp.getState().startBuild({ ...params, acceptUnresolved: true });
    expect(api.startBuild).toHaveBeenCalledWith(expect.objectContaining({
      classification_run_id: expected.run_id,
      classification_finished_at: expected.finished_at,
      server_mods: cancelled ? ["两端.jar", "待确认.jar"] : ["待确认.jar"], include_unresolved: true,
    }));
  });

  it("确认后同时传递两端和待确认项但仍排除仅客户端且保留证据", async () => {
    const profiles = [
      makeProfile("两端"),
      { ...makeProfile("待确认"), verdict: { requirement: "unresolved", supporting: [], dissenting: [{ provider: "冲突源" }], inconclusive: [] } },
      { ...makeProfile("仅客户端"), verdict: { requirement: "display-only" } },
    ];
    useApp.setState({ live: profiles as never, result: { ...useApp.getState().result!, profiles: profiles as never } });
    const before = JSON.stringify(useApp.getState().result);
    await useApp.getState().startBuild({ ...params, acceptUnresolved: true });
    expect(api.startBuild).toHaveBeenCalledWith(expect.objectContaining({
      server_mods: ["两端.jar", "待确认.jar"], include_unresolved: true,
      classification_run_id: 9, classification_finished_at: "完整扫描",
    }));
    expect(JSON.stringify(useApp.getState().result)).toBe(before);
  });
});

describe("生成任务取消", () => {
  beforeEach(() => {
    vi.mocked(api.cancelBuild).mockReset().mockResolvedValue(true);
    useApp.setState({ building: true, buildTask: { ...idleTask, status: "running" }, notices: [] });
  });

  it("取消命令失败后恢复运行态，允许用户再次停止", async () => {
    vi.mocked(api.cancelBuild).mockRejectedValueOnce(new Error("取消请求失败"));
    await useApp.getState().cancelBuild();
    expect(useApp.getState().buildTask.status).toBe("running");
    expect(useApp.getState().buildTask.stage).not.toContain("停止");
    expect(useApp.getState().notices.some((n) => n.message.includes("取消请求失败"))).toBe(true);
    await useApp.getState().cancelBuild();
    expect(api.cancelBuild).toHaveBeenCalledTimes(2);
    expect(useApp.getState().buildTask.status).toBe("cancelling");
  });

  it("等待取消响应期间不重复发送命令", async () => {
    let 完成!: (value: boolean) => void;
    vi.mocked(api.cancelBuild).mockImplementationOnce(() => new Promise((resolve) => { 完成 = resolve; }));
    const 首次 = useApp.getState().cancelBuild();
    await useApp.getState().cancelBuild();
    expect(api.cancelBuild).toHaveBeenCalledTimes(1);
    完成(true);
    await 首次;
  });

  it("任务已经结束时，迟到的取消失败不能恢复运行状态", async () => {
    let 拒绝!: (error: Error) => void;
    vi.mocked(api.cancelBuild).mockImplementationOnce(() => new Promise((_resolve, reject) => { 拒绝 = reject; }));
    const 取消 = useApp.getState().cancelBuild();
    useApp.setState({ building: false, buildTask: { ...idleTask, status: "success" } });
    拒绝(new Error("迟到的取消失败"));
    await 取消;
    expect(useApp.getState().buildTask.status).toBe("success");
    expect(useApp.getState().building).toBe(false);
  });
});

describe("恢复默认外观：沉静蓝 + 浅色 + 毛玻璃", () => {
  /**
   * 默认外观是「沉静蓝 + 浅色 + 毛玻璃 + 开玻璃」。
   *
   * 这几条与 Rust 侧 `UiConfig::default()` 和 `Skin` / `Material` / `Theme`
   * 的 `#[default]` 是**同一份事实的两处表达**——后端那条测试守配置默认值，
   * 这条守「恢复默认外观」按钮按下去之后界面与 store 都对得上。
   *
   * ⚠ 两个地方都要断言，不能只查 store：
   * `applyTheme` / `applyAppearance` 改的是 `<html>` 上的类与属性，
   * store 只是镜像。曾经出现过「store 改了、DOM 没改」的中间态
   * （漏了一句 apply*），表现为按钮按了没反应，直到下次重开窗口。
   */
  it("store、DOM 类与属性、落盘三处都是默认外观", async () => {
    useApp.setState({
      config: {
        ...(baseConfig() as never as Record<string, unknown>),
        ui: {
          ...(baseConfig() as never as { ui: Record<string, unknown> }).ui,
          theme: "dark",
          skin: "blush",
          material: "liquid",
          glass: false,
        },
      } as never,
      adaptiveText: null,
      palette: null,
      backgroundUrl: null,
    });
    // 先把 DOM 推到「非默认」状态，否则断言看不出 apply* 到底有没有跑
    document.documentElement.classList.remove("light", "panel-glass");
    document.documentElement.dataset.skin = "blush";
    document.documentElement.dataset.material = "liquid";

    await useApp.getState().resetAppearance();

    const s = useApp.getState();
    expect(s.config?.ui.theme).toBe("light");
    expect(s.config?.ui.skin).toBe("paper");
    expect(s.config?.ui.material).toBe("frosted");
    expect(s.config?.ui.glass).toBe(true);

    const root = document.documentElement;
    expect(root.classList.contains("light")).toBe(true);
    expect(root.classList.contains("panel-glass")).toBe(true);
    expect(root.dataset.skin).toBe("paper");
    expect(root.dataset.material).toBe("frosted");
  });

  it("恢复默认不重新暴露玻璃切换动作", () => {
    expect(useApp.getState()).not.toHaveProperty("setGlass");
  });
});
