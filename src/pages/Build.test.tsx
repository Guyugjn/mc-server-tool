import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("../lib/path-check", () => ({ checkPath: vi.fn().mockResolvedValue(true), confirmPathAction: vi.fn().mockResolvedValue(true), invalidatePathCheck: vi.fn(), wasPathWarningAccepted: vi.fn().mockReturnValue(false) }));
import { Build } from "./Build";
import { Results } from "./Results";

vi.mock("./settings/Server", () => ({ ServerSettings: () => <div data-testid="服务端配置" /> }));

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

vi.mock("../lib/bridge", async (original) => ({
  ...(await original<typeof import("../lib/bridge")>()),
  IN_TAURI: true,
  listClientWorlds: vi.fn().mockResolvedValue([]),
}));

const startBuild = vi.fn().mockResolvedValue(undefined);
const runScan = vi.fn().mockResolvedValue(undefined);
const cancelScan = vi.fn().mockResolvedValue(undefined);


/** 等待初始存档查询的 Promise 回调与状态更新完成；受控的未决查询不在此等待。 */
async function renderBuild() {
  let view!: ReturnType<typeof render>;
  await act(async () => { view = render(<Build />); });
  return view;
}

function scan(unresolved = 0, overrides: Partial<ScanResult> = {}): ScanResult {
  const profiles = [{
    id: "示例模组",
    file_name: "示例模组.jar",
    readable: true,
    verdict: { requirement: unresolved ? "unresolved" : "both-sides", dissenting: [] },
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
  vi.mocked(listClientWorlds).mockReset().mockResolvedValue([]);
  vi.mocked(checkPath).mockResolvedValue(true);
  vi.mocked(wasPathWarningAccepted).mockReturnValue(false);
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false, media: query, onchange: null,
    addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false,
  }));
  Element.prototype.scrollIntoView = vi.fn();
  const result = scan();
  useApp.setState({
    config: {
      paths: { last_build_dir: "D:/输出" },
      server: { copy_dirs: [], zip_after: false, verify_launch: false },
    } as unknown as Config,
    clientInstance: { root: "D:/实例", loader: "fabric", loader_version: "0.16.0", game_version: "1.20.1", required_java: 17, mods_count: 1, dirs: [] },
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
    buildError: null,
    buildResult: null,
    buildTask: idleTask(),
    scanTask: idleTask(),
    startBuild, runScan, cancel: cancelScan,
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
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
    vi.mocked(listClientWorlds).mockResolvedValueOnce([name]);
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
    let finishOld!: (value: string[]) => void;
    vi.mocked(listClientWorlds).mockImplementation((clientRoot) => clientRoot === "D:/实例"
      ? new Promise((resolve) => { finishOld = resolve; })
      : Promise.resolve(["新世界"]));
    await renderBuild();
    const original = useApp.getState().clientInstance!;
    await update({ clientInstance: { ...original, root: "D:/新实例" } });
    await waitFor(() => expect(listClientWorlds).toHaveBeenCalledWith("D:/新实例"));
    await act(async () => { finishOld(["旧世界"]); });
    await update({ clientInstance: { ...original, root: "D:/新实例" }, result: scan(0, { directory: "D:/新实例/mods" }), selectedDir: "D:/新实例/mods" });
    fireEvent.click(stageButton(t("build.section.options")));
    const select = screen.getByRole("combobox", { name: t("build.world.label") }) as HTMLSelectElement;
    expect(select.value).toBe("");
    expect(within(select).getByRole("option", { name: "新世界" })).toBeTruthy();
    expect(within(select).queryByRole("option", { name: "旧世界" })).toBeNull();
  });

  it("已选存档在实例切换后清空，即使新实例存在同名存档", async () => {
    vi.mocked(listClientWorlds).mockResolvedValue(["共同存档"]);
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
    vi.mocked(listClientWorlds).mockResolvedValueOnce(["生存"]);
    const instance = useApp.getState().clientInstance!;
    useApp.setState({ clientInstance: { ...instance, dirs: [{ name: "saves", path: "D:/实例/saves", file_count: 1, bytes: 1, recommended: true }] } });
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
    expect(screen.queryByRole("checkbox", { name: /忽略这/ })).toBeNull();
    expect(screen.queryByTestId("分类结果表")).toBeNull();
  });

  it("待确认决策位于嵌入表格之前，不藏在长表格后面", async () => {
    useApp.setState({ result: scan(1) });
    await renderBuild();
    const accept = screen.getByRole("checkbox", { name: /忽略这/ });
    const table = screen.getByTestId("分类结果表");
    expect(accept.compareDocumentPosition(table) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("路径确认等待中更改打包选项会作废旧生成请求", async () => {
    let finish!: (value: boolean) => void;
    vi.mocked(checkPath).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await renderBuild();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    expect(generateButton().disabled).toBe(true);
    fireEvent.click(stageButton(t("build.section.options")));
    fireEvent.click(screen.getByRole("switch", { name: t("build.zipOnly") }));
    await act(async () => { finish(true); });
    expect(startBuild).not.toHaveBeenCalled();
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ zipOnly: true })));
  });

  it("生成前确认未结束时重复点击只检查一次，拒绝后能重新点击", async () => {
    let finish!: (value: boolean) => void;
    vi.mocked(checkPath).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await renderBuild();
    const start = generateButton();
    fireEvent.click(start);
    fireEvent.click(start);
    expect(checkPath).toHaveBeenCalledOnce();
    await act(async () => { finish(false); });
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

  it("路径检查失败显示错误并允许恢复，不留下未处理拒绝", async () => {
    const notify = { ...useApp.getState().notify, error: vi.fn() };
    useApp.setState({ notify });
    vi.mocked(checkPath).mockRejectedValueOnce(new Error("路径检查不可用"));
    await renderBuild();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(notify.error).toHaveBeenCalledWith(expect.stringContaining("路径检查不可用")));
    expect(generateButton().disabled).toBe(false);
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("输出浏览旧确认不会覆盖后来手填的新目录", async () => {
    let finish!: (value: boolean) => void;
    vi.mocked(open).mockResolvedValueOnce("D:/浏览的旧目录");
    vi.mocked(checkPath).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const panel = screen.getByRole("region", { name: t("build.section.options") });
    fireEvent.click(within(panel).getAllByRole("button", { name: t("common.browse") })[0]!);
    await waitFor(() => expect(checkPath).toHaveBeenCalledOnce());
    const input = screen.getByRole("textbox", { name: t("build.kv.outDir") }) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "D:/手填新目录" } });
    await act(async () => { finish(true); });
    expect(input.value).toBe("D:/手填新目录");
  });

  it.each(["Java", "输出", "图标"]) ("%s文件对话框失败会显示错误", async (kind) => {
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
      fireEvent.click(within(panel).getAllByRole("button", { name: t("common.browse") })[kind === "输出" ? 0 : 1]!);
    }
    await waitFor(() => expect(notify.error).toHaveBeenCalledWith(expect.stringContaining(`${kind}选择失败`)));
  });
});

describe("生成服务端的线性流程", () => {
  it("生成选项阶段包含服务端配置", async () => {
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    expect(within(screen.getByRole("region", { name: t("build.section.options") })).getByTestId("服务端配置")).toBeTruthy();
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
  it("空实例始终展示五阶段，只允许第一阶段且只有一个实例浏览入口", async () => {
    useApp.setState({ clientInstance: null, result: null });
    await renderBuild();
    const track = screen.getByRole("navigation", { name: t("build.workspace.currentStep") });
    const buttons = within(track).getAllByRole("button") as HTMLButtonElement[];
    expect(buttons).toHaveLength(5);
    expect(buttons.map((button) => button.disabled)).toEqual([false, true, true, true, true]);
    expect(track.querySelectorAll('[aria-current="step"]')).toHaveLength(1);
    expect(screen.getAllByRole("region")).toHaveLength(1);
    expect(screen.getAllByRole("button", { name: t("build.workspace.browse") })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: t("build.start") })).toBeNull();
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
    const next = screen.getByRole("button", { name: new RegExp(t("build.workspace.next", { step: t("build.section.classify") })) }) as HTMLButtonElement;
    expect(next.disabled).toBe(true);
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

  it("阶段切换保留输出草稿和选项，只有当前编辑区能被读屏导航", async () => {
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const input = screen.getByPlaceholderText(t("build.outPlaceholder")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "D:/保留的草稿" } });
    fireEvent.click(screen.getByRole("switch", { name: t("build.zipAfter") }));
    fireEvent.click(stageButton(t("build.section.java")));
    expect(screen.getByText(t("build.javaTable.title"))).toBeTruthy();
    expect(screen.getAllByRole("region")).toHaveLength(1);
    expect(screen.queryByRole("switch", { name: t("build.zipAfter") })).toBeNull();
    fireEvent.click(stageButton(t("build.section.options")));
    expect(screen.getByPlaceholderText(t("build.outPlaceholder"))).toBe(input);
    expect(input.value).toBe("D:/保留的草稿");
    expect(screen.getByRole("switch", { name: t("build.zipAfter") }).getAttribute("aria-checked")).toBe("true");
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ outDir: "D:/保留的草稿", zipAfter: true, copyDirs: [] })));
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
          { name: "MoDs", path: "D:/实例/MoDs", file_count: 1, bytes: 10, recommended: false },
          { name: "shaderpacks", path: "D:/实例/shaderpacks", file_count: 1, bytes: 20, recommended: false },
          { name: "自定义目录", path: "D:/实例/自定义目录", file_count: 1, bytes: 30, recommended: false },
        ],
      },
      config: { paths: { last_build_dir: "D:/输出" }, server: { copy_dirs: ["MoDs", "自定义目录"] } } as unknown as Config,
    });
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const mods = screen.getByRole("checkbox", { name: /MoDs/ }) as HTMLButtonElement;
    expect(mods.disabled).toBe(true);
    expect(mods.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText(t("build.dirs.modsHandled"))).toBeTruthy();
    expect(screen.getByText(t("build.dirs.usuallyNotNeeded"))).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /自定义目录/ }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: t("build.dirs.selectAll") }));
    expect(mods.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByRole("checkbox", { name: /shaderpacks/ }).getAttribute("aria-checked")).toBe("true");
    expandGenerate();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ copyDirs: ["shaderpacks", "自定义目录"] })));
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
  it("完整分类与Java就绪后，空复制目录实例也会自动展示输出位置", async () => {
    useApp.setState({ config: { paths: {}, server: { copy_dirs: [] } } as unknown as Config });
    await renderBuild();
    expect(screen.getByPlaceholderText(t("build.outPlaceholder"))).toBeTruthy();
    const options = stageButton(t("build.section.options"));
    expect(options.getAttribute("aria-expanded")).toBe("true");
  });

  it("首次输入输出目录推进第五步但不卸载输入框或丢焦点", async () => {
    useApp.setState({ config: { paths: {}, server: { copy_dirs: [] } } as unknown as Config });
    await renderBuild();
    const input = screen.getByPlaceholderText(t("build.outPlaceholder")) as HTMLInputElement;
    input.focus();
    fireEvent.change(input, { target: { value: "D" } });
    expect(document.activeElement).toBe(input);
    expect(screen.getByPlaceholderText(t("build.outPlaceholder"))).toBe(input);
    fireEvent.change(input, { target: { value: "D:/新输出" } });
    expect(input.value).toBe("D:/新输出");
  });

  it("主动清空历史输出路径后不自动复活，退回选项步并阻止生成", async () => {
    await renderBuild();
    fireEvent.click(stageButton(t("build.section.options")));
    const input = screen.getByPlaceholderText(t("build.outPlaceholder")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "" } });
    expect(input.value).toBe("");
    expandGenerate();
    expect(generateButton().disabled).toBe(true);
    expect(stageButton(t("build.section.generate")).getAttribute("title")).toBe(t("build.needOutDir"));
    expect(stageButton(t("build.section.generate")).disabled).toBe(true);
  });

  it("存在待确认项时分类确认内容可见，接受后才生成并传给store", async () => {
    useApp.setState({ result: scan(1) });
    await renderBuild();
    const accept = screen.getByRole("checkbox", { name: /忽略这 1 个待确认项/ });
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

  it("待确认接受状态不沿用到新一轮或新实例", async () => {
    useApp.setState({ result: scan(1) });
    await renderBuild();
    fireEvent.click(screen.getByRole("checkbox", { name: /忽略这 1 个待确认项/ }));
    await update({ result: scan(1, { run_id: 2 }) });
    expect(screen.getByRole("checkbox", { name: /忽略这 1 个待确认项/ }).getAttribute("aria-checked")).toBe("false");
    fireEvent.click(screen.getByRole("checkbox", { name: /忽略这 1 个待确认项/ }));
    await update({ clientInstance: { ...useApp.getState().clientInstance!, root: "D:/另一个实例" } });
    expandGenerate();
    expect(generateButton().disabled).toBe(true);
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
    await update({ result: null, scanning: true, scanTask: { ...idleTask(), status: "running" } });
    expect(classify.getAttribute("aria-expanded")).toBe("true");
    expect(classify.getAttribute("aria-current")).toBe("step");
    expect(screen.getByRole("button", { name: t("classify.stop") })).toBeTruthy();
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

  it("生成前使用服务端输出路径专用检查，拒绝后不生成", async () => {
    vi.mocked(checkPath).mockResolvedValueOnce(false);
    await renderBuild();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(checkPath).toHaveBeenCalledWith("D:/输出", "server-output", { scope: "build-output", sourcePath: "D:/实例" }));
    expect(startBuild).not.toHaveBeenCalled();
  });

  it("默认开启启动验证但尚未同意EULA时，不传不可用的验证选项", async () => {
    const config = useApp.getState().config!;
    useApp.setState({ config: { ...config, server: { ...config.server, verify_launch: true } } });
    await renderBuild();
    fireEvent.click(screen.getByRole("button", { name: t("build.start") }));
    await waitFor(() => expect(startBuild).toHaveBeenCalledWith(expect.objectContaining({ verifyLaunch: false, acceptEula: false })));
  });
});
