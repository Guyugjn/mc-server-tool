/**
 * 状态层的回归测试：切换客户端实例时的状态清理。
 *
 * 文档 P0「重新选择客户端实例后旧状态残留」：
 * 更换客户端后，旧 Java、复制目录、输出状态和构建结果可能保留，
 * 用户会拿着「Java 17 + 旧目录勾选」去搭一个 1.21 的服。
 *
 * 这条测试的价值在于：它把「哪些必须重置、哪些必须保留」写成断言。
 * 改动 `probeClient` 时如果顺手多清了一项（比如 `javaScanned`），
 * 这里会立刻失败——而人工评审很难注意到这种「清多了」的问题。
 *
 * 注意：store 是模块级单例，`useApp.setState` 会在测试之间留存。
 * 所以每个用例开头都显式重置到已知状态，不依赖执行顺序。
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

/**
 * 在 import store 之前打桩 bridge。
 *
 * `store/app.ts` 顶层就 import 了 `../lib/bridge`，而 bridge 里
 * `IN_TAURI` 在模块加载时算出来是 false（jsdom 里没有 Tauri internals）。
 * 所以必须用 `vi.mock` 把它换掉，否则所有 IPC 都会走「浏览器预览」分支抛错。
 */
vi.mock("../lib/bridge", () => {
  return {
    IN_TAURI: true,
    NOT_IN_TAURI_HINT: "",
    formatUserError: (e: unknown) =>
      typeof e === "string" ? e : e instanceof Error ? e.message : String(e),
    getAppInfo: vi.fn(async () => ({
      name: "modtriage",
      version: "0.1.0",
      platform: "windows",
      data_dir: "D:/data",
    })),
    loadConfig: vi.fn(async () => ({
      config: baseConfig(),
      sources: [],
    })),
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
    onScanRows: vi.fn(async () => () => {}),
    onBuildProgress: vi.fn(async () => () => {}),
    startBuild: vi.fn(),
    cancelBuild: vi.fn(async () => true),
    setOverride: vi.fn(),
    clearOverride: vi.fn(async () => {}),
    clearAllOverrides: vi.fn(async () => {}),
    exportReport: vi.fn(),
    setBackground: vi.fn(),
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
      // 与 Rust 侧 `UiConfig::default()` 一致：默认玻璃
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

/** 造一个客户端实例探测结果 */
function makeInstance(root: string, gameVersion: string, loader = "fabric") {
  return {
    root,
    loader: loader as "fabric",
    loader_version: "0.15.0",
    game_version: gameVersion,
    mods_count: 128,
    required_java: gameVersion.startsWith("1.21") ? 21 : 17,
    dirs: [],
  };
}

import * as api from "../lib/bridge";
import { useApp } from "./app";

describe("probeClient：切换实例时的状态清理", () => {
  beforeEach(async () => {
    // 重置到「已加载配置、选了旧实例、旧状态齐全」的状态
    useApp.setState({
      config: baseConfig() as never,
      clientInstance: null,
      clientSwitched: false,
      javaPath: "",
      buildResult: null,
      buildError: null,
      javaScanned: true,
      javaRuntimes: [],
      buildTask: {
        status: "idle",
        stage: "",
        percent: null,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: 0,
      },
    });
    vi.mocked(api.probeClientInstance).mockReset();
    vi.mocked(api.pickJavaFor).mockReset();
    vi.mocked(api.pickJavaFor).mockResolvedValue(null);
  });

  it("已确认的整合包根名为 mods 时选择其 mods 子目录", async () => {
    const root = "D:/整合包/mods";
    vi.mocked(api.probeClientInstance).mockResolvedValue(makeInstance(root, "1.20.1") as never);
    await useApp.getState().probeClient(root);
    expect(useApp.getState().clientInstance?.root).toBe(root);
    expect(useApp.getState().selectedDir).toBe("D:/整合包/mods/mods");
  });

  it("换了实例：旧 Java 被清空", async () => {
    // 先选一个实例并手动指定 Java
    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/整合包A", "1.20.1") as never,
    );
    await useApp.getState().probeClient("D:/整合包A");
    useApp.setState({ javaPath: "C:/java17/bin/java.exe" });

    // 再换一个实例
    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/整合包B", "1.21.1") as never,
    );
    await useApp.getState().probeClient("D:/整合包B");

    expect(useApp.getState().javaPath).toBe("");
  });

  it("换了实例：旧的构建结果与错误被清空", async () => {
    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/A", "1.20.1") as never,
    );
    await useApp.getState().probeClient("D:/A");

    useApp.setState({
      buildResult: {
        run_id: 1,
        out_dir: "D:/out",
        zip_path: null,
        copied_mods: 72,
        copied_configs: 18,
        warnings: [],
        launch_verified: true,
        launch_log: null,
        launch_failed: false,
        diagnosis: null,
      },
      buildError: "上一次失败的原因",
    });

    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/B", "1.21.1") as never,
    );
    await useApp.getState().probeClient("D:/B");

    const s = useApp.getState();
    expect(s.buildResult).toBeNull();
    expect(s.buildError).toBeNull();
  });

  it("换了实例：置上 clientSwitched 标记（供界面提示）", async () => {
    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/A", "1.20.1") as never,
    );
    await useApp.getState().probeClient("D:/A");

    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/B", "1.21.1") as never,
    );
    await useApp.getState().probeClient("D:/B");

    expect(useApp.getState().clientSwitched).toBe(true);

    // 提示被消费后要能关掉，否则会一直挂在界面上
    useApp.getState().dismissClientSwitched();
    expect(useApp.getState().clientSwitched).toBe(false);
  });

  it("重选同一个实例：不算切换，不显示提示", async () => {
    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/A", "1.20.1") as never,
    );
    await useApp.getState().probeClient("D:/A");
    // 手动关掉首次选实例时的提示
    useApp.getState().dismissClientSwitched();

    // 同一个目录再探测一次（用户点了「重新选择」但选回了原目录）
    await useApp.getState().probeClient("D:/A");

    expect(useApp.getState().clientSwitched).toBe(false);
  });

  it("切换实例后不会再重扫 Java（javaScanned 被保留的行为后果）", async () => {
    // 这一条是「不要清多了」的护栏，而且**断言的是业务后果而不是内部字段**。
    //
    // 为什么不能直接断言 `javaScanned === true`：那个字段随时可能被
    // 别处的 `set` 重置掉，测出来的是巧合而不是契约。
    // 真正要守住的是行为——切实例之后，进「生成服务端」页调
    // `findJava()`（force=false）**不应该再跑一遍十几次 `java -version`**。
    //
    // 反向验证过：在 probeClient 里注入 `javaScanned: false`，
    // 这条会立刻失败。
    useApp.setState({ javaScanned: false, javaRuntimes: [] });
    vi.mocked(api.findJavaRuntimes).mockClear();
    vi.mocked(api.findJavaRuntimes).mockResolvedValue([] as never);

    // 第一次扫描：真的跑了一次
    await useApp.getState().findJava(true);
    expect(vi.mocked(api.findJavaRuntimes)).toHaveBeenCalledTimes(1);

    // 切实例
    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/A", "1.20.1") as never,
    );
    await useApp.getState().probeClient("D:/A");
    vi.mocked(api.probeClientInstance).mockResolvedValue(
      makeInstance("D:/B", "1.21.1") as never,
    );
    await useApp.getState().probeClient("D:/B");

    // 进页面时的正常调用：force 为 false，应该被 `javaScanned` 挡住
    await useApp.getState().findJava();
    expect(vi.mocked(api.findJavaRuntimes)).toHaveBeenCalledTimes(1);
  });

  it("探测失败：清掉实例但不静默吞掉原因", async () => {
    vi.mocked(api.probeClientInstance).mockRejectedValue("读取 minecraftinstance.json 失败");

    await useApp.getState().probeClient("D:/坏目录");

    const s = useApp.getState();
    expect(s.clientInstance).toBeNull();
    expect(s.buildError).toBe("读取 minecraftinstance.json 失败");
  });

  it("重扫后重新核验非标准目录的 Java；确认已失效才清除路径", async () => {
    const runtime = { path: "D:/手选/java.exe", major: 17, arch: "64", version: "17.0.1", vendor: "测试", source: "manual" };
    vi.mocked(api.findJavaRuntimes).mockResolvedValue([]);
    vi.mocked(api.inspectJava).mockResolvedValue(runtime);
    expect(await useApp.getState().inspectJava(runtime.path)).toBe(true);
    useApp.getState().setJavaPath(runtime.path);
    await useApp.getState().findJava(true);
    expect(useApp.getState()).toMatchObject({ javaPath: runtime.path, javaRuntimes: [runtime] });
    vi.mocked(api.inspectJava).mockRejectedValueOnce(new Error("测试 Java 文件已删除"));
    await useApp.getState().findJava(true);
    expect(useApp.getState()).toMatchObject({ javaPath: "", javaRuntimes: [], buildError: "测试 Java 文件已删除" });
  });

  it("重扫核验旧路径期间选择新 Java，旧失败不能覆盖新选择", async () => {
    const old = { path: "D:/旧/java.exe", major: 17, arch: "64", version: "17.0.1", vendor: "测试", source: "manual" };
    const next = { ...old, path: "D:/新/java.exe", major: 21, version: "21.0.1" };
    useApp.setState({ javaPath: old.path, javaRuntimes: [old] });
    vi.mocked(api.findJavaRuntimes).mockResolvedValue([]);
    let rejectOld!: (reason: Error) => void;
    vi.mocked(api.inspectJava).mockImplementationOnce(() => new Promise((_resolve, reject) => { rejectOld = reject; }));
    const scan = useApp.getState().findJava(true);
    await Promise.resolve();
    expect(rejectOld).toBeDefined();
    vi.mocked(api.inspectJava).mockResolvedValueOnce(next);
    await useApp.getState().inspectJava(next.path);
    useApp.getState().setJavaPath(next.path);
    rejectOld(new Error("旧路径已删除"));
    await scan;
    expect(useApp.getState()).toMatchObject({ javaPath: next.path, javaRuntimes: [next], buildError: null });
  });
});
