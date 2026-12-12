import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("../lib/path-check", () => ({ checkPath: vi.fn().mockResolvedValue(true), confirmPathAction: vi.fn().mockResolvedValue(true), invalidatePathCheck: vi.fn(), wasPathWarningAccepted: vi.fn().mockReturnValue(false) }));
import { Build } from "./Build";
import { Results } from "./Results";

const 生成选项渲染 = vi.hoisted(() => vi.fn());
vi.mock("./settings/Server", () => ({ ServerSettings: () => { 生成选项渲染(); return <div data-testid="服务端配置" />; } }));
vi.mock("../components/LaunchAttemptsPanel", () => ({
  LaunchAttemptsPanel: ({ attempts, onOpenPath }: { attempts: Array<{ attempt_id: string; log_path: string; observation_path?: string }>; onOpenPath: (path: string) => void }) => attempts.length > 0
    ? <div data-testid="逐轮启动观察">{attempts.map((attempt) => <button key={attempt.attempt_id} onClick={() => onOpenPath(attempt.log_path || attempt.observation_path || "")}>{attempt.attempt_id}</button>)}</div>
    : null,
}));

vi.mock("../components/ResultsTable", () => ({
  ResultsTable: () => <div data-testid="分类结果表" />,
  DetailPanel: () => null,
}));
import { useApp } from "../store/app";
import { idleTask, type Config, type ModProfile, type ScanResult } from "../lib/types";
import { t } from "../i18n";
import { open } from "@tauri-apps/plugin-dialog";
import { checkPath, wasPathWarningAccepted } from "../lib/path-check";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn().mockResolvedValue(null) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockResolvedValue([]), isTauri: () => true, convertFileSrc: (s: string) => s }));
import { listClientWorlds } from "../lib/bridge";
import * as api from "../lib/bridge";
import { TaskWarningDialog } from "../App";
import { setAppClosing } from "../lib/task-admission";
import { WorkspaceActiveContext } from "../components/WorkspaceHost";

vi.mock("../lib/bridge", async (original) => ({
  ...(await original<typeof import("../lib/bridge")>()),
  IN_TAURI: true,
  listClientWorlds: vi.fn().mockResolvedValue({ names: [], warnings: [] }),
  preflightDependencies: vi.fn(async () => ({ token: "测试预检", findings: [], checked_mods: 1 })),
  checkInstallNetwork: vi.fn(),
  onScanProgress: vi.fn(async () => () => {}),
  onScanRows: vi.fn(async () => () => {}),
  startScan: vi.fn(),
  onBuildProgress: vi.fn(async () => () => {}),
  startBuild: vi.fn(),
  cancelBuild: vi.fn(async () => true),
}));

const 原始任务 = { runScan: useApp.getState().runScan, recheckPending: useApp.getState().recheckPending, startBuild: useApp.getState().startBuild };
let 构建事件序号 = 102;
const 原始配置保存 = useApp.getState().patchConfig;
const startBuild = vi.fn().mockResolvedValue(undefined);
const runScan = vi.fn().mockResolvedValue(undefined);
const cancelScan = vi.fn().mockResolvedValue(undefined);


/** 等待初始存档查询的 Promise 回调与状态更新完成；受控的未决查询不在此等待。 */
async function renderBuild() {
  let view!: ReturnType<typeof render>;
  await act(async () => { view = render(<Build />); });
  return view;
}

it("手选32位Java不能仅凭主版本显示适配且必须确认风险", async () => {
  useApp.setState({ javaRuntimes: [{ path: "C:/Java/bin/java.exe", major: 17, version: "17.0.1", arch: "32", vendor: "示例", source: "manual" }] });
  await renderBuild();
  expect(screen.queryByText(t("build.javaTooSatisfied"))).toBeNull();
  expect(screen.getByText(t("build.java32Badge"))).toBeTruthy();
  expect(generateButton().disabled).toBe(true);
  fireEvent.click(screen.getByRole("checkbox", { name: t("build.javaOverride.toggle") }));
  expect(generateButton().disabled).toBe(false);
  expandGenerate();
  fireEvent.click(generateButton());
  await waitFor(() => expect(startBuild).toHaveBeenCalled());
  expect(startBuild.mock.calls[0]![0]).toMatchObject({ acceptJavaRisk: true });
});

function scan(unresolved = 0, overrides: Partial<ScanResult> = {}): ScanResult {
  const profiles = [{
    id: "示例模组",
    file_name: "示例模组.jar",
    readable: true,
    verdict: { requirement: unresolved ? "unresolved" : "both-sides", supporting: [], dissenting: [], inconclusive: [] },
  }] as unknown as ModProfile[];
  return {
    run_id: 1,
    finished_at: "2026-11-06T01:00:00Z",
    directory: "D:/实例/mods",
    cancelled: false,
    profiles,
    summary: { total: 1, both_sides: unresolved ? 0 : 1, display_only: 0, unresolved, contested: 0, damaged: 0, elapsed_ms: 10 },
    ...overrides,
  };
}

async function update(patch: Partial<ReturnType<typeof useApp.getState>>) {
  await act(async () => { useApp.setState(patch); });
}

function stageButton(title: string) {
  return within(screen.getByRole("navigation", { name: t("build.workspace.currentStep") }))
    .getByRole("button", { name: new RegExp(title) }) as HTMLButtonElement;
}

function expandGenerate() {
  const heading = stageButton(t("build.section.generate"));
  if (heading.getAttribute("aria-expanded") !== "true") fireEvent.click(heading);
}

/** 隐藏阶段仍核对禁用门槛，但真实操作必须先通过可见轨道导航。 */
function generateButton() {
  const panel = document.getElementById("build-stage-5")!;
  return within(panel).getByText(t("build.start")).closest("button") as HTMLButtonElement;
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(listClientWorlds).mockReset().mockResolvedValue({ names: [], warnings: [] });
  vi.mocked(api.preflightDependencies).mockReset().mockResolvedValue({ token: "测试预检", findings: [], checked_mods: 1 });
  vi.mocked(api.checkInstallNetwork).mockReset().mockResolvedValue({ loader_version: "0.16.0", artifact_url: "https://meta.fabricmc.net/" });
  vi.mocked(checkPath).mockReset().mockResolvedValue(true);
  vi.mocked(wasPathWarningAccepted).mockReturnValue(false);
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false, media: query, onchange: null,
    addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false,
  }));
  Element.prototype.scrollIntoView = vi.fn();
  const result = scan();
  useApp.setState({
    config: {
      paths: {},
      server: { copy_dirs: [], zip_after: false, verify_launch: false },
    } as unknown as Config,
    clientInstance: { root: "D:/实例", loader: "fabric", loader_capabilities: { auto_install: "supported" }, warnings: [], loader_version: "0.16.0", game_version: "1.20.1", required_java: 17, mods_count: 1, dirs: [] },
    clientSwitched: false,
    javaRuntimes: [{ path: "C:/Java/bin/java.exe", major: 17, version: "17.0.1", arch: "64", vendor: "示例", source: "registry" }],
    javaPath: "C:/Java/bin/java.exe",
    javaLoading: false,
    javaScanned: true,
    findJava: vi.fn().mockResolvedValue(undefined),
    result, live: result.profiles, restored: false, inspectingId: null,
    selectedDir: result.directory,
    scanning: false,
    building: false,
    importBusy: false, importTask: idleTask(), importResult: null, importError: null, importArchivePath: null,
    importInstance: { status: "idle" },
    taskWarnings: [], taskWarningSeen: [], taskWarningDetails: {},
    buildError: null,
    buildFailureDir: null,
    buildFailureAttempt: null,
    buildResult: null,
    buildTask: idleTask(),
    scanTask: idleTask(),
    startBuild, runScan, cancel: cancelScan, patchConfig: 原始配置保存,
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("任务中断确认", () => {
  it("安装失败后能打开该批次及安装日志，不从错误文本猜路径", async () => {
    const outDir = "D:/data/输出/服务端/批次-1";
    const installLog = `${outDir}/服务端/官方加载器安装日志.txt`;
    const open = vi.fn().mockResolvedValue(true);
    useApp.setState({ ...原始任务, openPathSafe: open });
    vi.mocked(api.startBuild).mockRejectedValueOnce({ message: "证书链异常", out_dir: outDir, install_log: installLog });
    await act(async () => { await useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false }); });
    expect(useApp.getState().buildTask.error).toBe("证书链异常");
    await renderBuild();
    fireEvent.click(screen.getByRole("button", { name: t("build.openBatch") }));
    fireEvent.click(screen.getByRole("button", { name: t("build.openInstallLog") }));
    expect(open.mock.calls).toEqual([[outDir], [installLog]]);
    expect(vi.mocked(api.startBuild).mock.calls[0]![0]).not.toHaveProperty("out_dir");
  });
  it("启动前阻止的结构化观察可从生成错误直接打开", async () => {
    const open = vi.fn().mockResolvedValue(true);
    useApp.setState({ ...原始任务, openPathSafe: open });
    const receipt = { attempt_id: "启动前检查夹具", phase: "configuration", duration_ms: 590, termination_reason: "exited-before-ready", log_path: "", observation_path: "D:/输出/真实观察.json" };
    vi.mocked(api.startBuild).mockRejectedValueOnce({ message: "未启动 Java", out_dir: "D:/输出", launch_attempt: receipt });
    await act(async () => { await useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: true, checkLaunch: true, zipAfter: false, serverIcon: null, acceptEula: true, acceptJavaRisk: false }); });
    expect(useApp.getState().buildFailureAttempt).toBe(receipt);
    expect(useApp.getState().buildResult).toBeNull();
    await renderBuild();
    fireEvent.click(screen.getByRole("button", { name: receipt.attempt_id }));
    expect(open).toHaveBeenCalledExactlyOnceWith(receipt.observation_path);
  });
  it.each([true, false])("启动业务失败保留诊断但不显示成功，且必须确认（诊断=%s）", async (有诊断) => {
    useApp.setState({ ...原始任务, patchConfig: vi.fn(async () => {}) });
    const 诊断 = { kind: "missing-dependency", title: "缺少前置模组", summary: "缺少依赖 示例库", advice: "补齐前置模组后重新生成。", highlights: ["Missing dependency 示例库"], mods: ["示例库"], log_text: "Missing dependency 示例库", log_path: "D:/输出/启动验证日志.txt" };
    const 结果 = { run_id: 1, out_dir: "D:/输出", zip_path: null, copied_mods: 1, copied_configs: 1, warnings: ["开服检测失败：缺少依赖 示例库"], launch_verified: false, launch_log: 诊断.log_path, launch_failed: true, diagnosis: 有诊断 ? 诊断 : null };
    vi.mocked(api.startBuild).mockResolvedValueOnce(结果);
    await act(async () => { await useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: true, checkLaunch: true, zipAfter: false, serverIcon: null, acceptEula: true, acceptJavaRisk: false }); });
    expect(useApp.getState().buildResult).toBe(结果);
    expect(useApp.getState().building).toBe(false);
    expect(useApp.getState().buildTask.status).toBe("failed");
    expect(useApp.getState().buildStageText).toBe(t("build.launchVerifiedFailed"));
    render(<TaskWarningDialog />);
    const 弹窗 = screen.getByRole("alertdialog");
    expect(弹窗.textContent).toContain(有诊断 ? 诊断.summary : t("build.launchVerifiedFailed"));
    expect(弹窗.textContent).toContain(诊断.log_path);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("alertdialog")).not.toBeNull();
    fireEvent.click(within(弹窗).getByRole("button", { name: "确认" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
  it("普通扫描取消和重扫失败均排队确认，遮罩、ESC 与焦点不能绕过", async () => {
    useApp.setState({ ...原始任务, config: { ...useApp.getState().config!, recheck: { enabled: false } } as Config, resetClassifyLog: vi.fn(async () => {}), refreshClassifyLog: vi.fn(async () => {}) });
    vi.mocked(api.startScan).mockResolvedValueOnce(scan(0, { cancelled: true }));
    await act(async () => { await useApp.getState().runScan(); });
    useApp.setState({ result: scan(1), live: scan(1).profiles });
    vi.mocked(api.startScan).mockRejectedValueOnce(new Error("重扫故障"));
    await act(async () => { await useApp.getState().recheckPending(); });
    render(<><button>其他操作</button><TaskWarningDialog /></>);
    expect(useApp.getState().taskWarnings).toHaveLength(2);
    let 弹窗 = screen.getByRole("alertdialog");
    expect(弹窗.textContent).toContain("操作已停止");
    expect(弹窗.contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.click(弹窗.parentElement!);
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    screen.getByText("其他操作").focus();
    expect(弹窗.contains(document.activeElement)).toBe(true);
    fireEvent.click(within(弹窗).getByRole("button", { name: "确认" }));
    弹窗 = screen.getByRole("alertdialog");
    expect(弹窗.textContent).toContain("重扫故障");
    fireEvent.click(within(弹窗).getByRole("button", { name: "确认" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("普通扫描失败与局部重扫取消均产生确认提醒", async () => {
    useApp.setState({ ...原始任务, config: { ...useApp.getState().config!, recheck: { enabled: false } } as Config, resetClassifyLog: vi.fn(async () => {}), refreshClassifyLog: vi.fn(async () => {}) });
    vi.mocked(api.startScan).mockRejectedValueOnce(new Error("扫描故障"));
    await act(async () => { await useApp.getState().runScan(); });
    useApp.setState({ result: scan(1), live: scan(1).profiles });
    vi.mocked(api.startScan).mockResolvedValueOnce(scan(1, { cancelled: true, partial: true }));
    await act(async () => { await useApp.getState().recheckPending(); });
    expect(useApp.getState().taskWarnings.map((w) => w.detail)).toEqual([expect.stringContaining("扫描故障"), "操作已停止。"]);
  });

  it("生成失败事件中的明确取消语句立即显示取消", async () => {
    useApp.setState({ ...原始任务 });
    let event!: (p: never) => void;
    let reject!: (error: Error) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(async (callback) => { event = callback as (p: never) => void; return () => {}; });
    vi.mocked(api.startBuild).mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
    const task = useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false });
    await waitFor(() => expect(reject).toBeDefined());
    act(() => event({ run_id: 100, stage: { kind: "failed", error: "复制存档已取消；部分 World 保留", retryable: false, stage_label: "复制存档", cancelled: true } } as never));
    expect(useApp.getState().buildTask.status).toBe("cancelled");
    expect(useApp.getState().taskWarnings.at(-1)?.outcome).toBe("cancelled");
    await act(async () => { reject(new Error("复制存档已取消；部分 World 保留")); await task; });
  });

  it("生成进度终态事件只显示收尾，迟到阶段不回退，命令成功后才完成", async () => {
    useApp.setState({ ...原始任务 });
    let event!: Parameters<typeof api.onBuildProgress>[0];
    let finish!: (value: Awaited<ReturnType<typeof api.startBuild>>) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(async (callback) => { event = callback; return () => {}; });
    vi.mocked(api.startBuild).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const task = useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false });
    await waitFor(() => expect(finish).toBeDefined());
    const run_id = ++构建事件序号;
    act(() => event({ run_id, stage: { kind: "download-installer", done: 2, total: 4, url: "" } }));
    expect(useApp.getState().buildTask).toMatchObject({ percent: 50, progressLabel: t("bstage.progress.download") });
    act(() => event({ run_id, stage: { kind: "advisory", message: "附加提示" } }));
    expect(useApp.getState().buildTask.percent).toBe(50);
    act(() => event({ run_id, stage: { kind: "done", out_dir: "D:/保存", zip: null } }));
    act(() => event({ run_id, stage: { kind: "copy-mods", done: 1, total: 2 } }));
    expect(useApp.getState().buildTask).toMatchObject({ status: "running", stage: t("build.guide.finishing"), percent: null });
    expect(useApp.getState().building).toBe(true);
    await act(async () => {
      finish({ run_id, out_dir: "D:/保存", copied_mods: 2, copied_configs: 1, warnings: [], zip_path: null,
        launch_verified: false, launch_failed: false, launch_log: null, diagnosis: null });
      await task;
    });
    expect(useApp.getState().buildTask).toMatchObject({ status: "success", percent: 100 });
  });

  it("关闭确认或保存期间迟到的预检不能启动新构建", async () => {
    useApp.setState({ ...原始任务 });
    setAppClosing(true);
    try {
      await useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false });
      expect(api.startBuild).not.toHaveBeenCalled();
      expect(useApp.getState().building).toBe(false);
    } finally { setAppClosing(false); }
  });

  it("生成监听建立前停止，不调用后端生成或取消", async () => {
    useApp.setState({ ...原始任务 });
    let ready!: (unlisten: () => void) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(() => new Promise((resolve) => { ready = resolve; }));
    const task = useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false });
    await waitFor(() => expect(ready).toBeDefined());
    await act(async () => { await useApp.getState().cancelBuild(); });
    expect(useApp.getState().buildTask.status).toBe("cancelling");
    ready(() => {});
    await act(async () => { await task; });
    expect(api.startBuild).not.toHaveBeenCalled();
    expect(api.cancelBuild).not.toHaveBeenCalled();
    expect(useApp.getState().buildTask.status).toBe("cancelled");
  });

  it("生成请求发出后等待启动事件才发送取消", async () => {
    useApp.setState({ ...原始任务 });
    let event!: (p: never) => void;
    let reject!: (error: Error) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(async (callback) => { event = callback as (p: never) => void; return () => {}; });
    vi.mocked(api.startBuild).mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
    const task = useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false });
    await waitFor(() => expect(reject).toBeDefined());
    await act(async () => { await useApp.getState().cancelBuild(); });
    expect(api.cancelBuild).not.toHaveBeenCalled();
    const run_id = ++构建事件序号;
    act(() => { event({ run_id, stage: { kind: "precheck", message: "检查输入目录" } } as never); });
    await waitFor(() => expect(api.cancelBuild).toHaveBeenCalledTimes(1));
    act(() => { event({ run_id, stage: { kind: "failed", error: "构建已取消", retryable: false, stage_label: "停止", cancelled: true } } as never); });
    await act(async () => { reject(new Error("构建已取消")); await task; });
    expect(useApp.getState().buildTask.status).toBe("cancelled");
  });

  it("生成停止 IPC 失败需要确认并保留运行状态", async () => {
    useApp.setState({ ...原始任务 });
    let event!: (p: never) => void;
    let finish!: (value: never) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(async (callback) => { event = callback as (p: never) => void; return () => {}; });
    vi.mocked(api.cancelBuild).mockRejectedValueOnce(new Error("停止请求失败"));
    vi.mocked(api.startBuild).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const task = useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false });
    await waitFor(() => expect(finish).toBeDefined());
    const run_id = ++构建事件序号;
    act(() => { event({ run_id, stage: { kind: "precheck", message: "检查输入目录" } } as never); });
    useApp.setState({ buildTask: { ...useApp.getState().buildTask, status: "running" }, taskWarnings: [] });
    await act(async () => { await useApp.getState().cancelBuild(); });
    expect(useApp.getState().buildTask.status).toBe("running");
    expect(useApp.getState().taskWarnings.at(-1)).toMatchObject({ outcome: "cancelFailed", detail: expect.stringContaining("停止请求失败") });
    await act(async () => { finish({ run_id, copied_mods: 1 } as never); await task; });
  });

  it.each([
    "存档预检查已取消", "复制存档已取消；部分 World 保留，请检查。", "打包已取消。", "打包失败：打包已取消。；已生成的文件保留在：D:/暂存",
    "安装已取消，Java 安装器进程已被终止。", "已取消启动验证。日志：D:/日志",
    "已取消获取Fabric 加载器版本列表。", "提示文字已变化但结局仍为取消",
  ])("结构化取消事件与文案 %s 无关", async (detail) => {
    useApp.setState({ ...原始任务 });
    let event!: (p: never) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(async (callback) => { event = callback as (p: never) => void; return () => {}; });
    vi.mocked(api.startBuild).mockImplementationOnce(async () => {
      event({ run_id: ++构建事件序号, stage: { kind: "failed", error: detail, stage_label: "停止", retryable: false, cancelled: true } } as never);
      throw new Error(detail);
    });
    await act(async () => { await useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false }); });
    expect(useApp.getState().buildTask.status).toBe("cancelled");
    expect(useApp.getState().taskWarnings.at(-1)).toMatchObject({ outcome: "cancelled", detail });
  });

  it.each(["取消请求失败", "安装失败：操作已取消选项不受支持", "安装已取消但磁盘写入失败", "构建已取消"])("结构化失败不因文案 %s 误显示取消", async (detail) => {
    useApp.setState({ ...原始任务 });
    let event!: (p: never) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(async (callback) => { event = callback as (p: never) => void; return () => {}; });
    vi.mocked(api.startBuild).mockImplementationOnce(async () => {
      event({ run_id: ++构建事件序号, stage: { kind: "failed", error: detail, stage_label: "处理", retryable: true, cancelled: false } } as never);
      throw new Error(detail);
    });
    await act(async () => { await useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false }); });
    expect(useApp.getState().buildTask.status).toBe("failed");
    expect(useApp.getState().taskWarnings.at(-1)).toMatchObject({ outcome: "failed", detail });
  });

  it("生成取消以命令错误返回时提示输出可能不完整", async () => {
    useApp.setState({ ...原始任务 });
    vi.mocked(api.startBuild).mockRejectedValueOnce(new Error("已取消"));
    await act(async () => { await useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false }); });
    render(<TaskWarningDialog />);
    expect(screen.getByRole("alertdialog").textContent).toContain("输出目录中的文件可能不完整");
    expect(screen.getByRole("alertdialog").textContent).toContain("已取消");
  });

  it("生成失败事件立即提示且重复事件与命令拒绝不重复弹窗", async () => {
    useApp.setState({ ...原始任务 });
    let 事件!: (p: never) => void;
    let 拒绝!: (reason: Error) => void;
    vi.mocked(api.onBuildProgress).mockImplementationOnce(async (callback) => { 事件 = callback as (p: never) => void; return () => {}; });
    vi.mocked(api.startBuild).mockImplementationOnce(() => new Promise((_, reject) => { 拒绝 = reject; }));
    const 任务 = useApp.getState().startBuild({ clientRoot: "D:/实例", javaPath: "java", copyDirs: [], verifyLaunch: false, checkLaunch: false, zipAfter: false, serverIcon: null, acceptEula: false, acceptJavaRisk: false });
    await waitFor(() => expect(事件).toBeDefined());
    const 失败 = { run_id: ++构建事件序号, stage: { kind: "failed", error: "安装失败", retryable: true, stage_label: "安装" } } as never;
    act(() => { 事件(失败); 事件(失败); });
    render(<TaskWarningDialog />);
    expect(screen.getByRole("alertdialog").textContent).toContain("可能不完整");
    fireEvent.click(screen.getByRole("button", { name: "确认" }));
    await act(async () => { 拒绝(new Error("安装失败；临时文件保留在：D:/暂存")); await 任务; });
    expect(useApp.getState().taskWarnings).toHaveLength(1);
    expect(screen.getByRole("alertdialog").textContent).toContain("D:/暂存");
    fireEvent.click(screen.getByRole("button", { name: "确认" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    act(() => { 事件(失败); });
    expect(useApp.getState().taskWarnings).toHaveLength(0);
  });
});

describe("结果页扫描完成语义", () => {
  it("取消后的部分结果不显示分类完成", () => {
    useApp.setState({ result: scan(0, { cancelled: true }) });
    render(<Results />);
    expect(screen.getByRole("status").textContent).toBe(t("results.status.cancelled", { total: 1, seconds: "0.0" }));
    expect(screen.getByRole("status").textContent).not.toContain(t("results.status.complete", { total: 1, seconds: "0.0" }));
  });

  it("真正完成的新扫描仍显示分类完成", () => {
    render(<Results />);
    expect(screen.getByRole("status").textContent).toBe(t("results.status.complete", { total: 1, seconds: "0.0" }));
  });
});

describe("客户端存档选择", () => {
  it("按原样选择中文和特殊字符，切换步骤后继续保留并传给生成", async () => {
    const name = "我的世界 & #1 🌍";
    vi.mocked(listClientWorlds).mockResolvedValueOnce({ names: [name], warnings: [] });
    await renderBuild();
    await waitFor(() => expect(listClientWorlds).toHaveBeenCalledWith("D:/实例"));
    fireEvent.click(stageButton(t("build.section.options")));
    const select = await screen.findByRole("combobox", { name: t("build.world.label") }) as HTMLSelectElement;
    await waitFor(() => expect(within(select).getByRole("option", { name })).toBeTruthy());
    select.focus();
    expect(document.activeElement).toBe(select);
    fireEvent.change(select, { target: { value: "1" } });
    fireEvent.click(stageButton(t("build.section.java")));
    fireEvent.click(stageButton(t("build.section.options")));
    expect(select.value).toBe("1");
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ worldName: name })));
  });

  it("切换实例清空选择且丢弃旧请求，即使旧请求最后返回", async () => {
    let finishOld!: (value: { names: string[]; warnings: string[] }) => void;
    vi.mocked(listClientWorlds).mockImplementation((clientRoot) => clientRoot === "D:/实例"
      ? new Promise((resolve) => { finishOld = resolve; })
      : Promise.resolve({ names: ["新世界"], warnings: [] }));
    await renderBuild();
    const original = useApp.getState().clientInstance!;
    await update({ clientInstance: { ...original, root: "D:/新实例" } });
    await waitFor(() => expect(listClientWorlds).toHaveBeenCalledWith("D:/新实例"));
    await act(async () => { finishOld({ names: ["旧世界"], warnings: [] }); });
    await update({ clientInstance: { ...original, root: "D:/新实例" }, result: scan(0, { directory: "D:/新实例/mods" }), selectedDir: "D:/新实例/mods" });
    fireEvent.click(stageButton(t("build.section.options")));
    const select = screen.getByRole("combobox", { name: t("build.world.label") }) as HTMLSelectElement;
    expect(select.value).toBe("");
    expect(within(select).getByRole("option", { name: "新世界" })).toBeTruthy();
    expect(within(select).queryByRole("option", { name: "旧世界" })).toBeNull();
  });

  it("已选存档在实例切换后清空，即使新实例存在同名存档", async () => {
    vi.mocked(listClientWorlds).mockResolvedValue({ names: ["共同存档"], warnings: [] });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const select = screen.getByRole("combobox", { name: t("build.world.label") }) as HTMLSelectElement;
    await waitFor(() => expect(within(select).getByRole("option", { name: "共同存档" })).toBeTruthy());
    fireEvent.change(select, { target: { value: "1" } });
    const original = useApp.getState().clientInstance!;
    await update({ clientInstance: { ...original, root: "D:/另一个实例" }, result: scan(0, { directory: "D:/另一个实例/mods" }), selectedDir: "D:/另一个实例/mods" });
    await waitFor(() => expect(listClientWorlds).toHaveBeenCalledWith("D:/另一个实例"));
    fireEvent.click(stageButton(t("build.section.options")));
    const newSelect = screen.getByRole("combobox", { name: t("build.world.label") }) as HTMLSelectElement;
    await waitFor(() => expect(within(newSelect).getByRole("option", { name: "共同存档" })).toBeTruthy());
    expect(newSelect.value).toBe("");
  });

  it("显示单项读取故障并在重试后保留可用存档", async () => {
    vi.mocked(listClientWorlds).mockResolvedValueOnce({ names: ["正常世界"], warnings: ["无法读取占用世界"] })
      .mockResolvedValueOnce({ names: ["正常世界", "已解锁世界"], warnings: [] });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    expect(await screen.findByText("无法读取占用世界")).toBeTruthy();
    expect(screen.queryByText(t("build.world.empty"))).toBeNull();
    const select = screen.getByRole("combobox", { name: t("build.world.label") });
    expect(within(select).getByRole("option", { name: "正常世界" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t("build.world.retry") }));
    expect(await within(select).findByRole("option", { name: "已解锁世界" })).toBeTruthy();
    expect(screen.queryByText("无法读取占用世界")).toBeNull();
  });

  it("查询失败允许不选存档继续生成", async () => {
    vi.mocked(listClientWorlds).mockRejectedValueOnce(new Error("读取失败"));
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    expect(await screen.findByText(/读取存档失败/)).toBeTruthy();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ worldName: null })));
  });

  it("选择单个存档时排除 saves，取消选择恢复原目录选择", async () => {
    vi.mocked(listClientWorlds).mockResolvedValueOnce({ names: ["生存"], warnings: [] });
    const instance = useApp.getState().clientInstance!;
    useApp.setState({ clientInstance: { ...instance, dirs: [{ name: "saves", path: "D:/实例/saves", file_count: 1, bytes: 1, recommended: true, loader_managed: false }] } });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const select = screen.getByRole("combobox", { name: t("build.world.label") }) as HTMLSelectElement;
    await waitFor(() => expect(within(select).getByRole("option", { name: "生存" })).toBeTruthy());
    const saves = screen.getByRole("checkbox", { name: /saves/ }) as HTMLButtonElement;
    expect(saves.getAttribute("aria-checked")).toBe("true");
    fireEvent.change(select, { target: { value: "1" } });
    expect(saves.disabled).toBe(true);
    expect(saves.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText(t("build.world.savesExcluded"))).toBeTruthy();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ worldName: "生存", copyDirs: [] })));
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.change(select, { target: { value: "" } });
    expect(saves.disabled).toBe(false);
    expect(saves.getAttribute("aria-checked")).toBe("true");
  });
});

describe("生成服务端异步动作回归", () => {
  it.each(["D:/其他实例/mods", ""]) ("共享目录为%s时本流程恢复当前实例再扫描", async (directory) => {
    useApp.setState({ selectedDir: directory, result: null });
    runScan.mockImplementationOnce(async () => {
      expect(useApp.getState().selectedDir.replace(/\\/g, "/")).toBe("D:/实例/mods");
    });
    await renderBuild();
    const run = screen.getByRole("button", { name: t("build.classify.run") }) as HTMLButtonElement;
    expect(run.disabled).toBe(false);
    fireEvent.click(run);
    await waitFor(() => expect(runScan).toHaveBeenCalledOnce());
  });

  it("共享目录不匹配时不显示可生成或其他实例的待确认决策", async () => {
    useApp.setState({ selectedDir: "D:/其他实例/mods", result: scan(1, { directory: "D:/其他实例/mods" }) });
    await renderBuild();
    expect(stageButton(t("build.section.generate")).disabled).toBe(true);
    expect(screen.queryByRole("checkbox", { name: /保留这/ })).toBeNull();
    expect(screen.queryByTestId("分类结果表")).toBeNull();
  });

  it("待确认决策位于嵌入表格之前，不藏在长表格后面", async () => {
    useApp.setState({ result: scan(1) });
    await renderBuild();
    const accept = screen.getByRole("checkbox", { name: /保留这/ });
    const table = screen.getByTestId("分类结果表");
    expect(accept.compareDocumentPosition(table) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("依赖预检等待中更改打包选项会作废旧生成请求", async () => {
    let finish!: (value: Awaited<ReturnType<typeof api.preflightDependencies>>) => void;
    vi.mocked(api.preflightDependencies).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await renderBuild();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    expect(generateButton().disabled).toBe(true);
    await waitFor(() => expect(finish).toBeDefined());
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.click(screen.getByRole("switch", { name: t("build.zipOnly") }));
    await act(async () => { finish({ token: "旧令牌", findings: [], checked_mods: 1 }); });
    expect(startBuild).not.toHaveBeenCalled();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ zipOnly: true })));
  });

  it("计划反映实际生成选项，配置变化会刷新计划", async () => {
    const instance = useApp.getState().clientInstance!;
    const config = useApp.getState().config!;
    useApp.setState({
      clientInstance: { ...instance, dirs: [{ name: "kubejs", path: "D:/实例/kubejs", file_count: 2, bytes: 2, recommended: true, loader_managed: false }] },
      config: { ...config, server: { ...config.server, installer_mirror: false, zip_after: true, verify_launch: true } },
    });
    await renderBuild();
    expandGenerate();
    const plan = within(screen.getByRole("region", { name: t("build.plan.title") }));
    expect(plan.getByText("Fabric · 0.16.0")).toBeTruthy();
    expect(plan.getByText("Java 17.0.1")).toBeTruthy();
    expect(plan.getByText(t("build.plan.directoryAndZip"))).toBeTruthy();
    expect(plan.getByText(t("build.plan.officialOnly"))).toBeTruthy();
    expect(plan.getByText(t("build.plan.willNotLaunch"))).toBeTruthy();
    expect(plan.queryByText(t("build.plan.usesFormalListening"))).toBeNull();
    expect(plan.getByText("kubejs")).toBeTruthy();
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.click(screen.getByRole("switch", { name: t("build.zipOnly") }));
    fireEvent.click(screen.getByRole("switch", { name: t("build.acceptEula") }));
    expandGenerate();
    expect(plan.getByText(t("build.plan.zipOnly"))).toBeTruthy();
    expect(plan.getByText(t("build.verifyLaunch"))).toBeTruthy();
    expect(plan.getByText(t("build.plan.usesFormalListening"))).toBeTruthy();
    fireEvent.click(generateButton());
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ copyDirs: ["kubejs"], zipAfter: true, zipOnly: true, verifyLaunch: true, acceptEula: true })));
  });

  it("安装网络检测用实际版本，仅按需发起且不阻断生成", async () => {
    const instance = useApp.getState().clientInstance!;
    useApp.setState({ clientInstance: { ...instance, game_version: " 1.20.1 ", loader_version: " 0.16.0 " } });
    let finish!: (value: Awaited<ReturnType<typeof api.checkInstallNetwork>>) => void;
    vi.mocked(api.checkInstallNetwork).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await renderBuild();
    expandGenerate();
    expect(api.checkInstallNetwork).not.toHaveBeenCalled();
    const optional = screen.getByText(t("build.guide.network")).closest("details")!;
    expect(optional.open).toBe(false);
    fireEvent.click(within(optional).getByText(t("build.guide.network")));
    const button = screen.getByRole("button", { name: t("build.installCheck.action") });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(api.checkInstallNetwork).toHaveBeenCalledExactlyOnceWith("fabric", "1.20.1", "0.16.0");
    fireEvent.click(generateButton());
    await waitFor(() => expect(startBuild).toHaveBeenCalledOnce());
    await act(async () => { finish({ loader_version: "0.16.0", artifact_url: "https://meta.fabricmc.net/" }); });
    expect(screen.getByText(t("build.installCheck.ok", { version: "0.16.0", url: "https://meta.fabricmc.net/" }))).toBeTruthy();
  });

  it("同一实例的加载器版本变化或离开生成步骤后，忽略旧探活回执，当前错误可以重试", async () => {
    const finishes: Array<(value: Awaited<ReturnType<typeof api.checkInstallNetwork>>) => void> = [];
    vi.mocked(api.checkInstallNetwork)
      .mockImplementationOnce(() => new Promise((resolve) => { finishes.push(resolve); }))
      .mockImplementationOnce(() => new Promise((resolve) => { finishes.push(resolve); }))
      .mockRejectedValueOnce({ message: "无法连接 NeoForge 官方端点" });
    await renderBuild();
    const check = () => {
      const summary = screen.getByText(t("build.guide.network"));
      if (!summary.closest("details")?.open) fireEvent.click(summary);
      fireEvent.click(screen.getByRole("button", { name: t("build.installCheck.action") }));
    };
    expandGenerate();
    check();
    const old = useApp.getState().clientInstance!;
    await update({ clientInstance: { ...old, loader_version: "0.17.0" } });
    check();
    fireEvent.click(stageButton(t("build.section.options")));
    await act(async () => { finishes[0]!({ loader_version: "旧版本", artifact_url: "https://meta.fabricmc.net/" }); });
    await act(async () => { finishes[1]!({ loader_version: "离开后才返回的版本", artifact_url: "https://meta.fabricmc.net/" }); });
    expandGenerate();
    expect(screen.queryByText(/旧版本|离开后才返回的版本/)).toBeNull();
    check();
    expect(await screen.findByText(t("build.installCheck.error", { detail: "无法连接 NeoForge 官方端点" }))).toBeTruthy();
    check();
    expect(await screen.findByText(/官方校验端点可用/)).toBeTruthy();
  });

  it("生成前预检未结束时重复点击只检查一次，失败后能重新点击", async () => {
    let reject!: (reason: Error) => void;
    vi.mocked(api.preflightDependencies).mockImplementationOnce(() => new Promise((_resolve, fail) => { reject = fail; }));
    await renderBuild();
    expandGenerate();
    const start = generateButton();
    fireEvent.click(start);
    fireEvent.click(start);
    await waitFor(() => expect(api.preflightDependencies).toHaveBeenCalledOnce());
    expect(screen.getByText(t("build.guide.checkingDependencies")).getAttribute("role")).toBe("status");
    await act(async () => { reject(new Error("预检失败")); });
    expect(screen.getByRole("alert").textContent).toContain("预检失败");
    expect(start.disabled).toBe(false);
    expect(startBuild).not.toHaveBeenCalled();
    fireEvent.click(start);
    await waitFor(() => expect(startBuild).toHaveBeenCalledOnce());
  });

  it("仅开服检测也按实际启动行为显示失败，页面重进不误称未开启验证", async () => {
    const { unmount } = await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.click(screen.getByRole("switch", { name: t("build.acceptEula") }));
    fireEvent.click(screen.getByRole("switch", { name: t("build.checkLaunch") }));
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ verifyLaunch: false, checkLaunch: true })));
    await update({ buildResult: {
      run_id: 1, out_dir: "D:/输出", zip_path: null, copied_mods: 1, copied_configs: 0,
      warnings: [], launch_verified: false, launch_failed: true, launch_log: null, diagnosis: null,
    } });
    expect(screen.getByText(t("build.launchVerifiedFailed"))).toBeTruthy();
    expect(screen.queryByText(t("build.launchVerifiedSkipped"))).toBeNull();
    unmount();
    await renderBuild();
    expect(screen.getByText(t("build.launchVerifiedFailed"))).toBeTruthy();
    expect(screen.queryByText(t("build.launchVerifiedSkipped"))).toBeNull();
  });

  it.each([0, 2])("生成结果按后端回执显示待确认文件数 %i", async (count) => {
    useApp.setState({ buildResult: {
      run_id: 1, out_dir: "D:/输出", zip_path: null, copied_mods: 3, copied_configs: 0,
      included_unresolved: count, warnings: [], launch_verified: false, launch_failed: false,
      launch_log: null, diagnosis: null,
    } });
    await renderBuild();
    expect(screen.getByText(count ? t("build.pendingIncluded", { count }) : t("build.pendingNone"))).toBeTruthy();
  });

  it("先呈现交付和失败原因，诊断与逐轮记录可展开，关闭诊断后可重开", async () => {
    const 打开 = vi.fn(async () => true);
    useApp.setState({ openPathSafe: 打开, buildResult: {
      run_id: 1, out_dir: "D:/输出", zip_path: null, copied_mods: 1, copied_configs: 0,
      warnings: [], launch_verified: false, launch_failed: true, launch_log: "D:/输出/日志.txt",
      diagnosis: { kind: "WrongJava", title: "运行时不符", summary: "服务端无法使用该运行时", advice: "核对版本", highlights: [], mods: [], log_text: "完整诊断日志", log_path: "D:/输出/日志.txt" },
      launch_attempts: [{ attempt_id: "本轮启动记录", phase: "verification", duration_ms: 20, exit_code: 1,
        termination_reason: "exited-before-ready", log_truncated: false, observation_path: "D:/输出/本轮.json",
        reached_done: false, eula_generated: true, properties_generated: true, forced_stop: false,
        log_path: "D:/输出/本轮日志.txt", failure: "未就绪退出" }],
    } });
    await renderBuild();
    const result = screen.getByRole("region", { name: t("build.section.done") });
    const diagnosisToggle = screen.getByText(t("diag.openDiagnosis"), { selector: "summary" });
    const attemptsToggle = screen.getByText(t("launchAttempts.title"), { selector: "summary" });
    expect(result.compareDocumentPosition(diagnosisToggle) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(result.compareDocumentPosition(attemptsToggle) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(result).getByText("服务端无法使用该运行时")).toBeTruthy();
    expect(within(result).getAllByText("D:/输出/日志.txt")).toHaveLength(1);
    expect(diagnosisToggle.closest("details")?.open).toBe(false);
    expect(attemptsToggle.closest("details")?.open).toBe(false);
    fireEvent.click(diagnosisToggle);
    fireEvent.click(screen.getByRole("button", { name: t("diag.dismiss") }));
    expect(document.activeElement).toBe(diagnosisToggle);
    expect(diagnosisToggle.closest("details")?.open).toBe(false);
    fireEvent.click(diagnosisToggle);
    expect(screen.getByRole("heading", { name: t("diag.title") })).toBeTruthy();
    fireEvent.click(attemptsToggle);
    fireEvent.click(screen.getByRole("button", { name: "本轮启动记录" }));
    expect(打开).toHaveBeenCalledWith("D:/输出/本轮日志.txt");
  });

  it("旧回执继续显示未验证，当前表单选择验证不会改写本轮结论", async () => {
    const config = useApp.getState().config!;
    useApp.setState({ config: { ...config, server: { ...config.server, verify_launch: true } }, buildResult: {
      run_id: 1, out_dir: "D:/输出", zip_path: null, copied_mods: 1, copied_configs: 0,
      warnings: [], launch_verified: false, launch_failed: false, launch_log: null, diagnosis: null,
    } });
    await renderBuild();
    fireEvent.click(screen.getByRole("switch", { name: t("build.acceptEula") }));
    expect(screen.getByRole("switch", { name: t("build.verifyLaunch") }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(t("build.launchVerifiedSkipped"))).toBeTruthy();
    expect(screen.queryByText(t("build.launchVerifiedFailed"))).toBeNull();
  });

  it("正在编辑时新回执不改变焦点和滚动；下一个新回执可落到交付标题", async () => {
    const receipt = { run_id: 1, out_dir: "D:/输出", zip_path: null, copied_mods: 1, copied_configs: 0,
      warnings: [], launch_verified: false, launch_failed: false, launch_log: null, diagnosis: null };
    const workspace = (active: boolean) => <WorkspaceActiveContext.Provider value={active}><Build /></WorkspaceActiveContext.Provider>;
    const page = render(workspace(true));
    const focused = screen.getByRole("switch", { name: t("build.acceptEula") });
    focused.focus();
    await update({ buildResult: receipt });
    expect(document.activeElement).toBe(focused);
    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled();
    focused.blur();
    await update({ buildResult: { ...receipt, run_id: 2 } });
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: t("build.doneTitle") }));
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledOnce();
    page.rerender(workspace(false));
    page.rerender(workspace(true));
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledOnce();
  });

  it("依赖预检失败显示错误并允许恢复，不留下未处理拒绝", async () => {
    const notify = { ...useApp.getState().notify, error: vi.fn() };
    useApp.setState({ notify });
    vi.mocked(api.preflightDependencies).mockRejectedValueOnce(new Error("依赖预检不可用"));
    await renderBuild();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(notify.error).toHaveBeenCalledWith(expect.stringContaining("依赖预检不可用")));
    expect(generateButton().disabled).toBe(false);
    expect(startBuild).not.toHaveBeenCalled();
  });

  it.each(["Java", "图标"]) ("%s文件对话框失败会显示错误", async (kind) => {
    const notify = { ...useApp.getState().notify, error: vi.fn() };
    useApp.setState({ notify });
    vi.mocked(open).mockRejectedValueOnce(new Error(`${kind}选择失败`));
    await renderBuild();
    if (kind === "Java") {
      fireEvent.click(stageButton(t("build.section.java")));
      fireEvent.click(screen.getByRole("button", { name: t("build.pickJavaManually") }));
    } else {
      fireEvent.click(stageButton(t("build.section.options")));
      const panel = screen.getByRole("region", { name: t("build.section.options") });
      fireEvent.click(within(panel).getAllByRole("button", { name: t("common.browse") })[0]!);
    }
    await waitFor(() => expect(notify.error).toHaveBeenCalledWith(expect.stringContaining(`${kind}选择失败`)));
  });
});

describe("生成服务端的线性流程", () => {
  it("生成选项仅有一个继续入口，确认后聚焦生成标题，回看仍保留完成状态", async () => {
    await renderBuild();
    const options = stageButton(t("build.section.options"));
    expect(options.dataset.state).toBe("current");
    expect(stageButton(t("build.section.generate")).dataset.state).toBe("pending");
    const next = screen.getAllByRole("button", { name: t("build.nextGenerate") });
    expect(next).toHaveLength(1);
    expect(next[0]?.closest("footer")).toBeTruthy();
    fireEvent.click(next[0]!);
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: t("build.section.generate") }));
    expect(startBuild).not.toHaveBeenCalled();
    fireEvent.click(options);
    expect(options.dataset.state).toBe("done");
    expect(stageButton(t("build.section.generate")).dataset.state).toBe("current");
  });

  it("运行中只在进度区提供一个停止入口，取消后等待真实收尾", async () => {
    const cancelBuild = vi.fn(async () => {});
    useApp.setState({ cancelBuild, building: true, buildTask: { ...idleTask(), status: "running", stage: "正在核对模组文件", percent: 2 } });
    await renderBuild();
    expandGenerate();
    const stop = screen.getAllByRole("button", { name: t("build.stop") });
    expect(stop).toHaveLength(1);
    expect(screen.getByText("正在核对模组文件").closest('[data-task-state="running"]')).toBeTruthy();
    fireEvent.click(stop[0]!);
    expect(cancelBuild).toHaveBeenCalledOnce();
    await update({ buildTask: { ...idleTask(), status: "cancelled" } });
    expect(screen.getByText(t("build.guide.finishing"))).toBeTruthy();
    expect(screen.queryByRole("button", { name: t("build.start") })).toBeNull();
  });

  it("生成进度变化只刷新任务条，不重渲染生成选项", async () => {
    const running = { ...idleTask(), status: "running" as const, stage: "校验模组", percent: null };
    useApp.setState({ building: true, buildTask: running });
    await renderBuild();
    expect(生成选项渲染).toHaveBeenCalled();
    生成选项渲染.mockClear();
    await update({ buildTask: { ...running, stage: "复制模组", progressLabel: "模组复制进度", percent: 50 } });
    expect(screen.getByRole("progressbar", { name: "模组复制进度" }).getAttribute("aria-valuenow")).toBe("50");
    expect(生成选项渲染).not.toHaveBeenCalled();
    const config = useApp.getState().config!;
    await update({ config: { ...config, ui: { ...config.ui } } });
    expect(生成选项渲染).not.toHaveBeenCalled();
  });

  it("生成结果的可选路径与操作分组，未运行的验证不会显示为失败", async () => {
    const openPathSafe = vi.fn(async () => true);
    const out_dir = "D:/输出/中文实例";
    const zip_path = `${out_dir}/服务端.zip`;
    useApp.setState({ openPathSafe, buildResult: {
      run_id: 1, out_dir, zip_path, copied_mods: 3, copied_configs: 4, warnings: [],
      launch_verified: false, launch_failed: false, launch_log: null, diagnosis: null,
    } });
    await renderBuild();
    const result = screen.getByRole("region", { name: t("build.section.done") });
    expect(within(result).getByRole("heading", { name: t("build.doneTitle") })).toBeTruthy();
    expect(within(result).getByText(t("build.launchVerifiedSkipped"))).toBeTruthy();
    expect(within(result).getByText(out_dir).tagName).toBe("DD");
    expect(within(result).getByText(zip_path).tagName).toBe("DD");
    const zipAction = within(result).getByRole("button", { name: t("build.openZip") });
    expect(zipAction.dataset.variant).toBe("primary");
    expect(zipAction.compareDocumentPosition(within(result).getByText(out_dir)) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(result).getByRole("button", { name: t("build.openDir") }).dataset.variant).toBe("secondary");
    fireEvent.click(within(result).getByRole("button", { name: t("build.openZip") }));
    expect(openPathSafe).toHaveBeenCalledExactlyOnceWith(zip_path);
  });

  it("步骤条键盘导航不绕过分类和Java门槛，查看完成阶段不会误标完成事实", async () => {
    useApp.setState({ clientInstance: null, result: null });
    await renderBuild();
    const first = stageButton(t("build.section.pick"));
    first.focus();
    fireEvent.keyDown(first, { key: "End" });
    expect(document.activeElement).toBe(first);
    await update({ clientInstance: { root: "D:/实例", loader: "fabric", loader_capabilities: { auto_install: "supported" }, warnings: [], loader_version: "0.16.0", game_version: "1.20.1", required_java: 17, mods_count: 1, dirs: [] } });
    fireEvent.keyDown(first, { key: "End" });
    const classify = stageButton(t("build.section.classify"));
    expect(document.activeElement).toBe(classify);
    expect(stageButton(t("build.section.java")).disabled).toBe(true);
    fireEvent.click(first);
    expect(first.getAttribute("aria-current")).toBe("step");
    expect(first.getAttribute("aria-label")).toContain(t("build.status.done"));
    expect(first.getAttribute("aria-label")).toContain(t("build.steps.viewing"));
    expect(classify.getAttribute("aria-label")).toContain(t("build.status.current"));
    expect(screen.getAllByRole("region")).toHaveLength(1);
    await update({ result: scan(), javaPath: "" });
    fireEvent.keyDown(first, { key: "End" });
    expect(document.activeElement).toBe(stageButton(t("build.section.java")));
    expect(stageButton(t("build.section.options")).disabled).toBe(true);
  });

  it("生成选项阶段包含服务端配置", async () => {
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    expect(within(screen.getByRole("region", { name: t("build.section.options") })).getByTestId("服务端配置")).toBeTruthy();
  });

  it("复制、打包与启动分别归组，许可开关仍明确控制两项实际启动", async () => {
    await renderBuild();
    const options = within(screen.getByRole("region", { name: t("build.section.options") }));
    const copying = within(options.getByRole("group", { name: t("build.options.copyGroup") }));
    expect(copying.getByRole("button", { name: t("build.dirs.selectAll") })).toBeTruthy();
    const output = within(options.getByRole("group", { name: t("build.options.outputGroup") }));
    expect(output.getByRole("switch", { name: t("build.zipOnly") })).toBeTruthy();
    const launching = within(options.getByRole("group", { name: t("build.options.launchGroup") }));
    const eula = launching.getByRole("switch", { name: t("build.acceptEula") });
    const validation = launching.getByRole("switch", { name: t("build.verifyLaunch") }) as HTMLButtonElement;
    const inspection = launching.getByRole("switch", { name: t("build.checkLaunch") }) as HTMLButtonElement;
    expect(validation.disabled && inspection.disabled).toBe(true);
    fireEvent.click(eula);
    expect(validation.disabled || inspection.disabled).toBe(false);
    fireEvent.click(validation);
    fireEvent.click(inspection);
    fireEvent.click(eula);
    for (const action of [validation, inspection]) {
      expect(action.disabled).toBe(true);
      expect(action.getAttribute("aria-checked")).toBe("false");
    }
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("分类阶段复用结果视图，切走后卸载表格且不显示重复的生成入口", async () => {
    await renderBuild();
    expect(screen.queryByTestId("分类结果表")).toBeNull();
    fireEvent.click(stageButton(t("build.section.classify")));
    expect(screen.getByTestId("分类结果表")).toBeTruthy();
    expect(screen.queryByRole("button", { name: t("results.complete.gotoBuild") })).toBeNull();
    fireEvent.click(stageButton(t("build.section.java")));
    expect(screen.queryByTestId("分类结果表")).toBeNull();
  });

  it("扫描实时结果可见，其他实例的历史结果不会混入当前分类", async () => {
    useApp.setState({ result: scan(0, { directory: "D:/其他实例/mods" }) });
    await renderBuild();
    expect(screen.queryByTestId("分类结果表")).toBeNull();
    await update({ result: null, scanning: true, scanTask: { ...idleTask(), status: "running" } });
    expect(screen.getByTestId("分类结果表")).toBeTruthy();
    await update({ selectedDir: "D:/其他实例/mods" });
    expect(screen.queryByTestId("分类结果表")).toBeNull();
  });
  it("空实例只开放首步，从浏览目录主操作或折叠的导入入口继续", async () => {
    useApp.setState({ clientInstance: null, result: null });
    await renderBuild();
    const track = screen.getByRole("navigation", { name: t("build.workspace.currentStep") });
    const buttons = within(track).getAllByRole("button") as HTMLButtonElement[];
    expect(buttons).toHaveLength(5);
    expect(buttons.map((button) => button.disabled)).toEqual([false, true, true, true, true]);
    expect(track.querySelectorAll('[aria-current="step"]')).toHaveLength(1);
    expect(screen.getAllByRole("region")).toHaveLength(1);
    const browse = screen.getByRole("button", { name: t("build.workspace.browse") });
    expect(browse.dataset.variant).toBe("primary");
    expect(document.getElementById(browse.getAttribute("aria-describedby")!)?.textContent)
      .toBe(t("build.workspace.chooseHint"));
    expect(screen.queryByText("选择客户端实例目录（含 mods 的那个）")).toBeNull();
    expect(screen.queryByText(t("build.section.pickDesc"))).toBeNull();
    expect(screen.queryByRole("button", { name: t("build.workspace.back") })).toBeNull();
    const importToggle = screen.getByText(t("packImport.title"), { selector: "summary" });
    const importDetails = importToggle.closest("details");
    expect(importDetails?.open).toBe(false);
    fireEvent.click(importToggle);
    expect(importDetails?.open).toBe(true);
    expect(within(importDetails!).queryByRole("heading", { name: t("packImport.title") })).toBeNull();
    expect(within(importDetails!).getByRole("button", { name: t("packImport.choose") }).dataset.variant).toBe("secondary");
    expect(screen.queryByRole("button", { name: t("build.start") })).toBeNull();
  });

  it("实例选择区仅显示一次完整路径，并保留关键事实、警告和下一步", async () => {
    const root = "D:\\客户端实例\\中文整合包";
    useApp.setState({ clientInstance: { ...useApp.getState().clientInstance!, root, warnings: ["实例需核对"] } });
    const { container } = await renderBuild();
    fireEvent.click(stageButton(t("build.section.pick")));
    const stage = screen.getByRole("region", { name: t("build.section.pick") });
    expect(within(stage).getByText(t("build.workspace.directoryLabel")).nextElementSibling?.textContent).toBe(root);
    expect(screen.getAllByText(root)).toHaveLength(1);
    const facts = stage.querySelector(".build-instance-facts")!;
    expect(facts.children).toHaveLength(5);
    expect(facts.textContent).toContain("0.16.0");
    expect(facts.textContent).toContain("1.20.1");
    expect(facts.textContent).toContain(t("build.kv.modCountValue", { count: 1 }));
    expect(facts.textContent).toContain("Java 17");
    expect(within(stage).getByText("实例需核对")).toBeTruthy();
    expect(stage.querySelector(".build-instance-art")).toBeNull();
    expect(within(stage).getByRole("button", { name: t("build.workspace.browse") }).dataset.variant).toBe("secondary");
    expect((screen.getByRole("button", { name: t("build.workspace.next", { step: t("build.section.classify") }) }) as HTMLButtonElement).disabled).toBe(false);
    expect(container.querySelector(".build-stage-content.divide-y")).toBeNull();
  });

  it("无法统计模组时显示未知；真实零项仍显示零", async () => {
    const instance = useApp.getState().clientInstance!;
    useApp.setState({ clientInstance: { ...instance, mods_count: null, warnings: ["无法完整统计模组目录"] } });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.pick")));
    const stage = within(screen.getByRole("region", { name: t("build.section.pick") }));
    expect(stage.getByText(t("build.kv.modCount")).nextElementSibling?.textContent).toBe(t("dependency.unknown"));
    expect(stage.getByText("无法完整统计模组目录")).toBeTruthy();
    await update({ clientInstance: { ...instance, mods_count: 0 } });
    expect(stage.getByText(t("build.kv.modCount")).nextElementSibling?.textContent).toBe(t("build.kv.modCountValue", { count: 0 }));
  });

  it("在其他步骤导入时显示任务，完成失败后继续展示原因与重试入口", async () => {
    await renderBuild();
    const details = screen.getByText(t("packImport.title"), { selector: "summary" }).closest("details")!;
    expect(details.hidden).toBe(true);
    const archive = "D:/整合包.zip";
    await update({ importBusy: true, importArchivePath: archive, importTask: { ...idleTask(), status: "running", stage: "正在校验" } });
    expect(details.hidden).toBe(false);
    expect(details.open).toBe(true);
    fireEvent.click(details.querySelector("summary")!);
    expect(details.open).toBe(true);
    expect(within(details).getByText("正在校验")).toBeTruthy();
    await update({ importBusy: false, importTask: { ...idleTask(), status: "failed" },
      importError: { message: "归档校验失败", retryable: true, cancelled: false, workspace: null, completed: 1, total: 4, reused: 0 } });
    expect(details.hidden).toBe(false);
    expect(details.open).toBe(true);
    expect(within(details).getByText("归档校验失败")).toBeTruthy();
    expect(within(details).getByRole("button", { name: t("packImport.retry") })).toBeTruthy();
    fireEvent.click(details.querySelector("summary")!);
    expect(details.open).toBe(false);
    expect(details.hidden).toBe(false);
    fireEvent.click(details.querySelector("summary")!);
    expect(details.open).toBe(true);
  });

  it("实例浏览选择真实目录后调用probeClient，取消不发探测", async () => {
    const probeClient = vi.fn().mockResolvedValue(undefined);
    useApp.setState({ clientInstance: null, result: null, probeClient });
    await renderBuild();
    vi.mocked(open).mockResolvedValueOnce(null);
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("build.workspace.browse") })); });
    expect(probeClient).not.toHaveBeenCalled();
    vi.mocked(open).mockResolvedValueOnce("D:/中文实例");
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("build.workspace.browse") })); });
    expect(open).toHaveBeenLastCalledWith({ directory: true, multiple: false });
    expect(probeClient).toHaveBeenCalledExactlyOnceWith("D:/中文实例", false);
    expect(stageButton(t("build.section.classify")).disabled).toBe(true);
  });

  it("仅明确确认后允许探测未知客户端结构", async () => {
    const probeClient = vi.fn().mockResolvedValue(undefined);
    vi.mocked(wasPathWarningAccepted).mockReturnValue(true);
    vi.mocked(open).mockResolvedValueOnce("D:/未知实例");
    useApp.setState({ clientInstance: null, result: null, probeClient });
    await renderBuild();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("build.workspace.browse") })); });
    expect(probeClient).toHaveBeenCalledWith("D:/未知实例", true);
  });

  it("阶段切换保留选项，只有当前编辑区能被读屏导航", async () => {
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.click(screen.getByRole("switch", { name: t("build.zipAfter") }));
    fireEvent.click(stageButton(t("build.section.java")));
    expect(screen.getByText(t("build.javaTable.title"))).toBeTruthy();
    expect(screen.getAllByRole("region")).toHaveLength(1);
    expect(screen.queryByRole("switch", { name: t("build.zipAfter") })).toBeNull();
    fireEvent.click(stageButton(t("build.section.options")));
    expect(screen.getByRole("switch", { name: t("build.zipAfter") }).getAttribute("aria-checked")).toBe("true");
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ zipAfter: true, copyDirs: [] })));
  });

  it("只输出 ZIP 时强制打包并向构建请求传递选择", async () => {
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.click(screen.getByRole("switch", { name: t("build.zipOnly") }));
    const zip = screen.getByRole("switch", { name: t("build.zipAfter") }) as HTMLButtonElement;
    expect(zip.getAttribute("aria-checked")).toBe("true");
    expect(zip.disabled).toBe(true);
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ zipOnly: true })));
  });

  it("目录列表标注无需上传项，模组目录不能选择且旧配置和全选都不会带入", async () => {
    const instance = useApp.getState().clientInstance!;
    useApp.setState({
      clientInstance: {
        ...instance,
        dirs: [
          { name: "MoDs", path: "D:/实例/MoDs", file_count: 1, bytes: 10, recommended: false, loader_managed: false },
          { name: "libraries", path: "D:/实例/libraries", file_count: 1, bytes: 5, recommended: false, loader_managed: true },
          { name: "shaderpacks", path: "D:/实例/shaderpacks", file_count: 1, bytes: 20, recommended: false, loader_managed: false },
          { name: "自定义目录", path: "D:/实例/自定义目录", file_count: 1, bytes: 30, recommended: false, loader_managed: false },
        ],
      },
      config: { paths: {}, server: { copy_dirs: ["MoDs", "libraries", "自定义目录"] } } as unknown as Config,
    });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const mods = screen.getByRole("checkbox", { name: /MoDs/ }) as HTMLButtonElement;
    expect(mods.disabled).toBe(true);
    expect(mods.getAttribute("aria-checked")).toBe("false");
    const libraries = screen.getByRole("checkbox", { name: /libraries/ }) as HTMLButtonElement;
    expect(libraries.disabled).toBe(true);
    expect(libraries.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText(t("build.copyDirs.loaderManaged"))).toBeTruthy();
    expect(screen.getByText(t("build.dirs.modsHandled"))).toBeTruthy();
    expect(screen.getByText(t("build.dirs.usuallyNotNeeded"))).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /自定义目录/ }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: t("build.dirs.selectAll") }));
    expect(mods.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByRole("checkbox", { name: /shaderpacks/ }).getAttribute("aria-checked")).toBe("true");
    expect(libraries.getAttribute("aria-checked")).toBe("false");
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ copyDirs: ["shaderpacks", "自定义目录"] })));
  });

  it.each([false, true])("高级规格可以审阅，取消全部不会回退到旧目录（清空=%s）", async (clear) => {
    const spec = { source: "配置/子目录", destination: "服务器配置", include: ["toml"], exclude: ["客户端"], recursive: false };
    useApp.setState({ config: { paths: {}, server: { copy_dirs: ["整目录回退"], copy_specs: [spec] } } as unknown as Config });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    expect(screen.getByRole("checkbox", { name: /配置\/子目录 → 服务器配置/ }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText('包含："toml"；排除："客户端"；仅当前层')).toBeTruthy();
    if (clear) fireEvent.click(screen.getByRole("button", { name: t("build.dirs.clearAll") }));
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ copyDirs: [], copySpecs: clear ? [] : [spec] })));
  });

  it("本轮明确不复制在旧目录切换为高级规格后仍然有效", async () => {
    const spec = { source: "配置", destination: "服务器配置", include: [], exclude: [], recursive: true };
    const config = useApp.getState().config!;
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.click(screen.getByRole("button", { name: t("build.dirs.clearAll") }));
    await update({ config: { ...config, server: { ...config.server, copy_specs: [spec] } } });
    expect(screen.getByRole("checkbox", { name: /配置 → 服务器配置/ }).getAttribute("aria-checked")).toBe("false");
    expandGenerate();
    fireEvent.click(generateButton());
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ copyDirs: [], copySpecs: [] })));
  });

  it("高级规格保留单存档和托管目录限制，并显示没有执行的原因", async () => {
    const valid = { source: "配置", destination: "服务器配置", include: ["toml"], exclude: [], recursive: true };
    const saved = { ...valid, source: "./SaVeS\\旧世界", destination: "配置备份" };
    const worldTarget = { ...valid, destination: "World/子目录" };
    const managed = { ...valid, destination: "libraries/配置" };
    useApp.setState({ config: { paths: {}, server: { copy_dirs: ["旧目录"], copy_specs: [valid, saved, worldTarget, managed] } } as unknown as Config });
    vi.mocked(listClientWorlds).mockResolvedValueOnce({ names: ["生存"], warnings: [] });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const select = screen.getByRole("combobox", { name: t("build.world.label") });
    await within(select).findByRole("option", { name: "生存" });
    fireEvent.change(select, { target: { value: "1" } });
    for (const pattern of [/SaVeS/, /World\/子目录/, /libraries\/配置/]) {
      expect((screen.getByRole("checkbox", { name: pattern }) as HTMLButtonElement).disabled).toBe(true);
    }
    const options = screen.getByRole("region");
    expect(within(options).getAllByText(t("build.copySpecs.worldBlocked"))).toHaveLength(2);
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ worldName: "生存", copyDirs: [], copySpecs: [valid] })));
  });

  it("按实例能力阻止自动安装，同时展示 PCL 跳过提示", async () => {
    const instance = useApp.getState().clientInstance!;
    const warning = "已跳过 PCL/config.v1.yml：超过 4 MiB 读取上限。";
    useApp.setState({ clientInstance: {
      ...instance,
      loader: "quilt",
      loader_capabilities: { auto_install: "unsupported-quilt" },
      warnings: [warning],
    } });
    await renderBuild();
    expect(generateButton().disabled).toBe(true);
    expect(screen.getAllByText(t("build.loaderBlocked.quilt")).length).toBeGreaterThan(0);
    expect(screen.getByText(warning)).toBeTruthy();
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("低版本Java风险未确认时锁定后续阶段，明确接受后仍传递风险标志", async () => {
    const runtime = useApp.getState().javaRuntimes[0]!;
    useApp.setState({ javaRuntimes: [{ ...runtime, major: 8 }] });
    await renderBuild();
    const generate = stageButton(t("build.section.generate")) as HTMLButtonElement;
    expect(generate.disabled).toBe(true);
    expect(generateButton().disabled).toBe(true);
    fireEvent.click(screen.getByRole("checkbox", { name: t("build.javaOverride.toggle") }));
    expect(generate.disabled).toBe(false);
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ acceptJavaRisk: true })));
  });
  it("默认展示选项，不需要输出路径即可进入生成", async () => {
    await renderBuild();
    expect(stageButton(t("build.section.options")).getAttribute("aria-expanded")).toBe("true");
    expandGenerate();
    expect(generateButton().disabled).toBe(false);
    expect(screen.getByText(t("build.section.outDesc"))).toBeTruthy();
  });
  it("存在待确认项时分类确认内容可见，接受后才生成并传给store", async () => {
    useApp.setState({ result: scan(1) });
    await renderBuild();
    const accept = screen.getByRole("checkbox", { name: /保留这 1 个待确认项并生成/ });
    const start = generateButton();
    const generateStep = stageButton(t("build.section.generate")) as HTMLButtonElement;
    expect(generateStep.disabled).toBe(true);
    expect(start.disabled).toBe(true);
    const nextJava = screen.getByRole("button", { name: new RegExp(t("build.workspace.next", { step: t("build.section.java") })) });
    expect(nextJava.getAttribute("title")).toBe(t("build.classify.needReview"));
    fireEvent.click(accept);
    expect(start.disabled).toBe(false);
    expect(generateStep.disabled).toBe(false);
    expandGenerate();
    expect(screen.getByRole("button", { name: t("build.start") })).toBe(start);
    fireEvent.click(start);
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ acceptUnresolved: true })));
  });

  it("可选默认保留，取消不代替待确认同意；预检和生成收到相同策略", async () => {
    const result = scan(1);
    result.profiles.push({ ...result.profiles[0]!, id: "可选", file_name: "可选.jar", verdict: { requirement: "server-optional", supporting: [], dissenting: [], inconclusive: [] } });
    result.summary.total = 2;
    result.summary.server_optional = 1;
    useApp.setState({ result });
    await renderBuild();
    const keep = screen.getByRole("checkbox", { name: /保留 1 个服务端可选模组/ });
    expect(keep.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(keep);
    expect(generateButton().disabled).toBe(true);
    fireEvent.click(screen.getByRole("checkbox", { name: /保留这 1 个待确认项并生成/ }));
    expandGenerate();
    fireEvent.click(generateButton());
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ acceptUnresolved: true, includeOptional: false })));
    expect(api.preflightDependencies).toHaveBeenCalledWith("D:/实例", true, false, { loader: "fabric", gameVersion: "1.20.1", loaderVersion: "0.16.0" });
  });

  it("待确认接受状态不沿用到新一轮或新实例", async () => {
    useApp.setState({ result: scan(1) });
    await renderBuild();
    fireEvent.click(screen.getByRole("checkbox", { name: /保留这 1 个待确认项并生成/ }));
    await update({ result: scan(1, { run_id: 2 }) });
    expect(screen.getByRole("checkbox", { name: /保留这 1 个待确认项并生成/ }).getAttribute("aria-checked")).toBe("false");
    fireEvent.click(screen.getByRole("checkbox", { name: /保留这 1 个待确认项并生成/ }));
    await update({ clientInstance: { ...useApp.getState().clientInstance!, root: "D:/另一个实例" } });
    expandGenerate();
    expect(generateButton().disabled).toBe(true);
  });

  it("重扫失败保留旧结果以及目录往返都不会恢复已确认状态", async () => {
    const result = scan(1);
    useApp.setState({ result });
    await renderBuild();
    const checkbox = () => screen.getByRole("checkbox", { name: /保留这 1 个待确认项并生成/ });
    fireEvent.click(checkbox());
    expect(generateButton().disabled).toBe(false);
    await update({ scanning: true });
    await update({ scanning: false, result });
    expect(checkbox().getAttribute("aria-checked")).toBe("false");
    fireEvent.click(checkbox());
    await update({ selectedDir: "D:/其他目录/mods" });
    await update({ selectedDir: result.directory });
    expect(checkbox().getAttribute("aria-checked")).toBe("false");
  });

  it.each([
    ["其它目录", scan(0, { directory: "D:/另一个实例/mods" })],
    ["取消后的部分结果", scan(0, { cancelled: true })],
    ["空扫描", scan(0, { profiles: [], summary: { ...scan().summary, total: 0, both_sides: 0 } })],
  ])("%s不算分类完成也不能生成", async (_name, result) => {
    useApp.setState({ result });
    await renderBuild();
    expandGenerate();
    expect(generateButton().disabled).toBe(true);
    expect((stageButton(t("build.section.generate")) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("button", { name: new RegExp(t("build.section.classify")) }).getAttribute("aria-label")).toContain(t("build.status.current"));
    fireEvent.click(generateButton());
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("重扫时从其它阶段回到分类阶段，任务反馈保持可见", async () => {
    await renderBuild();
    const classify = screen.getByRole("button", { name: new RegExp(t("build.section.classify")) });
    expect(classify.getAttribute("aria-expanded")).toBe("false");
    await update({ result: null, scanning: true, scanEta: null, scanRead: 2, scanPending: 1,
      scanTask: { ...idleTask(), status: "running", stage: "联网核查 1/2", percent: 75 } });
    expect(classify.getAttribute("aria-expanded")).toBe("true");
    expect(classify.getAttribute("aria-current")).toBe("step");
    expect(screen.getByRole("button", { name: t("classify.stop") })).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: t("task.scanTitle") }).getAttribute("aria-valuenow")).toBe("75");
    expect(screen.getByText("联网核查 1/2")).toBeTruthy();
    expect(screen.getByText(t("task.etaUnknown"))).toBeTruthy();
    expect(screen.getByText(t("task.scanRead", { count: 2 }))).toBeTruthy();
    expect(screen.getByText(t("task.scanPending", { count: 1 }))).toBeTruthy();
    expect(screen.getByText("75%").closest("[data-scan-progress]")?.closest("#build-stage-2")).toBeTruthy();
    expect(screen.getAllByRole("region")).toHaveLength(1);
  });

  it("扫描失败在本页保留原因和重试动作", async () => {
    useApp.setState({ result: null, scanTask: { ...idleTask(), status: "failed", error: "测试扫描失败", retryable: true } });
    await renderBuild();
    expect(screen.getByText("测试扫描失败")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t("task.retry") }));
    expect(runScan).toHaveBeenCalledOnce();
  });

  it("扫描中支持取消，取消中不能重复操作", async () => {
    useApp.setState({ result: null, scanning: true, scanTask: { ...idleTask(), status: "running" } });
    await renderBuild();
    fireEvent.click(screen.getByRole("button", { name: t("classify.stop") }));
    expect(cancelScan).toHaveBeenCalledOnce();
    await update({ scanTask: { ...idleTask(), status: "cancelling" } });
    expect((screen.getByRole("button", { name: new RegExp(t("classify.stopping")) }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("失败重试不能绕过当前待确认门槛", async () => {
    useApp.setState({ result: scan(1), buildTask: { ...idleTask(), status: "failed", error: "测试生成失败", retryable: true } });
    await renderBuild();
    expect(screen.queryByRole("button", { name: t("task.retry") })).toBeNull();
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("任务先报失败但底层尚未结束时不允许重试和重扫", async () => {
    useApp.setState({ building: true, buildTask: { ...idleTask(), status: "failed", error: "测试生成失败", retryable: true } });
    await renderBuild();
    expect(screen.queryByRole("button", { name: t("task.retry") })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: new RegExp(t("build.section.classify")) }));
    expect((screen.getByRole("button", { name: new RegExp(t("build.classify.rerun")) }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("生成不要求选择或检查输出路径", async () => {
    await renderBuild();
    expandGenerate();
    fireEvent.click(generateButton());
    await waitFor(() => expect(startBuild).toHaveBeenCalledOnce());
    expect(startBuild.mock.calls[0]![0]).not.toHaveProperty("outDir");
    expect(checkPath).not.toHaveBeenCalled();
  });
  it("预检全部发现必须明确确认后才传后端令牌", async () => {
    vi.mocked(api.preflightDependencies).mockResolvedValueOnce({ token: "后端风险令牌", checked_mods: 1, findings: [
      { kind: "unknown", severity: "warning", mod_id: "示例", file_name: "示例.jar", dependency_id: "前置", required_version: { kind: "unknown", value: "特殊约束" }, actual_version: null, message: "需要人工核对的约束" },
    ] });
    await renderBuild();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(screen.getByText("需要人工核对的约束")).toBeTruthy());
    expect(api.preflightDependencies).toHaveBeenCalledWith("D:/实例", false, true, { loader: "fabric", gameVersion: "1.20.1", loaderVersion: "0.16.0" });
    expect(startBuild).not.toHaveBeenCalled();
    expect(checkPath).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("checkbox", { name: t("dependency.confirm") }));
    fireEvent.click(screen.getByRole("button", { name: t("dependency.continue") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ dependencyPreflightToken: "后端风险令牌" })));
    expect(checkPath).not.toHaveBeenCalled();
  });

  it("预检返回前扫描结果改变时旧发现不显示也不生成", async () => {
    let 返回!: (value: Awaited<ReturnType<typeof api.preflightDependencies>>) => void;
    vi.mocked(api.preflightDependencies).mockImplementationOnce(() => new Promise((resolve) => { 返回 = resolve; }));
    await renderBuild();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(返回).toBeDefined());
    await update({ result: scan(0, { run_id: 99 }) });
    await act(async () => { 返回({ token: "旧令牌", checked_mods: 1, findings: [{ kind: "missing", severity: "error", mod_id: "旧", file_name: "旧.jar", dependency_id: "旧库", required_version: null, actual_version: null, message: "过期问题" }] }); });
    expect(screen.queryByText("过期问题")).toBeNull();
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("预检等待时高级规格过滤变化使旧意图作废", async () => {
    const spec = { source: "配置", destination: "服务器配置", include: ["toml"], exclude: ["客户端"], recursive: true };
    const config = useApp.getState().config!;
    useApp.setState({ config: { ...config, server: { ...config.server, copy_specs: [spec] } } });
    let finish!: (report: Awaited<ReturnType<typeof api.preflightDependencies>>) => void;
    vi.mocked(api.preflightDependencies).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await renderBuild();
    expandGenerate();
    fireEvent.click(generateButton());
    await waitFor(() => expect(finish).toBeDefined());
    const updated = { ...spec, exclude: ["客户端", "本地备份"] };
    await update({ config: { ...config, server: { ...config.server, copy_specs: [updated] } } });
    await act(async () => { finish({ token: "旧意图", checked_mods: 1, findings: [] }); });
    expect(startBuild).not.toHaveBeenCalled();
    fireEvent.click(generateButton());
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ copySpecs: [updated] })));
  });

  it("等待预检时可回看设置，返回依赖预检聚焦标题且不提交生成", async () => {
    let 返回!: (value: Awaited<ReturnType<typeof api.preflightDependencies>>) => void;
    vi.mocked(api.preflightDependencies).mockImplementationOnce(() => new Promise((resolve) => { 返回 = resolve; }));
    await renderBuild();
    expandGenerate();
    fireEvent.click(generateButton());
    await waitFor(() => expect(返回).toBeDefined());
    fireEvent.click(stageButton(t("build.section.options")));
    await act(async () => { 返回({ token: "等待确认", checked_mods: 1, findings: [
      { kind: "needs-review", severity: "unknown", mod_id: "示例", file_name: "示例.jar", dependency_id: "库", required_version: null, actual_version: null, message: "仍需核对" },
    ] }); });
    expect(screen.queryByRole("checkbox", { name: t("dependency.confirm") })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("dependency.review") }));
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: t("dependency.title") }));
    expect(screen.getByRole("checkbox", { name: t("dependency.confirm") }).getAttribute("aria-checked")).toBe("false");
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("同一路径的选择版本变更也会作废已经确认的依赖报告", async () => {
    vi.mocked(api.preflightDependencies).mockResolvedValue({ token: "选定版本令牌", checked_mods: 1, findings: [
      { kind: "needs-review", severity: "warning", mod_id: "示例", file_name: "示例.jar", dependency_id: "库", required_version: null, actual_version: null, message: "仍需核对" },
    ] });
    await renderBuild();
    expandGenerate();
    fireEvent.click(generateButton());
    fireEvent.click(await screen.findByRole("checkbox", { name: t("dependency.confirm") }));
    const before = useApp.getState().clientInstance!;
    await update({ clientInstance: { ...before, loader_version: "0.17.0" } });
    expect(screen.queryByRole("checkbox", { name: t("dependency.confirm") })).toBeNull();
    fireEvent.click(generateButton());
    await waitFor(() => expect(api.preflightDependencies).toHaveBeenLastCalledWith("D:/实例", false, true, { loader: "fabric", gameVersion: "1.20.1", loaderVersion: "0.17.0" }));
    expect((await screen.findByRole("checkbox", { name: t("dependency.confirm") })).getAttribute("aria-checked")).toBe("false");
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("预检确认后人工改判改变会清除确认并重新预检", async () => {
    const finding = { kind: "missing", severity: "error" as const, mod_id: "示例", file_name: "示例.jar", dependency_id: "库", required_version: null, actual_version: null, message: "缺少库" };
    vi.mocked(api.preflightDependencies).mockResolvedValue({ token: "每次预检", checked_mods: 1, findings: [finding] });
    await renderBuild();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(screen.getByText("缺少库")).toBeTruthy());
    fireEvent.click(screen.getByRole("checkbox", { name: t("dependency.confirm") }));
    const config = useApp.getState().config!;
    await update({ config: { ...config, overrides: [] } });
    expect(screen.queryByRole("checkbox", { name: t("dependency.confirm") })).toBeNull();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(api.preflightDependencies).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByRole("checkbox", { name: t("dependency.confirm") }).getAttribute("aria-checked")).toBe("false"));
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("默认开启启动验证但尚未同意EULA时，不传不可用的验证选项", async () => {
    const config = useApp.getState().config!;
    useApp.setState({ config: { ...config, server: { ...config.server, verify_launch: true } } });
    await renderBuild();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ verifyLaunch: false, acceptEula: false })));
  });
});
