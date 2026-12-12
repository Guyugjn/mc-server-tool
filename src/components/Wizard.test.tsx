import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { open } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import { probePath, type PathProbeResult } from "../lib/bridge";
import { useApp } from "../store/app";
import { PathCheckDialog } from "./PathCheckDialog";
import { Wizard } from "./Wizard";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true, probePath: vi.fn() }));

const 目录 = "D:/中文实例/mods";
const 正常: PathProbeResult = { severity: "ok", message: "", suggested_path: null, can_continue: true };
const 警告: PathProbeResult = { severity: "warning", message: "请核对所选目录", suggested_path: null, can_continue: true };
const 拒绝: PathProbeResult = { severity: "error", message: "目录不可用", suggested_path: null, can_continue: false };
const 保存引导完成 = vi.fn(async () => { useApp.setState({ showWizard: false }); });
const 提交目录 = vi.fn((path: string) => { useApp.setState({ selectedDir: path }); });
const 开始分类 = vi.fn();
const 环境自检 = vi.fn();
const 获取引导 = () => screen.getByRole("dialog", { name: t("wizard.title") });
const 选择目录 = () => within(获取引导()).getByRole("button", { name: t("wizard.start") });
const 跳过引导 = () => within(获取引导()).getByRole("button", { name: t("wizard.skip") });
const 查看环境 = () => within(获取引导()).getByRole("button", { name: t("wizard.environment") });

function 延迟返回<T>() {
  let 返回!: (value: T) => void;
  const 请求 = new Promise<T>((resolve) => { 返回 = resolve; });
  return { 请求, 返回 };
}

function 测试窗口() {
  const visible = useApp((state) => state.showWizard);
  return <><PathCheckDialog />{visible && <Wizard />}</>;
}

beforeEach(() => {
  vi.mocked(open).mockReset();
  vi.mocked(probePath).mockReset();
  vi.clearAllMocks();
  useApp.setState({
    showWizard: true, dismissWizard: 保存引导完成, selectedDir: "", setSelectedDir: 提交目录,
    runScan: 开始分类, runSelfCheck: 环境自检, module: "classify", classifyTab: "flow", settingsTab: "sources", settingsTarget: null,
    scanning: false, clearingResult: false, building: false, importBusy: false, taskWarnings: [],
  });
});
afterEach(cleanup);

it("突出选择目录，模态焦点循环，Escape 跳过并恢复旧焦点", async () => {
  render(<button>原入口</button>);
  const 原入口 = screen.getByRole("button", { name: "原入口" });
  原入口.focus();
  render(<StrictMode><测试窗口 /></StrictMode>);

  expect(获取引导().getAttribute("aria-modal")).toBe("true");
  expect(document.getElementById(获取引导().getAttribute("aria-describedby")!)?.textContent).toBe(t("wizard.subtitle"));
  expect(document.activeElement).toBe(选择目录());
  expect(选择目录().getAttribute("data-variant")).toBe("primary");
  expect(跳过引导().getAttribute("data-variant")).toBe("ghost");
  expect(环境自检).not.toHaveBeenCalled();
  expect(open).not.toHaveBeenCalled();
  expect(probePath).not.toHaveBeenCalled();

  fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(查看环境());
  fireEvent.keyDown(document, { key: "Tab" });
  expect(document.activeElement).toBe(选择目录());
  原入口.focus();
  expect(document.activeElement).toBe(选择目录());
  await act(async () => { fireEvent.keyDown(document, { key: "Escape" }); });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(保存引导完成).toHaveBeenCalledTimes(1);
  expect(document.activeElement).toBe(原入口);
});

it("环境入口只打开设置的常规分区，不启动自检或分类", () => {
  render(<测试窗口 />);
  fireEvent.click(查看环境());
  expect(useApp.getState()).toMatchObject({ module: "settings", settingsTab: "paths", settingsTarget: { section: "environment" } });
  expect(保存引导完成).toHaveBeenCalledTimes(1);
  expect(环境自检).not.toHaveBeenCalled();
  expect(开始分类).not.toHaveBeenCalled();
  expect(probePath).not.toHaveBeenCalled();
});

it("拒绝重复打开，取消原生选择后留在引导并能立即重选", async () => {
  const 待选 = 延迟返回<null>();
  vi.mocked(open).mockReturnValueOnce(待选.请求).mockResolvedValueOnce(目录);
  vi.mocked(probePath).mockResolvedValueOnce(正常);
  render(<测试窗口 />);
  const 按钮 = 选择目录();
  fireEvent.click(按钮);
  fireEvent.click(按钮);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(open).toHaveBeenCalledExactlyOnceWith({ directory: true, multiple: false });
  expect(保存引导完成).not.toHaveBeenCalled();
  expect(按钮.getAttribute("aria-disabled")).toBe("true");
  await act(async () => 待选.返回(null));
  expect(保存引导完成).not.toHaveBeenCalled();
  expect(probePath).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(按钮);
  expect(按钮.hasAttribute("aria-disabled")).toBe(false);

  await act(async () => { fireEvent.click(按钮); });
  expect(probePath).toHaveBeenCalledExactlyOnceWith(目录, "mods", undefined);
  expect(提交目录).toHaveBeenCalledExactlyOnceWith(目录);
  expect(useApp.getState().classifyTab).toBe("scan");
  expect(保存引导完成).toHaveBeenCalledTimes(1);
  expect(开始分类).not.toHaveBeenCalled();
});

it("选择器打开失败时播报错误并恢复重试", async () => {
  vi.mocked(open).mockRejectedValueOnce(new Error("目录选择器不可用"));
  render(<测试窗口 />);
  const 按钮 = 选择目录();
  await act(async () => { fireEvent.click(按钮); });
  expect(screen.getByRole("alert").textContent).toBe(t("wizard.pickFailed", { detail: "目录选择器不可用" }));
  expect(保存引导完成).not.toHaveBeenCalled();
  expect(按钮.hasAttribute("aria-disabled")).toBe(false);
  expect(document.activeElement).toBe(按钮);
});

it("路径准入继续独立显示警告；Escape 只关闭上层，明确确认才提交", async () => {
  vi.mocked(open).mockResolvedValue(目录);
  vi.mocked(probePath).mockResolvedValueOnce(警告).mockResolvedValueOnce(警告);
  render(<测试窗口 />);
  const 按钮 = 选择目录();
  await act(async () => { fireEvent.click(按钮); });
  expect(document.activeElement).toBe(within(screen.getByRole("alertdialog")).getByRole("button", { name: t("pathCheck.chooseAgain") }));
  expect(提交目录).not.toHaveBeenCalled();
  await act(async () => { fireEvent.keyDown(document, { key: "Escape" }); });
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(保存引导完成).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(按钮);
  await act(async () => { fireEvent.click(按钮); });
  await act(async () => { fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: t("pathCheck.continue") })); });
  expect(提交目录).toHaveBeenCalledExactlyOnceWith(目录);
  expect(保存引导完成).toHaveBeenCalledTimes(1);
});

it("路径硬拒绝后仍能跳过或重选，不更改工作区目录", async () => {
  vi.mocked(open).mockResolvedValue(目录);
  vi.mocked(probePath).mockResolvedValue(拒绝);
  render(<测试窗口 />);
  await act(async () => { fireEvent.click(选择目录()); });
  const 警告框 = within(screen.getByRole("alertdialog"));
  expect(警告框.queryByRole("button", { name: t("pathCheck.continue") })).toBeNull();
  await act(async () => { fireEvent.click(警告框.getByRole("button", { name: t("common.close") })); });
  expect(提交目录).not.toHaveBeenCalled();
  expect(保存引导完成).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(选择目录());
  fireEvent.click(跳过引导());
  expect(保存引导完成).toHaveBeenCalledTimes(1);
});

it("跳过后忽略迟到的原生选择，不再探查目录", async () => {
  const 待选 = 延迟返回<string>();
  vi.mocked(open).mockReturnValue(待选.请求);
  render(<测试窗口 />);
  fireEvent.click(选择目录());
  fireEvent.click(跳过引导());
  await act(async () => 待选.返回(目录));
  expect(probePath).not.toHaveBeenCalled();
  expect(提交目录).not.toHaveBeenCalled();
  expect(保存引导完成).toHaveBeenCalledTimes(1);
});

it("离开后丢弃正在检查的目录，迟到的警告不再出现", async () => {
  const 待查 = 延迟返回<PathProbeResult>();
  vi.mocked(open).mockResolvedValue(目录);
  vi.mocked(probePath).mockReturnValue(待查.请求);
  render(<测试窗口 />);
  await act(async () => { fireEvent.click(选择目录()); });
  expect(screen.getByRole("status").textContent).toBe(t("wizard.validating"));
  fireEvent.click(查看环境());
  await act(async () => 待查.返回(警告));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(提交目录).not.toHaveBeenCalled();
  expect(保存引导完成).toHaveBeenCalledTimes(1);
});

it("等候检查时若已有新目录，迟到的通过结果不会覆盖它", async () => {
  const 待查 = 延迟返回<PathProbeResult>();
  vi.mocked(open).mockResolvedValue(目录);
  vi.mocked(probePath).mockReturnValue(待查.请求);
  render(<测试窗口 />);
  await act(async () => { fireEvent.click(选择目录()); });
  act(() => useApp.setState({ selectedDir: "D:/新目录/mods" }));
  await act(async () => 待查.返回(正常));
  expect(useApp.getState().selectedDir).toBe("D:/新目录/mods");
  expect(提交目录).not.toHaveBeenCalled();
  expect(保存引导完成).not.toHaveBeenCalled();
  expect(选择目录().hasAttribute("aria-disabled")).toBe(false);
});

it("关闭引导后不把焦点从新出现的上层对话框抢回去", async () => {
  render(<button>原入口</button>);
  const 原入口 = screen.getByRole("button", { name: "原入口" });
  原入口.focus();
  const { rerender } = render(<测试窗口 />);
  await act(async () => {
    rerender(<div data-close-guard role="dialog" aria-modal="true"><button>继续处理保存</button></div>);
  });
  expect(document.activeElement).not.toBe(原入口);
  expect(screen.getByRole("button", { name: "继续处理保存" })).toBeTruthy();
});

it("选定目录后把键盘焦点交给分类的下一步", async () => {
  vi.mocked(open).mockResolvedValue(目录);
  vi.mocked(probePath).mockResolvedValue(正常);
  render(<><section tabIndex={-1} id="classify-stage-2" aria-label="分类下一步" /><测试窗口 /></>);
  await act(async () => { fireEvent.click(选择目录()); });
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "分类下一步" }));
});
